//! Which cached thumbnail shows which item, remembered between runs.
//!
//! A page of search results wants fifty pictures, and the source should be
//! asked for each of them once and not once a launch. The pictures themselves
//! are in the library's thumbnail cache, under a hash of their bytes; this is
//! the way from an item to that hash, and to the fact that an item has none.
//!
//! One line per answer, added at the end, the last one for a key winning. A
//! line lost to a crash costs one request.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;

/// Items remembered. The oldest answers go when the file is next read.
const ROOM: usize = 4000;

/// How long "it has no picture" is believed. One may be added later; one that
/// was there is not worth asking about again.
const NONE_LIFE_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq)]
struct Answer {
    /// Thumbnail key, `None` for an item without a picture.
    artwork: Option<String>,
    /// Unix seconds.
    at: u64,
}

pub struct Covers {
    file: PathBuf,
    /// Read on first use, so an app that never opens Discover never reads it.
    known: Mutex<Option<HashMap<String, Answer>>>,
}

impl Covers {
    pub fn new(file: PathBuf) -> Self {
        Self { file, known: Mutex::new(None) }
    }

    /// What is known about `key`: nothing, that it has no picture, or which.
    pub fn get(&self, key: &str) -> Option<Option<String>> {
        let mut known = self.known.lock();
        let answer = known.get_or_insert_with(|| self.read()).get(key)?;
        let fresh = answer.artwork.is_some() || now().saturating_sub(answer.at) < NONE_LIFE_SECS;
        fresh.then(|| answer.artwork.clone())
    }

    pub fn put(&self, key: &str, artwork: Option<String>) {
        let mut known = self.known.lock();
        let answer = Answer { artwork, at: now() };
        let line = line(key, &answer);
        known.get_or_insert_with(|| self.read()).insert(key.to_string(), answer);
        let added = std::fs::OpenOptions::new().create(true).append(true).open(&self.file);
        if let Err(e) = added.and_then(|mut file| file.write_all(line.as_bytes())) {
            tracing::debug!(error = %e, "could not remember a cover");
        }
    }

    /// [`put`](Self::put), forgotten when the app closes: for a source whose
    /// pictures are not to be collected.
    pub fn put_for_now(&self, key: &str, artwork: Option<String>) {
        let mut known = self.known.lock();
        let answer = Answer { artwork, at: now() };
        known.get_or_insert_with(|| self.read()).insert(key.to_string(), answer);
    }

    fn read(&self) -> HashMap<String, Answer> {
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        let lines = text.lines().count();
        let mut known: HashMap<String, Answer> = text.lines().filter_map(parse).collect();
        if known.len() > ROOM {
            let mut ages: Vec<u64> = known.values().map(|answer| answer.at).collect();
            ages.sort_unstable();
            let oldest_kept = ages[ages.len() - ROOM];
            known.retain(|_, answer| answer.at >= oldest_kept);
        }
        // Rewritten only when much of it is stale, so most runs only append.
        if lines > known.len() + ROOM / 4 {
            let whole: String = known.iter().map(|(key, answer)| line(key, answer)).collect();
            if let Err(e) = std::fs::write(&self.file, whole) {
                tracing::debug!(error = %e, "could not tidy the list of covers");
            }
        }
        known
    }
}

fn line(key: &str, answer: &Answer) -> String {
    format!("{key}\t{}\t{}\n", answer.artwork.as_deref().unwrap_or("-"), answer.at)
}

fn parse(line: &str) -> Option<(String, Answer)> {
    let mut parts = line.split('\t');
    let (key, artwork, at) = (parts.next()?, parts.next()?, parts.next()?.parse().ok()?);
    let artwork = (artwork != "-").then(|| artwork.to_string());
    Some((key.to_string(), Answer { artwork, at }))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_outlive_the_run_and_the_last_one_wins() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("covers.tsv");
        let covers = Covers::new(file.clone());
        assert_eq!(covers.get("archive/a"), None);
        covers.put("archive/a", None);
        covers.put("archive/b", Some("00000000000000bb".into()));
        covers.put("archive/a", Some("00000000000000aa".into()));
        covers.put_for_now("jamendo/a1", Some("00000000000000cc".into()));
        assert_eq!(covers.get("jamendo/a1"), Some(Some("00000000000000cc".into())));

        let again = Covers::new(file);
        assert_eq!(again.get("archive/a"), Some(Some("00000000000000aa".into())));
        assert_eq!(again.get("archive/b"), Some(Some("00000000000000bb".into())));
        assert_eq!(again.get("jamendo/a1"), None);
    }

    #[test]
    fn having_no_picture_is_believed_for_a_week_and_a_torn_line_is_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("covers.tsv");
        let (new, old) = (now() - 60, now() - NONE_LIFE_SECS - 60);
        let text = format!("archive/new\t-\t{new}\narchive/old\t-\t{old}\narchive/torn\t00");
        std::fs::write(&file, text).expect("a list");
        let covers = Covers::new(file);
        assert_eq!(covers.get("archive/new"), Some(None));
        assert_eq!(covers.get("archive/old"), None);
        assert_eq!(covers.get("archive/torn"), None);
    }

    #[test]
    fn a_long_list_is_cut_to_the_newest() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("covers.tsv");
        let lines = (0..ROOM + 2000).map(|n| format!("archive/{n}\t00000000000000aa\t{n}\n"));
        std::fs::write(&file, lines.collect::<String>()).expect("a list");
        let covers = Covers::new(file.clone());
        assert_eq!(covers.get("archive/0"), None);
        assert!(covers.get(&format!("archive/{}", ROOM + 1999)).is_some());
        let left = std::fs::read_to_string(&file).expect("the list");
        assert_eq!(left.lines().count(), ROOM);
    }
}
