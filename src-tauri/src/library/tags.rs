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
pub const TAG_REV: i64 = 3;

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

/// Read only the ReplayGain values from `path`.
///
/// The engine calls this when a track loads: it needs the gain for the file
/// actually playing — indexed or not — and must not pay for a full tag read
/// (properties, artwork bytes) to get four short strings. Properties are
/// switched off for the same reason. An unreadable file gets the defaults,
/// which is to say no gain, which is to say unity: a tag failure must never
/// stop music from playing.
pub fn replay_gain(path: &Path) -> ReplayGainTags {
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);
    match probe_file(path, options) {
        Ok(file) => replay_gain_from(&tag_sources(&file)),
        Err(_) => ReplayGainTags::default(),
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
    let sniffed = Probe::open(path)?.options(options).guess_file_type()?;
    let guessed = sniffed.file_type();

    let error = match sniffed.read() {
        Ok(file) => return Ok(file),
        Err(e) => e,
    };

    match FileType::from_path(path) {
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
        assert_eq!(replay_gain(&path).track_gain_db, Some(-6.12));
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
