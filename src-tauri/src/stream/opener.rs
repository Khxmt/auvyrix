//! Opening and seeking a stream, on a thread that is allowed to wait.
//!
//! The engine calls this from threads it starts for the purpose, never from
//! its own: resolving a key asks the source, probing reads the first part of
//! the file, and both take as long as the network does.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;

use super::archive::Archive;
use super::covers::Covers;
use super::jamendo::Jamendo;
use super::progressive::{Feed, ProgressiveSource};
use super::transfer::Cache;
use super::{
    saved, PreferId, Refusal, RemoteAsset, Source, SourceId, StreamAlbum, StreamKey, TrackLabels,
};
use crate::audio::decoder::Decoder;
use crate::library::tags::{self, PlaybackFacts};
use crate::library::Library;

/// A stream ready for the engine: probed, primed, and at its start position.
#[derive(Debug)]
pub struct Opened {
    pub decoder: Decoder,
    pub facts: PlaybackFacts,
    /// Where the decoder stands, in seconds.
    pub position: f64,
}

/// What the engine needs from streaming, and all it knows about it.
pub trait StreamOpener: Send + Sync {
    /// Open `key` at `start_at` seconds. Waits on the network until it is
    /// done, fails, or `cancel` is set. The error is shown to the listener.
    fn open(&self, key: &str, start_at: f64, cancel: &Arc<AtomicBool>) -> Result<Opened, String>;

    /// Labels for a key if they are already known. Must not wait.
    fn known_labels(&self, _key: &str) -> Option<TrackLabels> {
        None
    }
}

/// The sources, the cache they share, and the library that knows what has been
/// saved from them.
pub struct Streams {
    pub archive: Archive,
    pub jamendo: Jamendo,
    pub cache: Arc<Cache>,
    pub covers: Covers,
    pub library: Arc<Library>,
    /// Labels of saved tracks that were opened. Kept because [`known_labels`]
    /// is asked on the engine thread, which must not wait for the database.
    ///
    /// [`known_labels`]: StreamOpener::known_labels
    labels: Mutex<HashMap<String, TrackLabels>>,
    /// Which file to play where the key of a track leaves it open.
    prefer: Mutex<PreferId>,
}

impl Streams {
    pub fn new(
        archive: Archive,
        jamendo: Jamendo,
        cache: Arc<Cache>,
        covers: Covers,
        library: Arc<Library>,
    ) -> Self {
        let (labels, prefer) = (Mutex::default(), Mutex::default());
        Self { archive, jamendo, cache, covers, library, labels, prefer }
    }

    pub fn source(&self, id: SourceId) -> &dyn Source {
        match id {
            SourceId::Archive => &self.archive,
            SourceId::Jamendo => &self.jamendo,
        }
    }

    /// The source of an album or an artist, by its key.
    pub fn source_of(&self, key: &str) -> Result<&dyn Source, Refusal> {
        let (id, _) = super::album_key(key).ok_or("not from a source this version has")?;
        Ok(self.source(id))
    }

    /// Tracks opened from now on, where a source leaves the choice.
    pub fn set_prefer(&self, prefer: PreferId) {
        *self.prefer.lock() = prefer;
    }

    /// An album, in which a track that has been saved is the file it was saved as.
    pub fn album(&self, key: &str, prefer: PreferId) -> Result<StreamAlbum, Refusal> {
        let file_of = |key: &str| saved::file_of(&self.library, key);
        let mut album = self.source_of(key)?.album(key, prefer, &|key| file_of(key).is_some())?;
        for track in album.tracks.iter_mut().filter(|track| track.saved) {
            // Which is another kind of file than the source's once converted.
            let kind = file_of(&track.key).and_then(|path| Some(path.extension()?.to_owned()));
            if let Some(kind) = kind {
                track.format = kind.to_string_lossy().to_uppercase();
            }
        }
        Ok(album)
    }

    /// Open the file a stream was saved as.
    fn open_saved(&self, key: &str, path: &Path, start_at: f64) -> Result<Opened, String> {
        let mut decoder = Decoder::open(path).map_err(|e| e.to_string())?;
        let position =
            if start_at > 0.0 { decoder.seek(start_at).map_err(|e| e.to_string())? } else { 0.0 };
        let tags = tags::read(path);
        let labels = TrackLabels {
            title: tags.title.unwrap_or_else(|| tags::title_from_path(path)),
            artist: tags.artist.unwrap_or_default(),
            album: tags.album.unwrap_or_default(),
        };
        decoder.set_labels(labels.clone());
        self.labels.lock().insert(key.to_string(), labels);
        Ok(Opened { decoder, facts: tags::playback_facts(path), position })
    }
}

