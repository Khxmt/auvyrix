//! Streaming: music that is played from somewhere else.
//!
//! There is no second player here. A source turns a *stream key* into a
//! [`RemoteAsset`], a [`transfer`] fills a cache file from it, and the engine
//! decodes that file through a [`progressive`] reader while it is still
//! arriving. The queue, the ring and the output callback do not know the
//! difference. See `docs/streaming.md`.
//!
//! What is played can also be kept: [`download`] finishes the same transfer and
//! puts the result in the library, where the source allows it.
//!
//! There are two sources, behind one [`Source`] trait: the Internet Archive, and
//! Jamendo for a listener with a developer ID of their own there.

pub mod archive;
pub mod convert;
pub mod covers;
pub mod download;
pub(crate) mod http;
pub mod jamendo;
pub mod naming;
pub mod opener;
pub mod progressive;
pub mod saved;
pub mod transfer;

#[cfg(test)]
mod download_tests;
#[cfg(test)]
mod playback_tests;
#[cfg(test)]
pub(crate) mod testing;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use self::convert::Convert;
use crate::library::lyrics::percent_encode;

/// What a stream key starts with. Longer than a drive letter, so no Windows
/// path can be mistaken for one.
pub const KEY_SCHEME: &str = "stream:";

/// Whether `path` names something to stream and not a file.
pub fn is_stream_key(path: &str) -> bool {
    path.starts_with(KEY_SCHEME)
}

/// [`is_stream_key`] for a path. The engine carries keys as `PathBuf`s, like
/// everything else it plays.
pub fn is_stream_path(path: &Path) -> bool {
    path.to_str().is_some_and(is_stream_key)
}

/// Where something streamed comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceId {
    Archive,
    Jamendo,
}

impl SourceId {
    /// The name inside a key.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Archive => "archive",
            Self::Jamendo => "jamendo",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Archive, Self::Jamendo].into_iter().find(|source| source.name() == name)
    }

    /// Whether `item` could be an album here. It goes into addresses, so this is
    /// what keeps a key from naming anything else at the source.
    fn has_item(self, item: &str) -> bool {
        match self {
            Self::Archive => archive::is_identifier(item),
            Self::Jamendo => jamendo::album_number(item).is_some(),
        }
    }

    fn has_file(self, file: &str) -> bool {
        match self {
            Self::Archive => !file.is_empty(),
            Self::Jamendo => jamendo::is_number(file),
        }
    }
}

/// The source and the item in the key of an album or artist, `archive/<id>`.
pub fn album_key(key: &str) -> Option<(SourceId, &str)> {
    let (source, item) = key.split_once('/')?;
    let source = SourceId::from_name(source)?;
    source.has_item(item).then_some((source, item))
}

/// The page of an album or of a track at its source, for a browser. `None` when
/// `key` is neither.
pub fn page_url(key: &str) -> Option<String> {
    if let Some(track) = StreamKey::parse(key) {
        return Some(match track.source {
            SourceId::Archive => archive::page_url(&track.item),
            SourceId::Jamendo => jamendo::track_url(&track.file),
        });
    }
    let (source, item) = album_key(key)?;
    Some(match source {
        SourceId::Archive => archive::page_url(item),
        SourceId::Jamendo => jamendo::album_url(item),
    })
}

/// One track at a source, as the queue, playlists and history store it.
///
/// Names the item and never a URL: a URL can expire or move to another
/// server, and a saved playlist has to work next year.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StreamKey {
    pub source: SourceId,
    /// The Archive's item identifier, or `a` and the number of an album at
    /// Jamendo.
    pub item: String,
    /// File name inside the item, which may contain `/`. At Jamendo the number
    /// of the track.
    pub file: String,
}

impl StreamKey {
    pub fn new(source: SourceId, item: &str, file: &str) -> Self {
        Self { source, item: item.to_string(), file: file.to_string() }
    }

