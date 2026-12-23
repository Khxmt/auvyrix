//! The photo in the banner over the Artists and Genres lists.
//!
//! An artist's is the one Wikidata names for them. A name alone is not enough
//! to go by, since half the bands there are share theirs with a river or a
//! film, so the entry must be called exactly what the file's tag says and be
//! one MusicBrainz lists as an artist. A genre has no photo of its own and gets
//! one from a concert of that kind, where Commons keeps a category of them.
//!
//! **Only the featured name is sent, and only while the listener allows it.**
//! `commands::hero_photo` asks the setting, and the library whether it holds
//! that name, before this module is reached.
//!
//! What was found is kept, and so is that nothing was: Wikimedia asks for a
//! pause after a handful of questions, and an artist without a photo today has
//! none tomorrow. That nobody answered is not kept.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::commons::{file, is_page, now, replace, sweep, Commons, Photo, Shape, Shown};
use crate::library::db::GroupKind;
use crate::library::lyrics::{normalise, percent_encode};
use crate::queue::Rng;
use crate::stream::http::rows;
use crate::stream::Refusal;

const WIKIDATA: &str = "https://www.wikidata.org/w/api.php?format=json&formatversion=2";

/// Entries looked through for the artist: the well known come first.
const CANDIDATES: usize = 7;

const MAX_SEARCH_BYTES: u64 = 512 * 1024;
/// Everything known about a few people. A famous one runs to a megabyte.
const MAX_CLAIMS_BYTES: u64 = 12 * 1024 * 1024;

/// A portrait may be any shape; the banner crops to its upper part.
const PORTRAIT: Shape = Shape { width: 1280, at_least: 500, wide: false };
const CONCERT: Shape = Shape { width: 1280, at_least: 1280, wide: true };

/// How long an answer is good for, in seconds.
const LIFE: u64 = 30 * 24 * 60 * 60;

/// Photos kept, at a few hundred kilobytes each.
const MAX_PHOTOS: usize = 200;
/// Answers kept, most of them short.
const MAX_ENTRIES: usize = 2_000;

const LIST_FILE: &str = "heroes.json";

/// Which concerts look like a genre: words of a tag, and the category on
/// Commons for them. The first that fits is taken, so what narrows a genre
/// stands above what it narrows: "Christian Rock" is not just any rock.
const CONCERTS: [(&[&str], &str); 11] = [
    (&["metal", "metalcore", "djent"], "Heavy_metal_concerts"),
    (&["hip hop", "hiphop", "rap", "trap"], "Hip_hop_concerts"),
    (&["jazz", "swing", "bebop"], "Jazz_concerts"),
    (&["blues"], "Blues_concerts"),
    (&["r b", "rnb", "soul", "funk"], "Soul_concerts"),
    (&["christian", "worship", "praise", "gospel", "religious"], "Christian_music_concerts"),
    (&["opm", "pinoy", "pilipino", "filipino", "philippines"], "Concerts_in_the_Philippines"),
    (&["classical", "orchestral", "symphony", "baroque"], "Classical_concerts"),
    (&["folk", "country", "bluegrass"], "Folk_music_concerts"),
    (
        &[
            "rock",
            "jrock",
            "punk",
            "hardcore",
            "screamo",
            "emo",
            "grunge",
            "alternative",
            "alt",
            "indie",
            "britpop",
            "shoegaze",
        ],
        "Rock_concerts",
    ),
    (&["pop", "kpop", "jpop", "synthpop", "top 40"], "Pop_concerts"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Saved {
    /// Artwork-style key of the file beside the list.
    key: String,
    photo: Photo,
}

/// What was answered about one artist or genre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    kind: GroupKind,
    /// Lower case: the library groups names that way too.
    name: String,
    /// Unix seconds.
    at: u64,
    /// `None` when there is none to be had.
    saved: Option<Saved>,
}

/// Oldest first.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    entries: Vec<Entry>,
}