impl StreamOpener for Streams {
    fn open(&self, key: &str, start_at: f64, cancel: &Arc<AtomicBool>) -> Result<Opened, String> {
        let parsed = StreamKey::parse(key).ok_or("This version cannot play that kind of stream")?;
        if let Some(path) = saved::file_of(&self.library, key) {
            match self.open_saved(key, &path, start_at) {
                Ok(opened) => return Ok(opened),
                // Spoiled since. The source may still have it.
                Err(e) => tracing::warn!(error = %e, path = %path.display(), "saved file"),
            }
        }
        let source = self.source(parsed.source);
        let prefer = *self.prefer.lock();
        let asset = source.resolve(&parsed, prefer)?;
        let refusal = match open_asset(&self.cache, key, &asset, start_at, cancel) {
            Ok(opened) => return Ok(opened),
            Err(refusal) => refusal,
        };
        // A source that chooses the file by the setting, and not by the key, may
        // turn out not to have that one. The smaller one is better than nothing.
        if !refusal.passing && prefer == PreferId::Original {
            if let Ok(other) = source.resolve(&parsed, PreferId::Smaller) {
                if other.url != asset.url {
                    tracing::debug!(key, "no such file of this track; trying the smaller one");
                    return Ok(open_asset(&self.cache, key, &other, start_at, cancel)?);
                }
            }
        }
        Err(refusal.into())
    }

    fn known_labels(&self, key: &str) -> Option<TrackLabels> {
        if let Some(labels) = self.labels.lock().get(key) {
            return Some(labels.clone());
        }
        let key = StreamKey::parse(key)?;
        let known = self.source(key.source).known_labels(&key);
        Some(known.unwrap_or_else(|| TrackLabels {
            title: key.file_title().to_string(),
            ..TrackLabels::default()
        }))
    }
}

/// Fetch enough of `asset` to decode it, and open a decoder on it. The refusal is
/// a passing one unless the file itself is what is wrong.
pub fn open_asset(
    cache: &Arc<Cache>,
    key: &str,
    asset: &RemoteAsset,
    start_at: f64,
    cancel: &Arc<AtomicBool>,
) -> Result<Opened, Refusal> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Refusal::passing("cancelled"));
    }
    let feed = waiting_feed(cache, key, asset, cancel)?;
    let reason = |e: String| {
        let lost = feed.failure().is_some() && !feed.is_refused();
        let passing = lost || cancel.load(Ordering::Relaxed);
        Refusal { reason: feed.failure().unwrap_or(e), passing }
    };

    let source = ProgressiveSource::new(Arc::clone(&feed)).map_err(|e| e.to_string())?;
    let mut decoder = Decoder::open_stream(source, Arc::clone(&feed), asset, key)
        .map_err(|e| reason(e.to_string()))?;
    feed.set_duration(decoder.spec().duration);

    let mut position = 0.0;
    if start_at > 0.0 && feed.can_seek() {
        position = decoder.seek(start_at).map_err(|e| reason(e.to_string()))?;
    }

    // ReplayGain is read from FLAC only. Its tags are at the front, which has
    // just been fetched; an MP3's may be at the far end.
    let mut facts = PlaybackFacts::default();
    if asset.extension == "flac" {
        let tags = waiting_feed(cache, key, asset, cancel)?;
        if let Ok(source) = ProgressiveSource::new(tags) {
            facts = tags::playback_facts_from_flac(source);
        }
    }
    if facts.bitrate_kbps == 0 {
        facts.bitrate_kbps = asset.bitrate_kbps;
    }

    feed.end_wait();
    Ok(Opened { decoder, facts, position })
}

/// A feed on `key` whose reads wait, with the first bytes already there.
fn waiting_feed(
    cache: &Arc<Cache>,
    key: &str,
    asset: &RemoteAsset,
    cancel: &Arc<AtomicBool>,
) -> Result<Arc<Feed>, Refusal> {
    // What is not kept has a place for each kind of file. The setting may have
    // changed while the other kind is still open.
    let place = match asset.keep {
        true => key.to_string(),
        false => format!("{key}#{}", asset.extension),
    };
    let lease = cache
        .open_as(&place, &asset.url, asset.keep)
        .map_err(|e| format!("Could not use the cache: {e}"))?;
    if let Err(reason) = lease.transfer().wait_for(0, cancel) {
        return Err(Refusal { reason, passing: !lease.transfer().is_refused() });
    }
    let feed = Arc::new(Feed::new(lease));
    feed.begin_wait(cancel);
    Ok(feed)
}
