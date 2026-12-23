//! The photo behind the library pages, when that background is a wallpaper.
//!
//! The photos are from Wikimedia Commons, out of categories its reviewers fill
//! by hand. A keyword search there answers "music" with buildings and
//! paintings, and the free image searches that need no key allow a handful of
//! questions a day. A category needs neither: one request lists about thirty
//! usable photos, and that list lasts until all of them have been shown.
//!
//! **Nothing is sent unless the listener chose a wallpaper.** This module is
//! only reached through `commands::wallpaper`, which asks the setting first.
//! What is done with an answer from there is [`crate::commons`]'s business.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::commons::{file, is_page, now, replace, sweep, Commons, Photo, Shape, Shown};
use crate::queue::Rng;
use crate::settings::WallpaperChangeId;
use crate::stream::Refusal;

/// Where photos come from, the larger category more often than the smaller.
const CATEGORIES: [&str; 4] = [
    "Quality_images_of_concerts",
    "Quality_images_of_concerts",
    "Quality_images_of_concerts",
    "Quality_images_of_musical_instruments",
];

/// Photos that fill a window: wide, and sharp on a full-HD screen.
const SHAPE: Shape = Shape { width: 1920, at_least: 1920, wide: true };

/// Photos remembered as shown, so that a new one is new.
const SEEN: usize = 200;

/// Photos tried before giving up, when one after another is gone.
const TRIES: usize = 3;

const LIST_FILE: &str = "wallpapers.json";

/// The photo in use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Current {
    /// Artwork-style key of the file beside the list.
    key: String,
    /// Unix seconds when it was fetched.
    at: u64,
    photo: Photo,
}

/// What is remembered between runs. A cache: losing it costs one request.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    pool: Vec<Photo>,
    /// Pages of the photos shown, oldest first.
    #[serde(default)]
    seen: Vec<String>,
    #[serde(default)]
    current: Option<Current>,
}

#[derive(Default)]
struct Held {
    /// Read on first use, so an app without a wallpaper never reads it.
    store: Option<Store>,
    /// Whether a photo has been handed out since the app started.
    answered: bool,
}

pub struct Wallpapers {
    dir: PathBuf,
    commons: Arc<Commons>,
    /// Held across a download, so that two askers cannot fetch two photos.
    held: Mutex<Held>,
}

impl Wallpapers {
    pub fn new(dir: PathBuf, commons: Arc<Commons>) -> Self {
        Self { dir, commons, held: Mutex::default() }
    }

    /// Where the photo is kept: what the webview has to be able to read.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The photo to show. A new one when `next` asks for it or when `change`
    /// says the old one has had its time; the old one if that fails and
    /// nobody was waiting for a new one.
    pub fn get(&self, change: WallpaperChangeId, next: bool) -> Result<Shown, Refusal> {
        let mut held = self.held.lock();
        let answered = held.answered;
        let store = held.store.get_or_insert_with(|| read(&self.dir));
        let current = store.current.clone().filter(|c| file(&self.dir, &c.key).is_file());
        let shown = match current {
            Some(current) if !next && !is_due(change, current.at, now(), answered) => current,
            current => match (self.fetch(store), current) {
                (Ok(new), _) => new,
                (Err(refusal), Some(current)) if !next => {
                    tracing::debug!(reason = %refusal.reason, "keeping the old wallpaper");
                    // Not `answered`: a launch without a connection still owes
                    // its new photo.
                    return Ok(self.describe(&current));
                }
                (Err(refusal), _) => return Err(refusal),
            },
        };
        held.answered = true;
        Ok(self.describe(&shown))
    }

    /// The Commons page of the photo in use.
    pub fn page(&self) -> Option<String> {
        let mut held = self.held.lock();
        let store = held.store.get_or_insert_with(|| read(&self.dir));
        store.current.as_ref().map(|c| c.photo.page.clone()).filter(|page| is_page(page))
    }

    fn describe(&self, current: &Current) -> Shown {
        current.photo.shown(&self.dir, &current.key)
    }

    /// Download another photo and make it the one in use.
    fn fetch(&self, store: &mut Store) -> Result<Current, Refusal> {
        let mut rng = Rng::seeded();
        let mut last = Refusal::from("Wikimedia Commons had no photo to give");
        for _ in 0..TRIES {
            let Some(photo) = self.pick(store, &mut rng)? else { break };
            match self.commons.download(&photo, &self.dir) {
                Ok(key) => {
                    let current = Current { key, at: now(), photo };
                    store.seen.push(current.photo.page.clone());
                    let extra = store.seen.len().saturating_sub(SEEN);
                    store.seen.drain(..extra);
                    store.current = Some(current.clone());
                    write(&self.dir, store);
                    sweep(&self.dir, &[&current.key]);
                    return Ok(current);
                }
                // No connection: the next photo would fare no better.
                Err(refusal) if refusal.passing => return Err(refusal),
                Err(refusal) => {
                    store.pool.retain(|other| other.page != photo.page);
                    last = refusal;
                }
            }
        }
        Err(last)
    }