impl Store {
    fn find(&self, kind: GroupKind, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.kind == kind && e.name == name)
    }

    fn put(&mut self, entry: Entry) {
        self.entries.retain(|e| (e.kind, &e.name) != (entry.kind, &entry.name));
        self.entries.push(entry);
        let extra = self.entries.len().saturating_sub(MAX_ENTRIES);
        self.entries.drain(..extra);
        let photos = self.entries.iter().filter(|e| e.saved.is_some()).count();
        let mut extra = photos.saturating_sub(MAX_PHOTOS);
        self.entries.retain(|e| {
            let goes = extra > 0 && e.saved.is_some();
            extra -= usize::from(goes);
            !goes
        });
    }

    fn keys(&self) -> Vec<&str> {
        self.entries.iter().filter_map(|e| Some(e.saved.as_ref()?.key.as_str())).collect()
    }
}

pub struct Heroes {
    dir: PathBuf,
    commons: Arc<Commons>,
    /// Read on first use. Never held across a request, so a photo that is
    /// already here does not wait for one that is not.
    store: Mutex<Option<Store>>,
    /// Held across a request: one question at a time. Holds the picture's name
    /// for an artist whose photo could not be fetched after it was found, so
    /// that asking again does not start over.
    asking: Mutex<HashMap<String, Option<String>>>,
}

impl Heroes {
    /// Sends nothing by existing.
    pub fn new(dir: PathBuf, commons: Arc<Commons>) -> Self {
        Self { dir, commons, store: Mutex::default(), asking: Mutex::default() }
    }

    /// Where the photos are kept: what the webview has to be able to read.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The photo for an artist or a genre, or `None` when there is none.
    pub fn photo(&self, kind: GroupKind, name: &str) -> Result<Option<Shown>, Refusal> {
        let id = name.trim().to_lowercase();
        if let Some(known) = self.known(kind, &id, true) {
            return Ok(known);
        }
        let mut asking = self.asking.lock();
        // Somebody else may have asked for it while this waited.
        if let Some(known) = self.known(kind, &id, true) {
            return Ok(known);
        }
        let found = match kind {
            GroupKind::Artist => self.artist(name, &id, &mut asking),
            GroupKind::Genre => self.genre(name),
        };
        let saved = match found {
            Ok(saved) => saved,
            // An old photo is better than none.
            Err(refusal) => return self.known(kind, &id, false).ok_or(refusal),
        };
        let shown = saved.as_ref().map(|s| s.photo.shown(&self.dir, &s.key));
        self.with_store(|store| {
            store.put(Entry { kind, name: id, at: now(), saved });
            write(&self.dir, store);
            sweep(&self.dir, &store.keys());
        });
        Ok(shown)
    }

    /// The Commons page of the photo in use for an artist or a genre.
    pub fn page(&self, kind: GroupKind, name: &str) -> Option<String> {
        let id = name.trim().to_lowercase();
        self.with_store(|store| Some(store.find(kind, &id)?.saved.as_ref()?.photo.page.clone()))
            .filter(|page| is_page(page))
    }

    /// What is already known: outer `None` when it has to be asked.
    fn known(&self, kind: GroupKind, id: &str, fresh: bool) -> Option<Option<Shown>> {
        self.with_store(|store| {
            let entry = store.find(kind, id)?;
            if fresh && now().saturating_sub(entry.at) >= LIFE {
                return None;
            }
            match &entry.saved {
                None => Some(None),
                Some(saved) => file(&self.dir, &saved.key)
                    .is_file()
                    .then(|| Some(saved.photo.shown(&self.dir, &saved.key))),
            }
        })
    }

    fn with_store<T>(&self, use_it: impl FnOnce(&mut Store) -> T) -> T {
        use_it(self.store.lock().get_or_insert_with(|| read(&self.dir)))
    }

