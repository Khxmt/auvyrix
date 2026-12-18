//! SQLite storage for the media library.
//!
//! One table of tracks plus an FTS5 index over the text columns. Albums,
//! artists and genres are **derived** with `GROUP BY` rather than stored:
//! a denormalised album table would need invalidating on every tag edit and
//! every rescan. The cost of the choice is paid once per browse, not once per
//! scan — 28 ms for the album grid over 50k rows, measured by the `bench`
//! module, against a 120 ms bar.
//!
//! Two things hold that up, and both are easy to break by accident. Grouping
//! and ordering must use the **same collation**, or no index can serve both
//! and every row goes through a temp B-tree. And a grouping expression must be
//! written out, not referred to by a `SELECT` alias — an index matches the
//! expression as written, and through the alias the same query took 259 ms.
//! [`ALBUM_ARTIST`] exists so that expression is identical everywhere.
//!
//! Grouping is `COLLATE NOCASE`, so tags differing only in case are one album,
//! one artist, one genre. Every filter that consumes a grouping key compares
//! in the same collation; a binary `=` there would open a row on fewer tracks
//! than the row said it had.
//!
//! Threading: a `Connection` is not `Sync`, so callers own theirs. The command
//! handlers share one behind a mutex, and the scanner opens its own on the scan
//! thread. WAL mode plus a busy timeout is what makes that safe — a reader
//! never blocks the scanner's writes, and a writer that collides backs off
//! instead of returning `SQLITE_BUSY` to the UI.
//!
//! Everything in here treats its inputs as untrusted: paths come from the
//! user's disk, tags come from files written by other software, and the search
//! string comes from the webview. No value is ever formatted into SQL — the
//! search query is the one that looks like an exception and is handled in
//! [`fts_query`].

use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use serde::Serialize;

/// Schema migrations, applied in order. Index into this array **is** the
/// schema version: `user_version` records how many have run, so a migration is
/// appended and never edited in place once released.
const MIGRATIONS: &[&str] = &[
    // v1 — tracks, the FTS index, and the triggers that keep them in step.
    r#"
    CREATE TABLE tracks (
        id           INTEGER PRIMARY KEY,
        path         TEXT    NOT NULL UNIQUE,
        folder       TEXT    NOT NULL,
        title        TEXT    NOT NULL,
        artist       TEXT    NOT NULL DEFAULT '',
        album_artist TEXT    NOT NULL DEFAULT '',
        album        TEXT    NOT NULL DEFAULT '',
        genre        TEXT    NOT NULL DEFAULT '',
        year         INTEGER,
        track_no     INTEGER,
        disc_no      INTEGER,
        duration     REAL    NOT NULL DEFAULT 0,
        sample_rate  INTEGER NOT NULL DEFAULT 0,
        bit_depth    INTEGER NOT NULL DEFAULT 0,
        channels     INTEGER NOT NULL DEFAULT 0,
        codec        TEXT    NOT NULL DEFAULT '',
        size_bytes   INTEGER NOT NULL DEFAULT 0,
        mtime        INTEGER NOT NULL DEFAULT 0,
        artwork_id   TEXT,
        added_at     INTEGER NOT NULL
    );

    CREATE INDEX tracks_album        ON tracks(album, disc_no, track_no);
    CREATE INDEX tracks_artist       ON tracks(artist);
    CREATE INDEX tracks_album_artist ON tracks(album_artist);
    CREATE INDEX tracks_folder       ON tracks(folder);
    CREATE INDEX tracks_genre        ON tracks(genre);

    -- `content='tracks'` keeps the text in one place: the index stores only
    -- the inverted terms and reads columns back from `tracks` by rowid.
    -- remove_diacritics 2 is what makes "bjork" find "Björk".
    CREATE VIRTUAL TABLE tracks_fts USING fts5(
        title, artist, album, album_artist, genre,
        content='tracks',
        content_rowid='id',
        tokenize='unicode61 remove_diacritics 2'
    );

    -- An external-content FTS table does not observe writes to its content
    -- table; these triggers are the whole synchronisation mechanism. The
    -- 'delete' command rows are required — without them a row updated in
    -- place leaves its old terms behind and the index returns stale hits.
    CREATE TRIGGER tracks_fts_insert AFTER INSERT ON tracks BEGIN
        INSERT INTO tracks_fts(rowid, title, artist, album, album_artist, genre)
        VALUES (new.id, new.title, new.artist, new.album, new.album_artist, new.genre);
    END;

    CREATE TRIGGER tracks_fts_delete AFTER DELETE ON tracks BEGIN
        INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album, album_artist, genre)
        VALUES ('delete', old.id, old.title, old.artist, old.album, old.album_artist, old.genre);
    END;

    CREATE TRIGGER tracks_fts_update AFTER UPDATE ON tracks BEGIN
        INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album, album_artist, genre)
        VALUES ('delete', old.id, old.title, old.artist, old.album, old.album_artist, old.genre);
        INSERT INTO tracks_fts(rowid, title, artist, album, album_artist, genre)
        VALUES (new.id, new.title, new.artist, new.album, new.album_artist, new.genre);
    END;
    "#,
    // v2 — indexes in the collation the browse screens group and order in.
    //
    // The v1 indexes are binary-collated, so `GROUP BY album COLLATE NOCASE`
    // could not use one and SQLite fell back to `USE TEMP B-TREE FOR GROUP BY`
    // over every row: 178 ms for the album grid's first page at 50k tracks,
    // and the browse pages that query five times. These carry the grouping
    // expressions exactly as the queries write them, which is what lets SQLite
    // match an expression index at all.
    //
    // `tracks_album_group` also serves the artwork subquery in `ALBUM_SELECT`,
    // which looks a track up by album, album-artist, disc and track number.
    r#"
    CREATE INDEX tracks_album_group ON tracks(
        album COLLATE NOCASE,
        COALESCE(NULLIF(album_artist, ''), artist) COLLATE NOCASE,
        disc_no, track_no);

    CREATE INDEX tracks_artist_group ON tracks(
        COALESCE(NULLIF(album_artist, ''), artist) COLLATE NOCASE);

    CREATE INDEX tracks_genre_group ON tracks(genre COLLATE NOCASE);
    "#,
    // v3 — the Folders view reads from the library, so a folder needs the same
    // treatment the browse screens got in v2, and a path needs to match the way
    // Windows compares one.
    //
    // `tracks_folder` from v1 is binary-collated and cannot serve
    // `WHERE folder = ? COLLATE NOCASE`; without a matching index SQLite
    // rebuilds the v2 temp B-tree this schema spent a version removing. The
    // trailing columns are the full `ORDER BY`, down to the `title` tiebreaker
    // — leaving the last term out still cost a temp B-tree, just a smaller one.
    //
    // `tracks_path_nocase` is what lets [`track_by_path`] match case-insensitively.
    // The `UNIQUE(path)` constraint stays binary — changing a constraint needs
    // a table rebuild, and the duplicate it would guard against is prevented at
    // the source instead, in `library_add_folder`.
    //
    // Totals arrive as nullable columns: a file that never declared "of 15"
    // should read as unknown, not as zero.
    r#"
    CREATE INDEX tracks_folder_group ON tracks(
        folder COLLATE NOCASE,
        disc_no, track_no, title COLLATE NOCASE);

    CREATE INDEX tracks_path_nocase ON tracks(path COLLATE NOCASE);

    ALTER TABLE tracks ADD COLUMN track_total INTEGER;
    ALTER TABLE tracks ADD COLUMN disc_total  INTEGER;
    "#,
    // v4 — the tag-reader revision, and the indexes the Songs screen sorts by.
    //
    // `tag_rev` is what lets a fixed tag reader reach a library that is already
    // indexed. The scanner skips any file whose size and mtime match what the
    // database holds, which is correct for a file nobody edited — and wrong for
    // a file the *reader* now reads better. Three tag bugs were fixed with no
    // effect on an existing library because of it: 40% of this developer's
    // files kept a NULL year that the fixed reader finds. Rows written before
    // this column existed default to 0, so the first scan after a bump re-reads
    // every file once and then goes quiet again. See [`super::tags::TAG_REV`].
    //
    // The three sort indexes carry a trailing `id` so each order is total: two
    // tracks with the same title, the same `added_at` or the same duration
    // would otherwise come back in whatever order the scan happened to produce,
    // and a virtualized list that renumbers its rows between pages looks like
    // it is losing them.
    r#"
    ALTER TABLE tracks ADD COLUMN tag_rev INTEGER NOT NULL DEFAULT 0;

    CREATE INDEX tracks_title_sort ON tracks(title COLLATE NOCASE, id);
    CREATE INDEX tracks_added      ON tracks(added_at, id);
    CREATE INDEX tracks_duration   ON tracks(duration, id);
    "#,
    // v5 — ReplayGain, as declared by the file. Nullable throughout: a file
    // that was never measured has no gain, which is not the same as a gain of
    // 0 dB, and the engine's gain maths keeps that distinction. Existing rows
    // fill in on the next scan, because `TAG_REV` rose with this migration.
    r#"
    ALTER TABLE tracks ADD COLUMN replay_track_gain REAL;
    ALTER TABLE tracks ADD COLUMN replay_track_peak REAL;
    ALTER TABLE tracks ADD COLUMN replay_album_gain REAL;
    ALTER TABLE tracks ADD COLUMN replay_album_peak REAL;
    "#,
];

/// Columns every track query selects, in the order [`track_from_row`] reads.
///
/// Table-qualified: [`search`] joins `tracks_fts`, which carries columns of the
/// same names, and an unqualified `title` across that join is an error rather
/// than a silent pick of either side.
const TRACK_COLUMNS: &str = "tracks.id, tracks.path, tracks.title, tracks.artist, \
     tracks.album_artist, tracks.album, tracks.genre, tracks.year, tracks.track_no, \
     tracks.track_total, tracks.disc_no, tracks.disc_total, tracks.duration, \
     tracks.sample_rate, tracks.bit_depth, tracks.channels, tracks.codec, \
     tracks.artwork_id, tracks.replay_track_gain, tracks.replay_track_peak, \
     tracks.replay_album_gain, tracks.replay_album_peak";

