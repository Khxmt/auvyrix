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

use std::path::Path;

use lofty::config::{ParseOptions, ParsingMode, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::ItemKey;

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
/// errors, and the caller falls back to a sidecar. Saving goes through
/// lofty's own rewrite, which streams through a temporary file rather than
/// truncating in place.
///
/// Callers must not use this on a file that is loaded for playback: even a
/// temp-file rewrite replaced over a streaming decoder's open handle risks
/// the decoder reading shifted bytes. `library::lyrics` defers the write
/// until the file has unloaded; this stays a plain "write it now".
pub(crate) fn write_embedded_lyrics(path: &Path, text: &str) -> Result<(), String> {
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    let mut file = probe_file(path, options).map_err(|e| e.to_string())?;

    if file.primary_tag_mut().is_none() {
        let tag_type = file.primary_tag_type();
        if !file.tag_support(tag_type).is_writable() {
            return Err(format!("{} cannot hold a lyrics tag", path.display()));
        }
        file.insert_tag(lofty::tag::Tag::new(tag_type));
    }

    let tag = file.primary_tag_mut().ok_or_else(|| "no writable tag".to_string())?;
    tag.remove_key(ItemKey::Lyrics);
    tag.remove_key(ItemKey::UnsyncLyrics);
    let inserted = tag.insert_text(ItemKey::Lyrics, text.to_string())
        || tag.insert_text(ItemKey::UnsyncLyrics, text.to_string());
    if !inserted {
        return Err(format!("{} cannot hold a lyrics tag", path.display()));
    }

    file.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// What the player’s tag editor (the main player’s ⋯ menu) overwrites in one
/// file. Text fields are the whole new value: an empty string clears the tag
/// rather than leaving the old one behind. `track_total`/`disc_total` are not
/// edited in the UI; they ride along from the library row so writing a track
/// number does not silently drop a declared “of 12” in containers that store
/// the pair together (ID3’s `TRCK`).
#[derive(Debug, Clone)]
pub struct EditedTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub composer: String,
    pub comment: String,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    pub track_total: Option<i64>,
    pub disc_no: Option<i64>,
    pub disc_total: Option<i64>,
    pub art: ArtEdit,
}

/// What happens to the embedded cover. `Replace` carries the chosen picture’s
/// bytes, already size-checked by the caller, so a deferred write (see
/// [`PendingTagWrites`]) does not depend on that file still existing.
#[derive(Debug, Clone, Default)]
pub enum ArtEdit {
    #[default]
    Keep,
    Remove,
    Replace(Vec<u8>),
}

impl EditedTags {
    /// Trim, strip control characters and bound every text field, the same
    /// treatment [`read`] gives a file written by other software. The editor’s
    /// values crossed the IPC bridge, so they are untrusted in exactly the
    /// same way.
    pub fn sanitized(mut self) -> Self {
        self.title = clean(Some(&self.title)).unwrap_or_default();
        self.artist = clean(Some(&self.artist)).unwrap_or_default();
        self.album = clean(Some(&self.album)).unwrap_or_default();
        self.album_artist = clean(Some(&self.album_artist)).unwrap_or_default();
        self.genre = clean(Some(&self.genre)).unwrap_or_default();
        self.composer = clean(Some(&self.composer)).unwrap_or_default();
        self.comment = clean(Some(&self.comment)).unwrap_or_default();
        // A cleared numeric field arrives as None; a typed zero is the same
        // answer, not track/disc/year zero, which no container means.
        if self.year == Some(0) {
            self.year = None;
        }
        if self.track_no == Some(0) {
            self.track_no = None;
        }
        if self.disc_no == Some(0) {
            self.disc_no = None;
        }
        self
    }

    /// Reject numbers no container can mean, before anything is written to
    /// the file or the database — a save must not half-land.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(year) = self.year {
            if !(1000..=2999).contains(&year) {
                return Err(format!("year {year} is not a plausible release year"));
            }
        }
        for (label, value) in [("track number", self.track_no), ("disc number", self.disc_no)] {
            if let Some(n) = value {
                if !(1..=99_999).contains(&n) {
                    return Err(format!("{label} {n} is out of range"));
                }
            }
        }
        Ok(())
    }
}