    fn artist(
        &self,
        name: &str,
        id: &str,
        asked: &mut HashMap<String, Option<String>>,
    ) -> Result<Option<Saved>, Refusal> {
        let picture = match asked.get(id) {
            Some(picture) => picture.clone(),
            None => {
                let picture = self.picture_of(name)?;
                asked.insert(id.to_string(), picture.clone());
                picture
            }
        };
        let Some(picture) = picture else { return Ok(None) };
        let Some(photo) = self.commons.named(&picture, PORTRAIT)? else { return Ok(None) };
        let key = self.commons.download(&photo, &self.dir)?;
        Ok(Some(Saved { key, photo }))
    }

    /// The name of the picture file Wikidata has for an artist.
    fn picture_of(&self, name: &str) -> Result<Option<String>, Refusal> {
        let search = self.commons.ask(
            &format!(
                "{WIKIDATA}&action=wbsearchentities&language=en&uselang=en&type=item\
                 &limit={CANDIDATES}&search={}",
                percent_encode(name.trim())
            ),
            MAX_SEARCH_BYTES,
        )?;
        let ids = called(&search, name);
        if ids.is_empty() {
            return Ok(None);
        }
        let answer = self.commons.ask(
            &format!("{WIKIDATA}&action=wbgetentities&props=claims&ids={}", ids.join("%7C")),
            MAX_CLAIMS_BYTES,
        )?;
        Ok(picture_in(&answer, &ids))
    }

    fn genre(&self, name: &str) -> Result<Option<Saved>, Refusal> {
        let Some(category) = concerts_like(name) else { return Ok(None) };
        let mut rng = Rng::seeded();
        let mut photos = self.commons.list(category, CONCERT, &mut rng)?;
        // "Rock" and "Hard Rock" side by side with the same photo look like a
        // mistake, so one that is taken is a last resort.
        let taken: Vec<String> = self.with_store(|store| {
            store
                .entries
                .iter()
                .filter_map(|e| Some(e.saved.as_ref()?.photo.page.clone()))
                .collect()
        });
        if photos.iter().any(|p| !taken.contains(&p.page)) {
            photos.retain(|p| !taken.contains(&p.page));
        }
        if photos.is_empty() {
            return Ok(None);
        }
        let photo = photos.swap_remove(rng.below(photos.len()));
        let key = self.commons.download(&photo, &self.dir)?;
        Ok(Some(Saved { key, photo }))
    }
}

