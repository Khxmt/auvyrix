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

use std::collections::HashMap;
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::queue::Rng;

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
    // v6 — saved playlists (phase 6). A playlist stores the queue row as it
    // was saved — path plus the display fields, copied rather than joined to
    // `tracks` — because a playlist must keep working for files outside
    // every configured folder and after the library forgets them. `position`
    // is the playlist's own order; the same file may appear twice, at two
    // positions, which is why the key is (playlist, position) and not path.
    // Deleting a playlist takes its rows with it (foreign_keys is on).
    r#"
    CREATE TABLE playlists (
        id         INTEGER PRIMARY KEY,
        name       TEXT    NOT NULL,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );

    CREATE TABLE playlist_tracks (
        playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        position    INTEGER NOT NULL,
        path        TEXT    NOT NULL,
        title       TEXT    NOT NULL DEFAULT '',
        subtitle    TEXT    NOT NULL DEFAULT '',
        artwork_id  TEXT,
        duration    REAL    NOT NULL DEFAULT 0,
        PRIMARY KEY (playlist_id, position)
    );
    "#,
    // v7 — recently played (phase 6). One row per file, stamped with when it
    // last started playing; playing it again bumps the stamp rather than
    // adding a second row. Like a playlist row it copies the display fields
    // instead of joining `tracks`, so a file opened from Explorer and never
    // scanned is remembered too. The path is NOCASE because Windows paths
    // are, and the history is never pruned automatically — the tab reads the
    // last 7 days of it and the user's Clear is the only thing that deletes.
    r#"
    CREATE TABLE recent_tracks (
        path       TEXT    NOT NULL PRIMARY KEY COLLATE NOCASE,
        title      TEXT    NOT NULL DEFAULT '',
        subtitle   TEXT    NOT NULL DEFAULT '',
        artwork_id TEXT,
        duration   REAL    NOT NULL DEFAULT 0,
        played_at  INTEGER NOT NULL
    );

    CREATE INDEX recent_tracks_played_at ON recent_tracks(played_at DESC);
    "#,
    // v8 — composer and comment, read for the main player's tag editor (the
    // ⋯ menu). Text with an empty default: a file that never declared either
    // reads as blank, and existing rows fill in on the rescan `TAG_REV` 4
    // forces.
    r#"
    ALTER TABLE tracks ADD COLUMN composer TEXT NOT NULL DEFAULT '';
    ALTER TABLE tracks ADD COLUMN comment  TEXT NOT NULL DEFAULT '';
    "#,
    // v9 — what is being saved from a stream, and what was.
    //
    // Two tables because they end differently. A row of `downloads` goes when
    // the listener clears it. `saved_streams` stays: it is what makes a stream
    // key in a playlist play the file. Its path is not a foreign key into
    // `tracks`, whose rows come and go with the folders that are scanned.
    r#"
    CREATE TABLE downloads (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        key        TEXT    NOT NULL UNIQUE,
        album_key  TEXT    NOT NULL,
        title      TEXT    NOT NULL,
        artist     TEXT    NOT NULL DEFAULT '',
        album      TEXT    NOT NULL DEFAULT '',
        artwork_id TEXT,
        size_bytes INTEGER NOT NULL DEFAULT 0,
        state      TEXT    NOT NULL,
        reason     TEXT,
        path       TEXT,
        added_at   INTEGER NOT NULL
    );

    CREATE TABLE saved_streams (
        key       TEXT    PRIMARY KEY,
        album_key TEXT    NOT NULL,
        path      TEXT    NOT NULL,
        saved_at  INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX saved_streams_album ON saved_streams(album_key);
    "#,
    // v10 — what a download is converted to, NULL for the source's own file.
    "ALTER TABLE downloads ADD COLUMN convert_to TEXT;",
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
     tracks.replay_album_gain, tracks.replay_album_peak, \
     tracks.composer, tracks.comment";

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
    /// Composer as tagged (schema v8); empty when the file never declared one.
    pub composer: String,
    /// Comment as tagged (schema v8); empty when the file never declared one.
    pub comment: String,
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

/// Which of the two lists of names a [`NamedGroup`] is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    Artist,
    Genre,
}

/// An artist or a genre picked out for the banner over its list.
#[derive(Debug, Clone, Serialize)]
pub struct Feature {
    #[serde(flatten)]
    pub group: NamedGroup,
    /// Covers of its tracks, the most used first. Empty when none has one.
    pub artwork_ids: Vec<String>,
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
    /// Composer and comment as tagged (schema v8). Empty when undeclared.
    pub composer: String,
    pub comment: String,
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
                 replay_album_gain, replay_album_peak, composer, comment, added_at
             ) VALUES (
                 ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                 ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, unixepoch()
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
                 replay_album_peak = excluded.replay_album_peak,
                 composer = excluded.composer,
                 comment = excluded.comment",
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
                r.composer,
                r.comment,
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

/// One path that would not go, and why. Its row is left in the index.
#[derive(Debug, Clone, Serialize)]
pub struct RemoveFailure {
    pub path: String,
    pub error: String,
}

/// What [`remove_tracks`] did, per path.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RemoveReport {
    /// Files this call removed from disk. Their rows are gone from the index.
    pub removed: Vec<String>,
    /// Paths that were already missing before the call. The file could not be
    /// deleted because it was not there; the stale row is dropped, which is
    /// what a rescan would have done.
    pub already_gone: Vec<String>,
    /// Paths still on disk, with the reason. **Their rows are kept** — a row
    /// dropped for a file that is still there would hide the track from the
    /// library while it went on taking up the space.
    pub failed: Vec<RemoveFailure>,
}

/// Delete `paths` with `delete`, then drop the rows of whatever actually left
/// the disk.
///
/// The deleter is injected rather than hard-coded: the shell's Recycle Bin
/// (`os::recycle`) is the route a user's files take, a permanent unlink is the
/// route they have to ask for, and the tests want neither. Nothing about
/// *which* bin is used belongs in the library.
///
/// Whether a file is gone is read back from the filesystem, not taken from
/// the deleter's word, because the two can disagree — the shell reports
/// success for an operation the user then cancelled at a consent prompt. The
/// index is only ever told about files that are genuinely no longer there.
pub fn remove_tracks<F>(
    conn: &mut Connection,
    paths: &[String],
    delete: F,
) -> Result<RemoveReport, DbError>
where
    F: FnOnce(&[String]) -> Vec<RemoveFailure>,
{
    let mut already_gone: Vec<String> = Vec::new();
    let mut present: Vec<String> = Vec::new();
    for path in paths {
        if Path::new(path).exists() {
            present.push(path.clone());
        } else {
            already_gone.push(path.clone());
        }
    }

    let reported = if present.is_empty() { Vec::new() } else { delete(&present) };

    let mut removed: Vec<String> = Vec::new();
    let mut failed: Vec<RemoveFailure> = Vec::new();
    for path in present {
        if Path::new(&path).exists() {
            let error = reported
                .iter()
                .find(|f| f.path == path)
                .map(|f| f.error.clone())
                .unwrap_or_else(|| "the file is still on disk".to_string());
            failed.push(RemoveFailure { path, error });
        } else {
            removed.push(path);
        }
    }

    let mut gone = removed.clone();
    gone.extend(already_gone.iter().cloned());
    delete_paths(conn, &gone)?;

    Ok(RemoveReport { removed, already_gone, failed })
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

/// One line of the playlist list: the name, how much is in it, and when it
/// last changed. `updated_at` and `created_at` are seconds since the epoch.
#[derive(Debug, Clone, Serialize)]
pub struct PlaylistSummary {
    pub id: i64,
    pub name: String,
    pub track_count: i64,
    /// Sum of every entry's duration, in seconds — how long playing the
    /// whole playlist takes. Entries saved without a known duration carry
    /// 0, so this is 0 for an empty playlist or one with no known lengths.
    pub total_duration: f64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One saved playlist entry: the queue row as it was when saved. Same fields
/// as `queue::QueueItem`, defined here so storage does not depend on the
/// queue module; the command layer converts between the two.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaylistTrack {
    pub path: String,
    pub title: String,
    pub subtitle: String,
    pub artwork_id: Option<String>,
    /// Seconds; 0 when not known.
    pub duration: f64,
}

/// Create a playlist holding `items` in order, stamped at `now` (seconds
/// since the epoch, passed in so tests are deterministic). Returns its id.
pub fn create_playlist(
    conn: &mut Connection,
    name: &str,
    items: &[PlaylistTrack],
    now: i64,
) -> Result<i64, DbError> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO playlists (name, created_at, updated_at) VALUES (?1, ?2, ?2)",
        params![name, now],
    )?;
    let id = tx.last_insert_rowid();
    insert_playlist_tracks(&tx, id, 0, items)?;
    tx.commit()?;
    Ok(id)
}

/// Append `items` to a playlist, continuing its positions, and stamp it.
/// Appending to a playlist that does not exist writes nothing — a stale id
/// from the UI is an outcome to report, not rows to attach to nothing.
pub fn add_to_playlist(
    conn: &mut Connection,
    playlist_id: i64,
    items: &[PlaylistTrack],
    now: i64,
) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    let next: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_tracks WHERE playlist_id = ?1",
        params![playlist_id],
        |row| row.get(0),
    )?;
    let stamped = tx
        .execute("UPDATE playlists SET updated_at = ?1 WHERE id = ?2", params![now, playlist_id])?;
    if stamped == 0 {
        return Ok(());
    }
    insert_playlist_tracks(&tx, playlist_id, next, items)?;
    tx.commit()?;
    Ok(())
}

fn insert_playlist_tracks(
    tx: &rusqlite::Transaction<'_>,
    playlist_id: i64,
    first_position: i64,
    items: &[PlaylistTrack],
) -> Result<(), DbError> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO playlist_tracks (playlist_id, position, path, title, subtitle, artwork_id, duration)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for (offset, item) in items.iter().enumerate() {
        stmt.execute(params![
            playlist_id,
            first_position + offset as i64,
            item.path,
            item.title,
            item.subtitle,
            item.artwork_id,
            item.duration,
        ])?;
    }
    Ok(())
}

/// Every playlist, most recently changed first. `track_count` and
/// `total_duration` are subqueries rather than a join so a playlist with no
/// tracks still lists — an empty imported file is a playlist the user made,
/// and hiding it would read as the import having failed silently.
pub fn list_playlists(conn: &Connection) -> Result<Vec<PlaylistSummary>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, p.created_at, p.updated_at,
                (SELECT COUNT(*) FROM playlist_tracks t WHERE t.playlist_id = p.id),
                COALESCE(
                    (SELECT SUM(duration) FROM playlist_tracks t WHERE t.playlist_id = p.id),
                    0
                )
         FROM playlists p
         ORDER BY p.updated_at DESC, p.id DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(PlaylistSummary {
            id: row.get(0)?,
            name: row.get(1)?,
            created_at: row.get(2)?,
            updated_at: row.get(3)?,
            track_count: row.get(4)?,
            total_duration: row.get(5)?,
        })
    })?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// One playlist's name, or `None` when there is no playlist by that id.
pub fn playlist_name(conn: &Connection, playlist_id: i64) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row("SELECT name FROM playlists WHERE id = ?1", params![playlist_id], |row| {
            row.get(0)
        })
        .optional()?)
}