/// Write `edits` into `path`’s primary tag and save the file.
///
/// Mirrors [`write_embedded_lyrics`]: the primary tag is created when the
/// container has none but accepts one, every field is removed before it is
/// re-inserted so a stale secondary spelling cannot outrank the new value on
/// the next read, and an empty value clears the field. A field the container
/// cannot hold at all is an error rather than a silent drop — the editor
/// reports it instead of claiming a save that did not happen.
///
/// Callers must not use this on a file loaded for playback; queue it in
/// [`PendingTagWrites`] instead, for the same reason lyrics writes defer.
pub fn write_tags(path: &Path, edits: &EditedTags) -> Result<(), String> {
    edits.validate()?;
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    let mut file = probe_file(path, options).map_err(|e| e.to_string())?;

    if file.primary_tag_mut().is_none() {
        let tag_type = file.primary_tag_type();
        if !file.tag_support(tag_type).is_writable() {
            return Err(format!("{} cannot hold tags", path.display()));
        }
        file.insert_tag(lofty::tag::Tag::new(tag_type));
    }

    // The picture is validated before the tag is touched, so an unusable
    // image fails the save without rewriting the file minus its cover.
    let picture = match &edits.art {
        ArtEdit::Replace(bytes) => Some(picture_from_bytes(bytes)?),
        ArtEdit::Keep | ArtEdit::Remove => None,
    };

    let tag = file.primary_tag_mut().ok_or_else(|| "no writable tag".to_string())?;
    set_text(tag, ItemKey::TrackTitle, &edits.title)?;
    set_text(tag, ItemKey::TrackArtist, &edits.artist)?;
    set_text(tag, ItemKey::AlbumTitle, &edits.album)?;
    set_text(tag, ItemKey::AlbumArtist, &edits.album_artist)?;
    set_text(tag, ItemKey::Genre, &edits.genre)?;
    set_text(tag, ItemKey::Composer, &edits.composer)?;
    set_text(tag, ItemKey::Comment, &edits.comment)?;

    // Year is read back from `Year` first and `RecordingDate` second (see
    // `read_inner`), so both spellings go before the new one is written.
    tag.remove_key(ItemKey::Year);
    tag.remove_key(ItemKey::RecordingDate);
    if let Some(year) = edits.year {
        if !tag.insert_text(ItemKey::RecordingDate, year.to_string()) {
            return Err(format!("{} cannot hold a year tag", path.display()));
        }
    }

    match edits.track_no {
        Some(n) => tag.set_track(u32::try_from(n).map_err(|_| "track number out of range")?),
        None => tag.remove_track(),
    }
    match edits.track_total {
        Some(n) if n > 0 => {
            tag.set_track_total(u32::try_from(n).map_err(|_| "track total out of range")?)
        }
        _ => {}
    }
    match edits.disc_no {
        Some(n) => tag.set_disk(u32::try_from(n).map_err(|_| "disc number out of range")?),
        None => tag.remove_disk(),
    }
    match edits.disc_total {
        Some(n) if n > 0 => {
            tag.set_disk_total(u32::try_from(n).map_err(|_| "disc total out of range")?)
        }
        _ => {}
    }

    if !matches!(edits.art, ArtEdit::Keep) {
        set_tag_picture(tag, picture);
    }

    file.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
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
/// for them. Shared by [`write_tags`] and [`write_artwork`] so both fail the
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

/// Write only the cover art into `path`’s primary tag, leaving every text
/// field exactly as the file declares it.
///
/// The album-wide half of an auto art search: applying a matched cover to
/// every track of an album must not rewrite those files’ other tags from a
/// read-back snapshot (joined multi-values and a filename-stem title would
/// otherwise be baked in as if declared). `Keep` is a no-op. Callers must
/// not use this on a file loaded for playback; queue a full
/// [`EditedTags`] edit for that one instead (see [`PendingTagWrites`]).
pub fn write_artwork(path: &Path, art: &ArtEdit) -> Result<(), String> {
    if matches!(art, ArtEdit::Keep) {
        return Ok(());
    }
    let picture = match art {
        ArtEdit::Replace(bytes) => Some(picture_from_bytes(bytes)?),
        ArtEdit::Keep | ArtEdit::Remove => None,
    };
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    let mut file = probe_file(path, options).map_err(|e| e.to_string())?;

    if file.primary_tag_mut().is_none() {
        let tag_type = file.primary_tag_type();
        if !file.tag_support(tag_type).is_writable() {
            return Err(format!("{} cannot hold tags", path.display()));
        }
        file.insert_tag(lofty::tag::Tag::new(tag_type));
    }

    let tag = file.primary_tag_mut().ok_or_else(|| "no writable tag".to_string())?;
    set_tag_picture(tag, picture);
    file.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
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
/// UI reflects it at once; only the file rewrite defers, because rewriting a
/// tag header under the streaming decoder would shift the audio bytes under
/// it. The state pump calls [`flush_ready`](Self::flush_ready) when the
/// engine’s track changes; entries for unloaded files are written on their
/// own threads, with bounded retries like the lyrics queue.
#[derive(Debug, Default, Clone)]
pub struct PendingTagWrites {
    entries: std::sync::Arc<std::sync::Mutex<Vec<PendingTagWrite>>>,
}

#[derive(Debug)]
struct PendingTagWrite {
    path: std::path::PathBuf,
    edits: EditedTags,
    attempts: u8,
}

impl PendingTagWrites {
    /// Queue (or replace) the pending edit for one file.
    pub fn queue(&self, path: std::path::PathBuf, edits: EditedTags) {
        let mut queue = self.entries.lock().expect("pending tag writes lock");
        queue.retain(|entry| entry.path != path);
        queue.push(PendingTagWrite { path, edits, attempts: 0 });
    }

    /// Write every queued file the engine has unloaded, each on its own
    /// thread so one large FLAC rewrite cannot stall the state pump.
    pub fn flush_ready(&self, current_path: Option<&str>, stopped: bool) {
        let ready: Vec<PendingTagWrite> = {
            let mut queue = self.entries.lock().expect("pending tag writes lock");
            let mut taken = Vec::new();
            let mut kept = Vec::new();
            for entry in queue.drain(..) {
                let unloaded = stopped
                    || current_path.is_none_or(|current| {
                        !entry.path.to_string_lossy().eq_ignore_ascii_case(current)
                    });
                if unloaded {
                    taken.push(entry);
                } else {
                    kept.push(entry);
                }
            }
            *queue = kept;
            taken
        };

        for mut entry in ready {
            let entries = std::sync::Arc::clone(&self.entries);
            let write_path = entry.path.clone();
            let write_edits = entry.edits.clone();
            let attempts = entry.attempts;
            let spawned = std::thread::Builder::new()
                .name("auvyrix-tag-write".into())
                .spawn(move || match write_tags(&write_path, &write_edits) {
                    Ok(()) => {
                        tracing::info!(path = %write_path.display(), "edited tags written into file");
                    }
                    Err(e) => {
                        if attempts + 1 < 3 {
                            entries
                                .lock()
                                .expect("pending tag writes lock")
                                .push(PendingTagWrite {
                                    path: write_path.clone(),
                                    edits: write_edits,
                                    attempts: attempts + 1,
                                });
                        } else {
                            tracing::warn!(path = %write_path.display(), error = %e, "giving up on writing edited tags");
                        }
                    }
                });
            if spawned.is_err() {
                entry.attempts += 1;
                if entry.attempts < 3 {
                    self.entries.lock().expect("pending tag writes lock").push(entry);
                }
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

        let edits = EditedTags {
            title: "Temptation".into(),
            artist: "New Order".into(),
            album: "Power, Corruption & Lies".into(),
            album_artist: "New Order".into(),
            genre: "Synth-pop".into(),
            composer: "Bernard Sumner".into(),
            comment: "edited in a test".into(),
            year: Some(1983),
            track_no: Some(3),
            track_total: Some(8),
            disc_no: Some(1),
            disc_total: None,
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
        assert_eq!(read_back.track_total, Some(8), "the declared total survives the write");
        assert_eq!(read_back.disc_no, Some(1));
        assert!(read_back.art.is_some(), "the replacement cover is embedded");

        let cleared = EditedTags { comment: String::new(), art: ArtEdit::Remove, ..edits.clone() };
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
}