    /// Parse `stream:<source>/<item>/<file>`. `None` for anything else,
    /// including a source this build does not have.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix(KEY_SCHEME)?.split('/');
        let (source, item, file) = (parts.next()?, parts.next()?, parts.next()?);
        let source = SourceId::from_name(source).filter(|_| parts.next().is_none())?;
        let (item, file) = (percent_decode(item)?, percent_decode(file)?);
        (source.has_item(&item) && source.has_file(&file)).then_some(Self { source, item, file })
    }

    /// The public address that stands for the track in an exported playlist,
    /// since no other player knows a stream key. The file itself at the Archive.
    /// Jamendo's files are addressed with the listener's own ID in them, so there
    /// it is the track's page.
    pub fn public_url(&self) -> String {
        match self.source {
            SourceId::Archive => archive::download_url(&self.item, &self.file),
            SourceId::Jamendo => jamendo::track_url(&self.file),
        }
    }

    /// A stand-in for a title nobody has given yet: the file name without its
    /// folder or extension, where the file has a name.
    pub fn file_title(&self) -> &str {
        if self.source == SourceId::Jamendo {
            return "Track from Jamendo";
        }
        let name = self.file.rsplit('/').next().unwrap_or(&self.file);
        name.rsplit_once('.').map_or(name, |(stem, _)| stem)
    }
}

impl std::fmt::Display for StreamKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{KEY_SCHEME}{}/{}/{}",
            self.source.name(),
            percent_encode(&self.item),
            percent_encode(&self.file)
        )
    }
}

/// Undo [`percent_encode`]. `None` when the escapes or the text are malformed.
fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let high = char::from(bytes.next()?).to_digit(16)?;
        let low = char::from(bytes.next()?).to_digit(16)?;
        out.push((high * 16 + low) as u8);
    }
    String::from_utf8(out).ok()
}

/// What the screen calls a streamed track. A local file's come from the
/// library; a stream has no row there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackLabels {
    pub title: String,
    pub artist: String,
    pub album: String,
}

/// A track a source has agreed to serve, ready to be fetched.
///
/// There is deliberately no field for a decryption key: a source that would
/// need one is not a source. See "What counts as a source".
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteAsset {
    pub url: String,
    /// Lower case, without the dot. A hint for the probe, which still sniffs.
    pub extension: String,
    pub labels: TrackLabels,
    /// Seconds, 0 when the source does not say.
    pub duration: f64,
    /// As the source declares it, 0 when it does not.
    pub bitrate_kbps: u32,
    /// The file may stay in the stream cache after it was played. When not, it is
    /// there only while something has it open.
    pub keep: bool,
}

/// Why a source did not give what it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Written for the listener.
    pub reason: String,
    /// It could work later: no connection, or a server that is busy.
    pub passing: bool,
}

impl Refusal {
    pub fn passing(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), passing: true }
    }
}

impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self { reason, passing: false }
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        reason.to_string().into()
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.reason
    }
}

/// What a track is saved as when nobody says otherwise. A track with nothing
/// lossless is saved as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveFormatId {
    /// The source's own file.
    #[default]
    Original,
    Alac,
    Aac,
    Mp3,
}

/// Which of a track's files is played when the source has several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreferId {
    /// The uploader's own file, usually the FLAC.
    #[default]
    Original,
    /// The smaller lossy copy, for a slow or metered connection.
    Smaller,
}

/// Somewhere music can be found and played. Every method but [`known_labels`] may
/// wait on the network. Keys of albums are whole, `archive/<id>`, and are checked
/// by whoever takes them.
///
/// Saving is not in it: only the Archive's music can be saved.
///
/// [`known_labels`]: Source::known_labels
pub trait Source {
    /// Search by whatever names a recording. An empty query asks nothing.
    fn search(&self, text: &str, cursor: Option<&str>) -> Result<StreamPage, Refusal>;

    /// One row of the home page. `today` is the listener's own date, as
    /// `2026-12-22`: only their clock knows which day it is where they are.
    fn shelf(&self, shelf: ShelfId, today: &str) -> Result<Vec<StreamItem>, Refusal>;

    /// One album's page: what `key` from a search result opens.
    ///
    /// A track with a file that `is_saved` says is on disk is given that one,
    /// whatever the setting prefers.
    fn album(
        &self,
        key: &str,
        prefer: PreferId,
        is_saved: &dyn Fn(&str) -> bool,
    ) -> Result<StreamAlbum, Refusal>;

    /// An album's cover, as the bytes of a picture nobody has checked yet.
    fn cover(&self, key: &str) -> Result<Option<Vec<u8>>, Refusal>;