/// One playlist's tracks in their saved order. Empty for a playlist with no
/// tracks and for one that does not exist; [`playlist_name`] tells them apart.
pub fn playlist_tracks(conn: &Connection, playlist_id: i64) -> Result<Vec<PlaylistTrack>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT path, title, subtitle, artwork_id, duration
         FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position",
    )?;
    let rows = stmt.query_map(params![playlist_id], |row| {
        Ok(PlaylistTrack {
            path: row.get(0)?,
            title: row.get(1)?,
            subtitle: row.get(2)?,
            artwork_id: row.get(3)?,
            duration: row.get(4)?,
        })
    })?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Up to `limit` distinct artwork keys carried by a playlist's songs, in
/// random order. Entries with no cover are skipped; an empty or missing
/// playlist gives an empty list.
pub fn playlist_artworks(
    conn: &Connection,
    playlist_id: i64,
    limit: usize,
) -> Result<Vec<String>, DbError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT artwork_id FROM (
             SELECT DISTINCT artwork_id FROM playlist_tracks
             WHERE playlist_id = ?1 AND artwork_id IS NOT NULL AND artwork_id <> ''
         ) ORDER BY RANDOM() LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![playlist_id, limit as i64], |row| row.get(0))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Delete a playlist and its saved rows (the foreign key cascades to
/// `playlist_tracks`). Database rows only: this never touches the audio files
/// those rows name.
pub fn delete_playlist(conn: &Connection, playlist_id: i64) -> Result<(), DbError> {
    conn.execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])?;
    Ok(())
}

/// Replace a playlist's tracks with `items` in the given order and stamp it.
/// The whole list is rewritten inside one transaction so positions stay dense
/// from zero after a removal, move or sort. A missing playlist id writes
/// nothing and returns an empty list rather than creating orphan rows.
pub fn replace_playlist_tracks(
    conn: &mut Connection,
    playlist_id: i64,
    items: &[PlaylistTrack],
    now: i64,
) -> Result<Vec<PlaylistTrack>, DbError> {
    let tx = conn.transaction()?;
    let stamped = tx
        .execute("UPDATE playlists SET updated_at = ?1 WHERE id = ?2", params![now, playlist_id])?;
    if stamped == 0 {
        return Ok(Vec::new());
    }
    tx.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", params![playlist_id])?;
    insert_playlist_tracks(&tx, playlist_id, 0, items)?;
    tx.commit()?;
    Ok(items.to_vec())
}

/// Remove the entry at `position`, renumbering the rows after it, and stamp
/// the playlist. An out-of-range position (or a missing playlist) is a no-op
/// that returns the tracks as they already stood.
pub fn remove_playlist_track(
    conn: &mut Connection,
    playlist_id: i64,
    position: i64,
    now: i64,
) -> Result<Vec<PlaylistTrack>, DbError> {
    let mut tracks = playlist_tracks(conn, playlist_id)?;
    if position < 0 || position as usize >= tracks.len() {
        return Ok(tracks);
    }
    tracks.remove(position as usize);
    replace_playlist_tracks(conn, playlist_id, &tracks, now)
}

/// Move the entry at `from` to `to` and stamp the playlist. Both indices are
/// positions in the saved order; an out-of-range or equal move is a no-op.
pub fn move_playlist_track(
    conn: &mut Connection,
    playlist_id: i64,
    from: i64,
    to: i64,
    now: i64,
) -> Result<Vec<PlaylistTrack>, DbError> {
    let mut tracks = playlist_tracks(conn, playlist_id)?;
    let len = tracks.len() as i64;
    if from < 0 || to < 0 || from >= len || to >= len || from == to {
        return Ok(tracks);
    }
    let item = tracks.remove(from as usize);
    tracks.insert(to as usize, item);
    replace_playlist_tracks(conn, playlist_id, &tracks, now)
}

/// How a custom playlist's songs can be sorted.
///
/// Like [`TrackSort`] this is an enum rather than a string reaching SQL: the
/// sort is applied to the copied playlist rows, not to `tracks`, because a
/// playlist keeps working for files outside every indexed folder. Only the
/// display fields a playlist row actually carries are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistSort {
    Title,
    Artist,
    Duration,
}

impl PlaylistSort {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "title" => Some(Self::Title),
            "artist" => Some(Self::Artist),
            "duration" => Some(Self::Duration),
            _ => None,
        }
    }
}

/// Sort a playlist's songs in place by one of the fields its rows carry.
/// Stable: equal keys keep their relative order, so sorting twice does not
/// shuffle duplicates. A playlist with fewer than two songs is returned as is.
pub fn sort_playlist_tracks(
    conn: &mut Connection,
    playlist_id: i64,
    sort: PlaylistSort,
    desc: bool,
    now: i64,
) -> Result<Vec<PlaylistTrack>, DbError> {
    let mut tracks = playlist_tracks(conn, playlist_id)?;
    if tracks.len() < 2 {
        return Ok(tracks);
    }
    tracks.sort_by(|a, b| {
        let order = match sort {
            PlaylistSort::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            PlaylistSort::Artist => a.subtitle.to_lowercase().cmp(&b.subtitle.to_lowercase()),
            PlaylistSort::Duration => a.duration.total_cmp(&b.duration),
        };
        if desc {
            order.reverse()
        } else {
            order
        }
    });
    replace_playlist_tracks(conn, playlist_id, &tracks, now)
}

/// One track in the recently-played history: the queue row as it was when it
/// played, plus when it last started (seconds since the epoch).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecentTrack {
    pub path: String,
    pub title: String,
    pub subtitle: String,
    pub artwork_id: Option<String>,
    pub duration: f64,
    pub played_at: i64,
}

/// Remember that `track` started playing. One row per path: playing a file
/// again moves it to the top and refreshes its copied fields instead of
/// adding a duplicate. `artwork_id` is kept when the new row has none, so a
/// file re-opened outside the library does not lose its cover.
pub fn record_recent(conn: &Connection, track: &RecentTrack) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO recent_tracks (path, title, subtitle, artwork_id, duration, played_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(path) DO UPDATE SET
             path = excluded.path,
             title = excluded.title,
             subtitle = excluded.subtitle,
             artwork_id = COALESCE(excluded.artwork_id, recent_tracks.artwork_id),
             duration = excluded.duration,
             played_at = excluded.played_at",
        params![
            track.path,
            track.title,
            track.subtitle,
            track.artwork_id,
            track.duration,
            track.played_at
        ],
    )?;
    Ok(())
}

/// The recently-played history at or after `since`, newest first, bounded by
/// `limit`. Older rows stay in the table: the window is what the tab shows,
/// not a pruning rule.
pub fn list_recent_tracks(
    conn: &Connection,
    since: i64,
    limit: i64,
) -> Result<Vec<RecentTrack>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT path, title, subtitle, artwork_id, duration, played_at
         FROM recent_tracks
         WHERE played_at >= ?1
         ORDER BY played_at DESC, path COLLATE NOCASE
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![since, limit], |row| {
        Ok(RecentTrack {
            path: row.get(0)?,
            title: row.get(1)?,
            subtitle: row.get(2)?,
            artwork_id: row.get(3)?,
            duration: row.get(4)?,
            played_at: row.get(5)?,
        })
    })?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Forget every played track. The one way history leaves the table: nothing
/// else deletes from it on its own, and only history rows are removed — the
/// audio files are never touched.
pub fn clear_recent_tracks(conn: &Connection) -> Result<(), DbError> {
    conn.execute("DELETE FROM recent_tracks", [])?;
    Ok(())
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
        composer: row.get(22)?,
        comment: row.get(23)?,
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
    /// Which release year to keep.
    pub year: TrackYear,
    /// How lately a track has to have joined the library.
    pub added: TrackAdded,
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
        match self.year {
            TrackYear::Any => {}
            TrackYear::Untagged => terms.push("tracks.year IS NULL".to_string()),
            TrackYear::Is(year) => {
                args.push(Value::Integer(year));
                terms.push(format!("tracks.year = ?{}", args.len()));
            }
        }
        if let Some(seconds) = self.added.seconds() {
            terms.push(format!("tracks.added_at >= unixepoch() - {seconds}"));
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

/// Release years the Songs list can be narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackYear {
    /// Every year, and no year.
    #[default]
    Any,
    /// Only the tracks whose file declares no year, which is how to find the
    /// ones to tag.
    Untagged,
    /// One year.
    Is(i64),
}

impl TrackYear {
    /// Parse the wire form: `any`, `none`, or the year in digits. `None` for
    /// anything else, for the reason [`TrackQuality::parse`] gives.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "any" => Some(Self::Any),
            "none" => Some(Self::Untagged),
            year => year.parse().ok().map(Self::Is),
        }
    }
}

/// How lately a track joined the library, for the Songs list.
///
/// Counted from `added_at`, which is when the scanner first saw the file and
/// which a rescan leaves alone. It is not the date of the file: an old album
/// copied in today was added today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackAdded {
    /// Whenever.
    #[default]
    Any,
    /// The last 24 hours.
    Day,
    /// The last 7 days.
    Week,
    /// The last 30 days.
    Month,
    /// The last 90 days.
    Quarter,
}

impl TrackAdded {
    /// Parse the wire form. `None` for anything else, for the reason
    /// [`TrackQuality::parse`] gives.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "any" => Some(Self::Any),
            "day" => Some(Self::Day),
            "week" => Some(Self::Week),
            "month" => Some(Self::Month),
            "quarter" => Some(Self::Quarter),
            _ => None,
        }
    }

    /// How far back this reaches, or `None` when it keeps everything.
    fn seconds(self) -> Option<i64> {
        const DAY: i64 = 24 * 60 * 60;
        match self {
            Self::Any => None,
            Self::Day => Some(DAY),
            Self::Week => Some(7 * DAY),
            Self::Month => Some(30 * DAY),
            Self::Quarter => Some(90 * DAY),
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
/// a filtered list is a fraction of the rows. A year has no index and is a pass
/// over the table, about 30 ms at 50k tracks, which is not worth a migration.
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
/// What "shuffle library" plays: a run pulled from everything indexed rather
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

// --- duplicate detection ------------------------------------------------------

/// How close two durations may be and still count as the same recording.
///
/// Rips of the same track from different sources disagree by a fraction of a
/// second to a second or two: a lead-in trimmed differently, a decoder that
/// rounds the last frame, a tag written from a different reading. Matching on
/// the rounded second missed all of those — 180.49 s and 180.51 s round to
/// different integers and never met — so the window is explicit instead.
const DURATION_TOLERANCE: f64 = 2.0;

/// Below anything a present file can score, so a missing file never keeps.
const MISSING_PENALTY: i32 = -1_000_000;

/// One member of a detected duplicate set: the library row plus why it is
/// (or is not) the copy worth keeping.
#[derive(Debug, Clone, Serialize)]
pub struct DuplicateTrack {
    pub track: Track,
    /// Higher = stronger candidate to keep; the best member of a group keeps.
    pub quality_score: i32,
    /// Human-readable reasons, best first: "lossless (24-bit)", "96 kHz",
    /// "belongs to an album folder", "file is missing".
    pub reasons: Vec<String>,
    /// Do **not** advise deleting this copy.
    ///
    /// One copy per `Exact` group — the best — and *every* present copy of a
    /// `Release` or `Variant` group, because a different master or a
    /// different performance is not a surplus copy of anything. A missing
    /// file is never flagged: there is nothing there to keep.
    ///
    /// Advice, not a verdict: the webview seeds its ticks from this and the
    /// user overrules it per copy.
    pub keep: bool,
    /// File size in bytes, or 0 when the file could not be read — which is
    /// what the webview adds up to say how much a deletion would reclaim.
    pub size_bytes: u64,
    /// Average bitrate in kbps measured from size and duration; 0 when
    /// unknown. Measured, not declared: a tag can claim anything.
    pub bitrate_kbps: i64,
    /// The indexed file is no longer on disk. Such a row is never the copy to
    /// keep and never a delete candidate — there is nothing to delete, and a
    /// rescan is what clears it.
    pub missing: bool,
}

/// What a group actually is, which is what decides whether deleting from it
/// is advisable at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DuplicateConfidence {
    /// Same release: title, artist, album and duration all agree. The only
    /// kind where surplus copies really are surplus.
    Exact,
    /// Same performance, different release: same title, artist and duration,
    /// but a different album tag — a remaster, a reissue, a single against an
    /// album cut. Deleting one loses a different master, so none is advised
    /// for deletion.
    Release,
    /// Different performances of one song: an acoustic, live, instrumental,
    /// demo or remix version beside the studio cut. Not duplicates at all —
    /// every copy is flagged to keep, and the group is reported so the user
    /// can see why two near-identical rows exist.
    Variant,
}

/// One detected set of duplicates, with the best member flagged `keep = true`.
#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroup {
    /// Stable identity, distinct from the label: the lowest path in the group.
    ///
    /// Two different groups can carry the same label — the same song at two
    /// lengths is two recordings — so the label cannot be the key a view
    /// dismisses or indexes by.
    pub id: String,
    /// Human label: `"Title — Artist"`, or the title alone when untagged.
    pub key: String,
    pub confidence: DuplicateConfidence,
    pub tracks: Vec<DuplicateTrack>,
}