/// Disc and track number, with the files that declared neither at the end.
///
/// `NULL` sorts before every number in SQLite, so a plain `ORDER BY disc_no,
/// track_no` puts the untagged files at the *top* of a record — above track 1,
/// which reads as a scrambled album rather than as missing tags. The `IS NULL`
/// terms are what move them to the end, where "unnumbered" belongs.
///
/// The cost is that `tracks_album_group` and `tracks_folder_group` no longer
/// serve the whole `ORDER BY`, so SQLite sorts the result in a temp B-tree.
/// Every query that uses this filters to one album, artist, genre or directory
/// first and is bounded by the command layer's row cap, so the sort is over a
/// few dozen rows rather than over the table.
const DISC_TRACK_ORDER: &str =
    "tracks.disc_no IS NULL, tracks.disc_no, tracks.track_no IS NULL, tracks.track_no";

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database is newer than this build (schema v{found}, this build knows v{known})")]
    FromTheFuture { found: u32, known: u32 },
}

/// A track as the UI lists it.
///
/// `title` falls back to the file stem when the file carries no tag; `artist`
/// and `album` stay empty rather than being guessed from the path, which is
/// the same rule the phase 1 folder listing follows. `artwork_id` is the
/// thumbnail cache key, null when the track has no art.
#[derive(Debug, Clone, Serialize)]
pub struct Track {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub genre: String,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    /// How many tracks the release declares, for "3 of 12". `None` when the
    /// file never said — which is not the same as a release of one track.
    pub track_total: Option<i64>,
    pub disc_no: Option<i64>,
    pub disc_total: Option<i64>,
    /// Seconds; 0 when the file declares no duration.
    pub duration: f64,
    pub sample_rate: i64,
    /// Significant bits, or 0 for a lossy codec.
    pub bit_depth: i64,
    pub channels: i64,
    pub codec: String,
    pub artwork_id: Option<String>,
    /// Declared ReplayGain gains in decibels and peaks as linear magnitudes,
    /// straight from the file's tags. `None` throughout for a file no tagger
    /// measured; a stored gain is a fact about the file, never a claim about
    /// what is being applied — that is the engine snapshot's `replay_gain_db`.
    pub replay_track_gain: Option<f64>,
    pub replay_track_peak: Option<f64>,
    pub replay_album_gain: Option<f64>,
    pub replay_album_peak: Option<f64>,
}

/// One row of the album browse: the grouping key plus what the grid shows.
#[derive(Debug, Clone, Serialize)]
pub struct Album {
    /// Album title as tagged. Empty for tracks with no album tag, which group
    /// together under one "no album" entry rather than vanishing.
    pub album: String,
    /// Album artist when tagged, otherwise the track artist; a compilation
    /// with per-track artists collapses to its album artist here.
    pub artist: String,
    pub year: Option<i64>,
    pub track_count: i64,
    /// Total seconds across the album's tracks.
    pub duration: f64,
    /// Artwork of the album's first track that has any, for the grid tile.
    pub artwork_id: Option<String>,
}

/// One row of the artist or genre browse.
#[derive(Debug, Clone, Serialize)]
pub struct NamedGroup {
    pub name: String,
    pub track_count: i64,
    pub album_count: i64,
}

/// What the library holds right now, for the settings screen.
#[derive(Debug, Clone, Copy, Serialize, Default)]
pub struct LibraryStats {
    pub tracks: i64,
    pub albums: i64,
    pub artists: i64,
    /// Total seconds of audio in the library.
    pub duration: f64,
}

/// Open (or create) the library database and bring its schema up to date.
///
/// WAL mode so a scan's writes never block a browse, `synchronous = NORMAL`
/// because a lost library is a rescan rather than lost user data, and a busy
/// timeout so a collision waits instead of surfacing as an error in the UI.
pub fn open(path: &Path) -> Result<Connection, DbError> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = Connection::open(path)?;
    configure(&conn)?;
    migrate(&conn)?;
    Ok(conn)
}

/// In-memory database with the same schema.
///
/// Used by the tests, and as the fallback when the file on disk cannot be
/// opened: an unreadable library must not stop the app from starting, the same
/// rule the settings file follows. Nothing persists, and the reason is logged.
pub fn open_in_memory() -> Result<Connection, DbError> {
    let conn = Connection::open_in_memory()?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&conn)?;
    Ok(conn)
}

fn configure(conn: &Connection) -> Result<(), DbError> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

/// Fold the write-ahead log back into the database and truncate it to nothing.
///
/// WAL auto-checkpointing only runs **on a write commit**, so a library that
/// has been written once and then only read keeps whatever log that write left
/// behind — on this developer's machine, 48 MB of it beside a 294-track
/// database, re-validated on every start. Called when a scan finishes and once
/// on exit, which are the two moments after which no further write is coming.
pub fn checkpoint_truncate(conn: &Connection) -> Result<(), DbError> {
    // The pragma answers with a row (busy, log frames, checkpointed frames);
    // it has to be consumed or the statement never runs. A database with no
    // WAL answers with nothing, which is not an error here.
    let _: Option<(i64, i64, i64)> = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    Ok(())
}

/// A freelist of this many pages is worth a `VACUUM` on its own.
///
/// 4096 pages is 16 MB at the default page size: enough to be worth a second
/// of rewriting, and far above anything a few hundred deleted tracks leave.
const MIN_FREE_PAGES: i64 = 4_096;

/// `VACUUM` when the database is mostly holes, and report whether it ran.
///
/// Deleting rows returns their pages to a freelist rather than to the
/// filesystem, so a library that held 50k tracks and now holds 294 keeps the
/// 50k-track file — 49 MB of which 97% was free, here. Both conditions have to
/// hold: a proportion alone would rewrite a tiny database for nothing, and a
/// page count alone would rewrite a large healthy one.
///
/// Called at open, before the connection is shared, because `VACUUM` cannot run
/// inside a transaction and needs no other statement live on the connection.
pub fn reclaim_if_bloated(conn: &Connection) -> Result<bool, DbError> {
    let pages: i64 = conn.query_row("PRAGMA page_count", [], |row| row.get(0))?;
    let free: i64 = conn.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
    if free < MIN_FREE_PAGES || pages <= 0 || free * 4 < pages {
        return Ok(false);
    }
    // Without this the vacuum copies pages the log is about to supersede.
    checkpoint_truncate(conn)?;
    conn.execute_batch("VACUUM")?;
    checkpoint_truncate(conn)?;
    Ok(true)
}

/// Apply every migration the database has not seen yet.
///
/// A database written by a *newer* build is left untouched and reported: the
/// alternative is a half-understood schema, and silently dropping a library
/// because the user downgraded once is worse than refusing to open it.
fn migrate(conn: &Connection) -> Result<(), DbError> {
    let version: u32 =
        conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap_or_default();
    let known = MIGRATIONS.len() as u32;
    if version > known {
        return Err(DbError::FromTheFuture { found: version, known });
    }

    for (index, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        conn.execute_batch(migration)?;
        // `user_version` takes no parameter binding, hence the format!. The
        // value is a usize from an array index, never user input.
        conn.execute_batch(&format!("PRAGMA user_version = {}", index + 1))?;
    }
    Ok(())
}

/// A row the scanner is about to write. Separate from [`Track`] because it
/// carries the filesystem facts (`mtime`, `size_bytes`) that the UI never
/// needs and lacks the `id` the database assigns.
#[derive(Debug, Clone, Default)]
pub struct TrackRecord {
    pub path: String,
    pub folder: String,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub genre: String,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    pub track_total: Option<i64>,
    pub disc_no: Option<i64>,
    pub disc_total: Option<i64>,
    pub duration: f64,
    pub sample_rate: i64,
    pub bit_depth: i64,
    pub channels: i64,
    pub codec: String,
    pub size_bytes: i64,
    pub mtime: i64,
    pub artwork_id: Option<String>,
    /// Declared ReplayGain values, as read from the file. See [`Track`].
    pub replay_track_gain: Option<f32>,
    pub replay_track_peak: Option<f32>,
    pub replay_album_gain: Option<f32>,
    pub replay_album_peak: Option<f32>,
    /// Revision of the tag reader that produced this row. See
    /// [`super::tags::TAG_REV`].
    pub tag_rev: i64,
}

/// Insert or update one batch of tracks in a single transaction.
///
/// Batched on purpose: one transaction per file turns a 10k-track scan into
/// 10k fsyncs. `ON CONFLICT(path) DO UPDATE` is what makes a rescan idempotent
/// — the same tree scanned twice updates rows in place and never duplicates
/// them, which is the phase's dedup requirement.
pub fn upsert_batch(conn: &mut Connection, records: &[TrackRecord]) -> Result<usize, DbError> {
    let tx = conn.transaction()?;
    let mut written = 0usize;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO tracks (
                 path, folder, title, artist, album_artist, album, genre, year,
                 track_no, track_total, disc_no, disc_total, duration,
                 sample_rate, bit_depth, channels, codec, size_bytes, mtime,
                 artwork_id, tag_rev,
                 replay_track_gain, replay_track_peak,
                 replay_album_gain, replay_album_peak, added_at
             ) VALUES (
                 ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                 ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, unixepoch()
             )
             ON CONFLICT(path) DO UPDATE SET
                 folder = excluded.folder,
                 title = excluded.title,
                 artist = excluded.artist,
                 album_artist = excluded.album_artist,
                 album = excluded.album,
                 genre = excluded.genre,
                 year = excluded.year,
                 track_no = excluded.track_no,
                 track_total = excluded.track_total,
                 disc_no = excluded.disc_no,
                 disc_total = excluded.disc_total,
                 duration = excluded.duration,
                 sample_rate = excluded.sample_rate,
                 bit_depth = excluded.bit_depth,
                 channels = excluded.channels,
                 codec = excluded.codec,
                 size_bytes = excluded.size_bytes,
                 mtime = excluded.mtime,
                 artwork_id = excluded.artwork_id,
                 tag_rev = excluded.tag_rev,
                 replay_track_gain = excluded.replay_track_gain,
                 replay_track_peak = excluded.replay_track_peak,
                 replay_album_gain = excluded.replay_album_gain,
                 replay_album_peak = excluded.replay_album_peak",
        )?;
        for r in records {
            written += stmt.execute(params![
                r.path,
                r.folder,
                r.title,
                r.artist,
                r.album_artist,
                r.album,
                r.genre,
                r.year,
                r.track_no,
                r.track_total,
                r.disc_no,
                r.disc_total,
                r.duration,
                r.sample_rate,
                r.bit_depth,
                r.channels,
                r.codec,
                r.size_bytes,
                r.mtime,
                r.artwork_id,
                r.tag_rev,
                r.replay_track_gain.map(f64::from),
                r.replay_track_peak.map(f64::from),
                r.replay_album_gain.map(f64::from),
                r.replay_album_peak.map(f64::from),
            ])?;
        }
    }
    tx.commit()?;
    Ok(written)
}