    /// The small picture of an album or an artist, or `None` when there is none.
    fn picture(&self, key: &str) -> Result<Option<Vec<u8>>, Refusal>;

    /// Turn a key into something to fetch, if the source still offers it.
    /// `prefer` counts where the key does not name a file.
    fn resolve(&self, key: &StreamKey, prefer: PreferId) -> Result<RemoteAsset, Refusal>;

    /// The labels for a key whose album is already known. Asks nothing.
    fn known_labels(&self, key: &StreamKey) -> Option<TrackLabels>;
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StreamItem {
    /// What `stream_album` takes.
    pub key: String,
    pub title: String,
    pub artist: String,
    /// `1977-05-08`, or as much of it as the item gives. Empty when unknown.
    pub date: String,
    /// What tells this result from another like it. At the Archive the start of
    /// the uploader's `source` note, which is how two recordings of one concert
    /// are told apart. At Jamendo the track that matched. May be empty.
    pub source: String,
    /// The page of the artist, for a picture when the recording has none.
    pub artist_key: Option<String>,
    /// Something of it has been saved. Always false from a source: it does not
    /// know the library, so whoever has both fills it in.
    pub saved: bool,
}

/// One row of the home page. The last two are Jamendo's, the others the
/// Archive's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShelfId {
    /// Concerts played on this day of the year.
    Today,
    /// Concerts most played this week.
    Trending,
    /// Netlabel releases most played this week.
    Netlabels,
    /// Netlabel releases, newest first.
    Fresh,
    /// Artists with concerts, most played this week first. Their keys name an
    /// artist and not an album, so they are searched for and not opened.
    Artists,
    /// Albums and singles most popular this week.
    Popular,
    /// Albums and singles, newest first.
    Newest,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StreamPage {
    pub items: Vec<StreamItem>,
    /// How many there are in all, where the source says.
    pub total: Option<u64>,
    /// Pass back for the next page. `None` on the last.
    pub cursor: Option<String>,
}

/// What the uploader wrote about how a recording was made. Their words, and
/// nothing here is checked or judged.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RecordingDetails {
    pub source: Option<String>,
    pub lineage: Option<String>,
    pub taper: Option<String>,
    pub transferer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StreamTrack {
    /// Goes in `QueueItem.path`.
    pub key: String,
    pub title: String,
    pub artist: String,
    /// Seconds, 0 when the item does not say.
    pub duration: f64,
    /// `FLAC`, `MP3`: the file that will be played.
    pub format: String,
    pub size_bytes: u64,
    /// The key names a file that has been saved.
    pub saved: bool,
}

/// One way to save an album: the files the source has, or its lossless ones
/// converted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveFormat {
    /// The extension, which `download_start` takes as its format.
    pub id: String,
    /// Set when it is made here, and what `download_start` takes instead.
    pub convert: Option<Convert>,
    /// `FLAC`, `MP3`, `M4A lossless`.
    pub label: String,
    /// How many tracks have it, or can be converted to it. The others are saved
    /// as the best they have.
    pub track_count: usize,
    /// A guess when it is converted.
    pub size_bytes: u64,
    /// The very files that are played, so saving uses what has arrived already.
    pub is_played: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StreamAlbum {
    pub source: SourceId,
    pub key: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    /// A Creative Commons or public-domain address, when one is declared for all
    /// of it.
    pub license_url: Option<String>,
    /// The album's page at its source.
    pub page_url: String,
    /// The source lets this be played and not kept.
    pub stream_only: bool,
    /// Best first. Empty when it cannot be saved.
    pub formats: Vec<SaveFormat>,
    /// `None` at a source that has no such thing.
    pub recording: Option<RecordingDetails>,
    pub tracks: Vec<StreamTrack>,
}

/// What a shelf holds, and how many answers it is picked from.
const SHELF_ITEMS: usize = 18;

/// Most a shelf shows by one artist. The week after a tour starts, the most
/// played fifty concerts are by seven bands.
const SHELF_PER_ARTIST: usize = 3;

/// The first of each concert, and not too much by anyone. There are often
/// several recordings of one night, and one row should not be all of them.
fn varied(items: Vec<StreamItem>) -> Vec<StreamItem> {
    let mut nights = HashSet::new();
    let mut by_artist: HashMap<String, usize> = HashMap::new();
    let mut kept = Vec::new();
    for item in items {
        let artist = item.artist.to_lowercase();
        if !artist.is_empty() {
            let count = by_artist.entry(artist.clone()).or_default();
            let again = !item.date.is_empty() && !nights.insert((artist, item.date.clone()));
            if again || *count >= SHELF_PER_ARTIST {
                continue;
            }
            *count += 1;
        }
        kept.push(item);
        if kept.len() == SHELF_ITEMS {
            break;
        }
    }
    kept
}

/// The app's name and version, and nothing about the listener.
pub(crate) fn user_agent() -> String {
    format!("Auvyrix/{}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_survives_the_round_trip_with_awkward_names() {
        for file in ["01 Tuning.flac", "disc 1/Don't Ease #2 100%.mp3", "Señor.ogg", "a?b&c.flac"]
        {
            let key = StreamKey::new(SourceId::Archive, "gd1970-05-02.sbd", file);
            let text = key.to_string();
            assert_eq!(text.matches('/').count(), 2, "{text}: a name must not add a part");
            assert_eq!(StreamKey::parse(&text), Some(key));
        }
    }

    #[test]
    fn a_path_is_never_a_key_and_a_foreign_key_is_never_parsed() {
        for path in [r"C:\Music\a.flac", r"\\nas\music\a.flac", "stream.flac", "s:tream/a"] {
            assert!(!is_stream_key(path), "{path}");
        }
        for bad in [
            "stream:",
            "stream:archive/item",
            "stream:archive/item/",
            "stream:archive/../a.flac",
            "stream:archive/a%2Fb/c.flac",
            "stream:archive/item/a%zz.flac",
            "stream:archive/item/a/b.flac",
            "stream:elsewhere/item/a.flac",
            "stream:jamendo/104336/887202",
            "stream:jamendo/a104336/887202.flac",
            "stream:jamendo/a104336/",
            "stream:jamendo/a/1",
            "stream:jamendo/a1%26x=2/1",
            "stream:jamendo/a1/1%2F..",
            "stream:jamendo/a1/+1",
            "stream:jamendo/a1234567890123/1",
            "stream:jamendo/a1/1/1",
        ] {
            assert_eq!(StreamKey::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_jamendo_key_is_two_numbers_and_leads_to_two_pages() {
        let text = "stream:jamendo/a104336/887202";
        let key = StreamKey::parse(text).expect("a key");
        assert_eq!(key, StreamKey::new(SourceId::Jamendo, "a104336", "887202"));
        assert_eq!(key.to_string(), text);
        assert_eq!(key.public_url(), "https://www.jamendo.com/track/887202");
        assert_eq!(page_url(text).as_deref(), Some("https://www.jamendo.com/track/887202"));
        let album = page_url("jamendo/a104336");
        assert_eq!(album.as_deref(), Some("https://www.jamendo.com/list/a104336"));
        assert_eq!(
            page_url("stream:archive/show/a%20b.flac").as_deref(),
            Some("https://archive.org/details/show")
        );
        for bad in ["archive/../x", "jamendo/104336", "jamendo/show", "elsewhere/x", "show", ""] {
            assert_eq!((album_key(bad), page_url(bad)), (None, None), "{bad}");
        }
    }

    #[test]
    fn the_file_title_drops_the_folder_and_extension() {
        let key = StreamKey::new(SourceId::Archive, "x", "cd1/01. Jack Straw.flac");
        assert_eq!(key.file_title(), "01. Jack Straw");
    }

    #[test]
    fn a_shelf_is_not_all_one_night_or_one_band() {
        let one = |id: &str, artist: &str, date: &str| StreamItem {
            key: id.into(),
            title: id.into(),
            artist: artist.into(),
            date: date.into(),
            source: String::new(),
            artist_key: None,
            saved: false,
        };
        let kept = varied(vec![
            one("a1", "Band", "2020-01-01"),
            one("a1-other-tape", "band", "2020-01-01"),
            one("a2", "Band", "2020-01-02"),
            one("a3", "Band", ""),
            one("a4", "Band", "2020-01-04"),
            one("x", "", ""),
            one("y", "", ""),
        ]);
        let keys: Vec<&str> = kept.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["a1", "a2", "a3", "x", "y"]);
    }
}
