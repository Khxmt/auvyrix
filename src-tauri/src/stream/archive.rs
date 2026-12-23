//! The Internet Archive: live recordings, netlabels, and audio whose uploader
//! put a free licence on it.
//!
//! The Archive hosts uploads from anyone, so being there is no evidence that a
//! recording may be there. This searches the part where somebody has said so:
//!
//! - the `etree` collection: concerts by artists who permit taping
//! - the `netlabels` collection
//! - other audio that declares a Creative Commons or public-domain licence
//!
//! Which files of an item may be fetched is marked per file. A stream-only
//! item carries *both* the `stream_only` collection and
//! `access-restricted-item`; its lossless originals are `private` and answer
//! 401, and its MP3s play. A restricted item outside `stream_only` is a loan
//! and is not listed. Checked against live items, 2026-12-22.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::convert::{self, is_lossless, Convert};
use super::http::{
    bounded, date, flag, is_free_license, label, rows, seconds, text, texts, Memory, Web,
    MAX_LABEL_CHARS,
};
use super::{
    varied, PreferId, RecordingDetails, Refusal, RemoteAsset, SaveFormat, ShelfId, Source,
    SourceId, StreamAlbum, StreamItem, StreamKey, StreamPage, StreamTrack, TrackLabels,
};
use crate::library::artwork;
use crate::library::lyrics::percent_encode;
use crate::library::tags::{SavedTags, MAX_ART_BYTES};

/// The source's name inside a stream key.
const SOURCE: &str = SourceId::Archive.name();

const BASE_URL: &str = "https://archive.org";

/// Largest answer read. An item with thousands of files describes itself in a
/// few megabytes.
const MAX_ANSWER_BYTES: u64 = 16 * 1024 * 1024;

const PAGE_ROWS: usize = 50;
const MAX_QUERY_WORDS: usize = 12;

/// Pages past this are refused by the search itself.
const MAX_PAGE: u32 = 200;

/// Most tracks taken from one item.
const MAX_TRACKS: usize = 2000;

/// How long an answer is good for. Nobody notices a concert appearing in a
/// search five minutes late, and an item hardly ever changes.
const SEARCH_LIFE: Duration = Duration::from_secs(5 * 60);
const ITEM_LIFE: Duration = Duration::from_secs(24 * 60 * 60);

/// The home page's lists change by the day at most.
const SHELF_LIFE: Duration = Duration::from_secs(60 * 60);

/// The oldest concerts there are.
const FIRST_YEAR: u32 = 1960;

const MAX_DETAIL_CHARS: usize = 2000;
const MAX_ROW_SOURCE_CHARS: usize = 160;

/// What somebody asked to save tracks as. Neither means the best there is.
#[derive(Debug, Clone, Copy, Default)]
pub struct SaveAs<'a> {
    /// The source's own files of this extension.
    pub format: Option<&'a str>,
    /// Its lossless files, converted. Goes before `format`.
    pub convert: Option<Convert>,
}

/// A track somebody asked to save.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub key: String,
    /// Never set for a file that is lossy already.
    pub convert: Option<Convert>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub size_bytes: u64,
}

/// What it takes to save one track.
#[derive(Debug, Clone, PartialEq)]
pub struct SavePlan {
    pub asset: RemoteAsset,
    /// As the item declares it, 0 when it does not.
    pub size_bytes: u64,
    /// Lower-case hex, when the item gives one.
    pub sha1: Option<String>,
    pub tags: SavedTags,
    pub album_key: String,
}

#[derive(Debug, Clone, PartialEq)]
struct AudioFile {
    name: String,
    extension: String,
    size: u64,
    bitrate_kbps: u32,
    sha1: Option<String>,
    /// Lower is preferred under each setting.
    rank_original: u8,
    rank_smaller: u8,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Track {
    title: String,
    artist: String,
    album: String,
    duration: f64,
    /// As the file's own tag has it.
    number: Option<u32>,
    files: Vec<AudioFile>,
}

/// An item, understood.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    id: String,
    title: String,
    artist: String,
    date: String,
    license_url: Option<String>,
    stream_only: bool,
    recording: RecordingDetails,
    tracks: Vec<Track>,
    cover: Option<String>,
    artist_key: Option<String>,
}

pub struct Archive {
    base: String,
    web: Web,
    pages: Memory<(String, u32), StreamPage>,
    items: Memory<String, Arc<Item>>,
    shelves: Memory<(ShelfId, String), Vec<StreamItem>>,
}

impl Default for Archive {
    fn default() -> Self {
        Self::at(BASE_URL, true)
    }
}

impl Archive {
    /// An archive at another address, for tests to put a local server behind.
    pub(super) fn at(base: &str, https_only: bool) -> Self {
        Self {
            base: base.to_string(),
            web: Web::new("the Internet Archive", https_only),
            pages: Memory::new(SEARCH_LIFE, 64),
            items: Memory::new(ITEM_LIFE, 64),
            shelves: Memory::new(SHELF_LIFE, 16),
        }
    }

    /// One page of a search, most `sort` first.
    fn ask(&self, query: &str, sort: &str, page: u32) -> Result<StreamPage, Refusal> {
        let mut url = format!("{}/advancedsearch.php?q={}", self.base, percent_encode(query));
        for field in ["identifier", "title", "creator", "date", "source", "collection"] {
            url.push_str(&format!("&fl%5B%5D={field}"));
        }
        url.push_str(&format!("&sort%5B%5D={sort}%20desc&rows={PAGE_ROWS}&page={page}"));
        url.push_str("&output=json");
        Ok(parse_search(&self.web.read(&self.web.get(&url, MAX_ANSWER_BYTES)?)?, page)?)
    }

    fn asset(&self, item: &Item, track: &Track, file: &AudioFile) -> RemoteAsset {
        RemoteAsset {
            url: format!("{}/{}", self.base, download_path(&item.id, &file.name)),
            extension: file.extension.clone(),
            labels: item.labels(track),
            duration: track.duration,
            bitrate_kbps: file.bitrate_kbps,
            keep: true,
        }
    }

