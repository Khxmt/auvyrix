//! Tag and property reading, via lofty.
//!
//! Every value in here comes from a file written by other software, much of it
//! decades old and some of it simply wrong. The rules that follow from that:
//!
//! - A file that cannot be parsed is **not** an error for the scan. It is a
//!   track with no tags, whose title is its file name. Failing the scan on one
//!   bad file would mean one corrupt download hides a whole library.
//! - Strings are bounded ([`MAX_TAG_LEN`]) and stripped of control characters.
//!   A tag field is a length-prefixed blob in most containers, so "the title
//!   is 40 MB of NULs" is a thing a file can claim, and it would otherwise go
//!   straight into the database and then into a DOM node.
//! - Nothing is guessed. An untagged file gets its file stem as a title and
//!   leaves artist and album empty, rather than inventing them from the path.
//!   The same rule the phase 1 folder listing follows.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use lofty::config::{ParseOptions, ParsingMode, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::ItemKey;
use parking_lot::Mutex;

use crate::audio::dsp::replaygain::ReplayGainTags;

/// Revision of this reader, stored on every row it writes.
///
/// The scanner decides a file needs re-reading from its size and mtime, which
/// is right for a file nobody edited and wrong for a file *this code* now reads
/// better. Without a stamp, fixing the reader fixes nothing anybody already
/// scanned: the three bugs below were all fixed with no effect on an existing
/// library, which is how they were still on screen after the fix landed.
///
/// **Bump this whenever the output for an unchanged file could differ.** A bump
/// costs every user one full re-read of their library, so it is for a genuine
/// change in what is read, not for a refactor.
///
/// - **1** — fields fall back tag by tag instead of reading the primary tag
///   only (115 of 294 files here kept their year in an ID3v1 trailer alone);
///   a sniff that says AAC is reconsidered when the extension says MP3;
///   track and disc *totals* are read; repeated values are joined rather than
///   truncated to the first; ALAC in MP4 is no longer labelled `aac`.
/// - **2** — a large (720px) rendition of each cover is cached beside the
///   320px thumbnail, for the player screen. Tag output does not change; the
///   bump exists because the scanner only touches a file's art when it
///   re-reads the file, and existing libraries hold only 320px files.
/// - **3** — ReplayGain track/album gains and peaks are read. Existing rows
///   hold NULL in the new columns until their file is re-read, which is
///   exactly what the bump causes.
/// - **4** — composer and comment are read, for the player’s tag editor.
///   Existing rows hold empty strings in the new columns until re-read.
pub const TAG_REV: i64 = 4;

/// Longest tag string kept. Well past any real title; short enough that a
/// hostile file cannot grow the database or the UI with one field.
const MAX_TAG_LEN: usize = 512;

/// Largest embedded picture accepted, before any decode. Cover art above this
/// is not art, it is a decompression bomb or a scan of a booklet, and either
/// way the thumbnail does not need it.
pub const MAX_ART_BYTES: usize = 24 * 1024 * 1024;

/// What one file says about itself.
///
/// `art` holds the embedded picture's raw bytes when the file has one. The
/// scanner thumbnails it and drops it immediately — it is not stored on the
/// record, because a parallel scan holding every cover in memory at once is
/// how a 50k-track library exhausts RAM.
#[derive(Debug, Default)]
pub struct TrackTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub comment: Option<String>,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    /// How many tracks the release declares. `None` when the file never said.
    pub track_total: Option<i64>,
    pub disc_no: Option<i64>,
    pub disc_total: Option<i64>,
    /// Seconds. 0 when the container declares no duration.
    pub duration: f64,
    pub sample_rate: i64,
    /// Significant bits, or 0 where the format does not define one (lossy).
    pub bit_depth: i64,
    pub channels: i64,
    /// Short lowercase name, from the container rather than the extension
    /// where the two disagree.
    pub codec: String,
    /// The file's declared ReplayGain values: gains in decibels, peaks as
    /// linear sample magnitudes. Each independently optional — a tagger
    /// writes what it measured, and nothing is inferred from a sibling.
    pub replay_gain: ReplayGainTags,
    pub art: Option<Vec<u8>>,
}

/// Read what `path` declares about itself.
///
/// Never fails: an unparseable file comes back as [`TrackTags::default`] with
/// the codec guessed from the extension, which is exactly what the scanner
/// should store for it.
///
/// The failure is logged rather than only swallowed. A file that reads as
/// untagged looks identical on screen whether it is genuinely untagged or
/// merely unparsed, and the difference matters: the second is a bug in here.
/// This runs on scan worker threads, where logging is free.
pub fn read(path: &Path) -> TrackTags {
    match read_inner(path) {
        Ok(tags) => tags,
        Err(e) => {
            tracing::debug!(path = %path.display(), error = %e, "tags could not be read");
            TrackTags { codec: codec_from_extension(path), ..TrackTags::default() }
        }
    }
}

fn read_inner(path: &Path) -> Result<TrackTags, lofty::error::LoftyError> {
    // Relaxed parsing: a frame with a bad length or an unknown version should
    // yield the fields that did parse, not discard the file. `max_junk_bytes`
    // bounds how far lofty will hunt for a frame header in a file that is not
    // really the format its extension claims.
    let options = ParseOptions::new()
        .read_properties(true)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);

    let file = probe_file(path, options)?;

    let properties = file.properties();
    let mut out = TrackTags {
        duration: properties.duration().as_secs_f64(),
        sample_rate: properties.sample_rate().unwrap_or(0).into(),
        bit_depth: properties.bit_depth().unwrap_or(0).into(),
        channels: properties.channels().unwrap_or(0).into(),
        codec: codec_name(file.file_type(), path),
        ..TrackTags::default()
    };

    let sources = tag_sources(&file);
    if sources.is_empty() {
        return Ok(out);
    }

    out.title = first(&sources, |tag| clean(tag.title().as_deref()));
    out.artist = first(&sources, |tag| joined(tag, ItemKey::TrackArtist));
    out.album = first(&sources, |tag| clean(tag.album().as_deref()));
    out.genre = first(&sources, |tag| joined(tag, ItemKey::Genre));
    out.composer = first(&sources, |tag| joined(tag, ItemKey::Composer));
    out.comment = first(&sources, |tag| clean(tag.comment().as_deref()));
    out.album_artist = first(&sources, |tag| joined(tag, ItemKey::AlbumArtist));
    out.track_no = first(&sources, |tag| tag.track().map(i64::from));
    out.track_total = first(&sources, |tag| tag.track_total().map(i64::from));
    out.disc_no = first(&sources, |tag| tag.disk().map(i64::from));
    out.disc_total = first(&sources, |tag| tag.disk_total().map(i64::from));
    out.year = first(&sources, |tag| {
        tag.get_string(ItemKey::Year)
            .and_then(year_from_text)
            .or_else(|| tag.get_string(ItemKey::RecordingDate).and_then(year_from_text))
    });

    out.replay_gain = replay_gain_from(&sources);

    // First picture only, and only if it is a plausible size. A file may carry
    // a dozen (front, back, every booklet page); the library shows one.
    out.art = first(&sources, |tag| {
        tag.pictures()
            .iter()
            .find(|p| !p.data().is_empty() && p.data().len() <= MAX_ART_BYTES)
            .map(|p| p.data().to_vec())
    });

    Ok(out)
}

/// The embedded lyrics text, if the file carries any.
///
/// The keys are the ones lofty maps across containers: MP3's USLT frame
/// arrives as `UnsyncLyrics`, MP4's `©lyr` atom and FLAC/Ogg `LYRICS` as
/// `Lyrics`, `UNSYNCEDLYRICS` as `UnsyncLyrics`. `Lyrics` is asked first
/// because a file carrying both has put its synced/plain distinction in the
/// choice — and either way the text then goes through the LRC parser in
/// `library::lyrics`, which is what discovers timestamps in it.
///
/// Deliberately *not* routed through [`clean`]: that helper strips control
/// characters and caps at [`MAX_TAG_LEN`], both right for a title and both
/// fatal here — lyrics are multiline and longer than a title by an order of
/// magnitude. Bounding is the lyrics module's job ([`super::lyrics`]); this
/// returns the tag as written. ID3v2's binary SYLT frame is not read: lofty
/// stores it as an unparsed binary frame rather than a text item, so synced
/// lyrics in an MP3 arrive the way taggers actually write them, as LRC text
/// in USLT or as a sidecar file.
///
/// [`super::lyrics`]: crate::library::lyrics
pub(crate) fn embedded_lyrics(path: &Path) -> Option<String> {
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    let file = probe_file(path, options).ok()?;
    let sources = tag_sources(&file);
    first(&sources, |tag| tag.get_string(ItemKey::Lyrics).map(str::to_string)).or_else(|| {
        first(&sources, |tag| tag.get_string(ItemKey::UnsyncLyrics).map(str::to_string))
    })
}