/// What one pass over the filesystem learned about a track's file, so nothing
/// below stats the same path twice.
#[derive(Debug, Clone, Copy, Default)]
struct FileFacts {
    size: u64,
    kbps: f64,
    missing: bool,
}

/// Find groups of tracks that are very likely the same recording, and score
/// each member so the best one — highest audio quality, then the copy that
/// belongs to an album folder — is flagged as the one to keep.
///
/// Matching is on normalized title and artist plus a duration **window**
/// ([`DURATION_TOLERANCE`]), not an exact second: clusters are split into runs
/// of durations within the window of their neighbour, so two rips of one track
/// meet and a cover at a different length does not. Normalization strips a
/// leading track number and the version words a retailer appends
/// ("Remastered", "2011 Mix"), matched as **whole words** — a substring test
/// folded "Stayin Alive" into "Stayin", because "alive" contains "live".
///
/// Scoring prefers lossless, then resolution, then measured bitrate, then a
/// copy whose folder holds the rest of its album, because deleting that one
/// splits a record the library keeps together. A file that is no longer on
/// disk is demoted below everything: it cannot be the copy worth keeping.
///
/// Read-only: nothing is deleted or moved. The webview decides what to do with
/// the suggestion; the engine only says which copy is highest quality and
/// which keeps an album intact.
///
/// One pass over every indexed row plus one `stat` per candidate row — a
/// one-off action rather than part of a browse path, and a false negative
/// here is worse than the cost of the pass.
pub fn duplicate_tracks(conn: &Connection) -> Result<Vec<DuplicateGroup>, DbError> {
    let mut all: Vec<Track> = Vec::new();
    let mut offset = 0i64;
    loop {
        let page = tracks(conn, TrackSort::Title, false, &TrackFilter::default(), 10_000, offset)?;
        if page.is_empty() {
            break;
        }
        let len = page.len();
        let finished = len < 10_000;
        all.extend(page);
        if finished {
            break;
        }
        offset += len as i64;
        if all.len() >= 200_000 {
            break;
        }
    }

    // Cluster on title and artist only; duration splits the cluster below, so
    // a one-second difference cannot put two copies in different buckets.
    let mut clusters: HashMap<(String, String), Vec<usize>> = HashMap::new();
    // Which performance a title names, per row: "(Acoustic)" and "- Live" are
    // stripped so the two rows meet, and remembered so the group they meet in
    // can say they are different recordings rather than spare copies.
    let mut performances: HashMap<usize, Vec<String>> = HashMap::new();
    for (ix, track) in all.iter().enumerate() {
        if track.title.trim().is_empty() || track.artist.trim().is_empty() {
            continue; // nothing to match on
        }
        let key = title_key(&track.title);
        let artist = norm_artist(&track.artist);
        if key.title.is_empty() || artist.is_empty() {
            continue;
        }
        if !key.performance.is_empty() {
            performances.insert(ix, key.performance);
        }
        clusters.entry((key.title, artist)).or_default().push(ix);
    }

    // How many indexed tracks share each (album, folder) pair. Built once:
    // asking per member meant a scan of every row per member, which is
    // quadratic in the library and was the slow part of this pass.
    let mut album_folders: HashMap<(String, String), usize> = HashMap::new();
    for track in &all {
        if track.album.trim().is_empty() {
            continue;
        }
        *album_folders
            .entry((norm_album(&track.album), parent_folder(&track.path)))
            .or_insert(0) += 1;
    }

    // One `stat` per candidate row, not per comparison. Only tracks that
    // reached a cluster of two or more can matter, so nothing else is touched.
    let mut facts: HashMap<usize, FileFacts> = HashMap::new();
    for members in clusters.values().filter(|m| m.len() >= 2) {
        for &ix in members {
            facts.entry(ix).or_insert_with(|| file_facts(&all[ix]));
        }
    }

    let mut groups: Vec<DuplicateGroup> = Vec::new();
    for members in clusters.into_values().filter(|m| m.len() >= 2) {
        for run in duration_runs(&all, members) {
            if run.len() < 2 {
                continue;
            }

            // A performance marker that is not on every member of the run
            // means these are different recordings: the studio cut and its
            // acoustic, live, instrumental, demo or remix version. That
            // outranks the album comparison — two performances are not
            // duplicates however their albums are tagged.
            let mut takes: Vec<&[String]> = run
                .iter()
                .map(|ix| performances.get(ix).map(Vec::as_slice).unwrap_or(&[]))
                .collect();
            takes.sort();
            takes.dedup();

            // One album across the run = the same release; more than one =
            // remasters, reissues, a single against an album cut.
            let mut albums: Vec<String> =
                run.iter().map(|&ix| norm_album(&all[ix].album)).collect();
            albums.sort();
            albums.dedup();

            let confidence = if takes.len() > 1 {
                DuplicateConfidence::Variant
            } else if albums.len() == 1 {
                DuplicateConfidence::Exact
            } else {
                DuplicateConfidence::Release
            };

            let mut tracks: Vec<DuplicateTrack> = run
                .iter()
                .map(|&ix| {
                    let fact = facts.get(&ix).copied().unwrap_or_default();
                    let (score, reasons) = duplicate_score(&all[ix], fact, &album_folders);
                    DuplicateTrack {
                        track: all[ix].clone(),
                        quality_score: score,
                        reasons,
                        keep: false,
                        size_bytes: fact.size,
                        bitrate_kbps: fact.kbps.round() as i64,
                        missing: fact.missing,
                    }
                })
                .collect();

            // Best first, and the order is total: score, then a present file
            // over a missing one, then title, then path. Without the last two
            // a rescan could reorder a group that had not changed.
            tracks.sort_by(|a, b| {
                b.quality_score
                    .cmp(&a.quality_score)
                    .then_with(|| a.missing.cmp(&b.missing))
                    .then_with(|| a.track.title.cmp(&b.track.title))
                    .then_with(|| a.track.path.cmp(&b.track.path))
            });

            // Only an exact group has surplus copies, so only there is one
            // copy singled out to keep and the rest left as candidates. In a
            // release or variant group every copy that is actually on disk is
            // flagged — the engine advises deleting none of them. A group of
            // nothing but missing files flags none either way.
            match confidence {
                DuplicateConfidence::Exact => {
                    if let Some(best) = tracks.iter().position(|t| !t.missing) {
                        tracks[best].keep = true;
                    }
                }
                DuplicateConfidence::Release | DuplicateConfidence::Variant => {
                    for track in tracks.iter_mut().filter(|t| !t.missing) {
                        track.keep = true;
                    }
                }
            }

            let id =
                tracks.iter().map(|t| t.track.path.as_str()).min().unwrap_or_default().to_string();
            let label = tracks.iter().find(|t| t.keep).unwrap_or(&tracks[0]);
            let key = group_key(&label.track);
            groups.push(DuplicateGroup { id, key, confidence, tracks });
        }
    }

    groups.sort_by(|a, b| {
        b.tracks
            .len()
            .cmp(&a.tracks.len())
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(groups)
}

/// Split one title/artist cluster into runs of durations that are within
/// [`DURATION_TOLERANCE`] of their neighbour.
///
/// Sorted, then cut wherever the gap to the next duration exceeds the window.
/// Chaining through neighbours is deliberate: an edit that genuinely differs
/// from the album cut by half a minute ends up in its own run, while a spread
/// of rips a second apart stays one group.
fn duration_runs(all: &[Track], mut members: Vec<usize>) -> Vec<Vec<usize>> {
    members.sort_by(|&a, &b| {
        all[a].duration.total_cmp(&all[b].duration).then_with(|| all[a].path.cmp(&all[b].path))
    });
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    let mut previous: Option<f64> = None;
    for ix in members {
        let duration = all[ix].duration;
        match previous {
            Some(last) if (duration - last).abs() <= DURATION_TOLERANCE => run.push(ix),
            Some(_) => {
                runs.push(std::mem::take(&mut run));
                run.push(ix);
            }
            None => run.push(ix),
        }
        previous = Some(duration);
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// Lowercase, drop punctuation, collapse whitespace.
fn normalize_text(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Words that name a different **pressing** of the same performance: the same
/// musicians playing the same take, reissued. Dropped before matching, so
/// "Temptation (Remastered)" meets "Temptation" and is treated as a spare
/// copy of it.
///
/// Matched as whole words, never as substrings: "alive", "deliver" and
/// "clives" all contain "live", and a substring test turned "Stayin Alive"
/// into "stayin" — a title that then matched nothing it should have.
const EDITION_WORDS: &[&str] = &[
    "remaster",
    "remastered",
    "remastering",
    "edit",
    "version",
    "mix",
    "radio",
    "single",
    "album",
    "bonus",
    "deluxe",
    "expanded",
    "anniversary",
    "mono",
    "stereo",
    "hq",
    "hd",
];

/// Words that name a different **performance**: another take, another
/// arrangement, another room. Dropped before matching for the same reason —
/// otherwise the acoustic version never meets the studio cut and the user
/// never learns the pair exists — but *remembered*, because a group whose
/// members do not share these is not a set of duplicates at all. See
/// [`DuplicateConfidence::Variant`].
///
/// Deliberately short. A word earns a place here only when a title ending in
/// it is almost always a different recording: "cover", "take" and "session"
/// were left out because "Cover Me", "Take Five" and "Session Man" are songs.
const PERFORMANCE_WORDS: &[&str] = &[
    "live",
    "acoustic",
    "unplugged",
    "instrumental",
    "demo",
    "remix",
    "karaoke",
    "orchestral",
    "reprise",
    "rework",
    "dub",
    "alternate",
];

/// True for a word that only names a version: either list, or a bare year
/// such as the "2011" of "2011 Remaster".
fn is_version_word(word: &str) -> bool {
    if EDITION_WORDS.contains(&word) || PERFORMANCE_WORDS.contains(&word) {
        return true;
    }
    word.len() == 4 && word.chars().all(|c| c.is_ascii_digit())
}

/// A title reduced to what two copies of one song share, plus the performance
/// markers that were taken off it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TitleKey {
    /// What the clustering matches on.
    title: String,
    /// Performance markers found on it, normalized, sorted and deduplicated,
    /// so two titles can be compared for "is this the same take".
    performance: Vec<String>,
}

/// Strip the leading track number and the leading and trailing version words,
/// keeping the performance markers among them.
///
/// Never empties the title: one made only of version words ("Live", "Mono") is
/// a real title for this purpose, and reducing it to nothing would cluster
/// every such track together.
fn title_key(value: &str) -> TitleKey {
    let trimmed = strip_track_prefix(value);
    let normalized = normalize_text(&trimmed);
    let mut words: Vec<&str> = normalized.split_whitespace().collect();
    let mut performance: Vec<String> = Vec::new();

    let mut changed = true;
    while changed && words.len() > 1 {
        changed = false;
        if let Some(first) = words.first().copied().filter(|w| is_version_word(w)) {
            if PERFORMANCE_WORDS.contains(&first) {
                performance.push(first.to_string());
            }
            words.remove(0);
            changed = true;
        }
        if words.len() > 1 {
            if let Some(last) = words.last().copied().filter(|w| is_version_word(w)) {
                if PERFORMANCE_WORDS.contains(&last) {
                    performance.push(last.to_string());
                }
                words.pop();
                changed = true;
            }
        }
    }

    performance.sort();
    performance.dedup();
    TitleKey { title: words.join(" "), performance }
}

/// A leading track-number prefix ("03 ", "03 - ", "03.") is not part of the
/// title, but a title that genuinely starts with digits is left alone.
fn strip_track_prefix(title: &str) -> String {
    let digits: String = title.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 3 {
        return title.trim().to_string();
    }
    let rest =
        title[digits.len()..].trim().trim_start_matches(['-', '–', '—', '.', '_', ':']).trim();
    if rest.is_empty() {
        return title.trim().to_string();
    }
    rest.to_string()
}

fn norm_artist(value: &str) -> String {
    normalize_text(value)
}

fn norm_album(value: &str) -> String {
    normalize_text(value)
}

/// How worth keeping one member of a cluster is, as a score and the reasons
/// behind it, best reason first.
///
/// The weights are **tiers, not opinions**: each is larger than everything
/// below it can add up to, so the comparison is lexicographic even though it
/// is carried in one integer the UI can also show and sort by.
///
/// 1. **On disk.** A file that is gone cannot be the copy to keep, whatever
///    the index claims about it.
/// 2. **Belongs to an album folder** — its folder holds other tracks of the
///    same album. This outranks every quality signal on purpose: deleting it
///    punches a hole in a record the library keeps together, and a 320 kbps
///    MP3 that completes an album is worth more than a stray 24/96 copy of
///    one track. Re-ripping a hole is the expensive mistake; keeping a
///    slightly worse file is the cheap one.
/// 3. **Lossless** over lossy.
/// 4. **Resolution**, then measured **bitrate**.
/// 5. An album tag at all, then a track number — tie-breakers between copies
///    that are otherwise equal.
fn duplicate_score(
    t: &Track,
    facts: FileFacts,
    album_folders: &HashMap<(String, String), usize>,
) -> (i32, Vec<String>) {
    // Stated first and scored so low that no amount of claimed quality can
    // lift a file that is not there over one that is.
    if facts.missing {
        return (MISSING_PENALTY, vec!["file is missing".into()]);
    }

    let mut score = 0i32;
    // Built in weight order so `reasons[0]` is the reason that decided it —
    // the panel has room for one line per copy and shows the first.
    let mut reasons: Vec<String> = Vec::new();

    let mut quality: Vec<String> = Vec::new();
    if t.bit_depth > 0 {
        score += LOSSLESS_WEIGHT;
        quality.push(format!("lossless ({}-bit)", t.bit_depth));
    } else {
        quality.push("lossy".into());
    }
    if t.sample_rate > 48_000 {
        // Capped at 192 kHz: past that the number is a curiosity, and an
        // uncapped rate would climb into the album-folder tier.
        score += ((t.sample_rate / 1000) as i32).min(192);
        quality.push(format!("{} kHz", t.sample_rate / 1000));
    }
    if facts.kbps > 0.0 {
        // Capped: an uncompressed WAV is not twice the keeper a FLAC of the
        // same master is, and uncapped its bitrate alone outvoted resolution.
        score += ((facts.kbps / 10.0) as i32).min(120);
        if facts.kbps >= 1_000.0 {
            quality.push(format!("{} kbps", facts.kbps.round() as i64));
        }
    }

    if !t.album.trim().is_empty() {
        score += 15;
        let key = (norm_album(&t.album), parent_folder(&t.path));
        // The track counts itself, so a folder holding the rest of this album
        // has more than one.
        if album_folders.get(&key).copied().unwrap_or(0) > 1 {
            score += ALBUM_FOLDER_WEIGHT;
            reasons.push("belongs to an album folder".into());
        } else {
            reasons.push("tagged to an album".into());
        }
    }

    reasons.extend(quality);
    if t.track_no.is_some() {
        score += 5;
        reasons.push("track number".into());
    }
    (score, reasons)
}

/// Keeping an album whole beats every quality signal there is — see
/// [`duplicate_score`]. Larger than `LOSSLESS_WEIGHT` + the 192 kHz cap + the
/// 120 bitrate cap + the two tie-breakers (732), so no stack of them reaches
/// it.
const ALBUM_FOLDER_WEIGHT: i32 = 1_000;

/// Lossless beats lossy by more than resolution and bitrate together can
/// close (192 + 120 + 20).
const LOSSLESS_WEIGHT: i32 = 400;

fn parent_folder(path: &str) -> String {
    Path::new(path).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

/// Size, measured bitrate and whether the file is still there — one `stat`.
///
/// A file the index still lists but disk no longer holds is `missing`, which
/// is a different thing from a zero-length one: the first is cleared by a
/// rescan, the second is a broken file that is genuinely the worse copy.
fn file_facts(track: &Track) -> FileFacts {
    let Ok(metadata) = std::fs::metadata(&track.path) else {
        return FileFacts { size: 0, kbps: 0.0, missing: true };
    };
    let size = metadata.len();
    let kbps = if track.duration > 0.0 && size > 0 {
        (size as f64 * 8.0 / 1000.0) / track.duration
    } else {
        0.0
    };
    FileFacts { size, kbps, missing: false }
}

fn group_key(track: &Track) -> String {
    let artist = if track.artist.is_empty() { "Unknown artist" } else { &track.artist };
    if track.title.is_empty() {
        format!("Untitled — {artist}")
    } else {
        format!("{} — {}", track.title, artist)
    }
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

/// The library's rows for a set of paths, in whatever order SQLite returns
/// them.
///
/// What the player's queue pane needs. A queue row carries the title, the
/// artist and the duration that were copied into it when the list was played,
/// but never the album or the year — a saved playlist and an imported m3u had
/// no such columns to copy from, so those two facts only exist here. One query
/// for the whole pane rather than one per row: a 2000-track queue would
/// otherwise be 2000 round trips across the bridge.
///
/// Paths are matched `COLLATE NOCASE` for the reason [`track_by_path`] is, and
/// a path the scanner has never seen simply has no row — not an error, and not
/// a gap the caller can see, since it matches rows back to its own list by
/// `path`. Chunked so a long queue cannot exceed SQLite's bound-parameter
/// limit.
pub fn tracks_by_paths(conn: &Connection, paths: &[String]) -> Result<Vec<Track>, DbError> {
    /// Well inside `SQLITE_MAX_VARIABLE_NUMBER`, which is 999 on anything
    /// older than SQLite 3.32.
    const CHUNK: usize = 400;

    let mut out = Vec::with_capacity(paths.len());
    for chunk in paths.chunks(CHUNK) {
        // Placeholders, never values: the paths are bound, like everywhere
        // else in this module.
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT {TRACK_COLUMNS} FROM tracks \
             WHERE tracks.path COLLATE NOCASE IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(chunk), track_from_row)?;
        out.extend(rows.filter_map(Result::ok));
    }
    Ok(out)
}

/// Apply a tag edit to the library: the file's row, and the copies of its title,
/// artist and cover that playlists and the history hold.
///
/// Only the columns the edit names are touched — totals, durations and
/// ReplayGain stay as the scanner read them, except that a cleared track or disc
/// number takes its total with it, as it does in the file. The FTS update
/// trigger keeps search in step, as it does for a rescan.
///
/// `artwork_id` is the caller’s resolved cover key: `None` when the cover is not
/// part of the edit, `Some(None)` when none is left. A file that was never
/// scanned has no row, but may well be in a playlist.
pub fn update_tags(
    conn: &mut Connection,
    path: &str,
    edits: &super::tags::TagPatch,
    artwork_id: Option<Option<&str>>,
) -> Result<(), DbError> {
    // The scanner titles an untitled file by its name, and so must a file whose
    // title was just cleared.
    let title = edits.title.as_deref().map(|title| match title {
        "" => super::tags::title_from_path(Path::new(path)),
        title => title.to_string(),
    });
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE tracks SET
             title = COALESCE(?2, title),
             artist = COALESCE(?3, artist),
             album = COALESCE(?4, album),
             album_artist = COALESCE(?5, album_artist),
             genre = COALESCE(?6, genre),
             composer = COALESCE(?7, composer),
             comment = COALESCE(?8, comment),
             year = CASE WHEN ?9 THEN ?10 ELSE year END,
             track_no = CASE WHEN ?11 THEN ?12 ELSE track_no END,
             track_total = CASE WHEN ?11 AND ?12 IS NULL THEN NULL ELSE track_total END,
             disc_no = CASE WHEN ?13 THEN ?14 ELSE disc_no END,
             disc_total = CASE WHEN ?13 AND ?14 IS NULL THEN NULL ELSE disc_total END,
             artwork_id = CASE WHEN ?15 THEN ?16 ELSE artwork_id END
         WHERE path = ?1 COLLATE NOCASE",
        params![
            path,
            title,
            edits.artist,
            edits.album,
            edits.album_artist,
            edits.genre,
            edits.composer,
            edits.comment,
            edits.year.is_some(),
            edits.year.flatten(),
            edits.track_no.is_some(),
            edits.track_no.flatten(),
            edits.disc_no.is_some(),
            edits.disc_no.flatten(),
            artwork_id.is_some(),
            artwork_id.flatten(),
        ],
    )?;
    if title.is_some() || edits.artist.is_some() || artwork_id.is_some() {
        for table in ["playlist_tracks", "recent_tracks"] {
            tx.execute(
                &format!(
                    "UPDATE {table} SET
                         title = COALESCE(?2, title),
                         subtitle = COALESCE(?3, subtitle),
                         artwork_id = CASE WHEN ?4 THEN ?5 ELSE artwork_id END
                     WHERE path = ?1 COLLATE NOCASE"
                ),
                params![path, title, edits.artist, artwork_id.is_some(), artwork_id.flatten()],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Give playlists and the history the covers their files have now.
///
/// Both copy the cover key instead of joining `tracks`, and the key changes with
/// the picture. The sweep at the end of a scan deletes the old picture, so
/// without this a file whose cover was changed by another program would lose it
/// everywhere but in the library. A file with no row keeps what it has.
pub fn refresh_copied_covers(conn: &Connection) -> Result<(), DbError> {
    for table in ["playlist_tracks", "recent_tracks"] {
        conn.execute(
            &format!(
                "UPDATE {table} SET artwork_id =
                     (SELECT t.artwork_id FROM tracks t
                       WHERE t.path = {table}.path COLLATE NOCASE LIMIT 1)
                 WHERE EXISTS
                     (SELECT 1 FROM tracks t
                       WHERE t.path = {table}.path COLLATE NOCASE
                         AND t.artwork_id IS NOT {table}.artwork_id)"
            ),
            [],
        )?;
    }
    Ok(())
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

/// Names a tagger writes when it has none to write. They are listed like any
/// other, since the files say so, but there is nothing about them to feature.
const NOBODY: [&str; 13] = [
    "genre",
    "misc",
    "miscellaneous",
    "music",
    "none",
    "other",
    "unknown",
    "unknown artist",
    "unknown genre",
    "v a",
    "va",
    "various",
    "various artists",
];

fn is_nobody(name: &str) -> bool {
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let name = words.join(" ").trim().to_lowercase();
    name.is_empty() || NOBODY.contains(&name.as_str())
}

/// A few artists or genres at random, for the banner over their list.
///
/// Those with a few tracks come first: a banner that plays one song is a
/// disappointment. A small library has to make do with what there is.
pub fn features(conn: &Connection, kind: GroupKind) -> Result<Vec<Feature>, DbError> {
    const FEATURES: usize = 5;
    const ENOUGH_TRACKS: i64 = 3;

    let groups = match kind {
        GroupKind::Artist => artists(conn, -1, 0)?,
        GroupKind::Genre => genres(conn, -1, 0)?,
    };
    let (mut first, mut rest): (Vec<_>, Vec<_>) = groups
        .into_iter()
        .filter(|g| !is_nobody(&g.name))
        .partition(|g| g.track_count >= ENOUGH_TRACKS);
    let mut rng = Rng::seeded();
    let mut picked = Vec::with_capacity(FEATURES);
    for from in [&mut first, &mut rest] {
        while picked.len() < FEATURES && !from.is_empty() {
            picked.push(from.swap_remove(rng.below(from.len())));
        }
    }

    let mut covers = conn.prepare(&format!(
        "SELECT tracks.artwork_id FROM tracks
         WHERE {} = ?1 COLLATE NOCASE AND tracks.artwork_id IS NOT NULL
         GROUP BY tracks.artwork_id
         ORDER BY COUNT(*) DESC, tracks.artwork_id
         LIMIT 4",
        group_column(kind)
    ))?;
    picked
        .into_iter()
        .map(|group| {
            let ids = covers.query_map([&group.name], |row| row.get(0))?;
            Ok(Feature { artwork_ids: ids.filter_map(Result::ok).collect(), group })
        })
        .collect()
}

/// Whether any track is by this artist or of this genre.
pub fn has_group(conn: &Connection, kind: GroupKind, name: &str) -> Result<bool, DbError> {
    let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM tracks WHERE {} = ?1 COLLATE NOCASE)",
        group_column(kind)
    );
    Ok(!name.is_empty() && conn.query_row(&sql, [name], |row| row.get(0))?)
}

fn group_column(kind: GroupKind) -> &'static str {
    match kind {
        GroupKind::Artist => ALBUM_ARTIST,
        GroupKind::Genre => "tracks.genre",
    }
}

/// The release years the library holds, newest first, for the Songs filter.
///
/// Ends with `None` when some track declares no year.
pub fn years(conn: &Connection) -> Result<Vec<Option<i64>>, DbError> {
    // NULL sorts below every number, so a descending order puts it last.
    let mut stmt = conn.prepare("SELECT DISTINCT year FROM tracks ORDER BY year DESC")?;
    let rows = stmt.query_map([], |row| row.get(0))?;
    Ok(rows.filter_map(Result::ok).collect())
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
    use std::collections::HashSet;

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

    fn playlist_track(path: &str) -> PlaylistTrack {
        PlaylistTrack {
            path: path.to_string(),
            title: path.to_string(),
            subtitle: String::new(),
            artwork_id: None,
            duration: 0.0,
        }
    }

    #[test]
    fn playlists_keep_their_order_and_append_at_the_end() {
        let mut conn = open_in_memory().expect("opening");
        let id = create_playlist(
            &mut conn,
            "Favourites",
            &[playlist_track("a.flac"), playlist_track("b.flac"), playlist_track("a.flac")],
            100,
        )
        .expect("creating");
        let listed = list_playlists(&conn).expect("listing");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Favourites");
        assert_eq!(listed[0].track_count, 3, "the same file twice is two entries");
        assert_eq!(listed[0].created_at, 100);

        add_to_playlist(&mut conn, id, &[playlist_track("c.flac")], 200).expect("appending");
        let tracks = playlist_tracks(&conn, id).expect("tracks");
        assert_eq!(
            tracks.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["a.flac", "b.flac", "a.flac", "c.flac"]
        );
        assert_eq!(list_playlists(&conn).expect("listing")[0].updated_at, 200);
        assert_eq!(playlist_name(&conn, id).expect("name").as_deref(), Some("Favourites"));
        assert_eq!(playlist_name(&conn, 999).expect("name"), None);

        delete_playlist(&conn, id).expect("deleting");
        assert!(list_playlists(&conn).expect("listing").is_empty());
        assert!(
            playlist_tracks(&conn, id).expect("tracks").is_empty(),
            "deleting a playlist takes its tracks with it"
        );
    }

    #[test]
    fn playlist_artworks_are_distinct_bounded_and_skip_missing_covers() {
        let mut conn = open_in_memory().expect("opening");
        let entry = |path: &str, art: Option<&str>| PlaylistTrack {
            path: path.to_string(),
            title: path.to_string(),
            subtitle: String::new(),
            artwork_id: art.map(str::to_string),
            duration: 0.0,
        };
        let id = create_playlist(
            &mut conn,
            "Covers",
            &[
                entry("a.flac", Some("1111111111111111")),
                entry("b.flac", None),
                entry("c.flac", Some("1111111111111111")),
                entry("d.flac", Some("2222222222222222")),
                entry("e.flac", Some("3333333333333333")),
            ],
            10,
        )
        .expect("creating");

        let mut all = playlist_artworks(&conn, id, 9).expect("artworks");
        all.sort();
        assert_eq!(
            all,
            ["1111111111111111", "2222222222222222", "3333333333333333"],
            "duplicates and missing covers are skipped"
        );

        for _ in 0..8 {
            let one = playlist_artworks(&conn, id, 1).expect("bounded artworks");
            assert_eq!(one.len(), 1, "limit caps the answer");
            assert!(["1111111111111111", "2222222222222222", "3333333333333333"]
                .contains(&one[0].as_str()));
        }
        assert!(playlist_artworks(&conn, id, 0).expect("zero limit").is_empty());
        assert!(playlist_artworks(&conn, 999, 9).expect("missing id").is_empty());
    }

    /// Deleting a playlist drops rows from SQLite and nothing else. The audio
    /// files a playlist names must still exist, byte for byte, afterwards.
    #[test]
    fn deleting_a_playlist_leaves_its_audio_files_on_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = dir.path().join("one.flac");
        let second = dir.path().join("two.flac");
        std::fs::write(&first, b"first audio").expect("writing first");
        std::fs::write(&second, b"second audio").expect("writing second");
        let mut conn = open_in_memory().expect("opening");
        let id = create_playlist(
            &mut conn,
            "Favourites",
            &[playlist_track(&first.to_string_lossy()), playlist_track(&second.to_string_lossy())],
            100,
        )
        .expect("creating");

        delete_playlist(&conn, id).expect("deleting");

        assert!(list_playlists(&conn).expect("listing").is_empty());
        assert!(first.exists(), "deleting a playlist must not delete its audio files");
        assert_eq!(std::fs::read(&first).expect("reading first"), b"first audio");
        assert!(second.exists(), "deleting a playlist must not delete its audio files");
        assert_eq!(std::fs::read(&second).expect("reading second"), b"second audio");
    }

    #[test]
    fn a_playlist_can_be_trimmed_reordered_and_sorted() {
        let mut conn = open_in_memory().expect("opening");
        let entry = |path: &str, title: &str, artist: &str, duration: f64| PlaylistTrack {
            path: path.to_string(),
            title: title.to_string(),
            subtitle: artist.to_string(),
            artwork_id: None,
            duration,
        };
        let id = create_playlist(
            &mut conn,
            "Mix",
            &[
                entry("b.flac", "Beta", "Zed", 300.0),
                entry("a.flac", "Alpha", "Yak", 100.0),
                entry("c.flac", "Gamma", "Xen", 200.0),
            ],
            10,
        )
        .expect("creating");

        let moved = move_playlist_track(&mut conn, id, 2, 0, 20).expect("moving");
        assert_eq!(
            moved.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["c.flac", "b.flac", "a.flac"]
        );
        assert_eq!(list_playlists(&conn).expect("listing")[0].updated_at, 20);

        let trimmed = remove_playlist_track(&mut conn, id, 1, 30).expect("removing");
        assert_eq!(
            trimmed.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["c.flac", "a.flac"]
        );
        add_to_playlist(&mut conn, id, &[entry("d.flac", "Delta", "Wren", 50.0)], 40)
            .expect("appending");

        let by_title = sort_playlist_tracks(&mut conn, id, PlaylistSort::Title, false, 50)
            .expect("sorting by title");
        assert_eq!(
            by_title.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["a.flac", "d.flac", "c.flac"]
        );

        let by_title_desc = sort_playlist_tracks(&mut conn, id, PlaylistSort::Title, true, 60)
            .expect("sorting backwards");
        assert_eq!(
            by_title_desc.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["c.flac", "d.flac", "a.flac"]
        );

        let by_artist = sort_playlist_tracks(&mut conn, id, PlaylistSort::Artist, false, 70)
            .expect("sorting by artist");
        assert_eq!(
            by_artist.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["d.flac", "c.flac", "a.flac"]
        );

        let by_duration = sort_playlist_tracks(&mut conn, id, PlaylistSort::Duration, false, 80)
            .expect("sorting by duration");
        assert_eq!(
            by_duration.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["d.flac", "a.flac", "c.flac"]
        );
        assert_eq!(list_playlists(&conn).expect("listing")[0].updated_at, 80);

        // Invalid edits leave the playlist exactly as it stood, including its
        // timestamp; a stale id touches nothing.
        let unchanged = remove_playlist_track(&mut conn, id, 99, 90).expect("out of range");
        assert_eq!(unchanged.len(), 3);
        assert_eq!(list_playlists(&conn).expect("listing")[0].updated_at, 80);
        let unchanged = move_playlist_track(&mut conn, id, 0, 99, 90).expect("out of range");
        assert_eq!(unchanged.len(), 3);
        assert_eq!(list_playlists(&conn).expect("listing")[0].updated_at, 80);
        assert!(
            remove_playlist_track(&mut conn, 999, 0, 90).expect("missing id").is_empty(),
            "a missing playlist writes nothing"
        );
    }

    fn recent(path: &str, title: &str, played_at: i64) -> RecentTrack {
        RecentTrack {
            path: path.to_string(),
            title: title.to_string(),
            subtitle: "Artist".into(),
            artwork_id: None,
            duration: 180.0,
            played_at,
        }
    }

    #[test]
    fn recent_history_keeps_one_row_per_file_and_only_clear_removes() {
        let conn = open_in_memory().expect("opening");
        let mut first = recent(r"C:\M\a.flac", "A", 100);
        first.artwork_id = Some("art-a".into());
        record_recent(&conn, &first).expect("recording a");
        record_recent(&conn, &recent(r"C:\M\b.flac", "B", 200)).expect("recording b");

        let all = list_recent_tracks(&conn, 0, 50).expect("listing");
        assert_eq!(
            all.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            [r"C:\M\b.flac", r"C:\M\a.flac"],
            "newest first"
        );

        // The window filters what the tab shows without deleting older rows.
        let last_150 = list_recent_tracks(&conn, 150, 50).expect("window");
        assert_eq!(last_150.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(), [r"C:\M\b.flac"]);

        // Playing `a` again bumps it to the top and refreshes its fields. The
        // path is NOCASE, and a record without art keeps the art already known.
        let mut again = recent(r"c:\m\A.FLAC", "A (remaster)", 300);
        again.duration = 190.0;
        record_recent(&conn, &again).expect("recording a again");
        let all = list_recent_tracks(&conn, 0, 50).expect("listing");
        assert_eq!(all.len(), 2, "one row per file, not per play");
        assert_eq!(all[0].path, r"c:\m\A.FLAC");
        assert_eq!(all[0].title, "A (remaster)");
        assert_eq!(all[0].played_at, 300);
        assert_eq!(all[0].artwork_id.as_deref(), Some("art-a"));
        assert_eq!(all[0].duration, 190.0);

        // The older row is still there for a wider window: nothing pruned it.
        assert_eq!(list_recent_tracks(&conn, 0, 50).expect("still there").len(), 2);

        clear_recent_tracks(&conn).expect("clearing");
        assert!(list_recent_tracks(&conn, i64::MIN, 50).expect("cleared").is_empty());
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

    /// `count` tracks by one artist, each of the genre and with its own cover.
    fn songs(artist: &str, genre: &str, count: usize) -> Vec<TrackRecord> {
        (0..count)
            .map(|i| TrackRecord {
                genre: genre.into(),
                artwork_id: Some(format!("{artist}-{}", i / 2)),
                ..record(&format!("C:\\M\\{artist}\\{i}.flac"), "Song", artist, "Album")
            })
            .collect()
    }

    #[test]
    fn features_are_different_names_with_enough_to_play() {
        let mut conn = open_in_memory().expect("opening");
        for i in 0..8 {
            upsert_batch(&mut conn, &songs(&format!("Band {i}"), "Rock", 3)).expect("seeding");
        }
        upsert_batch(&mut conn, &songs("One Hit", "Pop", 1)).expect("seeding");
        for _ in 0..20 {
            let picked = features(&conn, GroupKind::Artist).expect("features");
            let names: HashSet<_> = picked.iter().map(|f| f.group.name.clone()).collect();
            assert_eq!((picked.len(), names.len()), (5, 5));
            assert!(!names.contains("One Hit"));
            // The cover two of its tracks share comes first.
            assert!(picked.iter().all(|f| f.artwork_ids.len() == 2));
            assert!(picked.iter().all(|f| f.artwork_ids[0] == format!("{}-0", f.group.name)));
        }
        // Too few genres to be choosy about.
        assert_eq!(features(&conn, GroupKind::Genre).expect("features").len(), 2);
    }

    #[test]
    fn a_placeholder_is_never_featured() {
        let mut conn = open_in_memory().expect("opening");
        for (artist, genre) in [
            ("Various Artists", "Genre:"),
            ("Unknown Artist", "Other"),
            ("V.A", "Unknown genre"),
            ("<unknown>", "Various"),
            ("Various Cruelties", "Other Worldly"),
        ] {
            upsert_batch(&mut conn, &songs(artist, genre, 4)).expect("seeding");
        }
        let names = |kind| -> Vec<String> {
            features(&conn, kind).expect("features").into_iter().map(|f| f.group.name).collect()
        };
        assert_eq!(names(GroupKind::Artist), ["Various Cruelties"]);
        assert_eq!(names(GroupKind::Genre), ["Other Worldly"]);
        assert!(features(&open_in_memory().expect("opening"), GroupKind::Genre)
            .expect("an empty library")
            .is_empty());
    }

    #[test]
    fn a_group_is_known_by_the_name_its_list_shows() {
        let mut conn = open_in_memory().expect("opening");
        upsert_batch(&mut conn, &songs("Paramore", "Rock", 1)).expect("seeding");
        let has = |kind, name| has_group(&conn, kind, name).expect("asking");
        assert!(has(GroupKind::Artist, "paramore") && has(GroupKind::Genre, "Rock"));
        assert!(!has(GroupKind::Genre, "Paramore") && !has(GroupKind::Artist, "Somebody"));
        assert!(!has(GroupKind::Genre, ""));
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

    /// What the player's queue pane asks for: every row it can fill, in one
    /// query, with the unscanned paths simply absent rather than an error —
    /// and the same case-insensitive match a single lookup makes, since a
    /// queue played from Folders carries the casing the user typed.
    #[test]
    fn tracks_by_paths_answers_for_the_scanned_paths_and_skips_the_rest() {
        let conn = discography();
        let asked = vec![
            r"C:\M\D\1.FLAC".to_string(),
            r"C:\M\c\2.flac".to_string(),
            r"C:\M\nowhere.flac".to_string(),
        ];

        let rows = tracks_by_paths(&conn, &asked).expect("lookup");
        let mut titles: Vec<&str> = rows.iter().map(|t| t.title.as_str()).collect();
        titles.sort_unstable();
        assert_eq!(titles, ["Early", "Last"], "the unscanned path has no row, and that is fine");

        // The two columns the queue itself cannot carry.
        let early = rows.iter().find(|t| t.title == "Early").expect("the shouted path matched");
        assert_eq!(early.album, "First");
        assert_eq!(early.year, Some(1981));

        assert!(
            tracks_by_paths(&conn, &[]).expect("lookup").is_empty(),
            "nothing asked, nothing said"
        );
    }

    /// The tag editor's save: only its columns move, the row it returns is the
    /// edited one, search follows through the FTS trigger, and totals the
    /// editor does not own stay put.
    #[test]
    fn update_tags_overwrites_the_editable_columns_and_nothing_else() {
        let mut conn = open_in_memory().expect("opening the database");
        let mut rec = record(r"C:\M\a\1.flac", "Old Title", "Old Artist", "Old Album");
        rec.track_total = Some(12);
        rec.disc_total = Some(2);
        upsert_batch(&mut conn, &[rec]).expect("seeding");

        let edits = super::super::tags::TagPatch {
            title: Some("New Title".into()),
            composer: Some("Stephen Morris".into()),
            year: Some(Some(1989)),
            track_no: Some(Some(3)),
            disc_no: Some(None),
            ..Default::default()
        };
        update_tags(&mut conn, r"c:\m\A\1.FLAC", &edits, Some(Some("0123456789abcdef")))
            .expect("update");
        let row = |conn: &Connection| {
            track_by_path(conn, r"C:\M\a\1.flac").expect("lookup").expect("the row exists")
        };
        let updated = row(&conn);
        assert_eq!(updated.title, "New Title");
        assert_eq!(updated.artist, "Old Artist", "not part of the edit");
        assert_eq!(updated.composer, "Stephen Morris");
        assert_eq!(updated.year, Some(1989));
        assert_eq!((updated.track_no, updated.track_total), (Some(3), Some(12)));
        assert_eq!((updated.disc_no, updated.disc_total), (None, None), "cleared as a pair");
        assert_eq!(updated.artwork_id.as_deref(), Some("0123456789abcdef"));

        let hits = search(&conn, "Stephen", 10).expect("search");
        assert_eq!(hits.len(), 0, "composer is not an FTS column");
        let hits = search(&conn, "New Title", 10).expect("search");
        assert_eq!(hits.len(), 1, "the FTS trigger followed the update");

        let untitled =
            super::super::tags::TagPatch { title: Some("".into()), ..Default::default() };
        update_tags(&mut conn, r"C:\M\a\1.flac", &untitled, None).expect("update");
        let updated = row(&conn);
        assert_eq!(updated.title, "1", "titled by its file name, as a scan would");
        assert_eq!(updated.artwork_id.as_deref(), Some("0123456789abcdef"), "the cover stays");
        update_tags(&mut conn, r"C:\M\nowhere.flac", &edits, None).expect("no row is no error");
    }

    /// Playlists and the history hold copies. A cover key that has moved on
    /// names a picture the next sweep deletes.
    #[test]
    fn copies_in_playlists_and_history_follow_an_edit_and_a_rescan() {
        let mut conn = open_in_memory().expect("opening the database");
        let path = r"C:\M\a\1.flac";
        let mut rec = record(path, "Old", "Artist", "Album");
        rec.artwork_id = Some("00000000000000aa".into());
        upsert_batch(&mut conn, std::slice::from_ref(&rec)).expect("seeding");
        for file in [path, r"C:\elsewhere\x.flac"] {
            for table in ["playlist_tracks (playlist_id, position,", "recent_tracks (played_at,"] {
                let first = if table.starts_with("playlist") {
                    "1, (SELECT COUNT(*) FROM playlist_tracks),"
                } else {
                    "1,"
                };
                conn.execute("INSERT OR IGNORE INTO playlists VALUES (1, 'p', 0, 0)", [])
                    .expect("p");
                conn.execute(
                    &format!(
                        "INSERT INTO {table} path, title, subtitle, artwork_id)
                         VALUES ({first} ?1, 'Old', 'Artist', '00000000000000aa')"
                    ),
                    [file],
                )
                .expect("a copy");
            }
        }
        let copies = |conn: &Connection| -> Vec<(String, String)> {
            let sql = "SELECT title, artwork_id FROM playlist_tracks
                       UNION ALL SELECT title, artwork_id FROM recent_tracks ORDER BY 1, 2";
            let mut stmt = conn.prepare(sql).expect("query");
            let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).expect("rows");
            rows.map(|row| row.expect("a row")).collect()
        };

        let edits =
            super::super::tags::TagPatch { title: Some("New".into()), ..Default::default() };
        update_tags(&mut conn, path, &edits, Some(Some("00000000000000bb"))).expect("update");
        let (new, old) = (("New", "00000000000000bb"), ("Old", "00000000000000aa"));
        let expect = |rows: [(&str, &str); 4]| rows.map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(copies(&conn), expect([new, new, old, old]));

        // Another program changed the cover, and a scan picked it up.
        rec.artwork_id = Some("00000000000000cc".into());
        upsert_batch(&mut conn, &[rec]).expect("rescan");
        refresh_copied_covers(&conn).expect("refresh");
        let new = ("New", "00000000000000cc");
        assert_eq!(copies(&conn), expect([new, new, old, old]), "an unscanned file keeps its own");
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

    /// Every year the filter offers has to find something, and the tracks with
    /// no year have to be reachable, since no year in the list would show them.
    #[test]
    fn the_songs_year_filter_finds_every_year_it_offers() {
        let mut conn = discography();
        upsert_batch(&mut conn, &[record(r"C:\M\f\1.flac", "Undated", "Unit", "Tape")])
            .expect("seeding");
        let count = |year: TrackYear| -> usize {
            let filter = TrackFilter { year, ..TrackFilter::default() };
            tracks(&conn, TrackSort::Title, false, &filter, 2_000, 0).expect("songs").len()
        };

        let offered = years(&conn).expect("years");
        assert_eq!(offered, [Some(1990), Some(1983), Some(1981), None], "newest first, none last");
        assert_eq!(count(TrackYear::Is(1983)), 2);
        assert_eq!(count(TrackYear::Is(1990)), 1);
        assert_eq!(count(TrackYear::Is(2001)), 0, "a year nothing carries is empty, not an error");
        assert_eq!(count(TrackYear::Untagged), 1);
        assert_eq!(count(TrackYear::Any), 6);
    }

    #[test]
    fn the_songs_added_filter_reaches_back_as_far_as_it_says() {
        const DAY: i64 = 24 * 60 * 60;
        let mut conn = open_in_memory().expect("opening the database");
        for (name, age) in [
            ("Now", 0),
            ("Days", 3 * DAY),
            ("Weeks", 20 * DAY),
            ("Months", 60 * DAY),
            ("Old", 400 * DAY),
        ] {
            let path = format!(r"C:\M\a\{name}.flac");
            upsert_batch(&mut conn, &[record(&path, name, "Unit", "Power")]).expect("seeding");
            conn.execute(
                "UPDATE tracks SET added_at = unixepoch() - ?1 WHERE path = ?2",
                params![age, path],
            )
            .expect("ageing");
        }
        // A rescan of an old file must not make it a new one.
        upsert_batch(&mut conn, &[record(r"C:\M\a\Old.flac", "Old", "Unit", "Power")])
            .expect("rescanning");

        let titles = |added: TrackAdded| -> Vec<String> {
            let filter = TrackFilter { added, ..TrackFilter::default() };
            tracks(&conn, TrackSort::Added, true, &filter, 2_000, 0)
                .expect("songs")
                .into_iter()
                .map(|t| t.title)
                .collect()
        };
        assert_eq!(titles(TrackAdded::Day), ["Now"]);
        assert_eq!(titles(TrackAdded::Week), ["Now", "Days"]);
        assert_eq!(titles(TrackAdded::Month), ["Now", "Days", "Weeks"]);
        assert_eq!(titles(TrackAdded::Quarter), ["Now", "Days", "Weeks", "Months"]);
        assert_eq!(titles(TrackAdded::Any).len(), 5);
    }

    /// The bound values are numbered by the terms before them, so the filters
    /// are only right together if they are tried together.
    #[test]
    fn the_songs_filters_narrow_together() {
        let conn = discography();
        let filter = TrackFilter {
            genre: Some("Post-Punk".into()),
            quality: TrackQuality::Lossless,
            year: TrackYear::Is(1981),
            added: TrackAdded::Day,
        };
        let page = |offset| -> Vec<String> {
            tracks(&conn, TrackSort::Title, false, &filter, 1, offset)
                .expect("songs")
                .into_iter()
                .map(|t| t.title)
                .collect()
        };
        assert_eq!(
            (page(0), page(1), page(2)),
            (vec!["Earlier".into()], vec!["Early".into()], vec![])
        );
    }

    #[test]
    fn an_unknown_sort_or_filter_name_is_refused_rather_than_defaulted() {
        assert_eq!(TrackSort::parse("title"), Some(TrackSort::Title));
        assert_eq!(TrackSort::parse("Title"), None, "the wire form is exact");
        assert_eq!(TrackSort::parse("rating"), None);

        assert_eq!(TrackQuality::parse("hires"), Some(TrackQuality::HiRes));
        assert_eq!(TrackQuality::parse("mp3"), None);

        assert_eq!(TrackYear::parse("1998"), Some(TrackYear::Is(1998)));
        assert_eq!(TrackYear::parse("none"), Some(TrackYear::Untagged));
        assert_eq!(TrackYear::parse("90s"), None);
        assert_eq!(TrackYear::parse(""), None);

        assert_eq!(TrackAdded::parse("week"), Some(TrackAdded::Week));
        assert_eq!(TrackAdded::parse("7"), None);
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
             ALTER TABLE tracks DROP COLUMN composer;
             ALTER TABLE tracks DROP COLUMN comment;
             DROP TABLE playlist_tracks;
             DROP TABLE playlists;
             DROP TABLE recent_tracks;
             DROP TABLE downloads;
             DROP TABLE saved_streams;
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

    /// A real file of `bytes` bytes under `dir`, and the record pointing at it.
    ///
    /// Duplicate detection reads the filesystem — a copy that is no longer on
    /// disk cannot be the one to keep, and bitrate is measured from size
    /// rather than taken from a tag — so its fixtures are files, not strings.
    fn file_record(
        dir: &std::path::Path,
        relative: &str,
        bytes: usize,
        title: &str,
        artist: &str,
        album: &str,
    ) -> TrackRecord {
        let path = dir.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("fixture dir");
        std::fs::write(&path, vec![0u8; bytes]).expect("fixture file");
        let full = path.to_string_lossy().to_string();
        TrackRecord {
            path: full,
            folder: path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            duration: 100.0,
            sample_rate: 44_100,
            bit_depth: 16,
            channels: 2,
            codec: "flac".into(),
            size_bytes: bytes as i64,
            mtime: 42,
            ..TrackRecord::default()
        }
    }

    /// Two rips of the same recording: the lossless one is flagged to keep and
    /// the lossy one is a delete candidate, each with reasons.
    #[test]
    fn duplicate_tracks_flags_the_best_copy_and_demotes_the_rest() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut lossless =
            file_record(dir.path(), r"a\1.flac", 480_000, "Temptation", "New Order", "Power");
        lossless.sample_rate = 96_000;
        lossless.bit_depth = 24;
        lossless.duration = 400.0;
        let mut lossy =
            file_record(dir.path(), r"b\1.mp3", 40_000, "Temptation", "New Order", "Power");
        lossy.codec = "mp3".into();
        lossy.bit_depth = 0;
        lossy.sample_rate = 44_100;
        lossy.duration = 400.0;
        let keeper_path = lossless.path.clone();
        let candidate_path = lossy.path.clone();
        upsert_batch(&mut conn, &[lossless, lossy]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1, "one duplicate group: {groups:#?}");
        assert_eq!(groups[0].confidence, DuplicateConfidence::Exact);
        assert_eq!(groups[0].tracks.len(), 2);

        let keep = groups[0]
            .tracks
            .iter()
            .find(|track| track.keep)
            .expect("exactly one copy is flagged to keep");
        assert_eq!(keep.track.path, keeper_path);
        assert!(
            keep.reasons.iter().any(|reason| reason.contains("lossless")),
            "{:?}",
            keep.reasons
        );
        assert_eq!(keep.size_bytes, 480_000, "the size the webview adds up is the file's");
        assert!(!keep.missing);

        let drop = groups[0]
            .tracks
            .iter()
            .find(|track| !track.keep)
            .expect("the other copy is a delete candidate");
        assert_eq!(drop.track.path, candidate_path);
        assert!(drop.reasons.iter().any(|reason| reason.contains("lossy")), "{:?}", drop.reasons);
    }

    /// Same song, different album tag — a remaster or reissue — is a release
    /// duplicate, not an exact one.
    #[test]
    fn duplicate_tracks_tracks_different_releases_as_release() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut original =
            file_record(dir.path(), r"a\1.flac", 1000, "Temptation", "New Order", "Power");
        original.duration = 400.0;
        let mut remaster = file_record(
            dir.path(),
            r"b\1.flac",
            1000,
            "Temptation",
            "New Order",
            "Power - Remastered",
        );
        remaster.duration = 400.0;
        upsert_batch(&mut conn, &[original, remaster]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].confidence, DuplicateConfidence::Release);
    }

    /// A copy that sits in a folder with other tracks of the same album is
    /// preferred over a tagged-but-loose copy: deleting it would split a record.
    #[test]
    fn duplicate_tracks_prefers_the_album_folder_copy() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut keeper = file_record(dir.path(), r"Album\01.flac", 1000, "One", "Artist", "Album");
        keeper.track_no = Some(1);
        let mut mate = file_record(dir.path(), r"Album\02.flac", 1000, "Two", "Artist", "Album");
        mate.track_no = Some(2);
        let loose = file_record(dir.path(), r"Other\01.flac", 1000, "One", "Artist", "Album");
        let keeper_path = keeper.path.clone();
        upsert_batch(&mut conn, &[keeper, mate, loose]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1);
        let keep = groups[0].tracks.iter().find(|track| track.keep).expect("a keep");
        assert_eq!(keep.track.path, keeper_path);
        assert!(
            keep.reasons.iter().any(|reason| reason.contains("album folder")),
            "{:?}",
            keep.reasons
        );
    }

    /// Different artists are different recordings even when the title matches,
    /// and a length that differs by more than the window is a different
    /// recording — neither is a duplicate.
    #[test]
    fn duplicate_tracks_ignores_different_artists_and_different_durations() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let same_name = file_record(dir.path(), r"a\1.flac", 1000, "One", "Artist A", "Album");
        let other_artist = file_record(dir.path(), r"b\1.flac", 1000, "One", "Artist B", "Album");
        let mut longer = file_record(dir.path(), r"c\1.flac", 1000, "One", "Artist A", "Album");
        longer.duration = 400.0;
        upsert_batch(&mut conn, &[same_name, other_artist, longer]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert!(groups.is_empty(), "no duplicates: {groups:#?}");
    }

    /// Version suffixes and leading track numbers do not split one recording:
    /// "03 - Temptation (Remastered)" matches "Temptation".
    #[test]
    fn duplicate_tracks_matches_across_version_suffixes_and_track_numbers() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut original =
            file_record(dir.path(), r"a\1.flac", 1000, "Temptation", "New Order", "Power");
        original.duration = 400.0;
        let mut remastered = file_record(
            dir.path(),
            r"b\03 - Temptation (Remastered).flac",
            1000,
            "03 - Temptation (Remastered)",
            "New Order",
            "Power",
        );
        remastered.duration = 400.0;
        upsert_batch(&mut conn, &[original, remastered]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(
            groups.len(),
            1,
            "version suffix and track number should not split one recording: {groups:#?}"
        );
    }

    /// Two rips of one track rarely agree to the sample. A second of drift is
    /// the same recording; half a minute is an edit, and they do not meet.
    #[test]
    fn duplicate_tracks_allows_a_second_of_drift_but_not_an_edit() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut first =
            file_record(dir.path(), r"a\1.flac", 1000, "Temptation", "New Order", "Power");
        first.duration = 400.49;
        let mut second =
            file_record(dir.path(), r"b\1.flac", 1000, "Temptation", "New Order", "Power");
        second.duration = 401.51;
        let mut edit =
            file_record(dir.path(), r"c\1.flac", 1000, "Temptation", "New Order", "Power");
        edit.duration = 212.0;
        upsert_batch(&mut conn, &[first, second, edit]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1, "one group, not one per rounded second: {groups:#?}");
        assert_eq!(groups[0].tracks.len(), 2, "the short edit is a different recording");
    }

    /// A version word is a word, not a substring: "Alive" ends in "live" and
    /// is not a live recording of "Stayin".
    #[test]
    fn duplicate_tracks_does_not_strip_words_that_merely_contain_a_version_word() {
        let title = |value: &str| title_key(value).title;
        assert_eq!(title("Stayin' Alive"), "stayin alive");
        assert_eq!(title("Deliver"), "deliver");
        // What the stripping is actually for still works, including the year
        // of a "2011 Remaster".
        assert_eq!(title("Temptation (Remastered)"), "temptation");
        assert_eq!(title("Temptation - 2011 Remaster"), "temptation");
        assert_eq!(title("03 - Blue Monday"), "blue monday");
        // A title that is nothing but version words keeps them: stripping to
        // an empty string would cluster every such track together.
        assert_eq!(title("Live"), "live");
    }

    /// The two word lists do different jobs: an edition word is taken off and
    /// forgotten, a performance word is taken off and remembered.
    #[test]
    fn title_key_remembers_which_performance_a_title_names() {
        assert_eq!(title_key("Hallelujah").performance, Vec::<String>::new());
        assert_eq!(title_key("Hallelujah (Remastered)").performance, Vec::<String>::new());
        assert_eq!(title_key("Hallelujah (Acoustic)").performance, vec!["acoustic".to_string()]);
        assert_eq!(title_key("Hallelujah - Live").performance, vec!["live".to_string()]);
        // Stripped down to the same title, so the two meet and the group they
        // meet in can tell they are different recordings.
        assert_eq!(title_key("Hallelujah (Acoustic Version)").title, "hallelujah");
        assert_eq!(
            title_key("Hallelujah (Acoustic Version)").performance,
            vec!["acoustic".to_string()]
        );
    }

    /// Keeping an album whole beats every quality signal: the 320 kbps copy
    /// that completes a record is kept over a stray 24/96 copy of one track.
    /// Re-ripping the hole is the expensive mistake.
    #[test]
    fn duplicate_tracks_keeps_the_album_folder_copy_over_a_better_loose_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");

        // The album's own folder: a lossy rip, but its neighbours are the rest
        // of the record.
        let mut in_album =
            file_record(dir.path(), r"Power\three.mp3", 40_000, "Temptation", "New Order", "Power");
        in_album.codec = "mp3".into();
        in_album.bit_depth = 0;
        in_album.duration = 400.0;
        in_album.track_no = Some(3);
        let mut neighbour =
            file_record(dir.path(), r"Power\four.mp3", 40_000, "Dreams", "New Order", "Power");
        neighbour.codec = "mp3".into();
        neighbour.bit_depth = 0;
        neighbour.track_no = Some(4);

        // Loose and far better: hi-res, lossless, twelve times the bitrate.
        let mut loose = file_record(
            dir.path(),
            r"Singles\temptation.flac",
            480_000,
            "Temptation",
            "New Order",
            "Power",
        );
        loose.sample_rate = 96_000;
        loose.bit_depth = 24;
        loose.duration = 400.0;

        let album_path = in_album.path.clone();
        upsert_batch(&mut conn, &[in_album, neighbour, loose]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1, "one group: {groups:#?}");
        let keep = groups[0].tracks.iter().find(|track| track.keep).expect("a keep");
        assert_eq!(
            keep.track.path, album_path,
            "the copy that completes the album keeps, bitrate notwithstanding"
        );
        assert_eq!(
            keep.reasons.first().map(String::as_str),
            Some("belongs to an album folder"),
            "and says why: {:?}",
            keep.reasons
        );
    }

    /// An acoustic, live, instrumental, demo or remix version is a different
    /// recording, not a spare copy. Every copy is flagged to keep and none is
    /// offered for deletion — even when the album tag is identical.
    #[test]
    fn duplicate_tracks_keeps_every_performance_of_one_song() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut studio =
            file_record(dir.path(), r"a\one.flac", 480_000, "Hallelujah", "Buckley", "Grace");
        studio.duration = 400.0;
        let mut acoustic = file_record(
            dir.path(),
            r"b\one.mp3",
            40_000,
            "Hallelujah (Acoustic Version)",
            "Buckley",
            "Grace",
        );
        acoustic.codec = "mp3".into();
        acoustic.bit_depth = 0;
        acoustic.duration = 400.0;
        upsert_batch(&mut conn, &[studio, acoustic]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1, "the pair is reported: {groups:#?}");
        assert_eq!(
            groups[0].confidence,
            DuplicateConfidence::Variant,
            "a different performance, not a duplicate"
        );
        assert!(
            groups[0].tracks.iter().all(|track| track.keep),
            "every performance is flagged to keep: {:#?}",
            groups[0].tracks
        );
    }

    /// A marker decides the group's kind, never what matches: two rips of the
    /// same live take are still duplicates of each other.
    #[test]
    fn duplicate_tracks_treats_two_rips_of_one_live_take_as_duplicates() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut live_a =
            file_record(dir.path(), r"a\one.flac", 1000, "Temptation (Live)", "New Order", "Live");
        live_a.duration = 400.0;
        let mut live_b =
            file_record(dir.path(), r"b\one.flac", 1000, "Temptation - Live", "New Order", "Live");
        live_b.duration = 400.0;
        upsert_batch(&mut conn, &[live_a, live_b]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0].confidence,
            DuplicateConfidence::Exact,
            "both carry the same marker, so neither is a different take: {groups:#?}"
        );
        assert_eq!(
            groups[0].tracks.iter().filter(|track| track.keep).count(),
            1,
            "and one of them is surplus"
        );
    }

    /// A remaster is the same performance, so a release group is not a
    /// variant — but nothing in it is offered for deletion either.
    #[test]
    fn duplicate_tracks_advises_deleting_nothing_from_a_release_group() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut original =
            file_record(dir.path(), r"a\one.flac", 1000, "Temptation", "New Order", "Power");
        original.duration = 400.0;
        let mut remaster = file_record(
            dir.path(),
            r"b\one.flac",
            1000,
            "Temptation",
            "New Order",
            "Power - Remastered",
        );
        remaster.duration = 400.0;
        upsert_batch(&mut conn, &[original, remaster]).expect("seeding");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups[0].confidence, DuplicateConfidence::Release);
        assert!(
            groups[0].tracks.iter().all(|track| track.keep),
            "a different master is not a surplus copy: {:#?}",
            groups[0].tracks
        );
    }

    /// A row whose file is gone is never the copy to keep, however good the
    /// index says it is — and when every copy is gone, nothing is flagged, so
    /// a disconnected drive cannot offer the user a deletion.
    #[test]
    fn duplicate_tracks_never_keeps_a_missing_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = open_in_memory().expect("opening the database");
        let mut gone =
            file_record(dir.path(), r"a\1.flac", 480_000, "Temptation", "New Order", "Power");
        gone.sample_rate = 96_000;
        gone.bit_depth = 24;
        gone.duration = 400.0;
        let mut present =
            file_record(dir.path(), r"b\1.mp3", 40_000, "Temptation", "New Order", "Power");
        present.codec = "mp3".into();
        present.bit_depth = 0;
        present.duration = 400.0;
        let gone_path = gone.path.clone();
        let present_path = present.path.clone();
        upsert_batch(&mut conn, &[gone, present]).expect("seeding");
        std::fs::remove_file(&gone_path).expect("removing the better copy from disk");

        let groups = duplicate_tracks(&conn).expect("duplicates");
        assert_eq!(groups.len(), 1);
        let keep = groups[0].tracks.iter().find(|track| track.keep).expect("a keep");
        assert_eq!(keep.track.path, present_path, "the file that is actually there keeps");
        let missing = groups[0]
            .tracks
            .iter()
            .find(|track| track.track.path == gone_path)
            .expect("the missing row is still listed");
        assert!(missing.missing);
        assert!(!missing.keep);
        assert_eq!(missing.reasons, vec!["file is missing".to_string()]);
    }

    /// Deleting duplicate tracks removes the audio files from disk and the
    /// library rows together; missing files still lose their rows.
    #[test]
    fn remove_tracks_deletes_files_and_rows() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path1 = dir.path().join("one.flac");
        let path2 = dir.path().join("two.flac");
        let missing = dir.path().join("gone.flac");
        std::fs::write(&path1, b"audio one").expect("writing fixture");
        std::fs::write(&path2, b"audio two").expect("writing fixture");

        let mut conn = open_in_memory().expect("opening the database");
        let rec1 = record(&path1.to_string_lossy(), "One", "Artist", "Album");
        let rec2 = record(&path2.to_string_lossy(), "Two", "Artist", "Album");
        let rec3 = record(&missing.to_string_lossy(), "Gone", "Artist", "Album");
        upsert_batch(&mut conn, &[rec1, rec2, rec3]).expect("seeding");
        assert_eq!(stats(&conn).expect("stats").tracks, 3);

        let report = remove_tracks(
            &mut conn,
            &[path1.to_string_lossy().to_string(), missing.to_string_lossy().to_string()],
            |paths| {
                for path in paths {
                    std::fs::remove_file(path).expect("the test deleter removes what exists");
                }
                Vec::new()
            },
        )
        .expect("removing");

        assert_eq!(report.removed, vec![path1.to_string_lossy().to_string()]);
        assert_eq!(
            report.already_gone,
            vec![missing.to_string_lossy().to_string()],
            "a row for a file that was already gone is still dropped"
        );
        assert!(report.failed.is_empty());
        assert!(!path1.exists(), "deleted file is gone from disk");
        assert!(path2.exists(), "a file we did not ask to delete survives");
        assert_eq!(stats(&conn).expect("stats").tracks, 1, "only the kept track remains");
        assert_eq!(
            track_by_path(&conn, &path2.to_string_lossy()).expect("lookup").map(|t| t.title),
            Some("Two".to_string()),
            "the surviving row is untouched"
        );
    }

    /// A file the deleter could not remove keeps its row. Dropping it would
    /// hide a track from the library while it went on taking up the space.
    #[test]
    fn remove_tracks_keeps_the_row_when_the_file_survives() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("stubborn.flac");
        std::fs::write(&path, b"audio").expect("writing fixture");
        let full = path.to_string_lossy().to_string();

        let mut conn = open_in_memory().expect("opening the database");
        upsert_batch(&mut conn, &[record(&full, "One", "Artist", "Album")]).expect("seeding");

        let report = remove_tracks(&mut conn, std::slice::from_ref(&full), |paths| {
            paths
                .iter()
                .map(|path| RemoveFailure {
                    path: path.clone(),
                    error: "the file is in use".into(),
                })
                .collect()
        })
        .expect("removing");

        assert!(report.removed.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].error, "the file is in use");
        assert!(path.exists(), "the file is untouched");
        assert!(
            track_by_path(&conn, &full).expect("lookup").is_some(),
            "the row survives a failed delete"
        );
    }

    /// A deleter that claims success for a file still on disk is not believed:
    /// the filesystem decides, and the row stays.
    #[test]
    fn remove_tracks_does_not_believe_a_deleter_that_deleted_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("claimed.flac");
        std::fs::write(&path, b"audio").expect("writing fixture");
        let full = path.to_string_lossy().to_string();

        let mut conn = open_in_memory().expect("opening the database");
        upsert_batch(&mut conn, &[record(&full, "One", "Artist", "Album")]).expect("seeding");

        let report = remove_tracks(&mut conn, std::slice::from_ref(&full), |_| Vec::new())
            .expect("removing");

        assert!(report.removed.is_empty());
        assert_eq!(report.failed.len(), 1, "silence is not proof: {report:#?}");
        assert!(track_by_path(&conn, &full).expect("lookup").is_some());
    }

    /// Deleting an empty list deletes nothing and removes nothing.
    #[test]
    fn remove_tracks_with_no_paths_is_a_noop() {
        let mut conn = open_in_memory().expect("opening the database");
        let report = remove_tracks(&mut conn, &[], |_| unreachable!("nothing to delete"))
            .expect("removing nothing");
        assert!(report.removed.is_empty());
        assert!(report.failed.is_empty());
        assert_eq!(stats(&conn).expect("stats").tracks, 0);
    }
}