    /// The files that saving an album comes to: `only` these tracks of it, or
    /// all, and in the form asked for where a track can have it. Refuses an item
    /// that may be played and not kept.
    pub fn to_save(
        &self,
        album: &str,
        as_: SaveAs,
        only: Option<&[String]>,
    ) -> Result<Vec<Wanted>, Refusal> {
        let item = self.item(item_id(album).ok_or("not an album from this source")?)?;
        item.may_be_saved()?;
        let only: Option<Vec<StreamKey>> =
            only.map(|keys| keys.iter().filter_map(|key| StreamKey::parse(key)).collect());
        let chosen = |track: &&Track| {
            only.as_ref().is_none_or(|keys| {
                keys.iter().any(|key| {
                    key.source == SourceId::Archive
                        && key.item == item.id
                        && track.files.iter().any(|file| file.name == key.file)
                })
            })
        };
        let album = item.album_title();
        let wanted = item.tracks.iter().filter(chosen).filter_map(|track| {
            let lossless = as_.convert.and_then(|_| track.to_convert());
            let format = as_.format.filter(|_| as_.convert.is_none());
            let file = lossless.or_else(|| track.to_save(format))?;
            let labels = item.labels(track);
            Some(Wanted {
                key: item.key_of(file),
                convert: as_.convert.filter(|_| lossless.is_some()),
                title: labels.title,
                artist: labels.artist,
                album: album.clone(),
                size_bytes: file.size,
            })
        });
        Ok(wanted.collect())
    }

    /// Everything about saving one track, checked again now: a download can be
    /// weeks old by the time it is resumed.
    pub fn plan(&self, key: &StreamKey) -> Result<SavePlan, Refusal> {
        let item = self.item(&key.item)?;
        item.may_be_saved()?;
        let (at, file) = item.find(&key.file)?;
        let track = &item.tracks[at];
        let labels = item.labels(track);
        Ok(SavePlan {
            asset: self.asset(&item, track, file),
            size_bytes: file.size,
            sha1: file.sha1.clone(),
            tags: SavedTags {
                title: labels.title,
                artist: labels.artist,
                album: item.album_title(),
                album_artist: item.artist.clone(),
                year: item.date.get(..4).and_then(|year| year.parse().ok()),
                track_no: item.number_of(at),
                track_total: item.tracks.len() as u32,
                comment: item.provenance(),
            },
            album_key: format!("{SOURCE}/{}", item.id),
        })
    }

    /// The picture for the saved files of an album: the uploader's cover, or
    /// what Discover shows when there is none.
    pub fn cover_to_save(&self, album: &str) -> Result<Option<Vec<u8>>, Refusal> {
        if let Some(cover) = self.cover(album)? {
            return Ok(Some(cover));
        }
        if let Some(picture) = self.picture(album)? {
            return Ok(Some(picture));
        }
        let item = self.item(item_id(album).ok_or("not an album from this source")?)?;
        item.artist_key.as_deref().map_or(Ok(None), |artist| self.picture(artist))
    }

    /// Ask about an item again the next time it is needed.
    pub fn forget(&self, id: &str) {
        self.items.forget(&id.to_string());
    }

    fn item(&self, id: &str) -> Result<Arc<Item>, Refusal> {
        if let Some(known) = self.items.get(&id.to_string()) {
            return Ok(known);
        }
        let answer = self.web.get(&format!("{}/metadata/{id}", self.base), MAX_ANSWER_BYTES)?;
        let item = Arc::new(parse_item(&self.web.read(&answer)?)?);
        self.items.put(id.to_string(), Arc::clone(&item));
        Ok(item)
    }
}

impl Source for Archive {
    /// Search by title, artist, venue or date. An empty query asks nothing.
    fn search(&self, text: &str, cursor: Option<&str>) -> Result<StreamPage, Refusal> {
        let words = query_words(text);
        if words.is_empty() {
            return Ok(StreamPage::default());
        }
        let page =
            cursor.map_or(Some(1), |c| c.parse().ok()).filter(|p| (1..=MAX_PAGE).contains(p));
        let page = page.ok_or("not a page of this search")?;

        let asked = (words.join(" "), page);
        if let Some(known) = self.pages.get(&asked) {
            return Ok(known);
        }
        let found = self.ask(&search_query(&words), "downloads", page)?;
        self.pages.put(asked, found.clone());
        Ok(found)
    }

    /// One row of the home page. `today` is the listener's own date, as
    /// `2026-12-22`: only their clock knows which day it is where they are.
    fn shelf(&self, shelf: ShelfId, today: &str) -> Result<Vec<StreamItem>, Refusal> {
        let day = if shelf == ShelfId::Today { today } else { "" };
        let asked = (shelf, day.to_string());
        if let Some(known) = self.shelves.get(&asked) {
            return Ok(known);
        }
        let (query, sort) =
            shelf_query(shelf, today).ok_or("not a shelf of this source, or not a date")?;
        let found = varied(self.ask(&query, sort, 1)?.items);
        self.shelves.put(asked, found.clone());
        Ok(found)
    }

    /// The small picture the Archive shows for an item or an artist, or
    /// `None` when it only has one it made up.
    fn picture(&self, key: &str) -> Result<Option<Vec<u8>>, Refusal> {
        let id = item_id(key).ok_or("not from this source")?;
        let url = format!("{}/services/img/{id}", self.base);
        let (bytes, from) = self.web.fetch(&url, MAX_ART_BYTES as u64)?;
        Ok((!from.contains("/images/notfound") && !is_waveform(&bytes)).then_some(bytes))
    }

    /// One item's page: what `key` from a search result opens.
    ///
    /// A track with a file that `is_saved` says is on disk is given that one,
    /// whatever the setting prefers.
    fn album(
        &self,
        key: &str,
        prefer: PreferId,
        is_saved: &dyn Fn(&str) -> bool,
    ) -> Result<StreamAlbum, Refusal> {
        let item = self.item(item_id(key).ok_or("not an album from this source")?)?;
        // Asking Windows starts its media library, for an album nobody may keep.
        let can = if item.stream_only { &[] } else { convert::available() };
        Ok(item.album(prefer, can, is_saved))
    }