    /// A photo not shown lately, asking for another list when there is none.
    fn pick(&self, store: &mut Store, rng: &mut Rng) -> Result<Option<Photo>, Refusal> {
        if unseen(store).is_empty() {
            let category = CATEGORIES[rng.below(CATEGORIES.len())];
            store.pool = self.commons.list(category, SHAPE, rng)?;
            if unseen(store).is_empty() {
                store.seen.clear();
            }
        }
        let choice = unseen(store);
        Ok((!choice.is_empty()).then(|| choice[rng.below(choice.len())].clone()))
    }
}

/// Whether the photo fetched `at` has had its time.
fn is_due(change: WallpaperChangeId, at: u64, now: u64, answered: bool) -> bool {
    let age = now.saturating_sub(at);
    match change {
        WallpaperChangeId::Launch => !answered,
        WallpaperChangeId::Hour => age >= 60 * 60,
        WallpaperChangeId::Day => age >= 24 * 60 * 60,
        WallpaperChangeId::Manual => false,
    }
}

fn unseen(store: &Store) -> Vec<&Photo> {
    store.pool.iter().filter(|photo| !store.seen.contains(&photo.page)).collect()
}

fn read(dir: &Path) -> Store {
    let text = std::fs::read(dir.join(LIST_FILE)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn write(dir: &Path, store: &Store) {
    let saved = serde_json::to_vec(store)
        .map_err(std::io::Error::from)
        .and_then(|text| replace(&dir.join(LIST_FILE), &text));
    if let Err(e) = saved {
        tracing::debug!(error = %e, "could not remember the wallpaper");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commons::tests::some_photo;

    fn with_current(dir: &Path, at: u64) -> Wallpapers {
        let key = "00000000000000aa".to_string();
        std::fs::write(file(dir, &key), b"x").expect("a photo");
        let current = Some(Current { key, at, photo: some_photo("Old") });
        write(dir, &Store { current, ..Store::default() });
        Wallpapers::new(dir.to_path_buf(), Arc::new(Commons::unreachable()))
    }

    #[test]
    fn a_photo_changes_when_its_time_is_up() {
        use WallpaperChangeId::*;
        let (hour, day) = (60 * 60, 24 * 60 * 60);
        assert!(is_due(Launch, 0, 0, false) && !is_due(Launch, 0, day * 9, true));
        assert!(!is_due(Hour, 0, hour - 1, false) && is_due(Hour, 0, hour, true));
        assert!(!is_due(Day, 0, day - 1, false) && is_due(Day, 0, day, true));
        assert!(!is_due(Manual, 0, day * 99, false));
        // A clock set back must not make every ask a download.
        assert!(!is_due(Day, 500, 100, true));
    }

    #[test]
    fn a_photo_still_in_its_time_is_answered_from_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let wallpapers = with_current(dir.path(), now());
        let shown = wallpapers.get(WallpaperChangeId::Day, false).expect("the photo");
        assert_eq!((shown.title.as_str(), shown.author.as_str()), ("Old", "Ana & Ben"));
        assert!(Path::new(&shown.path).starts_with(dir.path()));
        assert_eq!(wallpapers.page(), Some(some_photo("Old").page));
    }

    #[test]
    fn without_a_connection_the_old_photo_stays_unless_a_new_one_was_asked_for() {
        let dir = tempfile::tempdir().expect("temp dir");
        let wallpapers = with_current(dir.path(), 0);
        let kept = wallpapers.get(WallpaperChangeId::Day, false).expect("the old photo");
        assert_eq!(kept.title, "Old");
        assert!(wallpapers.get(WallpaperChangeId::Day, true).is_err());
        assert!(!wallpapers.held.lock().answered, "this launch still owes a new photo");
    }

    #[test]
    fn photos_already_shown_are_not_picked_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let wallpapers =
            Wallpapers::new(dir.path().to_path_buf(), Arc::new(Commons::unreachable()));
        let mut store = Store {
            pool: vec![some_photo("One"), some_photo("Two")],
            seen: vec![some_photo("One").page],
            current: None,
        };
        for _ in 0..20 {
            let picked = wallpapers.pick(&mut store, &mut Rng::seeded()).expect("no request");
            assert_eq!(picked.expect("a photo").title, "Two");
        }
    }
}