/// Write `text` into the file's primary tag as its lyrics, replacing any
/// lyrics already there, and save the file.
///
/// The key is chosen by what the container accepts, in the order the reader
/// prefers it: `Lyrics` where the format has one (MP4 `©lyr`, FLAC/Ogg
/// `LYRICS`), else `UnsyncLyrics` (MP3's USLT frame, where lofty maps the
/// key onto it) — [`Tag::insert_text`](lofty::tag::Tag::insert_text)
/// reports whether the mapping exists, so the fallback is lofty's answer,
/// not a table guessed here. Both keys are cleared first so a stale entry
/// under the other key cannot outrank the new text on the next read.
///
/// A file with no primary tag gets one of its container's primary type,
/// provided that type is writable; a container that takes no tag at all
/// errors, and the caller falls back to a sidecar.
///
/// The file is replaced whole (see [`rewrite_file`]), but callers still hold
/// this back for a file that is loaded for playback: not every filesystem lets
/// an open file be replaced. `library::lyrics` defers the write until the file
/// has unloaded; this stays a plain "write it now".
pub(crate) fn write_embedded_lyrics(path: &Path, text: &str) -> Result<(), TagWriteError> {
    rewrite_file(path, |file| {
        let tag = writable_primary(file)?;
        tag.remove_key(ItemKey::Lyrics);
        tag.remove_key(ItemKey::UnsyncLyrics);
        let inserted = tag.insert_text(ItemKey::Lyrics, text.to_string())
            || tag.insert_text(ItemKey::UnsyncLyrics, text.to_string());
        if inserted {
            Ok(())
        } else {
            Err("this format cannot hold a lyrics tag".into())
        }
    })
}

/// Why a file's tags were not written.
#[derive(Debug, thiserror::Error)]
pub enum TagWriteError {
    /// Another handle — the player's own, or another program's — is keeping
    /// the file from being replaced. Worth trying again once it is closed.
    #[error("the file is in use: {0}")]
    InUse(std::io::Error),
    #[error("{0}")]
    Failed(String),
}

impl From<String> for TagWriteError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// A working copy that is deleted unless it was renamed into place.
struct WorkingCopy(PathBuf);

impl Drop for WorkingCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Change a file's tags by building the new file beside it and renaming that
/// over the original.
///
/// lofty rewrites in place: it reads the file into memory, truncates it to
/// nothing and writes it back. A crash or a full disk between those two steps
/// destroys the song, and a decoder that has the file open finds other bytes
/// under it. Done on a copy, the original is whole until the rename, and a
/// decoder already reading it keeps the old file.
///
/// One write at a time, app-wide. Lyrics and tag edits for the same file are
/// flushed by the same track change on separate threads; two read-modify-write
/// passes at once would each undo the other.
fn rewrite_file(
    path: &Path,
    change: impl FnOnce(&mut TaggedFile) -> Result<(), String>,
) -> Result<(), TagWriteError> {
    static WRITING: Mutex<()> = Mutex::new(());
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let failed = |e: &dyn std::fmt::Display| TagWriteError::Failed(e.to_string());

    let _one_at_a_time = WRITING.lock();
    // Renaming over a link would replace the link, not the song it points to.
    let target = std::fs::canonicalize(path).map_err(|e| failed(&e))?;
    let before = std::fs::metadata(&target).map_err(|e| failed(&e))?;
    if before.permissions().readonly() {
        return Err(TagWriteError::Failed("the file is read-only".into()));
    }

    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    let mut file = probe_file(&target, options).map_err(|e| failed(&e))?;
    change(&mut file)?;

    // In the same directory, because a rename across volumes is a copy. The
    // extension is one neither the scanner nor the watcher looks at.
    let name =
        format!(".auvyrix-{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let copy = WorkingCopy(target.with_file_name(name));
    std::fs::copy(&target, &copy.0).map_err(|e| failed(&e))?;
    file.save_to_path(&copy.0, WriteOptions::default()).map_err(|e| failed(&e))?;
    {
        let written =
            std::fs::OpenOptions::new().write(true).open(&copy.0).map_err(|e| failed(&e))?;
        keep_creation_time(&written, &before);
        // On disk before it takes the name, or a power cut could leave the name
        // pointing at a file whose contents never arrived.
        written.sync_all().map_err(|e| failed(&e))?;
    }
    std::fs::rename(&copy.0, &target).map_err(|e| match e.raw_os_error() {
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION:
        // what Windows answers when the file being replaced is open.
        Some(5 | 32 | 33) if cfg!(windows) => TagWriteError::InUse(e),
        _ => failed(&e),
    })
}

/// "Date created" is when the listener got the song, not when they fixed its
/// genre. Best effort: a filesystem without one loses nothing.
#[cfg(windows)]
fn keep_creation_time(file: &std::fs::File, before: &std::fs::Metadata) {
    use std::os::windows::fs::FileTimesExt;
    if let Ok(created) = before.created() {
        let _ = file.set_times(std::fs::FileTimes::new().set_created(created));
    }
}

#[cfg(not(windows))]
fn keep_creation_time(_file: &std::fs::File, _before: &std::fs::Metadata) {}

/// The file's primary tag, created when the container has none but takes one.
fn writable_primary(file: &mut TaggedFile) -> Result<&mut lofty::tag::Tag, String> {
    let tag_type = file.primary_tag_type();
    if !file.tag_support(tag_type).is_writable() {
        return Err("this format cannot hold tags".into());
    }
    if file.primary_tag_mut().is_none() {
        file.insert_tag(lofty::tag::Tag::new(tag_type));
    }
    file.primary_tag_mut().ok_or_else(|| "no writable tag".to_string())
}

/// What the tag editors change in one file, and nothing else.
///
/// `None` leaves a field exactly as the file has it; an empty string, or
/// `Some(None)` for a number, clears it. The distinction is the point: what the
/// editor *shows* is a reading of the file — a year out of a full date, several
/// artists joined into one line, a file name standing in for a title — and
/// writing the reading back over fields nobody touched would destroy what it
/// was read from.
#[derive(Debug, Clone, Default)]
pub struct TagPatch {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub comment: Option<String>,
    pub year: Option<Option<i64>>,
    pub track_no: Option<Option<i64>>,
    pub disc_no: Option<Option<i64>>,
    pub art: ArtEdit,
}

/// What happens to the embedded cover. `Replace` carries the chosen picture’s
/// bytes, so a deferred write (see [`PendingTagWrites`]) does not depend on
/// that file still existing.
#[derive(Debug, Clone, Default)]
pub enum ArtEdit {
    #[default]
    Keep,
    Remove,
    Replace(Vec<u8>),
}

impl TagPatch {
    /// A patch that only replaces the cover.
    pub fn cover(bytes: Vec<u8>) -> Self {
        Self { art: ArtEdit::Replace(bytes), ..Self::default() }
    }

    fn texts(&mut self) -> [&mut Option<String>; 7] {
        [
            &mut self.title,
            &mut self.artist,
            &mut self.album,
            &mut self.album_artist,
            &mut self.genre,
            &mut self.composer,
            &mut self.comment,
        ]
    }

    /// Trim, strip control characters and bound every text field, the same
    /// treatment [`read`] gives a file written by other software. The editor’s
    /// values crossed the IPC bridge, so they are untrusted in exactly the
    /// same way.
    pub fn sanitized(mut self) -> Self {
        // The comment box takes line breaks and the reader drops them, which
        // would weld the words on either side together.
        if let Some(comment) = &mut self.comment {
            *comment = comment.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        for value in self.texts().into_iter().flatten() {
            *value = clean(Some(value)).unwrap_or_default();
        }
        // A typed zero is the same answer as a cleared field, not track, disc
        // or year zero, which no container means.
        for number in [&mut self.year, &mut self.track_no, &mut self.disc_no] {
            if *number == Some(Some(0)) {
                *number = Some(None);
            }
        }
        self
    }

    /// Reject numbers no container can mean, before anything is written to
    /// the file or the database — a save must not half-land.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(Some(year)) = self.year {
            if !(1000..=2999).contains(&year) {
                return Err(format!("year {year} is not a plausible release year"));
            }
        }
        for (label, value) in [("track number", self.track_no), ("disc number", self.disc_no)] {
            if let Some(Some(n)) = value {
                if !(1..=99_999).contains(&n) {
                    return Err(format!("{label} {n} is out of range"));
                }
            }
        }
        Ok(())
    }

    /// Lay a later edit of the same file over this one.
    fn merge(&mut self, mut later: TagPatch) {
        for (mine, theirs) in self.texts().into_iter().zip(later.texts()) {
            if theirs.is_some() {
                *mine = theirs.take();
            }
        }
        self.year = later.year.or(self.year);
        self.track_no = later.track_no.or(self.track_no);
        self.disc_no = later.disc_no.or(self.disc_no);
        if !matches!(later.art, ArtEdit::Keep) {
            self.art = later.art;
        }
    }

    /// Show `tags`, as read from the file, the way they will be once this has
    /// been written.
    fn overlay(&self, tags: &mut TrackTags) {
        let mut patch = self.clone();
        let shown = [
            &mut tags.title,
            &mut tags.artist,
            &mut tags.album,
            &mut tags.album_artist,
            &mut tags.genre,
            &mut tags.composer,
            &mut tags.comment,
        ];
        for (shown, edited) in shown.into_iter().zip(patch.texts()) {
            if let Some(value) = edited.take() {
                *shown = Some(value).filter(|v| !v.is_empty());
            }
        }
        if let Some(year) = self.year {
            tags.year = year;
        }
        if let Some(number) = self.track_no {
            tags.track_no = number;
        }
        if let Some(number) = self.disc_no {
            tags.disc_no = number;
        }
        match patch.art {
            ArtEdit::Keep => {}
            ArtEdit::Remove => tags.art = None,
            ArtEdit::Replace(bytes) => tags.art = Some(bytes),
        }
    }
}