    /// The item's cover, as the bytes of a picture nobody has checked yet.
    fn cover(&self, key: &str) -> Result<Option<Vec<u8>>, Refusal> {
        let item = self.item(item_id(key).ok_or("not an album from this source")?)?;
        let Some(name) = &item.cover else { return Ok(None) };
        let url = format!("{}/{}", self.base, download_path(&item.id, name));
        self.web.get(&url, MAX_ART_BYTES as u64).map(Some)
    }

    /// Turn a key into something to fetch, if the item still offers it.
    fn resolve(&self, key: &StreamKey, _prefer: PreferId) -> Result<RemoteAsset, Refusal> {
        let item = self.item(&key.item)?;
        let (at, file) = item.find(&key.file)?;
        Ok(self.asset(&item, &item.tracks[at], file))
    }

    /// The labels for a key whose item is already known. Asks nothing.
    fn known_labels(&self, key: &StreamKey) -> Option<TrackLabels> {
        let item = self.items.get(&key.item)?;
        let track = item
            .tracks
            .iter()
            .find(|track| track.files.iter().any(|file| file.name == key.file))?;
        Some(item.labels(track))
    }
}

impl Track {
    fn to_play(&self, prefer: PreferId) -> Option<&AudioFile> {
        self.files.iter().min_by_key(|file| match prefer {
            PreferId::Original => file.rank_original,
            PreferId::Smaller => file.rank_smaller,
        })
    }

    /// The best file in `format`, or the best there is when it has none.
    fn to_save(&self, format: Option<&str>) -> Option<&AudioFile> {
        let within = |file: &&AudioFile| format.is_none_or(|format| file.extension == format);
        let best = self.files.iter().filter(within).min_by_key(|file| file.rank_original);
        best.or_else(|| self.to_play(PreferId::Original))
    }

    /// The file to convert from. A lossy one would only get worse.
    fn to_convert(&self) -> Option<&AudioFile> {
        let lossless = self.files.iter().filter(|file| is_lossless(&file.extension));
        lossless.min_by_key(|file| file.rank_original)
    }

    /// About how big it will be once converted, or as it is when it cannot be.
    fn converted_size(&self, into: Convert) -> u64 {
        let Some(from) = self.to_convert() else {
            return self.to_save(None).map_or(0, |file| file.size);
        };
        match into.kbps() {
            Some(kbps) => (self.duration * f64::from(kbps) * 125.0) as u64,
            // Much like FLAC, which most of these are.
            None if from.extension == "flac" => from.size,
            None => from.size / 10 * 6,
        }
    }
}

impl Item {
    fn key_of(&self, file: &AudioFile) -> String {
        StreamKey::new(SourceId::Archive, &self.id, &file.name).to_string()
    }

    fn find(&self, name: &str) -> Result<(usize, &AudioFile), Refusal> {
        let mut tracks = self.tracks.iter().enumerate();
        let found = tracks.find_map(|(at, track)| {
            track.files.iter().find(|file| file.name == name).map(|file| (at, file))
        });
        found.ok_or_else(|| "This track is no longer available from its source".into())
    }

    fn may_be_saved(&self) -> Result<(), Refusal> {
        if self.stream_only {
            return Err(super::download::NOT_SAVED.into());
        }
        Ok(())
    }

    /// Every format some track has, best first, and what the album comes to in
    /// each. A track without it is counted as the file it would be saved as.
    /// After those, what its lossless files `can` be converted to.
    fn formats(&self, prefer: PreferId, can: &[Convert]) -> Vec<SaveFormat> {
        if self.stream_only {
            return Vec::new();
        }
        let mut ranked: Vec<(u8, &str)> = self
            .tracks
            .iter()
            .flat_map(|track| &track.files)
            .map(|file| (file.rank_original, file.extension.as_str()))
            .collect();
        ranked.sort_unstable();
        let mut formats: Vec<SaveFormat> = Vec::new();
        for (_, extension) in ranked {
            if formats.iter().any(|format| format.id == extension) {
                continue;
            }
            let files = || self.tracks.iter().map(|track| track.to_save(Some(extension)));
            formats.push(SaveFormat {
                id: extension.to_string(),
                convert: None,
                label: extension.to_uppercase(),
                track_count: files().flatten().filter(|file| file.extension == extension).count(),
                size_bytes: files().flatten().map(|file| file.size).sum(),
                is_played: files().eq(self.tracks.iter().map(|track| track.to_play(prefer))),
            });
        }
        let convertible = self.tracks.iter().filter(|track| track.to_convert().is_some()).count();
        for &into in can.iter().filter(|_| convertible > 0) {
            formats.push(SaveFormat {
                id: into.extension().to_string(),
                convert: Some(into),
                label: into.label().to_string(),
                track_count: convertible,
                size_bytes: self.tracks.iter().map(|track| track.converted_size(into)).sum(),
                is_played: false,
            });
        }
        formats
    }

    /// One album title for every track, so that the library shows one album.
    /// The files' own when those that have one agree, and the item's otherwise.
    fn album_title(&self) -> String {
        let mut own = self.tracks.iter().map(|track| &track.album).filter(|name| !name.is_empty());
        match own.next() {
            Some(first) if own.all(|other| other == first) => first.clone(),
            _ => self.title.clone(),
        }
    }

    /// The number of the track at `at`. The files' own numbers, unless one is
    /// missing or used twice, as on a second disc that starts again at 1: then
    /// all are counted from the top.
    fn number_of(&self, at: usize) -> u32 {
        let mut seen = std::collections::HashSet::new();
        let sound = self.tracks.iter().all(|t| t.number.is_some_and(|n| n > 0 && seen.insert(n)));
        let own = self.tracks.get(at).and_then(|track| track.number);
        own.filter(|_| sound).unwrap_or(at as u32 + 1)
    }

    /// Where a saved file came from and on what terms, for its comment tag. A
    /// Creative Commons licence asks for the credit, and a file that has lost
    /// its source cannot give it.
    fn provenance(&self) -> Vec<String> {
        let mut parts = vec![format!("Source: {BASE_URL}/details/{}", self.id)];
        let mut add = |label: &str, value: &Option<String>| {
            parts.extend(value.as_ref().map(|value| format!("{label}: {value}")));
        };
        add("Licence", &self.license_url);
        add("Recorded from", &self.recording.source);
        add("History", &self.recording.lineage);
        parts
    }