/// What one path's row already says, for deciding whether a rescan must re-read
/// its tags: `(size_bytes, mtime, tag_rev)`. `None` when the path is new to the
/// library.
///
/// The first two are filesystem facts; the third is which revision of the tag
/// reader produced the row, so a fixed reader can claim a file the filesystem
/// says is untouched.
pub fn stat_of(conn: &Connection, path: &str) -> Result<Option<(i64, i64, i64)>, DbError> {
    Ok(conn
        .query_row(
            "SELECT size_bytes, mtime, tag_rev FROM tracks WHERE path = ?1",
            params![path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?)
}

/// Every path the library knows under `root`, for finding the ones that are
/// gone. Matched on the stored prefix with `LIKE` escaped, so a root named
/// `C:\Music%` cannot turn into a wildcard.
pub fn paths_under(conn: &Connection, root: &str) -> Result<Vec<String>, DbError> {
    let pattern = format!("{}%", escape_like(root));
    let mut stmt =
        conn.prepare("SELECT path FROM tracks WHERE path LIKE ?1 ESCAPE '\\' ORDER BY path")?;
    let rows = stmt.query_map(params![pattern], |row| row.get::<_, String>(0))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Delete the given paths. Used for files that vanished between scans and for
/// a root the user removed.
pub fn delete_paths(conn: &mut Connection, paths: &[String]) -> Result<usize, DbError> {
    let tx = conn.transaction()?;
    let mut removed = 0usize;
    {
        let mut stmt = tx.prepare_cached("DELETE FROM tracks WHERE path = ?1")?;
        for path in paths {
            removed += stmt.execute(params![path])?;
        }
    }
    tx.commit()?;
    Ok(removed)
}

/// Remove every track whose path lies under `root`.
pub fn delete_under(conn: &Connection, root: &str) -> Result<usize, DbError> {
    let pattern = format!("{}%", escape_like(root));
    Ok(conn.execute("DELETE FROM tracks WHERE path LIKE ?1 ESCAPE '\\'", params![pattern])?)
}

/// Counts for the library header.
///
/// `albums` counts what the album grid *shows* — one row per (album,
/// album-artist) pair, [`albums`]'s own grouping — rather than distinct album
/// names. The two disagree whenever one name is credited to more than one album
/// artist, which on a compilation-heavy library is often: 169 names against the
/// 177 tiles on screen here. A header that contradicts the list under it reads
/// as a bug in whichever of the two the user trusts less.
///
/// Untagged tracks are counted the same way the grid counts them: they group
/// into one "no album" tile, and that tile is one album.
pub fn stats(conn: &Connection) -> Result<LibraryStats, DbError> {
    let sql = format!(
        "SELECT (SELECT COUNT(*) FROM tracks),
                (SELECT COUNT(*) FROM (
                     SELECT 1 FROM tracks
                     GROUP BY album COLLATE NOCASE, {ALBUM_ARTIST} COLLATE NOCASE)),
                (SELECT COUNT(DISTINCT NULLIF({ALBUM_ARTIST}, '') COLLATE NOCASE)
                   FROM tracks),
                (SELECT COALESCE(SUM(duration), 0) FROM tracks)"
    );
    Ok(conn.query_row(&sql, [], |row| {
        Ok(LibraryStats {
            tracks: row.get(0)?,
            albums: row.get(1)?,
            artists: row.get(2)?,
            duration: row.get(3)?,
        })
    })?)
}

fn track_from_row(row: &Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: row.get(0)?,
        path: row.get(1)?,
        title: row.get(2)?,
        artist: row.get(3)?,
        album_artist: row.get(4)?,
        album: row.get(5)?,
        genre: row.get(6)?,
        year: row.get(7)?,
        track_no: row.get(8)?,
        track_total: row.get(9)?,
        disc_no: row.get(10)?,
        disc_total: row.get(11)?,
        duration: row.get(12)?,
        sample_rate: row.get(13)?,
        bit_depth: row.get(14)?,
        channels: row.get(15)?,
        codec: row.get(16)?,
        artwork_id: row.get(17)?,
        replay_track_gain: row.get(18)?,
        replay_track_peak: row.get(19)?,
        replay_album_gain: row.get(20)?,
        replay_album_peak: row.get(21)?,
    })
}

/// Tracks of one album, in disc and track order — the order a listener
/// expects, not the order the files were scanned in.
pub fn album_tracks(
    conn: &Connection,
    album: &str,
    artist: &str,
    limit: i64,
) -> Result<Vec<Track>, DbError> {
    let sql = format!(
        "SELECT {TRACK_COLUMNS} FROM tracks
         WHERE album = ?1 COLLATE NOCASE
           AND {ALBUM_ARTIST} = ?2 COLLATE NOCASE
         ORDER BY {DISC_TRACK_ORDER}, tracks.title COLLATE NOCASE, tracks.id
         LIMIT ?3"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![album, artist, limit], track_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// How a Songs list is ordered.
///
/// A sort is an enum rather than a string reaching the SQL because the `ORDER
/// BY` is interpolated: the variant chooses between clauses written here, and
/// nothing a caller sends is ever formatted into the query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackSort {
    Title,
    Artist,
    Album,
    Added,
    Duration,
}

impl TrackSort {
    /// Parse the wire form. `None` for anything else — an unknown sort is a
    /// caller bug, and silently falling back to `Title` would hide it behind a
    /// list that looks almost right.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "title" => Some(Self::Title),
            "artist" => Some(Self::Artist),
            "album" => Some(Self::Album),
            "added" => Some(Self::Added),
            "duration" => Some(Self::Duration),
            _ => None,
        }
    }

    /// The `ORDER BY` for this sort, with `desc` applied to the leading key.
    ///
    /// Only the leading key reverses. Reversing the whole clause would play an
    /// album backwards inside a descending artist list, which is not what
    /// "Z–A by artist" asks for.
    ///
    /// Every clause ends at a unique column, so the order is total and a row
    /// cannot move between pages as the list is fetched. `Title`, `Added` and
    /// `Duration` are each served whole by a v4 index; `Artist` and `Album`
    /// sort, as the artist and genre browse lists already do.
    fn order_by(self, desc: bool) -> String {
        let d = if desc { " DESC" } else { "" };
        match self {
            Self::Title => format!("tracks.title COLLATE NOCASE{d}, tracks.id"),
            Self::Added => format!("tracks.added_at{d}, tracks.id"),
            Self::Duration => format!("tracks.duration{d}, tracks.id"),
            Self::Artist => format!(
                "{ALBUM_ARTIST} COLLATE NOCASE{d}, tracks.album COLLATE NOCASE, \
                 {DISC_TRACK_ORDER}, tracks.title COLLATE NOCASE, tracks.id"
            ),
            Self::Album => format!(
                "tracks.album COLLATE NOCASE{d}, {ALBUM_ARTIST} COLLATE NOCASE, \
                 {DISC_TRACK_ORDER}, tracks.title COLLATE NOCASE, tracks.id"
            ),
        }
    }
}

/// How the Songs list is narrowed before it is sorted.
///
/// The browse screens are the shape of the library, so narrowing one is a
/// query, not a pass over rows the webview already holds: the Songs list can be
/// the whole library, and filtering it in TypeScript would mean paging 50k rows
/// across the bridge to show 300 of them.
#[derive(Debug, Clone, Default)]
pub struct TrackFilter {
    /// Genre, matched `COLLATE NOCASE` against the whole tag — the same value
    /// the genre browse groups by, so a filter and a drill-down agree on what
    /// one genre holds. `None`, and the empty string, mean every genre.
    pub genre: Option<String>,
    /// Which audio formats to keep.
    pub quality: TrackQuality,
}

impl TrackFilter {
    /// The `WHERE` terms and their bound values, in parameter order.
    ///
    /// Terms are built here rather than interpolated at the call site so that
    /// the only thing a caller can put into the SQL is a choice between clauses
    /// written in this file; the genre itself is always bound.
    fn clauses(&self) -> (Vec<String>, Vec<Value>) {
        let mut terms: Vec<String> = Vec::new();
        let mut args: Vec<Value> = Vec::new();

        if let Some(genre) = self.genre.as_deref().filter(|g| !g.is_empty()) {
            args.push(Value::Text(genre.to_string()));
            terms.push(format!("tracks.genre = ?{} COLLATE NOCASE", args.len()));
        }
        if let Some(predicate) = self.quality.predicate() {
            terms.push(format!("({predicate})"));
        }

        (terms, args)
    }
}