/// Write `patch` into `path`’s tags and save the file.
///
/// Each changed field is set in the primary tag and taken out of every other
/// one. [`read`] falls back from tag to tag, so a comment cleared in ID3v2 and
/// left in ID3v1 would be back on the next scan. The one tag that cannot be
/// edited is an ID3v2 block in front of a FLAC, which lofty only reads.
///
/// A field the container cannot hold at all is an error rather than a silent
/// drop — the editor reports it instead of claiming a save that did not happen.
///
/// Go through [`PendingTagWrites::submit`] for a file that may be loaded.
pub fn write_tags(path: &Path, patch: &TagPatch) -> Result<(), TagWriteError> {
    patch.validate()?;
    // Checked before the file is opened, so an unusable image fails the save.
    let picture = match &patch.art {
        ArtEdit::Replace(bytes) => Some(picture_from_bytes(bytes)?),
        ArtEdit::Keep | ArtEdit::Remove => None,
    };

    rewrite_file(path, |file| {
        let tag = writable_primary(file)?;
        let mut changed: Vec<ItemKey> = Vec::new();

        for (key, value) in [
            (ItemKey::TrackTitle, &patch.title),
            (ItemKey::TrackArtist, &patch.artist),
            (ItemKey::AlbumTitle, &patch.album),
            (ItemKey::AlbumArtist, &patch.album_artist),
            (ItemKey::Genre, &patch.genre),
            (ItemKey::Composer, &patch.composer),
            (ItemKey::Comment, &patch.comment),
        ] {
            if let Some(value) = value {
                set_text(tag, key, value)?;
                changed.push(key);
            }
        }

        if let Some(year) = patch.year {
            // Read back from `Year` first and `RecordingDate` second (see
            // `read_inner`), so both spellings go before the new one is written.
            tag.remove_key(ItemKey::Year);
            let text = year.map(|y| y.to_string()).unwrap_or_default();
            set_text(tag, ItemKey::RecordingDate, &text)?;
            changed.extend([ItemKey::Year, ItemKey::RecordingDate]);
        }

        for (value, number, total) in [
            (patch.track_no, ItemKey::TrackNumber, ItemKey::TrackTotal),
            (patch.disc_no, ItemKey::DiscNumber, ItemKey::DiscTotal),
        ] {
            let Some(value) = value else { continue };
            let text = value.map(|n| n.to_string()).unwrap_or_default();
            set_text(tag, number, &text)?;
            changed.push(number);
            if value.is_none() {
                // ID3 keeps the pair in one frame, so a total on its own is
                // written as "0/12" and read back as track zero.
                tag.remove_key(total);
                changed.push(total);
            }
        }

        let new_cover = !matches!(patch.art, ArtEdit::Keep);
        if new_cover {
            set_tag_picture(tag, picture);
        }

        let primary = file.primary_tag_type();
        let others: Vec<_> =
            file.tags().iter().map(|tag| tag.tag_type()).filter(|kind| *kind != primary).collect();
        for kind in others {
            let Some(other) = file.tag_mut(kind) else { continue };
            for key in &changed {
                other.remove_key(*key);
            }
            if new_cover {
                set_tag_picture(other, None);
            }
        }
        Ok(())
    })
}

/// What is known about a file saved from a stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SavedTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub year: Option<u32>,
    pub track_no: u32,
    pub track_total: u32,
    /// Where it came from and on what terms, as `Label: value`. Added to a
    /// comment that is there, without what that says already.
    pub comment: Vec<String>,
}

/// Give a converted file the tags and pictures of the file it was made from.
/// What the new format has no place for is left behind, and so is the name of
/// the encoder, which is another one now.
pub fn carry_over(from: &Path, from_ext: &str, to: &Path, to_ext: &str) -> Result<(), String> {
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    let source =
        probe_as(from, FileType::from_ext(from_ext), options).map_err(|e| e.to_string())?;
    let Some(tag) = source.primary_tag().or_else(|| source.first_tag()) else { return Ok(()) };
    let mut tag = tag.clone();
    let mut file = probe_as(to, FileType::from_ext(to_ext), options).map_err(|e| e.to_string())?;
    tag.re_map(file.primary_tag_type());
    tag.remove_key(ItemKey::EncoderSoftware);
    tag.remove_key(ItemKey::EncoderSettings);
    tag.remove_key(ItemKey::EncodedBy);
    file.insert_tag(tag);
    file.save_to_path(to, WriteOptions::default()).map_err(|e| e.to_string())
}

/// Write which frames of an M4A are music, as `iTunSMPB`. After every other tag:
/// the general interface of the tag library does not know this one.
pub fn write_gapless(path: &Path, value: &str) -> Result<(), String> {
    use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst};

    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut mp4 = Mp4File::read_from(&mut file, ParseOptions::new().read_properties(false))
        .map_err(|e| e.to_string())?;
    drop(file);
    let ident = AtomIdent::Freeform { mean: "com.apple.iTunes".into(), name: "iTunSMPB".into() };
    let mut tags = mp4.remove_ilst().unwrap_or_else(Ilst::new);
    tags.replace_atom(Atom::new(ident, AtomData::UTF8(value.to_string())));
    mp4.set_ilst(tags);
    mp4.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// Tag a file that was just saved, keeping what its maker put in it.