    fn album(
        &self,
        prefer: PreferId,
        can: &[Convert],
        is_saved: &dyn Fn(&str) -> bool,
    ) -> StreamAlbum {
        let tracks = self.tracks.iter().filter_map(|track| {
            let on_disk = track.files.iter().filter(|file| is_saved(&self.key_of(file)));
            let on_disk = on_disk.min_by_key(|file| file.rank_original);
            let file = on_disk.or_else(|| track.to_play(prefer))?;
            Some(StreamTrack {
                key: self.key_of(file),
                title: track.title.clone(),
                artist: self.labels(track).artist,
                duration: track.duration,
                format: file.extension.to_uppercase(),
                size_bytes: file.size,
                saved: on_disk.is_some(),
            })
        });
        StreamAlbum {
            source: SourceId::Archive,
            key: format!("{SOURCE}/{}", self.id),
            title: self.title.clone(),
            artist: self.artist.clone(),
            date: self.date.clone(),
            license_url: self.license_url.clone(),
            page_url: format!("{BASE_URL}/details/{}", self.id),
            stream_only: self.stream_only,
            formats: self.formats(prefer, can),
            recording: Some(self.recording.clone()),
            tracks: tracks.collect(),
        }
    }

    fn labels(&self, track: &Track) -> TrackLabels {
        let or = |own: &String, whole: &String| if own.is_empty() { whole } else { own }.clone();
        TrackLabels {
            title: track.title.clone(),
            artist: or(&track.artist, &self.artist),
            album: or(&track.album, &self.title),
        }
    }
}

/// Whether `id` is an identifier the Archive could have issued. It goes into
/// URLs, so this is what keeps a key from naming anything else there.
pub fn is_identifier(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The identifier in the key of an album or artist, `archive/<id>`.
fn item_id(key: &str) -> Option<&str> {
    key.strip_prefix(SOURCE)?.strip_prefix('/').filter(|id| is_identifier(id))
}

/// The page of an item, for a browser.
pub fn page_url(item: &str) -> String {
    format!("{BASE_URL}/details/{item}")
}

pub fn download_url(item: &str, file: &str) -> String {
    format!("{BASE_URL}/{}", download_path(item, file))
}

fn download_path(item: &str, file: &str) -> String {
    let file: Vec<String> = file.split('/').map(percent_encode).collect();
    format!("download/{item}/{}", file.join("/"))
}

/// The words of a search, stripped of everything that means something to the
/// search language.
fn query_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| {
            let kept = |c: &char| c.is_alphanumeric() || matches!(c, '-' | '\'' | '.' | '&');
            word.chars().filter(kept).take(60).collect::<String>().to_lowercase()
        })
        .filter(|word| word.contains(char::is_alphanumeric))
        .take(MAX_QUERY_WORDS)
        .collect()
}

/// Every word somewhere in what names a recording, within the part of the
/// Archive this source is allowed to show.
fn search_query(words: &[String]) -> String {
    let named: Vec<String> = words
        .iter()
        .map(|w| {
            let fields = ["title", "creator", "subject", "venue", "coverage"];
            format!("({})", fields.map(|field| format!("{field}:\"{w}\"")).join(" OR "))
        })
        .collect();
    format!("{} AND {OFFERED}", named.join(" AND "))
}

/// The part of the Archive this source is allowed to show, and can play.
const OFFERED: &str = "(mediatype:etree OR mediatype:audio) \
     AND (collection:etree OR collection:netlabels \
     OR licenseurl:*creativecommons.org*) \
     AND format:(Flac OR \"24bit Flac\" OR \"VBR MP3\" OR \"Ogg Vorbis\") \
     AND -(access-restricted-item:true AND -collection:stream_only)";

/// The search behind a shelf, and what it is sorted by. `None` for a date
/// that is not one, and for another source's shelf.
fn shelf_query(shelf: ShelfId, today: &str) -> Option<(String, &'static str)> {
    let (query, sort) = match shelf {
        ShelfId::Today => {
            (format!("collection:etree AND date:({})", this_day(today)?), "downloads")
        }
        ShelfId::Trending => ("collection:etree".into(), "week"),
        ShelfId::Netlabels => ("collection:netlabels".into(), "week"),
        ShelfId::Fresh => ("collection:netlabels".into(), "publicdate"),
        ShelfId::Artists => {
            return Some(("mediatype:collection AND collection:etree".into(), "week"))
        }
        ShelfId::Popular | ShelfId::Newest => return None,
    };
    Some((format!("{query} AND {OFFERED}"), sort))
}