/// Audio-format bands the Songs list can be narrowed to.
///
/// Decided from what the library already records rather than from the codec
/// name: `bit_depth` is 0 for every lossy codec and the significant bit count
/// for every lossless one, which is the one field that answers this without a
/// list of format names to keep up to date.
///
/// A row written before the tag reader recorded a depth reads as lossy. That is
/// the same staleness the `tag_rev` bump in the v4 migration exists to clear,
/// and the first scan after an upgrade fixes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackQuality {
    /// Every format.
    #[default]
    Any,
    /// Anything that decodes to its original samples.
    Lossless,
    /// Lossless *and* beyond CD: more than 16 bits, or faster than 48 kHz.
    HiRes,
    /// Lossy only.
    Lossy,
}

impl TrackQuality {
    /// Parse the wire form. `None` for anything else, so an unknown band is an
    /// error rather than a silent fall back to `Any` — which would show the
    /// whole library under a heading that says it is filtered.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "any" => Some(Self::Any),
            "lossless" => Some(Self::Lossless),
            "hires" => Some(Self::HiRes),
            "lossy" => Some(Self::Lossy),
            _ => None,
        }
    }

    /// The `WHERE` term for this band, or `None` when it keeps everything.
    fn predicate(self) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::Lossless => Some("tracks.bit_depth > 0"),
            // Lossless first: a 48 kHz MP3 is not hi-res, and its depth is 0.
            Self::HiRes => Some(
                "tracks.bit_depth > 16 OR (tracks.bit_depth > 0 AND tracks.sample_rate > 48000)",
            ),
            Self::Lossy => Some("tracks.bit_depth = 0"),
        }
    }
}

