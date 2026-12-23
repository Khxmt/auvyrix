//! Jamendo: music its artists publish under Creative Commons licences.
//!
//! The API wants a client ID with every request, and its terms forbid giving one
//! away, which an ID inside an open-source program would do. So each listener
//! brings their own, and without one nothing here sends anything. The terms also
//! rule out offline access. What is played is therefore not kept, and there is no
//! way to save it. See `docs/jamendo.md`.
//!
//! **The ID must not get out.** It is in the address of every request, and in the
//! *answers* too, which give the address of the next page. Addresses of audio
//! name the application that asked for them. So no address and no answer is ever
//! logged, stored or handed on, and errors are put into our own words.
//!
//! Jamendo answers 200 to a request it refuses. Whether it worked is in the body.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;

use super::http::{bounded, date, is_free_license, label, rows, seconds, text, Memory, Web};
use super::{
    varied, PreferId, Refusal, RemoteAsset, ShelfId, Source, SourceId, StreamAlbum, StreamItem,
    StreamKey, StreamPage, StreamTrack, TrackLabels,
};
use crate::library::lyrics::percent_encode;
use crate::library::tags::MAX_ART_BYTES;

const SOURCE: &str = SourceId::Jamendo.name();
const API_URL: &str = "https://api.jamendo.com/v3.0";
const SITE_URL: &str = "https://www.jamendo.com";

/// Largest answer read. A page of results is 200 KB, most of it waveforms.
const MAX_ANSWER_BYTES: u64 = 8 * 1024 * 1024;

const PAGE_ROWS: usize = 50;
const MAX_PAGE: u32 = 100;
const MAX_TRACKS: usize = 500;
const MAX_QUERY_CHARS: usize = 200;
const MAX_ID_CHARS: usize = 64;

/// Jamendo's numbers have seven digits so far.
const MAX_DIGITS: usize = 12;

/// Edges of the pictures asked for, in pixels: for a tile, and for a cover.
const TILE_EDGE: u32 = 300;
const COVER_EDGE: u32 = 600;

/// How long an answer is good for. An album is not remembered for a day, as the
/// Archive's are: the terms ask that a change at Jamendo shows up soon.
const SEARCH_LIFE: Duration = Duration::from_secs(5 * 60);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// The first pause after being told that there were too many requests. Jamendo
/// does not say how long to wait, so each one after it is twice as long.
const FIRST_WAIT: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = HOUR;

const NO_ID: &str =
    "Jamendo needs a client ID of your own. Enter one under Settings, Streaming, Jamendo";
const NOT_AN_ID: &str = "A client ID is letters and digits, at most 64 of them";

/// What Jamendo has against the listener's ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Problem {
    NotAccepted,
    Suspended,
}

impl Problem {
    fn reason(self) -> &'static str {
        match self {
            Self::NotAccepted => {
                "Jamendo does not accept this client ID. Check it under Settings, Streaming, \
                 Jamendo"
            }
            Self::Suspended => {
                "Jamendo has suspended this client ID. Nothing more is sent until it is changed \
                 under Settings, Streaming, Jamendo"
            }
        }
    }
}

/// How a request can fail.
enum Failed {
    Id(Problem),
    Other(Refusal),
}

impl From<Refusal> for Failed {
    fn from(refusal: Refusal) -> Self {
        Self::Other(refusal)
    }
}

impl From<Failed> for Refusal {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Id(problem) => problem.reason().into(),
            Failed::Other(refusal) => refusal,
        }
    }
}

/// What the settings page is told. The ID itself is never in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JamendoStatus {
    pub has_id: bool,
    /// What was wrong last, or how long Jamendo is being left alone.
    pub problem: Option<String>,
}

/// The listener's ID. Deliberately not `Debug`.
#[derive(Default)]
struct Own {
    id: Option<String>,
    problem: Option<Problem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Format {
    Flac,
    /// Variable bit rate, good quality. There is also `mp31`, at 96 kbps, which
    /// is what comes when nothing is asked for.
    Mp3,
}

impl Format {
    fn of(prefer: PreferId) -> Self {
        match prefer {
            PreferId::Original => Self::Flac,
            PreferId::Smaller => Self::Mp3,
        }
    }

