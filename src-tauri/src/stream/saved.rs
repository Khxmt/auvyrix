//! What has been saved and what is being saved, in the library database.
//!
//! Two tables. `downloads` is the list on the Downloads page, and rows leave it
//! when it is cleared. `saved_streams` remembers which file a stream key became
//! and is kept, because that is what makes a key in an old playlist play the
//! file and not the network.

use std::path::PathBuf;

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::convert::Convert;
use super::download::{Download, DownloadState};
use crate::library::db::DbError;
use crate::library::Library;

/// The file `key` was saved as, if it is still there.
pub fn file_of(library: &Library, key: &str) -> Option<PathBuf> {
    let found = library.query(|conn| path_of(conn, key));
    let path = found.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "could not look up a saved track");
        None
    });
    path.map(PathBuf::from).filter(|path| path.is_file())
}

/// Whether anything of the album `key` was saved and is still there.
pub fn has_album(library: &Library, key: &str) -> bool {
    let paths = library.query(|conn| {
        let mut stmt =
            conn.prepare_cached("SELECT path FROM saved_streams WHERE album_key = ?1")?;
        let rows = stmt.query_map(params![key], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    });
    paths.is_ok_and(|paths| paths.iter().any(|path| PathBuf::from(path).is_file()))
}

fn path_of(conn: &Connection, key: &str) -> Result<Option<String>, DbError> {
    let mut stmt = conn.prepare_cached("SELECT path FROM saved_streams WHERE key = ?1")?;
    Ok(stmt.query_row(params![key], |row| row.get(0)).optional()?)
}

pub fn remember(conn: &Connection, key: &str, album: &str, path: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO saved_streams (key, album_key, path, saved_at)
         VALUES (?1, ?2, ?3, unixepoch())
         ON CONFLICT(key) DO UPDATE SET
             album_key = excluded.album_key, path = excluded.path, saved_at = excluded.saved_at",
        params![key, album, path],
    )?;
    Ok(())
}

/// The list as it was left, in order.
pub fn list(conn: &Connection) -> Result<Vec<Download>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, key, album_key, title, artist, album, artwork_id, size_bytes, state, reason,
                path, convert_to
         FROM downloads ORDER BY id",
    )?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn from_row(row: &Row) -> rusqlite::Result<Download> {
    Ok(Download {
        id: row.get(0)?,
        key: row.get(1)?,
        album_key: row.get(2)?,
        title: row.get(3)?,
        artist: row.get(4)?,
        album: row.get(5)?,
        artwork_id: row.get(6)?,
        size_bytes: row.get::<_, i64>(7)?.max(0) as u64,
        state: match row.get::<_, String>(8)?.as_str() {
            "paused" => DownloadState::Paused,
            "failed" => DownloadState::Failed,
            "done" => DownloadState::Done,
            _ => DownloadState::Waiting,
        },
        reason: row.get(9)?,
        path: row.get(10)?,
        convert: row.get::<_, Option<String>>(11)?.and_then(|id| Convert::from_id(&id)),
    })
}

/// Add rows, giving each its id. A row with the same key makes way.
pub fn insert(conn: &mut Connection, rows: &mut [Download]) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    for row in rows.iter_mut() {
        tx.execute("DELETE FROM downloads WHERE key = ?1", params![row.key])?;
        tx.execute(
            "INSERT INTO downloads
                 (key, album_key, title, artist, album, artwork_id, size_bytes, state, convert_to,
                  added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, unixepoch())",
            params![
                row.key,
                row.album_key,
                row.title,
                row.artist,
                row.album,
                row.artwork_id,
                row.size_bytes as i64,
                stored(row.state),
                row.convert.map(Convert::id),
            ],
        )?;
        row.id = tx.last_insert_rowid();
    }
    tx.commit()?;
    Ok(())
}

/// Write down where rows have got to.
pub fn update(conn: &mut Connection, rows: &[&Download]) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    for row in rows {
        tx.execute(
            "UPDATE downloads SET state = ?2, reason = ?3, path = ?4, size_bytes = ?5
             WHERE id = ?1",
            params![row.id, stored(row.state), row.reason, row.path, row.size_bytes as i64],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn delete(conn: &mut Connection, ids: &[i64]) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    for id in ids {
        tx.execute("DELETE FROM downloads WHERE id = ?1", params![id])?;
    }
    tx.commit()?;
    Ok(())
}

/// Work that was going on when the app closed is work that is waiting.
fn stored(state: DownloadState) -> &'static str {
    match state {
        DownloadState::Waiting | DownloadState::Fetching | DownloadState::Finishing => "waiting",
        DownloadState::Paused => "paused",
        DownloadState::Failed => "failed",
        DownloadState::Done => "done",
    }
}