/// Every track in the library, one page at a time.
///
/// The Songs screen's query. Unlike the album, artist and genre lists this one
/// genuinely pages: it is not an aggregate, so an offset can be resumed, and a
/// 50k-track library would be 10 MB of JSON in one answer.
///
/// `filter` narrows before the sort. With a genre set, `tracks_genre_group`
/// serves the filter and the result is sorted in a temp B-tree — the sort
/// indexes from v4 cover the unfiltered list, which is the common case, and
/// a filtered list is a fraction of the rows.
pub fn tracks(
    conn: &Connection,
    sort: TrackSort,
    desc: bool,
    filter: &TrackFilter,
    limit: i64,
    offset: i64,
) -> Result<Vec<Track>, DbError> {
    let order = sort.order_by(desc);
    let (terms, mut args) = filter.clauses();
    let where_sql =
        if terms.is_empty() { String::new() } else { format!(" WHERE {}", terms.join(" AND ")) };

    // The page's own two parameters follow whatever the filter bound, so their
    // indices depend on it; they are appended rather than numbered by hand.
    args.push(Value::Integer(limit));
    let limit_ix = args.len();
    args.push(Value::Integer(offset));
    let offset_ix = args.len();

    let sql = format!(
        "SELECT {TRACK_COLUMNS} FROM tracks{where_sql} \
         ORDER BY {order} LIMIT ?{limit_ix} OFFSET ?{offset_ix}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args), track_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// `limit` tracks drawn at random from the whole library.
///
/// What "shuffle category" plays: a run pulled from everything indexed rather
/// than from whatever list happens to be on screen.
///
/// Deliberately **not** a sixth [`TrackSort`] variant. Every variant there is
/// index-served and resumable at an offset, which is the property the Songs
/// screen's paging rests on; a random order has neither — page two would
/// re-roll the order and repeat rows page one already showed. The same lesson
/// the `GROUP BY` browse lists learned, applied before it can bite. So this is
/// one bounded request and there is no offset to pass.
///
/// Cost: `ORDER BY RANDOM()` cannot use an index, so SQLite scans the table
/// and keeps a heap of `limit` rows. That is one full pass — the same order of
/// cost as the aggregate browse queries, which also scan, and it runs once per
/// press rather than once per frame.
pub fn random_tracks(conn: &Connection, limit: i64) -> Result<Vec<Track>, DbError> {
    let sql = format!("SELECT {TRACK_COLUMNS} FROM tracks ORDER BY RANDOM() LIMIT ?1");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![limit], track_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// The album-artist expression: the album artist when tagged, else the track
/// artist.
///
/// Interpolated wherever an album is grouped, filtered or ordered, rather than
/// referred to by the `artist` output alias, because **an index can only match
/// the expression as written**. Grouping by the alias makes SQLite fall back to
/// `USE TEMP B-TREE FOR GROUP BY` over every row — 259 ms for one page of the
/// album grid at 50k tracks, against 187 ms for the whole list once the
/// expression is spelled out and `tracks_album_group` can stream it.
///
/// [`ALBUM_SELECT`] is a plain `const`, not a format template, so the copies
/// inside it are written out and have to be kept in step by hand.
const ALBUM_ARTIST: &str = "COALESCE(NULLIF(tracks.album_artist, ''), tracks.artist)";

/// Columns of one album row, up to but not including its `GROUP BY`.
///
/// Shared by [`albums`] and [`artist_albums`] so the two cannot drift: an
/// album showing a different cover depending on which screen you reached it
/// from would look like a bug, and would be one.
const ALBUM_SELECT: &str = "SELECT album,
                COALESCE(NULLIF(album_artist, ''), artist) AS artist,
                MIN(year),
                COUNT(*),
                COALESCE(SUM(duration), 0),
                -- One tile needs one picture: the lowest-numbered track that
                -- has art, so the choice is stable across rescans.
                -- The grouping expression is repeated rather than referred
                -- to by its output alias: inside a correlated subquery SQLite
                -- would resolve a bare `artist` to the column, not the alias,
                -- and compilations would pick up the wrong tile.
                (SELECT t2.artwork_id FROM tracks t2
                  WHERE t2.album = tracks.album
                    AND COALESCE(NULLIF(t2.album_artist, ''), t2.artist)
                      = COALESCE(NULLIF(tracks.album_artist, ''), tracks.artist)
                    AND t2.artwork_id IS NOT NULL
                  ORDER BY t2.disc_no, t2.track_no LIMIT 1)
         FROM tracks";

fn album_from_row(row: &Row<'_>) -> rusqlite::Result<Album> {
    Ok(Album {
        album: row.get(0)?,
        artist: row.get(1)?,
        year: row.get(2)?,
        track_count: row.get(3)?,
        duration: row.get(4)?,
        artwork_id: row.get(5)?,
    })
}

/// Albums by name. `limit` bounds what crosses the IPC bridge; the UI pages
/// rather than asking for 50k rows at once.
pub fn albums(conn: &Connection, limit: i64, offset: i64) -> Result<Vec<Album>, DbError> {
    let sql = format!(
        "{ALBUM_SELECT}
         GROUP BY album COLLATE NOCASE, {ALBUM_ARTIST} COLLATE NOCASE
         ORDER BY album COLLATE NOCASE, {ALBUM_ARTIST} COLLATE NOCASE
         LIMIT ?1 OFFSET ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![limit, offset], album_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Albums credited to one artist, oldest first.
///
/// Chronological rather than alphabetical: an artist screen is a discography,
/// and a listener scanning it is looking for a period, not a letter. Albums
/// with no year tag sort last — `NULL` would otherwise head the list and put
/// the least-identified releases first.
///
/// The filter repeats the full `COALESCE` with table-qualified columns: a bare
/// `artist` in the `WHERE` would resolve to the column rather than to the
/// aliased album-artist expression, so a compilation would be matched by its
/// featured performers instead of its album artist.
pub fn artist_albums(conn: &Connection, artist: &str, limit: i64) -> Result<Vec<Album>, DbError> {
    let sql = format!(
        "{ALBUM_SELECT}
         WHERE {ALBUM_ARTIST} = ?1 COLLATE NOCASE
         GROUP BY album COLLATE NOCASE, {ALBUM_ARTIST} COLLATE NOCASE
         ORDER BY MIN(year) IS NULL, MIN(year), album COLLATE NOCASE
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![artist, limit], album_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Every track credited to one artist, in discography order.
///
/// This is what "play everything by this artist" reads, so the order is the
/// one a listener would queue by hand: album by album, and within an album by
/// disc and track rather than by title.
pub fn artist_tracks(conn: &Connection, artist: &str, limit: i64) -> Result<Vec<Track>, DbError> {
    let sql = format!(
        "SELECT {TRACK_COLUMNS} FROM tracks
         WHERE {ALBUM_ARTIST} = ?1 COLLATE NOCASE
         ORDER BY tracks.year IS NULL, tracks.year, tracks.album COLLATE NOCASE,
                  {DISC_TRACK_ORDER}, tracks.title COLLATE NOCASE, tracks.id
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![artist, limit], track_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Every track tagged with one genre, grouped by album so a genre reads as a
/// run of records rather than as a shuffled pile of singles.
pub fn genre_tracks(conn: &Connection, genre: &str, limit: i64) -> Result<Vec<Track>, DbError> {
    let sql = format!(
        "SELECT {TRACK_COLUMNS} FROM tracks
         WHERE tracks.genre = ?1 COLLATE NOCASE
         ORDER BY {ALBUM_ARTIST} COLLATE NOCASE, tracks.album COLLATE NOCASE,
                  {DISC_TRACK_ORDER}, tracks.title COLLATE NOCASE, tracks.id
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![genre, limit], track_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// One track by path, compared the way the filesystem underneath compares one.
///
/// This is how library metadata — artwork above all — is attached to whatever
/// the engine reports playing, since the engine knows a path and nothing else.
///
/// The match is `COLLATE NOCASE`, served by `tracks_path_nocase`, because
/// Windows paths are case-insensitive and the two sides of this lookup are
/// spelled by different people: the scanner stores whatever casing the walk
/// produced from a configured root, while the Folders view hands over whatever
/// the user typed. A binary match dropped the artwork of every file whose
/// spelling disagreed, which looked exactly like a file with no cover.
///
/// `UNIQUE(path)` itself is still binary, so two rows differing only in case
/// could in principle exist and `LIMIT 1` would pick one. Nothing creates that
/// pair any more — `library_add_folder` refuses a root that only differs in
/// case or nests inside another — and removing the constraint would mean
/// rebuilding the table.
pub fn track_by_path(conn: &Connection, path: &str) -> Result<Option<Track>, DbError> {
    let sql =
        format!("SELECT {TRACK_COLUMNS} FROM tracks WHERE tracks.path = ?1 COLLATE NOCASE LIMIT 1");
    Ok(conn.query_row(&sql, params![path], track_from_row).optional()?)
}

/// Tracks the library holds for one directory, in disc and track order.
///
/// Not recursive: one directory, the same scope [`list_folder`] browses, so the
/// Folders view can show the library's rows for exactly what is on screen.
/// `folder` is matched `COLLATE NOCASE` for the reason [`track_by_path`] is,
/// and `tracks_folder_group` carries the filter and the order together.
///
/// [`list_folder`]: super::list_folder
pub fn folder_tracks(conn: &Connection, folder: &str, limit: i64) -> Result<Vec<Track>, DbError> {
    let sql = format!(
        "SELECT {TRACK_COLUMNS} FROM tracks
         WHERE tracks.folder = ?1 COLLATE NOCASE
         ORDER BY {DISC_TRACK_ORDER}, tracks.title COLLATE NOCASE, tracks.id
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![folder, limit], track_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Whether the library holds any track from this directory.
///
/// What the Folders view asks before it decides between showing tags and
/// offering to index. Deliberately "any", not "all": a directory part-way
/// through its first scan is already indexed, and the rows fill in as it runs.
pub fn folder_is_indexed(conn: &Connection, folder: &str) -> Result<bool, DbError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM tracks WHERE folder = ?1 COLLATE NOCASE LIMIT 1",
            params![folder],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

/// Distinct albums inside a group, counted the way the album grid counts them.
///
/// One tile per (album, album-artist) pair, so a genre holding "Greatest Hits"
/// by two different artists reports two albums rather than one. SQLite has no
/// multi-column `COUNT(DISTINCT)`, so the pair is joined with a separator that
/// cannot occur in a tag, and `lower` stands in for `COLLATE NOCASE` — both are
/// ASCII-only, so they agree on exactly which names are the same name.
///
/// Tracks with no album tag count as no album rather than as one: the grid's
/// "no album" tile is a place to put them, not a release they are from.
const ALBUM_PAIRS: &str = "COUNT(DISTINCT CASE WHEN tracks.album <> '' THEN
                    lower(tracks.album) || CHAR(31)
                    || lower(COALESCE(NULLIF(tracks.album_artist, ''), tracks.artist)) END)";

/// Artists, by album artist where one is tagged. Compilations therefore list
/// under their album artist rather than once per featured performer.
///
/// The grouping expression is written out through [`ALBUM_ARTIST`] rather than
/// referred to by the `name` alias. Two reasons, and the module header has the
/// measurement for the first: an index matches the expression as written, and
/// `tracks` having no column called `name` is the only thing that made the
/// alias resolve at all — a `name` column added later would silently retarget
/// the `WHERE`.
pub fn artists(conn: &Connection, limit: i64, offset: i64) -> Result<Vec<NamedGroup>, DbError> {
    let sql = format!(
        "SELECT {ALBUM_ARTIST} AS name, COUNT(*), {ALBUM_PAIRS}
         FROM tracks
         WHERE {ALBUM_ARTIST} <> ''
         GROUP BY {ALBUM_ARTIST} COLLATE NOCASE
         ORDER BY {ALBUM_ARTIST} COLLATE NOCASE
         LIMIT ?1 OFFSET ?2"
    );
    group_query(conn, &sql, limit, offset)
}

/// Genres, as tagged. A file carrying several genres in one tag is one genre
/// here, because that is what the tag says and splitting it would invent rows
/// the drill-down could not then fill.
pub fn genres(conn: &Connection, limit: i64, offset: i64) -> Result<Vec<NamedGroup>, DbError> {
    let sql = format!(
        "SELECT tracks.genre AS name, COUNT(*), {ALBUM_PAIRS}
         FROM tracks
         WHERE tracks.genre <> ''
         GROUP BY tracks.genre COLLATE NOCASE
         ORDER BY tracks.genre COLLATE NOCASE
         LIMIT ?1 OFFSET ?2"
    );
    group_query(conn, &sql, limit, offset)
}

fn group_query(
    conn: &Connection,
    sql: &str,
    limit: i64,
    offset: i64,
) -> Result<Vec<NamedGroup>, DbError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![limit, offset], |row| {
        Ok(NamedGroup { name: row.get(0)?, track_count: row.get(1)?, album_count: row.get(2)? })
    })?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Full-text search over titles, artists, albums and genres.
///
/// Ranked by FTS5's `bm25`, weighted towards the title: a word in a track's
/// name is a stronger hit than the same word in its genre.
pub fn search(conn: &Connection, query: &str, limit: i64) -> Result<Vec<Track>, DbError> {
    let Some(match_expr) = fts_query(query) else { return Ok(Vec::new()) };
    let sql = format!(
        "SELECT {TRACK_COLUMNS} FROM tracks
         JOIN tracks_fts ON tracks_fts.rowid = tracks.id
         WHERE tracks_fts MATCH ?1
         ORDER BY bm25(tracks_fts, 10.0, 4.0, 3.0, 3.0, 1.0)
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![match_expr, limit], track_from_row)?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Turn a user's search box contents into an FTS5 MATCH expression.
///
/// The string arrives from the webview and FTS5 has its own query syntax, so
/// `NOT`, `*`, `"` and column filters like `title:` would otherwise be live
/// operators — at best surprising, at worst a parse error thrown at the user
/// mid-keystroke. Each whitespace-separated token is therefore wrapped in
/// double quotes (FTS5's own escape for a quote inside a string is a doubled
/// quote) and given a trailing `*` so the last word matches as a prefix, which
/// is what makes search feel live while typing.
///
/// Returns `None` when nothing searchable is left, so the caller can answer
/// with an empty result instead of asking SQLite to match the empty string.
fn fts_query(query: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    for token in query.split_whitespace() {
        // Keep letters, digits and marks; drop punctuation entirely, since the
        // tokenizer would not index it anyway.
        let cleaned: String = token.chars().filter(|c| c.is_alphanumeric()).collect();
        if cleaned.is_empty() {
            continue;
        }
        terms.push(format!("\"{}\"*", cleaned.replace('"', "\"\"")));
    }
    if terms.is_empty() {
        return None;
    }
    // Implicit AND: every word must appear somewhere in the row.
    Some(terms.join(" "))
}

/// Escape the `LIKE` wildcards in a path prefix, with `\` as the escape
/// character (the queries that use this declare `ESCAPE '\'`).
fn escape_like(value: &str) -> String {
    value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(path: &str, title: &str, artist: &str, album: &str) -> TrackRecord {
        TrackRecord {
            path: path.into(),
            folder: path.rsplit_once('\\').map(|(dir, _)| dir.to_string()).unwrap_or_default(),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            duration: 100.0,
            sample_rate: 44_100,
            bit_depth: 16,
            channels: 2,
            codec: "flac".into(),
            size_bytes: 1000,
            mtime: 42,
            ..TrackRecord::default()
        }
    }

    fn seeded() -> Connection {
        let mut conn = open_in_memory().expect("opening the database");
        let records = vec![
            record("C:\\M\\a\\1.flac", "Blue Monday", "New Order", "Power"),
            record("C:\\M\\a\\2.flac", "Temptation", "New Order", "Power"),
            record("C:\\M\\b\\1.flac", "Björk Song", "Björk", "Debut"),
        ];
        upsert_batch(&mut conn, &records).expect("seeding");
        conn
    }

    /// A library tagged inconsistently, which is the ordinary case rather than
    /// a contrived one: the same record ripped twice by different software
    /// disagrees about capitalisation.
    fn case_variants() -> Connection {
        let mut conn = open_in_memory().expect("opening the database");
        let records = vec![
            record(r"C:\M\a\1.flac", "One", "Portishead", "Dummy"),
            record(r"C:\M\a\2.flac", "Two", "Portishead", "Dummy"),
            // Same record, same artist, different casing on both.
            record(r"C:\M\b\1.flac", "Three", "PORTISHEAD", "DUMMY"),
        ];
        upsert_batch(&mut conn, &records).expect("seeding");
        conn
    }

    #[test]
    fn case_variant_albums_are_one_album_whose_count_matches_its_tracks() {
        let conn = case_variants();

        let albums = albums(&conn, 100, 0).expect("albums");
        assert_eq!(albums.len(), 1, "one record, not one per capitalisation: {albums:#?}");

        let album = &albums[0];
        assert_eq!(album.track_count, 3);

        // The browse row hands these two strings to the drill-down. Whatever
        // casing the group chose, the drill-down must return every track the
        // row counted — a tile saying 3 that opens on 2 is the bug.
        let tracks = album_tracks(&conn, &album.album, &album.artist, 2_000).expect("album tracks");
        assert_eq!(
            tracks.len() as i64,
            album.track_count,
            "album '{}' by '{}' counted {} tracks but opened on {}",
            album.album,
            album.artist,
            album.track_count,
            tracks.len()
        );
    }

    #[test]
    fn case_variant_artists_are_one_artist_whose_count_matches_its_tracks() {
        let conn = case_variants();

        let artists = artists(&conn, 100, 0).expect("artists");
        assert_eq!(artists.len(), 1, "one artist, not one per capitalisation: {artists:#?}");

        let artist = &artists[0];
        assert_eq!(artist.track_count, 3);
        assert_eq!(artist.album_count, 1, "one record under one artist");

        let tracks = artist_tracks(&conn, &artist.name, 100).expect("artist tracks");
        assert_eq!(
            tracks.len() as i64,
            artist.track_count,
            "artist '{}' counted {} tracks but opened on {}",
            artist.name,
            artist.track_count,
            tracks.len()
        );

        // The artist screen's grid must agree with the artist's own row too.
        let records = artist_albums(&conn, &artist.name, 2_000).expect("artist albums");
        assert_eq!(records.len() as i64, artist.album_count);
    }

    #[test]
    fn case_variant_genres_are_one_genre_whose_count_matches_its_tracks() {
        let mut conn = open_in_memory().expect("opening the database");
        let mut rows = vec![
            record(r"C:\M\a\1.flac", "One", "A", "X"),
            record(r"C:\M\a\2.flac", "Two", "A", "X"),
            record(r"C:\M\b\1.flac", "Three", "B", "Y"),
        ];
        rows[0].genre = "Trip-Hop".into();
        rows[1].genre = "Trip-Hop".into();
        rows[2].genre = "TRIP-HOP".into();
        upsert_batch(&mut conn, &rows).expect("seeding");

        let genres = genres(&conn, 100, 0).expect("genres");
        assert_eq!(genres.len(), 1, "one genre, not one per capitalisation: {genres:#?}");

        let genre = &genres[0];
        assert_eq!(genre.track_count, 3);

        let tracks = genre_tracks(&conn, &genre.name, 100).expect("genre tracks");
        assert_eq!(
            tracks.len() as i64,
            genre.track_count,
            "genre '{}' counted {} tracks but opened on {}",
            genre.name,
            genre.track_count,
            tracks.len()
        );
    }

    #[test]
    fn a_v1_database_migrates_forward_and_still_answers_every_browse_query() {
        // A library written by a build that predates the v2 indexes. Built by
        // running only the first migration, so this exercises the real upgrade
        // path rather than a fresh database pretending to be an old one.
        let conn = Connection::open_in_memory().expect("opening");
        configure(&conn).expect("configure");
        conn.execute_batch(MIGRATIONS[0]).expect("v1 schema");
        conn.execute_batch("PRAGMA user_version = 1").expect("stamp v1");

        // Written the way a v1 build wrote: `upsert_batch` now carries columns
        // v1 does not have, and a build that old could not have set them.
        for (path, title, artist, album) in [
            (r"C:\M\a\1.flac", "One", "Portishead", "Dummy"),
            (r"C:\M\b\1.flac", "Two", "PORTISHEAD", "DUMMY"),
        ] {
            conn.execute(
                "INSERT INTO tracks (path, folder, title, artist, album, added_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, unixepoch())",
                params![
                    path,
                    path.rsplit_once('\\').map(|(dir, _)| dir).unwrap_or(""),
                    title,
                    artist,
                    album
                ],
            )
            .expect("seeding v1");
        }

        migrate(&conn).expect("migrating v1 forward");
        let version: u32 =
            conn.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("version");
        assert_eq!(version, MIGRATIONS.len() as u32);

        // The indexes v2 adds must exist and be the ones the queries name.
        let indexes: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE '%_group'")
            .expect("prepare")
            .query_map([], |r| r.get(0))
            .expect("query")
            .filter_map(Result::ok)
            .collect();
        for wanted in ["tracks_album_group", "tracks_artist_group", "tracks_genre_group"] {
            assert!(indexes.iter().any(|name| name == wanted), "{wanted} missing: {indexes:?}");
        }

        // Rows written under v1 must group and drill down under v2 rules.
        let albums = albums(&conn, 100, 0).expect("albums");
        assert_eq!(albums.len(), 1, "pre-existing case variants merge after the upgrade");
        assert_eq!(albums[0].track_count, 2);
        let tracks =
            album_tracks(&conn, &albums[0].album, &albums[0].artist, 2_000).expect("tracks");
        assert_eq!(tracks.len(), 2, "the drill-down must return what the row counted");

        assert_eq!(artists(&conn, 100, 0).expect("artists").len(), 1);
        assert_eq!(stats(&conn).expect("stats").albums, 1);
        assert!(!search(&conn, "Dummy", 10).expect("search").is_empty(), "FTS survives");
    }

    #[test]
    fn migrations_apply_forward_from_an_empty_database() {
        let conn = open_in_memory().expect("opening");
        let version: u32 =
            conn.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("version");
        assert_eq!(version, MIGRATIONS.len() as u32);

        // Running them again must be a no-op rather than an error.
        migrate(&conn).expect("re-running migrations");
    }

    #[test]
    fn a_database_from_a_newer_build_is_refused_not_wiped() {
        let conn = Connection::open_in_memory().expect("opening");
        conn.execute_batch("PRAGMA user_version = 99").expect("marking");
        let err = migrate(&conn).expect_err("should refuse");
        assert!(matches!(err, DbError::FromTheFuture { found: 99, .. }), "got {err:?}");
    }

    #[test]
    fn rescanning_the_same_tree_updates_rows_instead_of_duplicating_them() {
        let mut conn = seeded();
        assert_eq!(stats(&conn).expect("stats").tracks, 3);

        // Same paths, one with an edited tag: the dedup requirement.
        let mut again = record("C:\\M\\a\\1.flac", "Blue Monday 88", "New Order", "Power");
        again.mtime = 99;
        upsert_batch(&mut conn, &[again]).expect("rescan");

        assert_eq!(stats(&conn).expect("stats").tracks, 3, "rescan must not duplicate");
        let (_, mtime, _) = stat_of(&conn, "C:\\M\\a\\1.flac").expect("stat").expect("row");
        assert_eq!(mtime, 99, "rescan must update the row it matched");
    }

    #[test]
    fn search_finds_a_title_by_prefix() {
        let conn = seeded();
        let hits = search(&conn, "tempt", 20).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Temptation");
    }

    #[test]
    fn search_ignores_diacritics_in_both_directions() {
        let conn = seeded();
        assert_eq!(search(&conn, "bjork", 20).expect("search").len(), 1, "unaccented query");
        assert_eq!(search(&conn, "Björk", 20).expect("search").len(), 1, "accented query");
    }

    #[test]
    fn an_edited_tag_leaves_no_stale_hit_behind() {
        // The update trigger's 'delete' row is what this covers: without it the
        // old terms stay in the index and the search lies.
        let mut conn = seeded();
        let mut edited = record("C:\\M\\b\\1.flac", "Human Behaviour", "Björk", "Debut");
        edited.mtime = 7;
        upsert_batch(&mut conn, &[edited]).expect("re-tagging");

        assert!(search(&conn, "Björk Song", 20).expect("search").is_empty(), "stale title hit");
        assert_eq!(search(&conn, "human", 20).expect("search").len(), 1);
    }

    #[test]
    fn deleting_a_track_removes_it_from_the_index_too() {
        let mut conn = seeded();
        delete_paths(&mut conn, &["C:\\M\\a\\2.flac".to_string()]).expect("delete");
        assert!(search(&conn, "tempt", 20).expect("search").is_empty());
        assert_eq!(stats(&conn).expect("stats").tracks, 2);
    }

    #[test]
    fn fts_operators_in_the_search_box_are_text_not_syntax() {
        let conn = seeded();
        // Each of these parses as FTS5 syntax if passed through raw: a bare
        // `*`, an unbalanced quote, a column filter, and a boolean operator.
        for query in ["*", "\"", "title:power", "NOT", "new NOT order", "power AND"] {
            let hits = search(&conn, query, 20);
            assert!(hits.is_ok(), "query {query:?} must not error: {:?}", hits.err());
        }
        // The operator words are searched for, not obeyed: no row says "NOT".
        assert!(search(&conn, "NOT", 20).expect("search").is_empty());
        assert_eq!(search(&conn, "new order", 20).expect("search").len(), 2);
    }

    #[test]
    fn an_empty_or_punctuation_only_query_returns_nothing() {
        let conn = seeded();
        assert!(search(&conn, "", 20).expect("search").is_empty());
        assert!(search(&conn, "   ", 20).expect("search").is_empty());
        assert!(search(&conn, "!!! ???", 20).expect("search").is_empty());
    }

    #[test]
    fn albums_group_by_album_artist_and_count_their_tracks() {
        let conn = seeded();
        let albums = albums(&conn, 50, 0).expect("albums");
        assert_eq!(albums.len(), 2);
        let power = albums.iter().find(|a| a.album == "Power").expect("Power");
        assert_eq!(power.track_count, 2);
        assert_eq!(power.artist, "New Order");
        assert_eq!(power.duration, 200.0);
    }

    #[test]
    fn album_tracks_come_back_in_disc_and_track_order() {
        let mut conn = open_in_memory().expect("opening");
        let mut second = record("C:\\M\\a\\2.flac", "Second", "A", "Album");
        second.track_no = Some(2);
        let mut first = record("C:\\M\\a\\1.flac", "First", "A", "Album");
        first.track_no = Some(1);
        // Inserted out of order on purpose.
        upsert_batch(&mut conn, &[second, first]).expect("seeding");

        let tracks = album_tracks(&conn, "Album", "A", 2_000).expect("album tracks");
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["First", "Second"]);
    }

    #[test]
    fn a_path_prefix_with_like_wildcards_is_not_a_wildcard() {
        let mut conn = open_in_memory().expect("opening");
        upsert_batch(
            &mut conn,
            &[
                record("C:\\100%\\song.flac", "In the literal folder", "A", "X"),
                record("C:\\1009\\song.flac", "In a folder LIKE would match", "A", "X"),
            ],
        )
        .expect("seeding");

        let under = paths_under(&conn, "C:\\100%").expect("paths");
        assert_eq!(under, ["C:\\100%\\song.flac"], "% in a root must be literal");
    }

    #[test]
    fn deleting_a_root_removes_only_its_own_tracks() {
        let conn = seeded();
        assert_eq!(delete_under(&conn, "C:\\M\\a").expect("delete"), 2);
        assert_eq!(stats(&conn).expect("stats").tracks, 1);
    }

    #[test]
    fn stats_count_distinct_albums_and_artists() {
        let conn = seeded();
        let stats = stats(&conn).expect("stats");
        assert_eq!((stats.tracks, stats.albums, stats.artists), (3, 2, 2));
        assert_eq!(stats.duration, 300.0);
    }

    /// The fields the browse queries group and order by, added to a record
    /// that leaves them at their defaults.
    fn tagged(
        base: TrackRecord,
        album_artist: &str,
        genre: &str,
        year: i64,
        disc: i64,
        track: i64,
    ) -> TrackRecord {
        TrackRecord {
            album_artist: album_artist.into(),
            genre: genre.into(),
            year: Some(year),
            disc_no: Some(disc),
            track_no: Some(track),
            ..base
        }
    }

    /// Two releases by one artist plus a compilation the same performer
    /// appears on, which is the case the album-artist rule exists for.
    fn discography() -> Connection {
        let mut conn = open_in_memory().expect("opening the database");
        let punk = "Post-Punk";
        let records = vec![
            tagged(record(r"C:\M\c\1.flac", "Later", "Unit", "Second"), "Unit", punk, 1983, 1, 1),
            tagged(record(r"C:\M\c\2.flac", "Last", "Unit", "Second"), "Unit", punk, 1983, 2, 1),
            tagged(record(r"C:\M\d\1.flac", "Early", "Unit", "First"), "Unit", punk, 1981, 1, 2),
            tagged(record(r"C:\M\d\2.flac", "Earlier", "Unit", "First"), "Unit", punk, 1981, 1, 1),
            tagged(
                record(r"C:\M\e\1.flac", "Guest Spot", "Unit", "Mixtape"),
                "Various",
                "Pop",
                1990,
                1,
                7,
            ),
        ];
        upsert_batch(&mut conn, &records).expect("seeding");
        conn
    }

    #[test]
    fn artist_albums_lists_a_discography_oldest_first() {
        let conn = discography();
        let albums = artist_albums(&conn, "Unit", 2_000).expect("artist albums");
        let names: Vec<&str> = albums.iter().map(|a| a.album.as_str()).collect();
        assert_eq!(names, ["First", "Second"], "chronological, not alphabetical");
        assert_eq!(albums[0].track_count, 2);
    }

    #[test]
    fn artist_albums_matches_the_album_artist_not_the_performer() {
        let conn = discography();
        // "Unit" plays on the compilation but is not its album artist, so the
        // compilation belongs to "Various" and nowhere else.
        let unit: Vec<String> = artist_albums(&conn, "Unit", 2_000)
            .expect("unit")
            .into_iter()
            .map(|a| a.album)
            .collect();
        assert!(!unit.contains(&"Mixtape".to_string()), "got {unit:?}");

        let various = artist_albums(&conn, "Various", 2_000).expect("various");
        assert_eq!(various.len(), 1);
        assert_eq!(various[0].album, "Mixtape");
    }

    #[test]
    fn artist_tracks_run_album_by_album_in_disc_and_track_order() {
        let conn = discography();
        let titles: Vec<String> = artist_tracks(&conn, "Unit", 50)
            .expect("artist tracks")
            .into_iter()
            .map(|t| t.title)
            .collect();
        assert_eq!(titles, ["Earlier", "Early", "Later", "Last"]);
    }

    #[test]
    fn genre_tracks_are_grouped_by_album_rather_than_scattered() {
        let conn = discography();
        let hits = genre_tracks(&conn, "Post-Punk", 50).expect("genre tracks");
        assert_eq!(hits.len(), 4, "the compilation track is tagged Pop");
        let albums: Vec<&str> = hits.iter().map(|t| t.album.as_str()).collect();
        assert_eq!(albums, ["First", "First", "Second", "Second"]);
    }

    #[test]
    fn track_by_path_finds_a_scanned_file_and_misses_an_unscanned_one() {
        let conn = discography();
        let found = track_by_path(&conn, r"C:\M\d\1.flac").expect("lookup");
        assert_eq!(found.map(|t| t.title).as_deref(), Some("Early"));

        let missing = track_by_path(&conn, r"C:\M\nowhere.flac").expect("lookup");
        assert!(missing.is_none(), "an unscanned path has no row, and that is not an error");
    }

    /// The regression behind "a track played from Folders has no cover": the
    /// scanner stores the casing its walk produced, the view asks with the
    /// casing the user typed, and Windows considers those the same file.
    #[test]
    fn track_by_path_matches_a_differently_cased_spelling_of_the_same_file() {
        let conn = discography();

        let shouted = track_by_path(&conn, r"C:\M\D\1.FLAC").expect("lookup");
        assert_eq!(shouted.map(|t| t.title).as_deref(), Some("Early"));

        let whispered = track_by_path(&conn, r"c:\m\d\1.flac").expect("lookup");
        assert_eq!(whispered.map(|t| t.title).as_deref(), Some("Early"));
    }

    #[test]
    fn folder_tracks_lists_one_directory_in_disc_and_track_order() {
        let mut conn = open_in_memory().expect("opening the database");
        let mut second = record(r"C:\M\a\2.flac", "Second", "Unit", "Power");
        second.track_no = Some(2);
        let mut first = record(r"C:\M\a\1.flac", "First", "Unit", "Power");
        first.track_no = Some(1);
        let elsewhere = record(r"C:\M\b\1.flac", "Elsewhere", "Unit", "Power");
        upsert_batch(&mut conn, &[second, first, elsewhere]).expect("seeding");

        let titles: Vec<String> = folder_tracks(&conn, r"C:\M\a", 50)
            .expect("folder tracks")
            .into_iter()
            .map(|t| t.title)
            .collect();
        assert_eq!(titles, ["First", "Second"], "track order, not insertion order");
    }

    #[test]
    fn folder_tracks_and_indexed_ignore_the_casing_of_the_directory() {
        let conn = discography();

        assert_eq!(folder_tracks(&conn, r"C:\M\D", 50).expect("folder tracks").len(), 2);
        assert_eq!(folder_tracks(&conn, r"c:\m\d", 50).expect("folder tracks").len(), 2);

        assert!(folder_is_indexed(&conn, r"C:\M\D").expect("indexed"));
        assert!(!folder_is_indexed(&conn, r"C:\M\nowhere").expect("indexed"));
    }

    /// The v2 lesson, re-checked for v3: a `COLLATE NOCASE` filter needs an
    /// index written in that collation, or SQLite reads every row in the table
    /// to find one directory's — which is what cost the album grid 178 ms at
    /// 50k tracks.
    ///
    /// The query sorts untagged files last ([`DISC_TRACK_ORDER`]), which no
    /// index can serve, so the result is sorted in a temp B-tree on purpose.
    /// What still has to hold is that the *filter* is an index lookup: the
    /// sort is over one directory's files, the scan would be over the library.
    #[test]
    fn folder_tracks_finds_its_directory_through_an_index_not_a_table_scan() {
        let conn = discography();
        let sql = format!(
            "SELECT {TRACK_COLUMNS} FROM tracks
             WHERE tracks.folder = ?1 COLLATE NOCASE
             ORDER BY {DISC_TRACK_ORDER}, tracks.title COLLATE NOCASE, tracks.id
             LIMIT ?2"
        );

        let mut stmt =
            conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).expect("explaining the plan");
        let plan: String = stmt
            .query_map(params![r"C:\M\d", 50], |row| row.get::<_, String>(3))
            .expect("plan rows")
            .filter_map(Result::ok)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(
            plan.contains("tracks_folder_group"),
            "the v3 index should serve the filter, plan was:\n{plan}"
        );
        assert!(
            !plan.contains("SCAN tracks"),
            "one directory must not read the whole table, plan was:\n{plan}"
        );
    }

    /// A release where some files declared a track number and some did not.
    /// `NULL` sorts before every number in SQLite, so the untagged ones used to
    /// land above track 1 and the record read as scrambled.
    #[test]
    fn untagged_tracks_sort_after_numbered_ones_rather_than_above_them() {
        let mut conn = open_in_memory().expect("opening the database");
        let untagged = record(r"C:\M\a\0.flac", "Hidden", "Unit", "Power");
        let mut first = record(r"C:\M\a\1.flac", "Opener", "Unit", "Power");
        first.track_no = Some(1);
        let mut second = record(r"C:\M\a\2.flac", "Closer", "Unit", "Power");
        second.track_no = Some(2);
        upsert_batch(&mut conn, &[untagged, second, first]).expect("seeding");

        let order =
            |rows: Vec<Track>| -> Vec<String> { rows.into_iter().map(|t| t.title).collect() };

        assert_eq!(
            order(album_tracks(&conn, "Power", "Unit", 2_000).expect("album tracks")),
            ["Opener", "Closer", "Hidden"]
        );
        assert_eq!(
            order(artist_tracks(&conn, "Unit", 50).expect("artist tracks")),
            ["Opener", "Closer", "Hidden"]
        );
        assert_eq!(
            order(folder_tracks(&conn, r"C:\M\a", 50).expect("folder tracks")),
            ["Opener", "Closer", "Hidden"]
        );

        let by_album =
            tracks(&conn, TrackSort::Album, false, &TrackFilter::default(), 50, 0).expect("songs");
        assert_eq!(order(by_album), ["Opener", "Closer", "Hidden"]);
    }

    /// A genre a track carries, a genre it does not, and a genre nothing
    /// carries. The filter must agree with the genre browse about which tracks
    /// belong to a name, including its capitalisation.
    #[test]
    fn the_songs_genre_filter_matches_the_genre_browse() {
        let conn = discography();
        let count = |genre: &str| -> usize {
            let filter = TrackFilter { genre: Some(genre.into()), ..TrackFilter::default() };
            tracks(&conn, TrackSort::Title, false, &filter, 2_000, 0).expect("songs").len()
        };

        assert_eq!(count("Post-Punk"), 4);
        assert_eq!(count("POST-PUNK"), 4, "the same collation the browse groups in");
        assert_eq!(count("Pop"), 1);
        assert_eq!(count("Jazz"), 0, "a genre nothing carries is empty, not an error");

        // An empty genre is "every genre", not "tracks with no genre tag".
        let blank = TrackFilter { genre: Some(String::new()), ..TrackFilter::default() };
        assert_eq!(
            tracks(&conn, TrackSort::Title, false, &blank, 2_000, 0).expect("songs").len(),
            5
        );
    }

    #[test]
    fn the_songs_quality_filter_separates_lossless_hi_res_and_lossy() {
        let mut conn = open_in_memory().expect("opening the database");

        // 16/44.1 FLAC, 24/96 FLAC, 16/96 FLAC, and an MP3 — which reports no
        // depth at all, the way every lossy codec does.
        let cd = record(r"C:\M\a\1.flac", "CD", "Unit", "Power");
        let mut hi_bits = record(r"C:\M\a\2.flac", "Deep", "Unit", "Power");
        hi_bits.bit_depth = 24;
        hi_bits.sample_rate = 96_000;
        let mut hi_rate = record(r"C:\M\a\3.flac", "Fast", "Unit", "Power");
        hi_rate.sample_rate = 96_000;
        let mut lossy = record(r"C:\M\a\4.mp3", "Squashed", "Unit", "Power");
        lossy.bit_depth = 0;
        lossy.codec = "mp3".into();
        lossy.sample_rate = 48_000;
        upsert_batch(&mut conn, &[cd, hi_bits, hi_rate, lossy]).expect("seeding");

        let titles = |quality: TrackQuality| -> Vec<String> {
            let filter = TrackFilter { quality, ..TrackFilter::default() };
            tracks(&conn, TrackSort::Title, false, &filter, 2_000, 0)
                .expect("songs")
                .into_iter()
                .map(|t| t.title)
                .collect()
        };

        assert_eq!(titles(TrackQuality::Any).len(), 4);
        assert_eq!(titles(TrackQuality::Lossless), ["CD", "Deep", "Fast"]);
        assert_eq!(titles(TrackQuality::HiRes), ["Deep", "Fast"], "by depth or by rate");
        assert_eq!(titles(TrackQuality::Lossy), ["Squashed"], "48 kHz lossy is not hi-res");
    }

    #[test]
    fn an_unknown_sort_or_quality_name_is_refused_rather_than_defaulted() {
        assert_eq!(TrackSort::parse("title"), Some(TrackSort::Title));
        assert_eq!(TrackSort::parse("Title"), None, "the wire form is exact");
        assert_eq!(TrackSort::parse("rating"), None);

        assert_eq!(TrackQuality::parse("hires"), Some(TrackQuality::HiRes));
        assert_eq!(TrackQuality::parse("mp3"), None);
    }

    /// A genre filter narrows a list that is otherwise the whole table, so the
    /// filter has to be an index lookup even though the sort cannot be.
    #[test]
    fn the_songs_genre_filter_is_an_index_lookup_not_a_table_scan() {
        let conn = discography();
        let filter = TrackFilter { genre: Some("Post-Punk".into()), ..TrackFilter::default() };
        let (terms, _) = filter.clauses();
        let order = TrackSort::Title.order_by(false);
        let sql = format!(
            "SELECT {TRACK_COLUMNS} FROM tracks WHERE {} ORDER BY {order} LIMIT 50",
            terms.join(" AND ")
        );

        let mut stmt =
            conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).expect("explaining the plan");
        let plan: String = stmt
            .query_map(params!["Post-Punk"], |row| row.get::<_, String>(3))
            .expect("plan rows")
            .filter_map(Result::ok)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(
            plan.contains("tracks_genre_group"),
            "the v2 genre index should serve the filter, plan was:\n{plan}"
        );
    }

    /// Totals are nullable on purpose: "this release has 15 tracks" and "this
    /// file never said" are different answers, and 0 is neither.
    #[test]
    fn track_and_disc_totals_survive_a_round_trip_and_stay_null_when_untagged() {
        let mut conn = open_in_memory().expect("opening the database");
        let mut tagged = record(r"C:\M\a\1.flac", "Tagged", "Unit", "Power");
        tagged.track_no = Some(2);
        tagged.track_total = Some(15);
        tagged.disc_no = Some(1);
        tagged.disc_total = Some(2);
        let untagged = record(r"C:\M\a\2.flac", "Untagged", "Unit", "Power");
        upsert_batch(&mut conn, &[tagged, untagged]).expect("seeding");

        let found = track_by_path(&conn, r"C:\M\a\1.flac").expect("lookup").expect("a row");
        assert_eq!((found.track_no, found.track_total), (Some(2), Some(15)));
        assert_eq!((found.disc_no, found.disc_total), (Some(1), Some(2)));

        let blank = track_by_path(&conn, r"C:\M\a\2.flac").expect("lookup").expect("a row");
        assert_eq!((blank.track_total, blank.disc_total), (None, None));
    }

    /// A rescan must carry a corrected total through the `ON CONFLICT` branch.
    /// Forgetting a column there is silent: the insert path looks right and
    /// only a re-tagged file shows the stale value.
    #[test]
    fn a_rescan_updates_totals_rather_than_keeping_the_first_scans() {
        let mut conn = open_in_memory().expect("opening the database");
        let mut before = record(r"C:\M\a\1.flac", "Song", "Unit", "Power");
        before.track_total = Some(9);
        before.disc_total = Some(1);
        before.replay_track_gain = Some(-6.12);
        before.replay_track_peak = Some(0.999_969);
        before.replay_album_gain = Some(-5.0);
        before.replay_album_peak = Some(0.99);
        upsert_batch(&mut conn, &[before.clone()]).expect("first scan");

        let mut after = before;
        after.track_total = Some(15);
        after.disc_total = Some(2);
        after.replay_track_gain = Some(-3.25);
        after.replay_track_peak = None;
        upsert_batch(&mut conn, &[after]).expect("rescan");

        let found = track_by_path(&conn, r"C:\M\a\1.flac").expect("lookup").expect("a row");
        assert_eq!((found.track_total, found.disc_total), (Some(15), Some(2)));
        assert_eq!(
            (found.replay_track_gain, found.replay_track_peak),
            (Some(-3.25), None),
            "a rescan updates the declared gains too, including back to undeclared"
        );
        assert_eq!(found.replay_album_gain, Some(-5.0));
        assert!(
            (found.replay_album_peak.expect("album peak") - 0.99).abs() < 1e-6,
            "album peak {} did not round-trip",
            found.replay_album_peak.expect("checked above")
        );
        assert_eq!(stats(&conn).expect("stats").tracks, 1, "a rescan updates, never duplicates");
    }

    /// Every migration after v2 adds columns or indexes to a populated table.
    /// The rows have to come through intact — a migration that drops a user's
    /// library is worse than one that never ran.
    #[test]
    fn later_migrations_apply_over_a_populated_v2_database() {
        let mut conn = open_in_memory().expect("opening the database");
        upsert_batch(&mut conn, &[record(r"C:\M\a\1.flac", "Song", "Unit", "Power")])
            .expect("seeding");

        // Rewind to v2 and drop what came after it, so `migrate` has to apply
        // both. Every later migration has to be undone here, not just the one
        // under test: anything left behind makes `migrate` fail on a duplicate.
        conn.execute_batch(
            "DROP INDEX tracks_folder_group;
             DROP INDEX tracks_path_nocase;
             DROP INDEX tracks_title_sort;
             DROP INDEX tracks_added;
             DROP INDEX tracks_duration;
             ALTER TABLE tracks DROP COLUMN track_total;
             ALTER TABLE tracks DROP COLUMN disc_total;
             ALTER TABLE tracks DROP COLUMN tag_rev;
             ALTER TABLE tracks DROP COLUMN replay_track_gain;
             ALTER TABLE tracks DROP COLUMN replay_track_peak;
             ALTER TABLE tracks DROP COLUMN replay_album_gain;
             ALTER TABLE tracks DROP COLUMN replay_album_peak;
             PRAGMA user_version = 2;",
        )
        .expect("rewinding to v2");

        migrate(&conn).expect("later migrations apply");

        let version: u32 =
            conn.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("version");
        assert_eq!(version, MIGRATIONS.len() as u32);

        let found = track_by_path(&conn, r"C:\M\a\1.flac").expect("lookup").expect("a row");
        assert_eq!(found.title, "Song", "the existing row survives the migration");
        assert_eq!(found.track_total, None, "a column added after the fact reads as unknown");
        assert_eq!(found.replay_track_gain, None, "and the same for the ReplayGain columns");

        // The whole point of the stamp: a row written before it existed must
        // read as behind the current reader, so the next scan re-reads it.
        let rev: i64 = conn
            .query_row("SELECT tag_rev FROM tracks LIMIT 1", [], |r| r.get(0))
            .expect("tag_rev");
        assert_eq!(rev, 0, "a pre-v4 row defaults to revision 0");
        assert!(rev < super::super::tags::TAG_REV, "and is therefore behind the reader");
    }

    #[test]
    fn a_random_run_is_as_long_as_asked_and_never_repeats_a_track() {
        let mut conn = open_in_memory().expect("opening the database");
        let records: Vec<TrackRecord> = (0..50)
            .map(|i| {
                record(
                    &format!(r"C:\M\r\{i}.flac"),
                    &format!("Track {i}"),
                    "Someone",
                    "Some Record",
                )
            })
            .collect();
        upsert_batch(&mut conn, &records).expect("seeding");

        let run = random_tracks(&conn, 20).expect("a random run");
        assert_eq!(run.len(), 20, "a shorter run than asked for would end the shuffle early");

        // The failure this guards is a shuffle that plays the same file twice
        // in twenty tracks, which reads as a bug in the shuffle rather than as
        // chance. `ORDER BY RANDOM()` picks without replacement; pin it.
        let mut paths: Vec<&str> = run.iter().map(|t| t.path.as_str()).collect();
        paths.sort_unstable();
        let distinct = paths.len();
        paths.dedup();
        assert_eq!(paths.len(), distinct, "a track appeared twice in one run");

        for track in &run {
            assert!(
                track_by_path(&conn, &track.path).expect("lookup").is_some(),
                "a random run returned a path that is not in the library: {}",
                track.path
            );
        }

        // Asking for more than exists returns what exists rather than failing:
        // a small library still shuffles.
        let everything = random_tracks(&conn, 500).expect("an oversized request");
        assert_eq!(everything.len(), 50);
    }
}