    /// As the API calls it.
    fn name(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Mp3 => "mp32",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Track {
    number: String,
    title: String,
    duration: f64,
    license_url: String,
    /// Names the listener's application. For fetching, and nothing else.
    audio: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Album {
    /// `a104336`.
    item: String,
    title: String,
    artist: String,
    date: String,
    picture: Option<String>,
    tracks: Vec<Track>,
}

pub struct Jamendo {
    base: String,
    /// Off only for a test with a server of its own.
    https_only: bool,
    first_wait: Duration,
    web: Web,
    own: Mutex<Own>,
    /// How long to stay away the next time there were too many requests.
    next_wait: Mutex<Duration>,
    pages: Memory<(String, u32), StreamPage>,
    albums: Memory<(String, Format), Arc<Album>>,
    shelves: Memory<ShelfId, Vec<StreamItem>>,
    /// Where the pictures of albums seen lately are. Not written to disk.
    pictures: Memory<String, String>,
}

impl Jamendo {
    /// `id` is the one the listener entered earlier, if there is one.
    pub fn new(id: Option<String>) -> Self {
        Self::at(API_URL, true, FIRST_WAIT, id)
    }

    /// Jamendo at another address, for tests to put a local server behind.
    pub(super) fn at(
        base: &str,
        https_only: bool,
        first_wait: Duration,
        id: Option<String>,
    ) -> Self {
        Self {
            base: base.to_string(),
            https_only,
            first_wait,
            web: Web::new("Jamendo", https_only),
            own: Mutex::new(Own { id: id.filter(|id| is_id(id)), problem: None }),
            next_wait: Mutex::new(first_wait),
            pages: Memory::new(SEARCH_LIFE, 64),
            albums: Memory::new(HOUR, 64),
            shelves: Memory::new(HOUR, 4),
            pictures: Memory::new(HOUR * 24, 1000),
        }
    }

    pub fn status(&self) -> JamendoStatus {
        let own = self.own.lock();
        let problem = own.problem.map(|problem| problem.reason().to_string());
        let resting = || self.web.resting().map(|refusal| refusal.reason);
        let has_id = own.id.is_some();
        JamendoStatus { has_id, problem: problem.or_else(|| resting().filter(|_| has_id)) }
    }

    /// Use another ID from now on, or none. It is tried with one small request
    /// and then given to `store`, and only counts once both have worked.
    pub fn set_id(
        &self,
        id: Option<&str>,
        store: impl FnOnce(Option<&str>) -> Result<(), String>,
    ) -> Result<(), String> {
        let id = id.map(str::trim);
        if let Some(id) = id {
            if !is_id(id) {
                return Err(NOT_AN_ID.into());
            }
            self.ask(id, "albums", "limit=1").map_err(Refusal::from)?;
        }
        store(id)?;
        *self.own.lock() = Own { id: id.map(str::to_string), problem: None };
        // The addresses in them name the application of the ID before.
        self.albums.clear();
        self.pages.clear();
        self.shelves.clear();
        Ok(())
    }

    /// One request with the listener's ID.
    fn call(&self, method: &str, query: &str) -> Result<Value, Refusal> {
        let id = {
            let own = self.own.lock();
            if own.problem == Some(Problem::Suspended) {
                return Err(Problem::Suspended.reason().into());
            }
            own.id.clone().ok_or(NO_ID)?
        };
        let answer = self.ask(&id, method, query);
        let mut own = self.own.lock();
        if own.id.as_deref() != Some(id.as_str()) {
            // An answer to the ID before, with that one's addresses in it.
            return Err(Refusal::passing("The Jamendo client ID was changed. Try again"));
        }
        own.problem = match &answer {
            Ok(_) => None,
            Err(Failed::Id(problem)) => Some(*problem),
            Err(Failed::Other(_)) => own.problem,
        };
        Ok(answer?)
    }

    /// One request with any ID, and what Jamendo itself says about it.
    fn ask(&self, id: &str, method: &str, query: &str) -> Result<Value, Failed> {
        let url = format!("{}/{method}/?client_id={id}&format=json&{query}", self.base);
        let answer = self.web.get(&url, MAX_ANSWER_BYTES)?;
        let answer = self.web.read(&answer).map_err(Refusal::from)?;
        let code = answer.get("headers").and_then(|headers| text(headers, "code"));
        match code.as_deref() {
            Some("0") => {
                *self.next_wait.lock() = self.first_wait;
                Ok(answer)
            }
            Some("5") => Err(Failed::Id(Problem::NotAccepted)),
            Some("11") => Err(Failed::Id(Problem::Suspended)),
            Some("6") => {
                let mut next = self.next_wait.lock();
                let wait = *next;
                *next = (wait * 2).min(LONGEST_WAIT);
                Err(self.web.rest(wait).into())
            }
            code => {
                // Of a length that cannot be anything but a number.
                let code: String = code.unwrap_or("none").chars().take(4).collect();
                tracing::warn!(code, method, "jamendo refused a request");
                Err(Refusal::passing("Jamendo could not answer").into())
            }
        }
    }

    /// Whether an address in an answer is Jamendo's own, and so one to follow.
    fn is_own(&self, url: &str) -> bool {
        is_jamendo(url) || (!self.https_only && url.starts_with(&self.base))
    }

    fn remember_picture(&self, item: &str, row: &Value) {
        if let Some(url) = text(row, "image").filter(|url| self.is_own(url)) {
            self.pictures.put(item.to_string(), url);
        }
    }

    /// One album, from memory or from Jamendo.
    fn fetch_album(&self, item: &str, format: Format) -> Result<Arc<Album>, Refusal> {
        let number = album_number(item).ok_or("not an album from this source")?;
        let asked = (item.to_string(), format);
        if let Some(known) = self.albums.get(&asked) {
            return Ok(known);
        }
        let format = format.name();
        let query = format!("id={number}&audioformat={format}&imagesize={COVER_EDGE}");
        let answer = self.call("albums/tracks", &query)?;
        let row = rows(&answer, "results").first().ok_or_else(|| self.web.gone())?;
        let album = Arc::new(self.parse_album(item, row)?);
        self.albums.put(asked, Arc::clone(&album));
        Ok(album)
    }

    /// The album in either format, if it is already known.
    fn known_album(&self, item: &str) -> Option<Arc<Album>> {
        let known = |format| self.albums.get(&(item.to_string(), format));
        known(Format::Flac).or_else(|| known(Format::Mp3))
    }

    fn parse_album(&self, item: &str, row: &Value) -> Result<Album, Refusal> {
        let mut tracks: Vec<(u32, Track)> = rows(row, "tracks")
            .iter()
            .filter_map(|track| {
                let audio = text(track, "audio").filter(|url| self.is_own(url))?;
                let license_url =
                    text(track, "license_ccurl").filter(|url| is_free_license(url))?;
                let position = text(track, "position").and_then(|n| n.parse().ok());
                let track = Track {
                    number: text(track, "id").filter(|id| is_number(id))?,
                    title: label(track, "name").unwrap_or_else(|| "Untitled".into()),
                    duration: text(track, "duration").map_or(0.0, |length| seconds(&length)),
                    license_url,
                    audio,
                };
                Some((position.unwrap_or(u32::MAX), track))
            })
            .take(MAX_TRACKS)
            .collect();
        if tracks.is_empty() {
            return Err("Jamendo has nothing here that can be played".into());
        }
        tracks.sort_by_key(|(position, _)| *position);
        Ok(Album {
            item: item.to_string(),
            title: label(row, "name").unwrap_or_else(|| "Untitled".into()),
            artist: label(row, "artist_name").unwrap_or_default(),
            date: date(row, "releasedate"),
            picture: text(row, "image").filter(|url| self.is_own(url)),
            tracks: tracks.into_iter().map(|(_, track)| track).collect(),
        })
    }

    /// The bytes of a picture, or `None` when it is not there.
    fn fetch_picture(&self, url: Option<&str>) -> Result<Option<Vec<u8>>, Refusal> {
        let Some(url) = url else { return Ok(None) };
        match self.web.get(url, MAX_ART_BYTES as u64) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(refusal) if refusal.passing => Err(refusal),
            Err(_) => Ok(None),
        }
    }
}

impl Source for Jamendo {
    fn search(&self, search: &str, cursor: Option<&str>) -> Result<StreamPage, Refusal> {
        let words = search.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let words: String = words.chars().take(MAX_QUERY_CHARS).collect();
        if !words.contains(char::is_alphanumeric) {
            return Ok(StreamPage::default());
        }
        let page = cursor.map_or(Some(1), |c| c.parse().ok());
        let page =
            page.filter(|p| (1..=MAX_PAGE).contains(p)).ok_or("not a page of this search")?;
        let asked = (words, page);
        if let Some(known) = self.pages.get(&asked) {
            return Ok(known);
        }

        // No `order`: any but the default throws the relevance away. One track
        // for each album is what makes this a list of albums.
        let query = format!(
            "search={}&groupby=album_id&type=single%20albumtrack&imagesize={TILE_EDGE}\
             &limit={PAGE_ROWS}&offset={}",
            percent_encode(&asked.0),
            (page as usize - 1) * PAGE_ROWS
        );
        let answer = self.call("tracks", &query)?;
        let found = rows(&answer, "results");
        let mut items: Vec<StreamItem> = Vec::new();
        for row in found.iter().take(PAGE_ROWS) {
            let Some(item) = track_row(row) else { continue };
            // A list with one key twice cannot be drawn.
            if items.iter().all(|other| other.key != item.key) {
                self.remember_picture(item.key.trim_start_matches("jamendo/"), row);
                items.push(item);
            }
        }
        let more = found.len() >= PAGE_ROWS && page < MAX_PAGE;
        // How many there are in all is a slower question, by Jamendo's own word.
        let page = StreamPage { items, total: None, cursor: more.then(|| (page + 1).to_string()) };
        self.pages.put(asked, page.clone());
        Ok(page)
    }

    fn shelf(&self, shelf: ShelfId, _today: &str) -> Result<Vec<StreamItem>, Refusal> {
        let order = match shelf {
            ShelfId::Popular => "popularity_week",
            ShelfId::Newest => "releasedate_desc",
            _ => return Err("not a shelf of this source".into()),
        };
        if let Some(known) = self.shelves.get(&shelf) {
            return Ok(known);
        }
        let query = format!("order={order}&imagesize={TILE_EDGE}&limit={PAGE_ROWS}");
        let answer = self.call("albums", &query)?;
        let items = rows(&answer, "results").iter().take(PAGE_ROWS).filter_map(|row| {
            let item = text(row, "id").map(|id| format!("a{id}"))?;
            album_number(&item)?;
            self.remember_picture(&item, row);
            Some(StreamItem {
                key: format!("{SOURCE}/{item}"),
                title: label(row, "name").unwrap_or_else(|| "Untitled".into()),
                artist: label(row, "artist_name").unwrap_or_default(),
                date: date(row, "releasedate"),
                source: String::new(),
                artist_key: None,
                saved: false,
            })
        });
        let found = varied(items.collect());
        self.shelves.put(shelf, found.clone());
        Ok(found)
    }

    fn album(
        &self,
        key: &str,
        prefer: PreferId,
        _is_saved: &dyn Fn(&str) -> bool,
    ) -> Result<StreamAlbum, Refusal> {
        let format = Format::of(prefer);
        let album = self.fetch_album(item_of(key)?, format)?;
        let first = &album.tracks[0].license_url;
        let same = album.tracks.iter().all(|track| track.license_url == *first);
        let tracks = album.tracks.iter().map(|track| StreamTrack {
            key: StreamKey::new(SourceId::Jamendo, &album.item, &track.number).to_string(),
            title: track.title.clone(),
            artist: album.artist.clone(),
            duration: track.duration,
            format: format.extension().to_uppercase(),
            size_bytes: 0,
            saved: false,
        });
        Ok(StreamAlbum {
            source: SourceId::Jamendo,
            key: format!("{SOURCE}/{}", album.item),
            title: album.title.clone(),
            artist: album.artist.clone(),
            date: album.date.clone(),
            license_url: same.then(|| first.clone()),
            page_url: album_url(&album.item),
            stream_only: true,
            formats: Vec::new(),
            recording: None,
            tracks: tracks.collect(),
        })
    }

    fn cover(&self, key: &str) -> Result<Option<Vec<u8>>, Refusal> {
        let item = item_of(key)?;
        let album = match self.known_album(item) {
            Some(known) => known,
            None => self.fetch_album(item, Format::Flac)?,
        };
        self.fetch_picture(album.picture.as_deref())
    }

    fn picture(&self, key: &str) -> Result<Option<Vec<u8>>, Refusal> {
        match self.pictures.get(&item_of(key)?.to_string()) {
            Some(url) => self.fetch_picture(Some(&url)),
            None => self.cover(key),
        }
    }

    fn resolve(&self, key: &StreamKey, prefer: PreferId) -> Result<RemoteAsset, Refusal> {
        if key.source != SourceId::Jamendo {
            return Err("not from this source".into());
        }
        let format = Format::of(prefer);
        let album = self.fetch_album(&key.item, format)?;
        let track = album.tracks.iter().find(|track| track.number == key.file);
        let track = track.ok_or("This track is no longer available from its source")?;
        Ok(RemoteAsset {
            url: track.audio.clone(),
            extension: format.extension().into(),
            labels: album.labels(track),
            duration: track.duration,
            bitrate_kbps: 0,
            keep: false,
        })
    }

    fn known_labels(&self, key: &StreamKey) -> Option<TrackLabels> {
        let album = self.known_album(&key.item)?;
        let track = album.tracks.iter().find(|track| track.number == key.file)?;
        Some(album.labels(track))
    }
}

impl Album {
    fn labels(&self, track: &Track) -> TrackLabels {
        TrackLabels {
            title: track.title.clone(),
            artist: self.artist.clone(),
            album: self.title.clone(),
        }
    }
}

/// A search result: the album a matching track is on. A single is an album of
/// one track. `None` without a free licence.
fn track_row(row: &Value) -> Option<StreamItem> {
    let item = format!("a{}", text(row, "album_id")?);
    album_number(&item)?;
    text(row, "license_ccurl").filter(|url| is_free_license(url))?;
    let track = label(row, "name").unwrap_or_default();
    let title = label(row, "album_name").unwrap_or_else(|| track.clone());
    Some(StreamItem {
        key: format!("{SOURCE}/{item}"),
        artist: label(row, "artist_name").unwrap_or_default(),
        date: date(row, "releasedate"),
        source: bounded(Some(track), 160).filter(|track| *track != title).unwrap_or_default(),
        title,
        artist_key: None,
        saved: false,
    })
}

fn is_id(id: &str) -> bool {
    (1..=MAX_ID_CHARS).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Whether `text` is a number Jamendo could have given out.
pub fn is_number(text: &str) -> bool {
    (1..=MAX_DIGITS).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

/// `104336` out of `a104336`.
pub fn album_number(item: &str) -> Option<&str> {
    item.strip_prefix('a').filter(|number| is_number(number))
}

fn item_of(key: &str) -> Result<&str, Refusal> {
    let item = key.strip_prefix(SOURCE).and_then(|rest| rest.strip_prefix('/'));
    Ok(item.filter(|item| album_number(item).is_some()).ok_or("not an album from this source")?)
}

pub fn album_url(item: &str) -> String {
    format!("{SITE_URL}/list/{item}")
}

pub fn track_url(number: &str) -> String {
    format!("{SITE_URL}/track/{number}")
}

/// HTTPS, and `jamendo.com` or a host under it. Anything unusual where the host
/// should be, such as a user name or a port, is not.
fn is_jamendo(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let plain = host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b));
    plain && (host == "jamendo.com" || host.ends_with(".jamendo.com"))
}

#[cfg(test)]
mod tests;