///
/// Unlike [`write_tags`], which writes what the listener typed, this sets only
/// the fields that hold an album together, and adds a year or a cover only where
/// there is none. A field the format cannot hold is left out.
///
/// `extension` is what the file will be called: it may still have a working name.
pub fn write_saved(
    path: &Path,
    extension: &str,
    tags: &SavedTags,
    cover: Option<&[u8]>,
) -> Result<(), String> {
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    let mut file =
        probe_as(path, FileType::from_ext(extension), options).map_err(|e| e.to_string())?;
    if file.primary_tag_mut().is_none() {
        let tag_type = file.primary_tag_type();
        if !file.tag_support(tag_type).is_writable() {
            return Err("this format cannot hold tags".into());
        }
        file.insert_tag(lofty::tag::Tag::new(tag_type));
    }
    let tag = file.primary_tag_mut().ok_or("no writable tag")?;

    for (key, value) in [
        (ItemKey::TrackTitle, &tags.title),
        (ItemKey::TrackArtist, &tags.artist),
        (ItemKey::AlbumTitle, &tags.album),
        (ItemKey::AlbumArtist, &tags.album_artist),
    ] {
        if !value.is_empty() {
            let _ = set_text(tag, key, value);
        }
    }
    let theirs = tag.get_string(ItemKey::Comment).map(str::trim).unwrap_or_default();
    let is_news = |line: &&str| {
        let value = line.split_once(": ").map_or(*line, |(_, value)| value);
        !theirs.contains(value)
    };
    let ours = tags.comment.iter().map(String::as_str).filter(is_news);
    let parts: Vec<&str> = Some(theirs).filter(|t| !t.is_empty()).into_iter().chain(ours).collect();
    let comment = parts.join(" | ");
    let _ = set_text(tag, ItemKey::Comment, &comment);
    let has_year = [ItemKey::Year, ItemKey::RecordingDate]
        .into_iter()
        .any(|key| tag.get_string(key).is_some_and(|year| !year.trim().is_empty()));
    if let Some(year) = tags.year.filter(|_| !has_year) {
        let _ = set_text(tag, ItemKey::RecordingDate, &year.to_string());
    }
    tag.set_track(tags.track_no);
    tag.set_track_total(tags.track_total);
    if let Some(cover) = cover.filter(|_| tag.pictures().is_empty()) {
        match picture_from_bytes(cover) {
            Ok(picture) => tag.push_picture(picture),
            Err(e) => tracing::debug!(error = %e, "a cover was left out"),
        }
    }

    file.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// Validate raw picture bytes and build the front-cover [`lofty::picture::Picture`]
/// for them. Used by [`write_tags`] and [`write_saved`], so both fail the
/// same way on an unusable image, before any file is touched.
fn picture_from_bytes(bytes: &[u8]) -> Result<lofty::picture::Picture, String> {
    let mut cursor = std::io::Cursor::new(bytes);
    let mut picture = lofty::picture::Picture::from_reader(&mut cursor)
        .map_err(|e| format!("that image cannot be embedded: {e}"))?;
    picture.set_pic_type(lofty::picture::PictureType::CoverFront);
    Ok(picture)
}

/// Replace a tag’s pictures with exactly `picture` (or none): one cover,
/// deliberately — replacing or removing must not leave the booklet pages the
/// file carried competing with the chosen picture on the next read.
fn set_tag_picture(tag: &mut lofty::tag::Tag, picture: Option<lofty::picture::Picture>) {
    while !tag.pictures().is_empty() {
        tag.remove_picture(0);
    }
    if let Some(picture) = picture {
        tag.push_picture(picture);
    }
}

/// Remove `key` and re-insert `value` when non-empty; an error when the
/// container has no spelling for the key at all.
fn set_text(tag: &mut lofty::tag::Tag, key: ItemKey, value: &str) -> Result<(), String> {
    tag.remove_key(key);
    if value.is_empty() {
        return Ok(());
    }
    if tag.insert_text(key, value.to_string()) {
        Ok(())
    } else {
        Err(format!("the file's format cannot hold a {key:?} tag"))
    }
}

/// Tag edits whose write into the audio file is waiting for that file to
/// unload — the tag-editor twin of `library::lyrics::PendingEmbeds`.
///
/// The command applies the edit to the library database immediately, so the
/// UI reflects it at once; only the file rewrite defers. The state pump calls
/// [`flush_ready`](Self::flush_ready) when the engine’s track changes, and the
/// app calls [`flush_all`](Self::flush_all) as it closes.
///
/// An entry stays in the queue while it is being written, and leaves when the
/// write has landed. That way the editor never finds a moment where the edit is
/// in neither the queue nor the file, and an app that closes mid-write knows
/// there is something left to do. Writing one twice is harmless.
#[derive(Debug, Default, Clone)]
pub struct PendingTagWrites {
    entries: Arc<Mutex<Vec<PendingTagWrite>>>,
    /// Held from looking an entry up until it is written. Without it a save
    /// made while an older edit is on its way to the file could land first, and
    /// be undone.
    turn: Arc<Mutex<()>>,
}

#[derive(Debug, Clone)]
struct PendingTagWrite {
    path: PathBuf,
    patch: TagPatch,
    /// Goes up with every edit merged in, so a finished write can tell whether
    /// it wrote all there is.
    revision: u64,
    attempts: u8,
    writing: bool,
}

/// Writes tried before an edit is given up on.
const MAX_ATTEMPTS: u8 = 3;

/// Whether two paths name the same file: Windows ignores case, and the library
/// and the engine need not agree on it.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

impl PendingTagWrites {
    /// Save `patch` into `path`: now if it can be, later if the file is
    /// `loaded` or turns out to be in use. Returns whether it was put off.
    ///
    /// The one way in for an edit. An earlier edit of the file still waiting
    /// here is written along with it; written later, it would undo this one.
    pub fn submit(&self, path: &Path, patch: TagPatch, loaded: bool) -> Result<bool, String> {
        patch.validate()?;
        if loaded {
            self.queue(path.to_path_buf(), patch);
            return Ok(true);
        }
        let _turn = self.turn.lock();
        let waiting = self.find(path);
        let revision = waiting.as_ref().map(|entry| entry.revision);
        let mut whole = waiting.map(|entry| entry.patch).unwrap_or_default();
        whole.merge(patch.clone());
        match write_tags(path, &whole) {
            Ok(()) => {
                if let Some(revision) = revision {
                    self.done(path, revision);
                }
                Ok(false)
            }
            Err(TagWriteError::InUse(e)) => {
                tracing::debug!(path = %path.display(), error = %e, "file in use; edit put off");
                self.queue(path.to_path_buf(), patch);
                Ok(true)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Show what the file will say once the edits waiting for it are written.
    pub fn overlay(&self, path: &Path, tags: &mut TrackTags) {
        if let Some(entry) = self.find(path) {
            entry.patch.overlay(tags);
        }
    }

    fn queue(&self, path: PathBuf, patch: TagPatch) {
        let mut entries = self.entries.lock();
        if let Some(entry) = entries.iter_mut().find(|entry| same_file(&entry.path, &path)) {
            entry.patch.merge(patch);
            entry.revision += 1;
            entry.attempts = 0;
        } else {
            entries.push(PendingTagWrite { path, patch, revision: 0, attempts: 0, writing: false });
        }
    }

    fn find(&self, path: &Path) -> Option<PendingTagWrite> {
        self.entries.lock().iter().find(|entry| same_file(&entry.path, path)).cloned()
    }

    /// Forget an entry whose `revision` is in the file. One edited since stays,
    /// for the next flush.
    fn done(&self, path: &Path, revision: u64) {
        let mut entries = self.entries.lock();
        entries.retain(|entry| !(same_file(&entry.path, path) && entry.revision == revision));
        for entry in entries.iter_mut().filter(|entry| same_file(&entry.path, path)) {
            entry.writing = false;
        }
    }

    /// Write what is waiting for `path`, as it is by now: a save may have
    /// added to it since, or have written it already.
    fn write_waiting(&self, path: &Path) -> Result<(), TagWriteError> {
        let _turn = self.turn.lock();
        let Some(entry) = self.find(path) else { return Ok(()) };
        write_tags(&entry.path, &entry.patch)?;
        self.done(&entry.path, entry.revision);
        tracing::info!(path = %entry.path.display(), "edited tags written into file");
        Ok(())
    }

    /// Note a failed write: tried again on the next flush, up to a limit.
    fn not_written(&self, path: &Path, error: &dyn std::fmt::Display) {
        self.entries.lock().retain_mut(|entry| {
            if !same_file(&entry.path, path) {
                return true;
            }
            entry.writing = false;
            entry.attempts += 1;
            if entry.attempts >= MAX_ATTEMPTS {
                tracing::warn!(path = %path.display(), %error, "giving up on writing edited tags");
            }
            entry.attempts < MAX_ATTEMPTS
        });
    }

    /// Write every queued file the engine has unloaded, each on its own
    /// thread so one large FLAC rewrite cannot stall the state pump.
    pub fn flush_ready(&self, current_path: Option<&str>, stopped: bool) {
        let loaded = current_path.filter(|_| !stopped).map(Path::new);
        let ready: Vec<PendingTagWrite> = self
            .entries
            .lock()
            .iter_mut()
            .filter(|entry| {
                !entry.writing && !loaded.is_some_and(|path| same_file(&entry.path, path))
            })
            .map(|entry| {
                entry.writing = true;
                entry.clone()
            })
            .collect();

        for entry in ready {
            let path = entry.path.clone();
            let queue = self.clone();
            let spawned =
                std::thread::Builder::new().name("auvyrix-tag-write".into()).spawn(move || {
                    if let Err(e) = queue.write_waiting(&entry.path) {
                        queue.not_written(&entry.path, &e);
                    }
                });
            if let Err(e) = spawned {
                self.not_written(&path, &e);
            }
        }
    }

    /// Write everything that is left, on this thread: the app is closing, and
    /// this queue is the only place these edits are. A file still being let go
    /// of is given a moment.
    pub fn flush_all(&self) {
        let entries = self.entries.lock().clone();
        for entry in entries {
            let mut result = self.write_waiting(&entry.path);
            for _ in 0..5 {
                if !matches!(result, Err(TagWriteError::InUse(_))) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
                result = self.write_waiting(&entry.path);
            }
            if let Err(e) = result {
                tracing::warn!(path = %entry.path.display(), error = %e, "an edit was lost on exit");
            }
        }
    }
}

/// Every tag the file carries, best first.
///
/// A file routinely carries more than one, and they do not agree about what
/// they contain. The primary tag is the container's native one — Vorbis
/// comments in FLAC, ID3v2 in MP3 — and leads, because it is the richer format
/// and the one current software writes. The others follow rather than being
/// discarded: plenty of MP3s in a real library carry a release year in their
/// ID3v1 tag and *only* there, because the tagger wrote a date frame ID3v2.3
/// does not define, or lofty's v2.3 date handling dropped it. Reading one tag
/// and stopping threw those years away — 115 of 294 files in one ordinary
/// folder — while the answer sat in the next tag along.
fn tag_sources(file: &lofty::file::TaggedFile) -> Vec<&lofty::tag::Tag> {
    let primary = file.primary_tag().map(|tag| tag.tag_type());
    let mut sources: Vec<&lofty::tag::Tag> = Vec::with_capacity(file.tags().len());
    sources.extend(file.primary_tag());
    // A file cannot carry two tags of one type, so the type identifies the
    // primary well enough to avoid reading it twice.
    sources.extend(file.tags().iter().filter(|tag| Some(tag.tag_type()) != primary));
    sources
}

/// The first answer any tag gives for one field.
///
/// Field by field rather than tag by tag: a file whose ID3v2 tag has a title
/// and no year, next to an ID3v1 tag with both, should yield the ID3v2 title
/// *and* the ID3v1 year. Picking one tag for everything would mean choosing
/// which half of the metadata to lose.
fn first<T>(
    sources: &[&lofty::tag::Tag],
    read: impl Fn(&lofty::tag::Tag) -> Option<T>,
) -> Option<T> {
    sources.iter().find_map(|tag| read(tag))
}

/// The ReplayGain values across all of a file's tags, field by field, like
/// every other field here.
fn replay_gain_from(sources: &[&lofty::tag::Tag]) -> ReplayGainTags {
    ReplayGainTags {
        track_gain_db: first(sources, |tag| {
            tag.get_string(ItemKey::ReplayGainTrackGain).and_then(replay_gain_db_from_text)
        }),
        track_peak: first(sources, |tag| {
            tag.get_string(ItemKey::ReplayGainTrackPeak).and_then(replay_peak_from_text)
        }),
        album_gain_db: first(sources, |tag| {
            tag.get_string(ItemKey::ReplayGainAlbumGain).and_then(replay_gain_db_from_text)
        }),
        album_peak: first(sources, |tag| {
            tag.get_string(ItemKey::ReplayGainAlbumPeak).and_then(replay_peak_from_text)
        }),
    }
}

/// What a file says about itself that playback has to show or act on.
///
/// Read in one pass: the engine wants both of these at the same moment — when
/// a decoder opens — and two probes of the same file to collect them would be
/// two parses of the same headers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlaybackFacts {
    /// The ReplayGain values the file declares, as written.
    pub replay: ReplayGainTags,
    /// Audio bitrate in kbps, as the container declares or lofty derives it,
    /// and 0 when it cannot be known. The *audio* rate, not the file's
    /// overall one: tags and embedded artwork are not part of what was
    /// encoded, and a size-over-duration figure counts them — a 320 kbps MP3
    /// carrying a cover reads as 326 that way, which is a number no encoder
    /// ever wrote.
    pub bitrate_kbps: u32,
}

/// Read what playback needs from `path`: the declared ReplayGain, and the
/// bitrate the badge shows.
///
/// The engine calls this when a track loads and again when it pre-opens the
/// next one: it needs these for the file actually playing — indexed or not —
/// so the library's copy is never consulted for playback.
///
/// Properties are read, unlike the rest of this module's cheap paths, because
/// the bitrate is one of them. That is a header parse (and, for an MP3 with no
/// Xing header, a scan for the last frame), paid once per track on the engine
/// thread, never on the output callback. An unreadable file gets the defaults:
/// no gain, no bitrate. A tag failure must never stop music from playing.
pub fn playback_facts(path: &Path) -> PlaybackFacts {
    let options = ParseOptions::new()
        .read_properties(true)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    match probe_file(path, options) {
        Ok(file) => PlaybackFacts {
            replay: replay_gain_from(&tag_sources(&file)),
            bitrate_kbps: file.properties().audio_bitrate().unwrap_or(0),
        },
        Err(_) => PlaybackFacts::default(),
    }
}

/// [`playback_facts`] for a FLAC that is not a file on disk. Reads the
/// metadata at the front and nothing past it.
pub fn playback_facts_from_flac(reader: impl std::io::Read + std::io::Seek) -> PlaybackFacts {
    let options =
        ParseOptions::new().read_properties(true).read_cover_art(false).max_junk_bytes(1024);
    let probe = Probe::with_file_type(std::io::BufReader::new(reader), FileType::Flac);
    match probe.options(options).read() {
        Ok(file) => PlaybackFacts {
            replay: replay_gain_from(&tag_sources(&file)),
            bitrate_kbps: file.properties().audio_bitrate().unwrap_or(0),
        },
        Err(_) => PlaybackFacts::default(),
    }
}

/// A ReplayGain gain as taggers write it: `-6.12 dB`, `+3.4 dB`, or a bare
/// number. Anything else — a word, an empty string, a number too large to be
/// a measurement — is no value. Outlandish-but-finite values are clamped by
/// the gain maths, not rejected here, so this stays a
/// parser and that stays the policy.
fn replay_gain_db_from_text(value: &str) -> Option<f32> {
    let text = value.trim();
    let text = text.strip_suffix("dB").or_else(|| text.strip_suffix("db")).unwrap_or(text);
    let gain: f32 = text.trim().parse().ok()?;
    gain.is_finite().then_some(gain)
}

/// A ReplayGain peak as written: a plain positive number. Zero and negative
/// values are not magnitudes, and a non-number is not a measurement; both
/// read as absent rather than poisoning the clipping cap.
/// (Written gain values are clamped in `dsp::replaygain`, where the bound
/// lives.)
fn replay_peak_from_text(value: &str) -> Option<f32> {
    let peak: f32 = value.trim().parse().ok()?;
    (peak.is_finite() && peak > 0.0).then_some(peak)
}

/// Parse the container, sniffing it first and falling back to its extension.
///
/// The sniff usually wins, and has to come first: an extension lies more often
/// than a magic number does. But a sniff can lose outright. Two MP3s in a real
/// library carry an ID3 tag followed by a stretch of junk whose first
/// sync-looking bytes are `FF F9` — a valid ADTS AAC sync, and an invalid MPEG
/// layer. Lofty reads the file as AAC on the strength of it, then fails on the
/// sample-rate index, and both files came back with no tags, no artwork and no
/// duration at all, which on screen is indistinguishable from an untagged file.
///
/// So when the sniffed parse fails and the extension names a *different*
/// container, the extension gets its turn. The original error is what surfaces
/// if that fails too: the sniff is still the better-informed guess, and
/// reporting the fallback's error would describe the wrong attempt.
fn probe_file(
    path: &Path,
    options: ParseOptions,
) -> Result<lofty::file::TaggedFile, lofty::error::LoftyError> {
    probe_as(path, FileType::from_path(path), options)
}

/// [`probe_file`], for a file whose name does not say what it is.
fn probe_as(
    path: &Path,
    named: Option<FileType>,
    options: ParseOptions,
) -> Result<lofty::file::TaggedFile, lofty::error::LoftyError> {
    let sniffed = Probe::open(path)?.options(options).guess_file_type()?;
    let guessed = sniffed.file_type();

    let error = match sniffed.read() {
        Ok(file) => return Ok(file),
        Err(e) => e,
    };

    match named {
        Some(from_ext) if Some(from_ext) != guessed => {
            Probe::open(path)?.options(options).set_file_type(from_ext).read().map_err(|_| error)
        }
        _ => Err(error),
    }
}

/// Separator between the values of a field a file tagged more than once.
const MULTI_VALUE_JOIN: &str = "; ";

/// Read every value of one field and join them, rather than keeping the first.
///
/// Two things make a field multi-valued, and both used to lose data here:
/// a container may store the key more than once (Vorbis comments, MP4 atoms),
/// and ID3v2.4 packs several values into *one* frame separated by NUL. The
/// second is the damaging one — `clean` drops control characters, so a frame
/// reading `Artist A\0Artist B` arrived as `Artist AArtist B`, a name belonging
/// to nobody that then grouped as its own artist.
///
/// Each value is cleaned and bounded individually, so one field cannot exceed
/// [`MAX_TAG_LEN`] per value; a dozen credited artists are a long string by
/// intent, not by attack.
///
/// What this deliberately does **not** do is split a multi-artist tag into
/// separate artists. The library groups on this string, so splitting changes
/// what an artist *is* — a decision with its own schema and its own screens,
/// not a side effect of reading a tag.
fn joined(tag: &lofty::tag::Tag, key: ItemKey) -> Option<String> {
    let values: Vec<String> = tag
        .get_strings(key)
        .flat_map(|value| value.split('\0'))
        .filter_map(|value| clean(Some(value)))
        .collect();

    if values.is_empty() {
        None
    } else {
        Some(values.join(MULTI_VALUE_JOIN))
    }
}

/// Trim, bound, and drop control characters from a tag string.
///
/// Returns `None` for anything that is empty once cleaned, so "tagged with a
/// space" and "untagged" are the same thing to the rest of the library.
fn clean(value: Option<&str>) -> Option<String> {
    let value = value?;
    let cleaned: String = value
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TAG_LEN)
        .collect::<String>()
        .trim()
        .to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// Pull a four-digit year out of whatever the date field holds — "1989",
/// "1989-06-12", "1989/06", or a free-text mess with a year in it.
fn year_from_text(value: &str) -> Option<i64> {
    let digits: String = value.chars().take_while(|c| c.is_ascii_digit()).collect();
    let year: i64 = digits.parse().ok()?;
    // Plausibility, not validation: 0 and 99999 are tag noise, not dates.
    (1000..=2999).contains(&year).then_some(year)
}

fn codec_name(file_type: FileType, path: &Path) -> String {
    match file_type {
        FileType::Flac => "flac".into(),
        FileType::Mpeg => "mp3".into(),
        FileType::Mp4 => mp4_codec_name(path),
        FileType::Wav => "wav".into(),
        FileType::Aiff => "aiff".into(),
        FileType::Vorbis => "vorbis".into(),
        FileType::Opus => "opus".into(),
        FileType::Aac => "aac".into(),
        // Lofty knows containers Symphonia cannot decode (APE, WavPack); the
        // scanner never offers those, but the extension is the honest answer
        // for anything else.
        _ => codec_from_extension(path),
    }
}

fn codec_from_extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// Which codec is actually inside an MP4 container.
///
/// `.m4a` is a container, not a codec: it carries AAC most of the time and
/// ALAC when the file is lossless. This used to answer `aac` for all of them,
/// so a lossless rip read as lossy in the library while the decoder reported
/// `alac` at playback — the row and the now-playing strip disagreed about the
/// same file.
///
/// `TaggedFile` does not carry the codec, so this reads the container a second
/// time as a concrete [`Mp4File`], parsing properties only. That cost falls on
/// MP4s alone, and only on a file the scan already decided to read. If the
/// parse fails or lofty does not recognise the codec, the honest answer is the
/// container: `m4a` is never wrong, where `aac` sometimes is.
fn mp4_codec_name(path: &Path) -> String {
    let probe = std::fs::File::open(path).ok().and_then(|mut file| {
        Mp4File::read_from(&mut file, ParseOptions::new().read_properties(true)).ok()
    });

    match probe.as_ref().map(|file| file.properties().codec()) {
        Some(Mp4Codec::AAC) => "aac".into(),
        Some(Mp4Codec::ALAC) => "alac".into(),
        Some(Mp4Codec::MP3) => "mp3".into(),
        Some(Mp4Codec::FLAC) => "flac".into(),
        _ => "m4a".into(),
    }
}

/// Whether an MP4-family container declares a video track.
///
/// `.mp4` names both a music video and an audio-only file (the latter usually
/// spelled `.m4a`), so the extension alone cannot tell the scanner to skip
/// videos without also skipping audio it could index. The container can: every
/// track carries an `hdlr` box in its `mdia`, and a video track's handler type
/// is `vide` where audio's is `soun`.
///
/// This walks box headers only — seeking past `mdat`, never reading it — so a
/// multi-gigabyte video costs a handful of seeks rather than a read. Box count
/// and depth are bounded, and anything unparseable answers `false`: an
/// inconclusive file stays indexed, because skipping playable audio on a guess
/// is worse than indexing one video whose boxes nobody wrote correctly.
pub(crate) fn mp4_has_video_track(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};

    fn walk(
        file: &mut std::fs::File,
        start: u64,
        end: u64,
        depth: usize,
        budget: &mut usize,
    ) -> bool {
        if depth > 8 || *budget == 0 {
            return false;
        }
        let mut offset = start;
        while offset + 8 <= end {
            *budget -= 1;
            if *budget == 0 {
                return false;
            }
            if file.seek(SeekFrom::Start(offset)).is_err() {
                return false;
            }
            let mut header = [0u8; 8];
            if file.read_exact(&mut header).is_err() {
                return false;
            }
            let size32 = u64::from(u32::from_be_bytes(header[0..4].try_into().unwrap_or([0; 4])));
            let box_type = &header[4..8];
            let (size, header_len) = match size32 {
                0 => (end - offset, 8u64),
                1 => {
                    let mut ext = [0u8; 8];
                    if file.read_exact(&mut ext).is_err() {
                        return false;
                    }
                    (u64::from_be_bytes(ext), 16u64)
                }
                n => (n, 8u64),
            };
            if size < header_len {
                return false;
            }
            let box_end = offset.saturating_add(size).min(end);
            let payload = offset + header_len;
            let is_container = matches!(
                box_type,
                b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"dinf"
            );
            if is_container {
                if walk(file, payload, box_end, depth + 1, budget) {
                    return true;
                }
            } else if box_type == b"hdlr" && payload + 12 <= box_end {
                // version/flags (4) + pre_defined (4) + handler_type (4).
                let mut hdlr = [0u8; 12];
                if file.seek(SeekFrom::Start(payload)).is_ok()
                    && file.read_exact(&mut hdlr).is_ok()
                    && &hdlr[8..12] == b"vide"
                {
                    return true;
                }
            }
            offset = box_end;
        }
        false
    }

    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let Ok(len) = file.metadata().map(|m| m.len()) else { return false };
    let mut budget = 8192usize;
    walk(&mut file, 0, len, 0, &mut budget)
}

/// Title to store when the file has none: the file stem, never the path.
pub fn title_from_path(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_audio_reads_as_untagged_rather_than_failing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("lying.flac");
        std::fs::write(&path, b"this is not a FLAC file").expect("writing");

        let tags = read(&path);
        assert!(tags.title.is_none(), "nothing may be invented for an unreadable file");
        assert_eq!(tags.codec, "flac", "the extension is the only honest guess left");
        assert_eq!(tags.duration, 0.0);
    }

    #[test]
    fn an_empty_file_reads_as_untagged() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("empty.mp3");
        std::fs::write(&path, b"").expect("writing");
        assert!(read(&path).title.is_none());
    }

    #[test]
    fn control_characters_and_padding_are_stripped() {
        assert_eq!(clean(Some("  Blue Monday\u{0}\u{0}  ")).as_deref(), Some("Blue Monday"));
        assert_eq!(clean(Some("A\tB")).as_deref(), Some("AB"));
    }

    #[test]
    fn a_saved_file_keeps_what_its_maker_wrote_and_gets_what_is_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("auvyrix-1.part");
        let samples: Vec<i16> = (0..20_000).map(|i| i as i16).collect();
        std::fs::write(&path, crate::stream::testing::flac(&samples)).expect("writing");
        let link = "https://archive.org/details/show";
        let mut tags = SavedTags {
            title: "Song".into(),
            album: "Show".into(),
            year: Some(1999),
            track_no: 3,
            track_total: 9,
            comment: vec![format!("Source: {link}"), "Licence: CC".into()],
            ..SavedTags::default()
        };
        write_saved(&path, "flac", &tags, None).expect("tagging");
        let first = read(&path);
        assert_eq!((first.track_no, first.year), (Some(3), Some(1999)));
        assert_eq!(first.comment, Some(format!("Source: {link} | Licence: CC")));

        // Again, as if the maker had written all that.
        tags.year = Some(2005);
        tags.comment.push("Recorded from: SBD".into());
        write_saved(&path, "flac", &tags, None).expect("tagging");
        let second = read(&path);
        assert_eq!(second.year, Some(1999), "the file knew its year");
        let comment = second.comment.expect("a comment");
        assert_eq!(comment, format!("Source: {link} | Licence: CC | Recorded from: SBD"));
    }

    #[test]
    fn a_whitespace_only_tag_is_the_same_as_no_tag() {
        assert_eq!(clean(Some("   ")), None);
        assert_eq!(clean(Some("")), None);
        assert_eq!(clean(None), None);
    }

    #[test]
    fn an_absurdly_long_tag_is_bounded() {
        let huge = "x".repeat(MAX_TAG_LEN * 10);
        let cleaned = clean(Some(&huge)).expect("non-empty");
        assert_eq!(cleaned.chars().count(), MAX_TAG_LEN);
    }

    #[test]
    fn a_year_is_taken_from_the_front_of_a_date() {
        assert_eq!(year_from_text("1989"), Some(1989));
        assert_eq!(year_from_text("1989-06-12"), Some(1989));
        assert_eq!(year_from_text("2024/01"), Some(2024));
        assert_eq!(year_from_text(""), None);
        assert_eq!(year_from_text("unknown"), None);
        assert_eq!(year_from_text("0"), None, "0 is tag noise, not a year");
        assert_eq!(year_from_text("99999"), None);
    }

    #[test]
    fn a_title_falls_back_to_the_file_stem_without_its_directory() {
        let path = Path::new("C:\\Music\\Album\\03 Temptation.flac");
        assert_eq!(title_from_path(path), "03 Temptation");
    }

    fn tag_with(key: ItemKey, values: &[&str]) -> lofty::tag::Tag {
        let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::Id3v2);
        for value in values {
            tag.push(lofty::tag::TagItem::new(
                key,
                lofty::tag::ItemValue::Text((*value).to_string()),
            ));
        }
        tag
    }

    /// The damaging case. ID3v2.4 separates several values inside one frame
    /// with NUL, and `clean` strips control characters — so the two artists
    /// used to arrive welded together as a name belonging to nobody.
    #[test]
    fn a_nul_separated_frame_becomes_separated_values_rather_than_one_welded_name() {
        let tag = tag_with(ItemKey::TrackArtist, &["Artist A\u{0}Artist B"]);
        assert_eq!(joined(&tag, ItemKey::TrackArtist).as_deref(), Some("Artist A; Artist B"));
    }

    #[test]
    fn a_field_stored_more_than_once_keeps_every_value() {
        let tag = tag_with(ItemKey::TrackArtist, &["Artist A", "Artist B"]);
        assert_eq!(joined(&tag, ItemKey::TrackArtist).as_deref(), Some("Artist A; Artist B"));
    }

    #[test]
    fn a_single_valued_field_is_unchanged_by_the_join() {
        let tag = tag_with(ItemKey::TrackArtist, &["New Order"]);
        assert_eq!(joined(&tag, ItemKey::TrackArtist).as_deref(), Some("New Order"));
    }

    #[test]
    fn empty_values_around_a_separator_do_not_become_empty_entries() {
        let tag = tag_with(ItemKey::TrackArtist, &["\u{0}Artist A\u{0}\u{0}", "   "]);
        assert_eq!(joined(&tag, ItemKey::TrackArtist).as_deref(), Some("Artist A"));

        let nothing = tag_with(ItemKey::TrackArtist, &["\u{0}", "  "]);
        assert_eq!(joined(&nothing, ItemKey::TrackArtist), None);
    }

    #[test]
    fn an_absent_field_reads_as_absent() {
        let tag = tag_with(ItemKey::TrackArtist, &["New Order"]);
        assert_eq!(joined(&tag, ItemKey::Genre), None);
    }

    /// A minimal but real MP3: an ID3v2.3 tag, one MPEG-1 Layer III frame, and
    /// an ID3v1 trailer — the shape of a great many files in a real library.
    ///
    /// Built byte by byte rather than checked in as a binary, so what it
    /// contains is readable in the test that depends on it.
    fn mp3_with_two_tags(dir: &Path, v2_artist: &str, v1_year: &str) -> std::path::PathBuf {
        mp3_with_tags(dir, v2_artist, v1_year, None)
    }

    fn mp3_with_tags(
        dir: &Path,
        v2_artist: &str,
        v1_year: &str,
        replay_gain_track: Option<&str>,
    ) -> std::path::PathBuf {
        let mut bytes: Vec<u8> = Vec::new();

        // --- ID3v2.3: one TPE1 (artist) frame and deliberately no date ---
        let mut payload = vec![0x00]; // ISO-8859-1
        payload.extend_from_slice(v2_artist.as_bytes());
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(b"TPE1");
        body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]); // frame flags
        body.extend_from_slice(&payload);

        // Optionally, a TXXX frame carrying REPLAYGAIN_TRACK_GAIN the way the
        // taggers that write it into MP3s do: encoding byte, description,
        // NUL, value.
        if let Some(gain) = replay_gain_track {
            let mut txxx = vec![0x00];
            txxx.extend_from_slice(b"REPLAYGAIN_TRACK_GAIN");
            txxx.push(0);
            txxx.extend_from_slice(gain.as_bytes());
            body.extend_from_slice(b"TXXX");
            body.extend_from_slice(&(txxx.len() as u32).to_be_bytes());
            body.extend_from_slice(&[0, 0]);
            body.extend_from_slice(&txxx);
        }

        bytes.extend_from_slice(b"ID3");
        bytes.extend_from_slice(&[3, 0, 0]); // v2.3, no flags
        let size = body.len() as u32;
        // Syncsafe: seven bits per byte.
        bytes.extend_from_slice(&[
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ]);
        bytes.extend_from_slice(&body);

        // --- audio: MPEG-1 Layer III, 44.1 kHz, 128 kbps, stereo ---
        // 144 * 128000 / 44100 = 417 bytes per frame including its four-byte
        // header. Several of them, because a parser confirms a sync word by
        // finding the next frame exactly where this one says it will be.
        for _ in 0..4 {
            bytes.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
            bytes.extend_from_slice(&[0u8; 413]);
        }

        // --- ID3v1: fixed 128-byte trailer, carrying the year v2 lacks ---
        let mut v1 = vec![0u8; 128];
        v1[..3].copy_from_slice(b"TAG");
        v1[3..3 + 5].copy_from_slice(b"Title");
        v1[93..93 + 4].copy_from_slice(v1_year.as_bytes());
        v1[127] = 0xff; // genre: none
        bytes.extend_from_slice(&v1);

        let path = dir.join("two-tags.mp3");
        std::fs::write(&path, &bytes).expect("writing the fixture");
        path
    }

    /// The regression that cost 115 of 294 files in one ordinary folder their
    /// release year: reading only the primary tag. The year was in the ID3v1
    /// tag the whole time, one tag along.
    #[test]
    fn a_field_missing_from_the_primary_tag_is_read_from_the_next_tag_along() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");

        let tags = read(&path);
        assert_eq!(tags.year, Some(1989), "the year is only in the ID3v1 tag");
        assert_eq!(
            tags.artist.as_deref(),
            Some("Unit"),
            "and the primary tag still wins where it has the field"
        );
    }

    /// Falling back must not mean overriding: where both tags have a field,
    /// the container's own tag is the better-informed one.
    #[test]
    fn the_primary_tag_wins_over_a_secondary_one_for_the_same_field() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "The Real Artist", "1989");

        // The ID3v1 trailer written above carries the title "Title"; ID3v2
        // carries none, so this also pins that the fallback is per field.
        let tags = read(&path);
        assert_eq!(tags.artist.as_deref(), Some("The Real Artist"));
        assert_eq!(tags.title.as_deref(), Some("Title"));
    }

    #[test]
    fn a_replaygain_gain_is_parsed_as_written_and_unknown_text_is_absent() {
        assert_eq!(replay_gain_db_from_text("-6.12 dB"), Some(-6.12));
        assert_eq!(replay_gain_db_from_text("+3.4 dB"), Some(3.4));
        assert_eq!(replay_gain_db_from_text("  -1.5  "), Some(-1.5));
        assert_eq!(replay_gain_db_from_text("loud"), None);
        assert_eq!(replay_gain_db_from_text(""), None);
        assert_eq!(replay_gain_db_from_text("NaN"), None, "NaN parses in Rust and means nothing");

        assert_eq!(replay_peak_from_text("0.999969"), Some(0.999969));
        assert_eq!(replay_peak_from_text("0"), None, "zero is not a magnitude");
        assert_eq!(replay_peak_from_text("-0.5"), None);
        assert_eq!(replay_peak_from_text("big"), None);
    }

    #[test]
    fn replaygain_keys_are_read_through_loftys_mapping() {
        let tag = tag_with(ItemKey::ReplayGainTrackGain, &["-6.12 dB"]);
        let tag2 = tag_with(ItemKey::ReplayGainAlbumGain, &["-5.00 dB"]);
        let values = replay_gain_from(&[&tag, &tag2]);
        assert_eq!(values.track_gain_db, Some(-6.12));
        assert_eq!(values.album_gain_db, Some(-5.0));
        assert_eq!(values.track_peak, None, "nothing was declared, so nothing is invented");
    }

    /// End to end through a real container: a TXXX frame in an ID3v2.3 tag,
    /// read back by both the scanner's reader and the engine's.
    #[test]
    fn a_replaygain_tag_in_a_real_mp3_reaches_both_readers() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_tags(dir.path(), "Unit", "1989", Some("-6.12 dB"));

        assert_eq!(read(&path).replay_gain.track_gain_db, Some(-6.12));
        assert_eq!(playback_facts(&path).replay.track_gain_db, Some(-6.12));
    }

    /// The bitrate the badge shows is the *audio* bitrate, read from the frame
    /// header — not the file's size over its duration.
    ///
    /// This fixture is the case that tells the two apart: four 128 kbps frames
    /// (1668 bytes of audio) wrapped in ID3v2 and ID3v1 tags, so size over
    /// duration would report something close to twice the truth. A real
    /// library makes the same mistake more quietly — an MP3 with a cover in it
    /// reads as 326 kbps instead of 320, a number no encoder ever wrote.
    #[test]
    fn the_bitrate_is_the_encoded_audios_own_not_the_files_size_over_its_duration() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_tags(dir.path(), "Unit", "1989", None);

        assert_eq!(playback_facts(&path).bitrate_kbps, 128, "the frame header declares 128 kbps");
    }

    /// The tag editor's write, end to end through a real MP3: every field it
    /// owns round-trips through [`read`], a cleared field reads back cleared,
    /// and a replacement cover becomes the file's only picture — then a
    /// removal leaves none.
    #[test]
    fn edited_tags_round_trip_through_a_real_mp3_including_art() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");

        // A tiny PNG, encoded in-test like the artwork module's fixtures.
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            8,
            8,
            image::Rgb([200, 30, 30]),
        ))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encoding the fixture cover");

        let edits = TagPatch {
            title: Some("Temptation".into()),
            artist: Some("New Order".into()),
            album: Some("Power, Corruption & Lies".into()),
            album_artist: Some("New Order".into()),
            genre: Some("Synth-pop".into()),
            composer: Some("Bernard Sumner".into()),
            comment: Some("edited in a test".into()),
            year: Some(Some(1983)),
            track_no: Some(Some(3)),
            disc_no: Some(Some(1)),
            art: ArtEdit::Replace(png),
        };
        write_tags(&path, &edits).expect("writing the edits");

        let read_back = read(&path);
        assert_eq!(read_back.title.as_deref(), Some("Temptation"));
        assert_eq!(read_back.artist.as_deref(), Some("New Order"));
        assert_eq!(read_back.album.as_deref(), Some("Power, Corruption & Lies"));
        assert_eq!(read_back.album_artist.as_deref(), Some("New Order"));
        assert_eq!(read_back.genre.as_deref(), Some("Synth-pop"));
        assert_eq!(read_back.composer.as_deref(), Some("Bernard Sumner"));
        assert_eq!(read_back.comment.as_deref(), Some("edited in a test"));
        assert_eq!(read_back.year, Some(1983));
        assert_eq!(read_back.track_no, Some(3));
        assert_eq!(read_back.disc_no, Some(1));
        assert!(read_back.art.is_some(), "the replacement cover is embedded");

        let cleared =
            TagPatch { comment: Some(String::new()), art: ArtEdit::Remove, ..TagPatch::default() };
        write_tags(&path, &cleared).expect("clearing the comment and cover");
        let read_back = read(&path);
        assert_eq!(read_back.comment, None, "an emptied field clears the tag");
        assert!(read_back.art.is_none(), "removing the cover leaves no picture");
        assert_eq!(read_back.title.as_deref(), Some("Temptation"), "untouched fields stay");
    }

    /// An MP4 container holds AAC or ALAC, and labelling both `aac` made a
    /// lossless rip read as lossy. A file that is not really an MP4 falls back
    /// to the container, which is never wrong.
    #[test]
    fn an_unreadable_mp4_is_labelled_by_its_container_not_guessed_as_aac() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("lying.m4a");
        std::fs::write(&path, b"not really an MP4").expect("writing");
        assert_eq!(mp4_codec_name(&path), "m4a");
    }

    fn png(edge: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(edge, edge, image::Rgb([9; 3])))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("encoding the fixture cover");
        out
    }

    fn flac_with(dir: &Path, items: &[(ItemKey, &str)]) -> PathBuf {
        let path = dir.join("song.flac");
        let samples: Vec<i16> = (0..20_000).map(|i| i as i16).collect();
        std::fs::write(&path, crate::stream::testing::flac(&samples)).expect("writing");
        let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::VorbisComments);
        for (key, value) in items {
            tag.push(lofty::tag::TagItem::new(*key, lofty::tag::ItemValue::Text((*value).into())));
        }
        let mut file = probe_file(&path, ParseOptions::new()).expect("reading");
        file.insert_tag(tag);
        file.save_to_path(&path, WriteOptions::default()).expect("tagging");
        path
    }

    fn genre(value: &str) -> TagPatch {
        TagPatch { genre: Some(value.into()), ..TagPatch::default() }
    }

    fn leftovers(dir: &Path) -> usize {
        let names = std::fs::read_dir(dir).expect("listing").flatten().map(|e| e.file_name());
        names.filter(|name| name.to_string_lossy().ends_with(".tmp")).count()
    }

    /// What the editor shows is a reading of the file. Saving one field used to
    /// write the reading of all the others back over them.
    #[test]
    fn changing_one_field_leaves_the_others_as_the_file_has_them() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = flac_with(
            dir.path(),
            &[
                (ItemKey::RecordingDate, "1989-06-12"),
                (ItemKey::Comment, "one\ntwo"),
                (ItemKey::TrackArtist, "Artist A"),
                (ItemKey::TrackArtist, "Artist B"),
            ],
        );
        write_tags(&path, &genre("Rock")).expect("writing");

        let file = probe_file(&path, ParseOptions::new()).expect("reading");
        let tag = file.primary_tag().expect("a tag");
        assert_eq!(tag.get_string(ItemKey::Genre), Some("Rock"));
        assert_eq!(tag.get_string(ItemKey::RecordingDate), Some("1989-06-12"));
        assert_eq!(tag.get_string(ItemKey::Comment), Some("one\ntwo"));
        assert_eq!(tag.get_strings(ItemKey::TrackArtist).count(), 2);
        assert_eq!(tag.get_string(ItemKey::TrackTitle), None, "no title was made up");
    }

    /// The ID3v1 trailer of this fixture holds a title and a year that the
    /// reader falls back to.
    #[test]
    fn a_cleared_field_does_not_come_back_from_another_tag() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        assert_eq!(read(&path).year, Some(1989));
        let patch =
            TagPatch { title: Some(String::new()), year: Some(None), ..TagPatch::default() };
        write_tags(&path, &patch).expect("writing");
        let tags = read(&path);
        assert_eq!((tags.title, tags.year), (None, None));
        assert_eq!(tags.artist.as_deref(), Some("Unit"));
    }

    #[test]
    fn a_cleared_track_number_takes_its_total_along_and_a_new_one_keeps_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        rewrite_file(&path, |file| {
            writable_primary(file)?.set_track_total(12);
            Ok(())
        })
        .expect("a total");
        let number = |n| TagPatch { track_no: Some(n), ..TagPatch::default() };

        write_tags(&path, &number(Some(3))).expect("numbering");
        assert_eq!((read(&path).track_no, read(&path).track_total), (Some(3), Some(12)));
        write_tags(&path, &number(None)).expect("clearing");
        assert_eq!((read(&path).track_no, read(&path).track_total), (None, None), "not 0/12");
    }

    /// The engine opens the next track ahead of time, so an album edited while
    /// it plays includes a file with a decoder on it.
    #[test]
    fn a_reader_that_has_the_file_open_keeps_the_bytes_it_opened() {
        use std::io::Read;
        let dir = tempfile::tempdir().expect("temp dir");
        let path = flac_with(dir.path(), &[]);
        let before = std::fs::read(&path).expect("reading");
        let mut open = std::fs::File::open(&path).expect("opening");

        write_tags(&path, &genre(&"x".repeat(400))).expect("writing");

        let mut seen = Vec::new();
        open.read_to_end(&mut seen).expect("reading on");
        assert!(seen == before, "the bytes under an open reader changed");
        assert_eq!(read(&path).genre.map(|g| g.len()), Some(400), "and the file has the edit");
        assert_eq!(leftovers(dir.path()), 0);
    }

    #[test]
    fn a_save_that_fails_leaves_the_file_as_it_was() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        let before = std::fs::read(&path).expect("reading");

        let bad_cover = TagPatch { art: ArtEdit::Replace(b"no picture".to_vec()), ..genre("Rock") };
        assert!(write_tags(&path, &bad_cover).is_err());
        let bad_year = TagPatch { year: Some(Some(12)), ..genre("Rock") };
        assert!(write_tags(&path, &bad_year).is_err());

        assert!(std::fs::read(&path).expect("reading") == before);
        assert_eq!(leftovers(dir.path()), 0);
    }

    /// A program that shares a file for reading only keeps it from being
    /// replaced. That is a reason to wait, not to fail.
    #[cfg(windows)]
    #[test]
    fn a_file_another_program_holds_is_written_once_it_lets_go() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .expect("holding");

        let pending = PendingTagWrites::default();
        assert_eq!(pending.submit(&path, genre("Rock"), false), Ok(true), "put off");
        assert_eq!(read(&path).genre, None);
        drop(held);
        pending.flush_all();
        assert_eq!(read(&path).genre.as_deref(), Some("Rock"));
        assert!(pending.entries.lock().is_empty());
    }

    #[test]
    fn edits_waiting_for_one_file_add_up() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        let pending = PendingTagWrites::default();
        let titled = TagPatch { title: Some("Edited".into()), ..genre("Rock") };
        assert_eq!(pending.submit(&path, titled, true), Ok(true));
        assert_eq!(pending.submit(&path, TagPatch::cover(png(8)), true), Ok(true));
        let shouted = PathBuf::from(path.to_string_lossy().to_uppercase());
        assert_eq!(pending.submit(&shouted, genre("Pop"), true), Ok(true));

        assert_eq!(read(&path).title.as_deref(), Some("Title"), "nothing is written yet");
        let mut shown = read(&path);
        pending.overlay(&path, &mut shown);
        assert_eq!(shown.title.as_deref(), Some("Edited"), "but the editor shows it");
        assert_eq!((shown.genre.as_deref(), shown.art.is_some()), (Some("Pop"), true));

        // Closing the app writes what is left.
        pending.flush_all();
        let written = read(&path);
        assert_eq!(written.title.as_deref(), Some("Edited"));
        assert_eq!((written.genre.as_deref(), written.art.is_some()), (Some("Pop"), true));
        assert_eq!(written.artist.as_deref(), Some("Unit"));
        assert!(pending.entries.lock().is_empty());
    }

    #[test]
    fn a_direct_save_takes_the_waiting_edit_with_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        let pending = PendingTagWrites::default();
        let first = TagPatch { title: Some("Edited".into()), ..genre("Rock") };
        pending.submit(&path, first, true).expect("queueing");
        assert_eq!(pending.submit(&path, genre("Pop"), false), Ok(false));
        assert!(pending.entries.lock().is_empty(), "nothing is left to undo it later");
        let tags = read(&path);
        assert_eq!((tags.title.as_deref(), tags.genre.as_deref()), (Some("Edited"), Some("Pop")));
    }

    /// The write thread was started for the first edit, and gets its turn after
    /// the second has been saved.
    #[test]
    fn a_late_write_does_not_undo_a_newer_save() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        let pending = PendingTagWrites::default();
        pending.submit(&path, genre("Rock"), true).expect("queueing");
        let turn = pending.turn.lock();
        pending.flush_ready(None, true);
        let saving = {
            let (pending, path) = (pending.clone(), path.clone());
            std::thread::spawn(move || pending.submit(&path, genre("Pop"), false))
        };
        drop(turn);
        assert_eq!(saving.join().expect("the save"), Ok(false));
        // Whichever went first, the write thread is done once it has had a turn.
        for _ in 0..20 {
            drop(pending.turn.lock());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(read(&path).genre.as_deref(), Some("Pop"));
        assert!(pending.entries.lock().is_empty());
    }

    #[test]
    fn a_queued_edit_lands_when_the_file_unloads() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = mp3_with_two_tags(dir.path(), "Unit", "1989");
        let pending = PendingTagWrites::default();
        pending.submit(&path, genre("Rock"), true).expect("queueing");
        pending.flush_ready(path.to_str(), false);
        assert_eq!(read(&path).genre, None, "still loaded");

        pending.flush_ready(Some("C:\\another.mp3"), false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !pending.entries.lock().is_empty() {
            assert!(std::time::Instant::now() < deadline, "the edit never landed");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(read(&path).genre.as_deref(), Some("Rock"));
    }

    #[test]
    fn a_comment_typed_on_two_lines_keeps_its_words_apart() {
        let patch = TagPatch { comment: Some("one\ntwo".into()), ..TagPatch::default() };
        assert_eq!(patch.sanitized().comment.as_deref(), Some("one two"));
    }
}