/// The entries of a search that are called exactly `name`, in its order.
fn called(search: &Value, name: &str) -> Vec<String> {
    let wanted = normalise(name);
    if wanted.is_empty() {
        return Vec::new();
    }
    rows(search, "search")
        .iter()
        .filter(|found| {
            let text = found.get("match").and_then(|m| m.get("text")).and_then(Value::as_str);
            text.is_some_and(|text| normalise(text) == wanted)
        })
        .filter_map(|found| found.get("id")?.as_str())
        // It goes into the next address.
        .filter(|id| id.starts_with('Q') && id[1..].bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

/// The picture of the first of `ids` that MusicBrainz knows as an artist. If
/// that one has none there is none: the next is somebody else.
fn picture_in(answer: &Value, ids: &[String]) -> Option<String> {
    let claims = |id: &String| answer.get("entities")?.get(id)?.get("claims");
    let artist = ids.iter().filter_map(claims).find(|c| !rows(c, "P434").is_empty())?;
    let rank = |claim: &&Value| match claim.get("rank").and_then(Value::as_str) {
        Some("preferred") => 0,
        Some("deprecated") => 2,
        _ => 1,
    };
    let picture = rows(artist, "P18").iter().filter(|c| rank(c) < 2).min_by_key(rank)?;
    Some(picture.get("mainsnak")?.get("datavalue")?.get("value")?.as_str()?.to_string())
}

/// The category of concerts for a genre tag. A tag is whatever somebody typed,
/// often several genres in one.
fn concerts_like(tag: &str) -> Option<&'static str> {
    let tag = format!(" {} ", normalise(tag));
    let fits = |words: &&[&str]| words.iter().any(|word| tag.contains(&format!(" {word} ")));
    CONCERTS.iter().find(|(words, _)| fits(words)).map(|(_, category)| *category)
}

fn read(dir: &Path) -> Store {
    let text = std::fs::read(dir.join(LIST_FILE)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn write(dir: &Path, store: &Store) {
    let saved = serde_json::to_vec(store).map_err(std::io::Error::from).and_then(|text| {
        std::fs::create_dir_all(dir)?;
        replace(&dir.join(LIST_FILE), &text)
    });
    if let Err(e) = saved {
        tracing::debug!(error = %e, "could not remember the banner photos");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commons::tests::some_photo;
    use serde_json::json;

    fn offline(dir: &Path) -> Heroes {
        Heroes::new(dir.to_path_buf(), Arc::new(Commons::unreachable()))
    }

    fn saved(dir: &Path, key: &str, title: &str) -> Saved {
        std::fs::write(file(dir, key), b"x").expect("a photo");
        Saved { key: key.into(), photo: some_photo(title) }
    }

    fn entry(name: &str, at: u64, saved: Option<Saved>) -> Entry {
        Entry { kind: GroupKind::Artist, name: name.into(), at, saved }
    }

    #[test]
    fn only_an_entry_of_exactly_that_name_is_the_artist() {
        let hit = |id: &str, text: &str| json!({ "id": id, "match": { "text": text } });
        let search = json!({ "search": [
            hit("Q1", "Nirvana (film)"),
            hit("Q2", "nirvana"),
            hit("Q3", "Nirvana"),
            hit("Q4&action=x", "Nirvana"),
            { "id": "Q5" }
        ] });
        assert_eq!(called(&search, " Nirvana "), ["Q2", "Q3"]);
        assert!(called(&search, "Nirvan").is_empty());
        // Nothing to go by must not match an entry with nothing to go by.
        assert!(called(&json!({ "search": [hit("Q1", "???")] }), "!!!").is_empty());
    }

    #[test]
    fn the_picture_is_the_first_musicians_and_nobody_elses() {
        let picture = |name: &str, rank: &str| json!({ "rank": rank, "mainsnak": { "datavalue": { "value": name } } });
        let ids = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
        let answer = json!({ "entities": {
            "Q1": { "claims": { "P18": [picture("River.jpg", "normal")] } },
            "Q2": { "claims": { "P434": [{}], "P18": [
                picture("Wrong.jpg", "deprecated"),
                picture("Old.jpg", "normal"),
                picture("Best.jpg", "preferred")
            ] } },
            "Q3": { "claims": { "P434": [{}] } },
            // An entry with no claims has a list there, not an object.
            "Q4": { "claims": [] }
        } });
        assert_eq!(picture_in(&answer, &ids(&["Q1", "Q4", "Q2"])).as_deref(), Some("Best.jpg"));
        assert_eq!(picture_in(&answer, &ids(&["Q3", "Q2"])), None, "Q2 is somebody else");
        assert_eq!(picture_in(&answer, &ids(&["Q1", "Q9"])), None);
    }

    #[test]
    fn a_tag_finds_the_concerts_that_look_like_it() {
        for (tag, category) in [
            ("Pop", Some("Pop_concerts")),
            ("Pop, Rock", Some("Rock_concerts")),
            ("Rock / Alternativo", Some("Rock_concerts")),
            ("Alt. Rock", Some("Rock_concerts")),
            ("JRock", Some("Rock_concerts")),
            ("Hard Rock / Heavy Metal", Some("Heavy_metal_concerts")),
            ("Progressive Metal/Djent/Instrumental", Some("Heavy_metal_concerts")),
            ("Hip-Hop/Rap", Some("Hip_hop_concerts")),
            ("Acid Jazz", Some("Jazz_concerts")),
            ("R&B", Some("Soul_concerts")),
            ("Contemporary Christian", Some("Christian_music_concerts")),
            ("Praise & Worship", Some("Christian_music_concerts")),
            ("Opm", Some("Concerts_in_the_Philippines")),
            ("OPM Alternative Rock", Some("Concerts_in_the_Philippines")),
            ("Original Pilipino Music", Some("Concerts_in_the_Philippines")),
            // A word inside another is not that word.
            ("Trapeze", None),
            ("Acoustic", None),
            ("Films/Games", None),
            ("Love Song", None),
            ("", None),
        ] {
            assert_eq!(concerts_like(tag), category, "{tag}");
        }
    }

    #[test]
    fn a_known_answer_needs_no_connection_whatever_it_was() {
        let dir = tempfile::tempdir().expect("temp dir");
        let photo = saved(dir.path(), "00000000000000aa", "Stage");
        let entries =
            vec![entry("paramore", now(), Some(photo)), entry("sponge cola", now(), None)];
        write(dir.path(), &Store { entries });
        let heroes = offline(dir.path());
        let shown = heroes.photo(GroupKind::Artist, "Paramore").expect("known").expect("a photo");
        assert_eq!((shown.title.as_str(), shown.author.as_str()), ("Stage", "Ana & Ben"));
        assert!(Path::new(&shown.path).starts_with(dir.path()));
        assert_eq!(heroes.photo(GroupKind::Artist, "Sponge Cola"), Ok(None));
        assert!(heroes.page(GroupKind::Artist, "PARAMORE").is_some());
        assert_eq!(heroes.page(GroupKind::Genre, "Paramore"), None);
    }

    #[test]
    fn that_nobody_answered_is_not_remembered() {
        let dir = tempfile::tempdir().expect("temp dir");
        let heroes = offline(dir.path());
        for _ in 0..2 {
            let refusal = heroes.photo(GroupKind::Artist, "Paramore").expect_err("no connection");
            assert!(refusal.passing);
        }
        assert!(!dir.path().join(LIST_FILE).exists());
    }

    #[test]
    fn a_genre_no_concert_looks_like_is_settled_without_asking() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(offline(dir.path()).photo(GroupKind::Genre, "Love Song"), Ok(None));
    }

    #[test]
    fn an_old_photo_outlives_a_failed_refresh() {
        let dir = tempfile::tempdir().expect("temp dir");
        let photo = saved(dir.path(), "00000000000000aa", "Stage");
        write(dir.path(), &Store { entries: vec![entry("paramore", 0, Some(photo))] });
        let shown = offline(dir.path()).photo(GroupKind::Artist, "Paramore").expect("the old one");
        assert_eq!(shown.expect("a photo").title, "Stage");
        // Its file gone, there is nothing to fall back on.
        std::fs::remove_file(file(dir.path(), "00000000000000aa")).expect("removing");
        assert!(offline(dir.path()).photo(GroupKind::Artist, "Paramore").is_err());
    }

    #[test]
    fn the_oldest_photos_make_room_and_short_answers_do_not_cost_one() {
        let photo = |i: usize| Saved { key: format!("{i:016x}"), photo: some_photo("Stage") };
        let mut store = Store::default();
        for i in 0..MAX_PHOTOS {
            store.put(entry(&format!("a{i}"), 1, Some(photo(i))));
        }
        store.put(entry("nobody", 1, None));
        assert_eq!(store.keys().len(), MAX_PHOTOS);
        store.put(entry("one more", 1, Some(photo(MAX_PHOTOS))));
        assert_eq!(store.keys().len(), MAX_PHOTOS);
        assert!(store.find(GroupKind::Artist, "a0").is_none());
        assert!(store.find(GroupKind::Artist, "nobody").is_some());
        // The same artist again replaces the answer rather than adding one.
        store.put(entry("a5", 2, None));
        assert_eq!(store.entries.iter().filter(|e| e.name == "a5").count(), 1);
    }
}