/// `2026-12-22` as that day in every year there could be a concert from.
fn this_day(today: &str) -> Option<String> {
    let parts: Vec<u32> = today.split('-').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let [year, month, day] = parts[..] else { return None };
    let leap = |y: u32| (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let longest = match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(FIRST_YEAR..=2200).contains(&year) || !(1..=longest).contains(&day) {
        return None;
    }
    // The search refuses the whole question over one 29 February too many.
    let years = (FIRST_YEAR..=year).filter(|y| (month, day) != (2, 29) || leap(*y));
    Some(years.map(|y| format!("{y}-{month:02}-{day:02}")).collect::<Vec<_>>().join(" OR "))
}

/// The collection a concert is filed under, which is its artist's. The others
/// it is in are the whole of `etree`, and listeners' favourites.
fn artist_key(row: &Value) -> Option<String> {
    let within = texts(row, "collection");
    if !within.iter().any(|name| name == "etree") {
        return None;
    }
    let shared = |name: &String| {
        name == "etree" || name == "stream_only" || name.starts_with("fav-") || !is_identifier(name)
    };
    within.iter().find(|name| !shared(name)).map(|name| format!("{SOURCE}/{name}"))
}

/// Whether a picture is the strip of waveform the Archive draws for audio that
/// came without one. It is four times as wide as it is high, and no cover is.
fn is_waveform(picture: &[u8]) -> bool {
    artwork::dimensions(picture).is_some_and(|(width, height)| width >= height.saturating_mul(3))
}

fn parse_search(answer: &Value, page: u32) -> Result<StreamPage, String> {
    let response = answer.get("response").ok_or("The Internet Archive refused this search")?;
    let total = response.get("numFound").and_then(Value::as_u64).unwrap_or(0);
    let items = rows(response, "docs")
        .iter()
        .take(PAGE_ROWS)
        .filter_map(|row| {
            let id = text(row, "identifier").filter(|id| is_identifier(id))?;
            Some(StreamItem {
                key: format!("{SOURCE}/{id}"),
                title: label(row, "title").unwrap_or(id),
                artist: label(row, "creator").unwrap_or_default(),
                date: date(row, "date"),
                source: bounded(text(row, "source"), MAX_ROW_SOURCE_CHARS).unwrap_or_default(),
                artist_key: artist_key(row),
                saved: false,
            })
        })
        .collect();
    let more = u64::from(page) * (PAGE_ROWS as u64) < total && page < MAX_PAGE;
    Ok(StreamPage { items, total: Some(total), cursor: more.then(|| (page + 1).to_string()) })
}

fn parse_item(answer: &Value) -> Result<Item, String> {
    let gone = "This is no longer at the Internet Archive";
    let about = answer.get("metadata").filter(|_| !flag(answer, "is_dark")).ok_or(gone)?;
    let id = text(about, "identifier").filter(|id| is_identifier(id)).ok_or(gone)?;

    let collections = texts(about, "collection");
    let within = |name: &str| collections.iter().any(|c| c == name);
    let license_url = texts(about, "licenseurl").into_iter().find(|url| is_free_license(url));
    let stream_only = within("stream_only");
    let is_audio = matches!(text(about, "mediatype").as_deref(), Some("etree" | "audio"));
    let offered = is_audio
        && (within("etree") || within("netlabels") || license_url.is_some())
        && (stream_only || !flag(about, "access-restricted-item"));
    if !offered {
        return Err("The Internet Archive does not offer this recording for streaming".into());
    }

    let files = rows(answer, "files");
    let tracks = parse_tracks(files);
    if tracks.is_empty() {
        return Err("This item has no audio that can be played".into());
    }
    let detail = |name| bounded(text(about, name), MAX_DETAIL_CHARS);
    Ok(Item {
        title: label(about, "title").unwrap_or_else(|| id.clone()),
        artist: label(about, "creator").unwrap_or_default(),
        date: date(about, "date"),
        license_url,
        stream_only,
        recording: RecordingDetails {
            source: detail("source"),
            lineage: detail("lineage"),
            taper: detail("taper"),
            transferer: detail("transferer"),
        },
        tracks,
        cover: find_cover(files),
        artist_key: artist_key(about),
        id,
    })
}

/// Group an item's audio files into tracks: an upload and the copies the
/// Archive made of it are one track in several formats.
fn parse_tracks(files: &[Value]) -> Vec<Track> {
    let mut by_name: HashMap<String, Track> = HashMap::new();
    for file in files {
        let Some(name) = text(file, "name") else { continue };
        let Some(audio) = playable(file, &name) else { continue };
        // A copy names the file it was made from. The extension goes, so an
        // item uploaded as both FLAC and MP3 does not list everything twice.
        let made_from = file.get("original").and_then(Value::as_str).unwrap_or(&name);
        let stem = made_from.rsplit_once('.').map_or(made_from, |(stem, _)| stem).to_string();
        let track = by_name.entry(stem).or_default();
        let fill = |slot: &mut String, name: &str| {
            if slot.is_empty() {
                *slot = label(file, name).unwrap_or_default();
            }
        };
        fill(&mut track.title, "title");
        fill(&mut track.artist, "artist");
        fill(&mut track.artist, "creator");
        fill(&mut track.album, "album");
        if track.duration <= 0.0 {
            track.duration = text(file, "length").map_or(0.0, |length| seconds(&length));
        }
        if track.number.is_none() {
            // `3`, `03` or `3/12`.
            let number = text(file, "track");
            track.number = number.and_then(|n| n.split('/').next()?.trim().parse().ok());
        }
        track.files.push(audio);
    }
    let mut tracks: Vec<(String, Track)> = by_name.into_iter().collect();
    tracks.sort_by(|a, b| natural(&a.0, &b.0));
    tracks.truncate(MAX_TRACKS);
    tracks
        .into_iter()
        .map(|(stem, mut track)| {
            if track.title.is_empty() {
                let name = stem.rsplit('/').next().unwrap_or(&stem).to_string();
                track.title = bounded(Some(name), MAX_LABEL_CHARS).unwrap_or_default();
            }
            track
        })
        .collect()
}

/// A file this build can decode and the Archive will hand over.
fn playable(file: &Value, name: &str) -> Option<AudioFile> {
    if flag(file, "private") {
        return None;
    }
    let format = text(file, "format").unwrap_or_default().to_lowercase();
    if format.contains("opus") || format.contains("video") {
        return None;
    }
    let extension = name.rsplit_once('.')?.1.to_lowercase();
    let poor = format.contains("64kb");
    let (rank_original, rank_smaller) = match extension.as_str() {
        "flac" => (0, 5),
        "wav" | "aif" | "aiff" => (1, 6),
        "m4a" => (3, 2),
        "mp3" if poor => (7, 4),
        "mp3" if format.contains("vbr") => (4, 0),
        "mp3" => (2, 1),
        "ogg" => (5, 3),
        _ => return None,
    };
    Some(AudioFile {
        name: name.to_string(),
        extension,
        size: text(file, "size").and_then(|size| size.parse().ok()).unwrap_or(0),
        bitrate_kbps: text(file, "bitrate").and_then(|b| b.parse::<f64>().ok()).unwrap_or(0.0)
            as u32,
        sha1: text(file, "sha1")
            .map(|sha1| sha1.to_lowercase())
            .filter(|sha1| sha1.len() == 40 && sha1.bytes().all(|b| b.is_ascii_hexdigit())),
        rank_original,
        rank_smaller,
    })
}

/// The picture most likely to be the cover, from the uploader's own files. The
/// Archive's waveforms and spectrograms are pictures too, and are not it.
fn find_cover(files: &[Value]) -> Option<String> {
    let rank = |file: &&Value| {
        let name = text(file, "name")?.to_lowercase();
        let picture = [".jpg", ".jpeg", ".png"].iter().any(|ext| name.ends_with(ext));
        let own = text(file, "source").as_deref() == Some("original");
        let size: usize = text(file, "size")?.parse().ok()?;
        if !picture || !own || flag(file, "private") || size > MAX_ART_BYTES {
            return None;
        }
        // The Archive's own stand-in tile, usually a picture of nothing.
        if name.starts_with("__ia_thumb") {
            return None;
        }
        let says = |word: &str| name.contains(word);
        Some(if says("cover") || says("front") || says("folder") { 0 } else { 1 })
    };
    let best = files.iter().filter(|file| rank(file).is_some()).min_by_key(rank)?;
    text(best, "name")
}

/// Order names the way a person would: `track 2` before `track 10`.
fn natural(a: &str, b: &str) -> Ordering {
    fn parts(name: &str) -> impl Iterator<Item = (bool, String)> + '_ {
        let mut rest = name;
        std::iter::from_fn(move || {
            let digits = rest.chars().next()?.is_ascii_digit();
            let end = rest.find(|c: char| c.is_ascii_digit() != digits).unwrap_or(rest.len());
            let (part, tail) = rest.split_at(end);
            rest = tail;
            Some((digits, part.to_lowercase()))
        })
    }
    let (mut left, mut right) = (parts(a), parts(b));
    loop {
        let order = match (left.next(), right.next()) {
            (None, None) => return a.cmp(b),
            (None, _) => Ordering::Less,
            (_, None) => Ordering::Greater,
            (Some((true, x)), Some((true, y))) => {
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                x.len().cmp(&y.len()).then_with(|| x.cmp(y))
            }
            (Some((_, x)), Some((_, y))) => x.cmp(&y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{BadServer, Faults};
    use super::*;

    // Real answers, cut down to a few files each.
    const DETAILS: &[u8] = include_bytes!("fixtures/details.json");
    const STREAM_ONLY: &[u8] = include_bytes!("fixtures/stream_only.json");
    const NO_DETAILS: &[u8] = include_bytes!("fixtures/no_details.json");
    const LONG_SOURCE: &[u8] = include_bytes!("fixtures/long_source.json");
    const LICENSED: &[u8] = include_bytes!("fixtures/licensed.json");
    const SEARCH: &[u8] = include_bytes!("fixtures/search.json");

    fn read(answer: &[u8]) -> Value {
        serde_json::from_slice(answer).expect("JSON")
    }

    fn item(answer: &[u8]) -> Item {
        parse_item(&read(answer)).expect("a playable item")
    }

    /// A real answer with its `metadata` changed.
    fn altered(answer: &[u8], change: impl Fn(&mut Value)) -> Vec<u8> {
        let mut value: Value = serde_json::from_slice(answer).expect("a fixture");
        change(&mut value);
        serde_json::to_vec(&value).expect("writing")
    }

    #[test]
    fn copies_of_one_recording_are_one_track() {
        let album = item(DETAILS).album(PreferId::Original, &[], &|_| false);
        let titles: Vec<&str> = album.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Mississippi Half-Step", "Jack Straw", "U.S. Blues"]);
        let first = &album.tracks[0];
        assert_eq!((first.format.as_str(), first.duration), ("FLAC", 528.58));
        assert_eq!(first.key, "stream:archive/DD2016-04-23.AUD.FLAC/20160423_01_Track01.flac");
        assert_eq!(first.artist, "Dupree's Diamonds");
        assert!(StreamKey::parse(&first.key).is_some());

        let smaller = item(DETAILS).album(PreferId::Smaller, &[], &|_| false);
        assert!(smaller.tracks.iter().all(|t| t.format == "MP3"));
        assert!(smaller.tracks[0].size_bytes < first.size_bytes);
    }

    #[test]
    fn an_album_can_be_saved_in_any_format_it_has() {
        let item = item(DETAILS);
        let formats = item.formats(PreferId::Smaller, &[]);
        let ids: Vec<&str> = formats.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["flac", "mp3", "ogg"]);
        let played: Vec<bool> = formats.iter().map(|f| f.is_played).collect();
        assert_eq!(played, [false, true, false]);
        assert!(formats[0].size_bytes > formats[1].size_bytes);
        assert_eq!(formats[0].track_count, 3);

        // What is saved already is what the page plays, whatever is preferred.
        let flac = item.key_of(item.tracks[1].to_save(Some("flac")).expect("a file"));
        let album = item.album(PreferId::Smaller, &[], &|key| key == flac);
        let shown: Vec<_> = album.tracks.iter().map(|t| (t.format.as_str(), t.saved)).collect();
        assert_eq!(shown, [("MP3", false), ("FLAC", true), ("MP3", false)]);
    }

    #[test]
    fn only_lossless_files_are_converted() {
        // The second song has no FLAC.
        let bytes = altered(DETAILS, |v| {
            let files = v["files"].as_array_mut().expect("files");
            let flacs: Vec<usize> =
                (0..files.len()).filter(|at| files[*at]["format"] == "Flac").collect();
            files.remove(flacs[1]);
        });
        let server = BadServer::serving(bytes.clone());
        let archive = Archive::at(&server.base, false);
        let item = item(&bytes);

        let formats = item.formats(PreferId::Original, &Convert::ALL);
        let made: Vec<_> = formats.iter().filter_map(|f| Some((f.convert?, f))).collect();
        assert_eq!(made.iter().map(|(into, _)| *into).collect::<Vec<_>>(), Convert::ALL);
        assert!(made.iter().all(|(_, f)| f.track_count == 2 && !f.is_played));
        assert!(made[0].1.size_bytes > made[2].1.size_bytes, "lossless is bigger than MP3");
        assert!(made[2].1.size_bytes > made[1].1.size_bytes, "320 kbps is more than 256");

        let save_as = SaveAs { format: Some("ogg"), convert: Some(Convert::Mp3) };
        let album = format!("{SOURCE}/{}", item.id);
        let wanted = archive.to_save(&album, save_as, None).expect("an album");
        let convert: Vec<_> = wanted.iter().map(|w| w.convert).collect();
        assert_eq!(convert, [Some(Convert::Mp3), None, Some(Convert::Mp3)]);
        assert!(wanted[0].key.ends_with(".flac") && wanted[2].key.ends_with(".flac"));
        assert!(!wanted[1].key.ends_with(".flac"));

        // An album with nothing lossless has nothing to convert.
        let bytes = altered(DETAILS, |v| {
            v["files"].as_array_mut().expect("files").retain(|file| file["format"] != "Flac");
        });
        let formats = super::parse_item(&read(&bytes)).expect("an item");
        let formats = formats.formats(PreferId::Original, &Convert::ALL);
        assert!(formats.iter().all(|format| format.convert.is_none()));
    }

    #[test]
    fn numbers_come_from_the_files_unless_they_clash() {
        let with = |numbers: [&str; 3]| {
            let bytes = altered(DETAILS, |v| {
                let mut numbers = numbers.iter();
                for file in v["files"].as_array_mut().expect("files") {
                    if file["format"] == "Flac" {
                        file["track"] = Value::from(*numbers.next().unwrap_or(&""));
                    } else if let Some(file) = file.as_object_mut() {
                        file.remove("track");
                    }
                }
            });
            let item = item(&bytes);
            [0, 1, 2].map(|at| item.number_of(at))
        };
        assert_eq!(with(["2/9", "03", "7"]), [2, 3, 7]);
        assert_eq!(with(["1", "2", "1"]), [1, 2, 3], "a second disc");
        assert_eq!(with(["4", "", "6"]), [1, 2, 3]);
    }

    #[test]
    fn a_recording_that_may_only_be_played_is_not_saved() {
        let server = BadServer::serving(STREAM_ONLY.to_vec());
        let archive = Archive::at(&server.base, false);
        let album = "archive/gd1970-05-02.138227.sbd.miller.flac1648";
        let page = archive.album(album, PreferId::Original, &|_| false).expect("it plays");
        assert!(page.formats.is_empty());
        let refused = archive.to_save(album, SaveAs::default(), None).expect_err("refused");
        assert!(!refused.passing && refused.reason.contains("not saved"), "{refused:?}");
        let key = StreamKey::parse(&page.tracks[0].key).expect("a key");
        archive.plan(&key).expect_err("nor by the key of a track");
    }

    #[test]
    fn recording_details_are_passed_on_and_their_absence_too() {
        let given = item(DETAILS).recording;
        assert_eq!(given.source.as_deref(), Some("Audience"));
        assert_eq!(
            given.lineage.as_deref(),
            Some("AUD > Yamaha Pocketrak PR7 > Soundforge > FLAC")
        );
        assert_eq!(given.taper.as_deref(), Some("Dupree's Diamonds"));
        assert_eq!(given.transferer, None);
        assert_eq!(item(NO_DETAILS).recording, RecordingDetails::default());
        assert!(item(LONG_SOURCE).recording.source.is_some_and(|s| s.len() > 300));
    }

    #[test]
    fn a_stream_only_recording_plays_from_the_files_it_hands_over() {
        let item = item(STREAM_ONLY);
        assert!(item.stream_only);
        // The FLACs are listed and answer 401, whatever the setting says.
        let album = item.album(PreferId::Original, &[], &|_| false);
        assert_eq!(album.tracks.len(), 2);
        assert!(album.tracks.iter().all(|t| t.format == "MP3"), "{:?}", album.tracks);
        assert_eq!(album.tracks[0].duration, 107.0, "01:47, as the MP3 gives it");
    }

    #[test]
    fn what_may_not_be_streamed_is_refused() {
        let loan = altered(STREAM_ONLY, |v| {
            v["metadata"]["collection"] = serde_json::json!(["GratefulDead", "etree"]);
        });
        let unlicensed = altered(LICENSED, |v| v["metadata"]["licenseurl"] = Value::Null);
        let elsewhere = altered(LICENSED, |v| {
            v["metadata"]["licenseurl"] = "https://creativecommons.org.example/by/4.0".into();
        });
        let film = altered(DETAILS, |v| v["metadata"]["mediatype"] = "movies".into());
        let dark = altered(DETAILS, |v| v["is_dark"] = true.into());
        for refused in [loan, unlicensed, elsewhere, film, dark, b"{}".to_vec()] {
            assert!(parse_item(&read(&refused)).is_err());
        }
        assert!(item(LICENSED).license_url.is_some());
    }

    #[test]
    fn a_cover_is_a_picture_the_uploader_chose() {
        assert_eq!(item(LICENSED).cover.as_deref(), Some("cover.jpg"));
        assert_eq!(item(DETAILS).cover, None, "a waveform is not a cover");
    }

    #[test]
    fn a_search_answer_is_read_as_the_archive_writes_it() {
        let page = parse_search(&read(SEARCH), 1).expect("parsing");
        assert_eq!((page.total, page.items.len()), (Some(25909), 3));
        assert_eq!(page.cursor.as_deref(), Some("2"));
        assert_eq!(page.items[0].artist, "", "no creator given");
        assert_eq!(page.items[1].source, "SBD > CDR");
        assert_eq!(page.items[2].key, "archive/PhuncleSam2012-04-25");
        assert_eq!(page.items[2].date, "2012-04-25");
        assert_eq!(parse_search(&read(SEARCH), MAX_PAGE).expect("parsing").cursor, None);
        assert!(parse_search(&read(br#"{"error":"bad query"}"#), 1).is_err());
    }

    #[test]
    fn a_strangers_text_cannot_run_on_or_break_the_line() {
        let loud = altered(DETAILS, |v| {
            v["metadata"]["title"] = "a\n\u{7}b".into();
            v["metadata"]["source"] = "x".repeat(100_000).into();
        });
        let item = item(&loud);
        assert_eq!(item.title, "a b");
        assert_eq!(item.recording.source.map(|s| s.chars().count()), Some(MAX_DETAIL_CHARS + 1));
    }

    #[test]
    fn a_search_cannot_be_talked_out_of_its_limits() {
        let words = query_words("Dead\" OR collection:* AND (1977) ~ -- O'Brien");
        assert_eq!(words, ["dead", "or", "collection", "and", "1977", "o'brien"]);
        let query = search_query(&words);
        assert_eq!(query.matches('"').count() % 2, 0);
        assert!(query.contains("collection:etree OR collection:netlabels"));
        assert!(query_words(" \" () * ").is_empty());
    }

    #[test]
    fn identifiers_lengths_and_order() {
        for bad in ["", "..", ".hidden", "a/b", "a b", "a?b", "a%2f", &"x".repeat(101)] {
            assert!(!is_identifier(bad), "{bad}");
        }
        assert!(is_identifier("gd1970-05-02.138227.sbd.miller.flac1648"));
        assert_eq!(seconds("01:12:01"), 4321.0);
        assert_eq!((seconds("528.58"), seconds("08:48")), (528.58, 528.0));
        assert_eq!((seconds("-3"), seconds("nan"), seconds("long")), (0.0, 0.0, 0.0));
        let mut names = ["d2t1", "d1t10", "d1t2", "d1t02b"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["d1t2", "d1t02b", "d1t10", "d2t1"]);
        assert_eq!(
            download_url("it", "a b/#1.mp3"),
            "https://archive.org/download/it/a%20b/%231.mp3"
        );
        assert_eq!(item_id("archive/../x"), None);
        assert_eq!(item_id("jamendo/a1"), None);
    }

    #[test]
    fn this_day_is_asked_for_in_every_year_that_had_it() {
        let days = this_day("2026-12-22").expect("a date");
        assert!(days.starts_with("1960-12-22 OR ") && days.ends_with(" OR 2026-12-22"));
        let leap = this_day("2028-02-29").expect("a date");
        assert!(leap.contains("2000-02-29") && !leap.contains("2026"));
        for bad in
            ["", "2026-13-01", "2026-04-31", "2026-12", "2026-12-22-1", "9999-01-01", "a-b-c"]
        {
            assert_eq!(this_day(bad), None, "{bad}");
        }
        for shelf in [ShelfId::Today, ShelfId::Trending, ShelfId::Netlabels, ShelfId::Fresh] {
            let (query, _) = shelf_query(shelf, "2026-12-22").expect("a shelf");
            assert!(query.ends_with(OFFERED), "{shelf:?}");
        }
    }

    #[test]
    fn a_concert_names_its_artist() {
        let row = |collections: Value| serde_json::json!({ "collection": collections });
        let key = |collections| artist_key(&row(collections));
        let dead = serde_json::json!(["fav-someone", "GratefulDead", "etree", "stream_only"]);
        assert_eq!(key(dead).as_deref(), Some("archive/GratefulDead"));
        assert_eq!(key("etree".into()), None);
        assert_eq!(key(serde_json::json!(["some-label", "netlabels"])), None);
        assert_eq!(key(serde_json::json!(["../up", "etree"])), None);
    }

    #[test]
    fn a_waveform_is_not_a_picture() {
        let png = |width, height| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(width, height)
                .write_to(&mut out, image::ImageFormat::Png)
                .expect("writing a picture");
            out.into_inner()
        };
        let server = BadServer::serving(png(180, 45));
        let archive = Archive::at(&server.base, false);
        assert_eq!(archive.picture("archive/show"), Ok(None));
        server.replace(png(180, 130), "\"two\"");
        assert!(archive.picture("archive/show").expect("an answer").is_some());
        assert_eq!(server.requests()[0].0, "/services/img/show");
        assert!(archive.picture("archive/../x").is_err());
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn one_busy_machine_does_not_stop_everything() {
        let server = BadServer::serving(SEARCH.to_vec());
        let archive = Archive::at(&server.base, false);
        server.misbehave(Faults { refuse: Some((503, None)), ..Faults::default() });
        assert!(archive.picture("archive/show").is_err());
        server.misbehave(Faults::default());
        assert!(archive.search("dead", None).is_ok());

        server.misbehave(Faults { refuse: Some((503, Some(60))), ..Faults::default() });
        assert!(archive.picture("archive/show").is_err());
        server.misbehave(Faults::default());
        assert!(archive.search("alive", None).is_err(), "asked to wait, and waiting");
    }

    #[test]
    fn a_shelf_is_asked_for_once() {
        let server = BadServer::serving(SEARCH.to_vec());
        let archive = Archive::at(&server.base, false);
        for _ in 0..2 {
            let shelf = archive.shelf(ShelfId::Trending, "2026-12-22").expect("a shelf");
            assert_eq!(shelf.len(), 3);
        }
        assert_eq!(server.requests().len(), 1);
        archive.shelf(ShelfId::Today, "2026-12-22").expect("a shelf");
        archive.shelf(ShelfId::Today, "2026-12-23").expect("another day");
        assert_eq!(server.requests().len(), 3);
    }

    #[test]
    fn looking_twice_asks_once() {
        let server = BadServer::serving(DETAILS.to_vec());
        let archive = Archive::at(&server.base, false);
        let key = "archive/DD2016-04-23.AUD.FLAC";
        let album = archive.album(key, PreferId::Original, &|_| false).expect("the album");
        archive.album(key, PreferId::Smaller, &|_| false).expect("again");
        let track = StreamKey::parse(&album.tracks[1].key).expect("a key");
        let asset = archive.resolve(&track, PreferId::Original).expect("a file");
        assert_eq!(asset.labels.title, "Jack Straw");
        assert!(asset.url.ends_with("/download/DD2016-04-23.AUD.FLAC/20160423_01_Track02.flac"));
        assert_eq!(archive.known_labels(&track).map(|l| l.title), Some("Jack Straw".into()));
        assert_eq!(server.requests().len(), 1);

        let gone = StreamKey { file: "not-there.flac".into(), ..track };
        assert!(archive.resolve(&gone, PreferId::Original).is_err());
        assert!(archive.album("archive/../etc", PreferId::Original, &|_| false).is_err());
    }

    #[test]
    fn a_request_to_slow_down_is_kept_and_an_empty_search_asks_nothing() {
        let server = BadServer::serving(SEARCH.to_vec());
        let archive = Archive::at(&server.base, false);
        assert_eq!(archive.search("  ", None).expect("nothing").items.len(), 0);
        assert!(archive.search("dead", Some("0")).is_err());
        assert!(server.requests().is_empty());

        server.misbehave(Faults { refuse: Some((429, Some(60))), ..Faults::default() });
        assert!(archive.search("dead", None).expect_err("told to wait").reason.contains("60 s"));
        server.misbehave(Faults::default());
        assert!(archive.search("dead", None).is_err(), "still inside the minute");
        assert_eq!(server.requests().len(), 1);
    }
}
