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

use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::FileType;
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::ItemKey;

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
    pub disc_no: Option<i64>,
    /// Seconds. 0 when the container declares no duration.
    pub duration: f64,
    pub sample_rate: i64,
    /// Significant bits, or 0 where the format does not define one (lossy).
    pub bit_depth: i64,
    pub channels: i64,
    /// Short lowercase name, from the container rather than the extension
    /// where the two disagree.
    pub codec: String,
    pub art: Option<Vec<u8>>,
}

/// Read what `path` declares about itself.
///
/// Never fails: an unparseable file comes back as [`TrackTags::default`] with
/// the codec guessed from the extension, which is exactly what the scanner
/// should store for it.
pub fn read(path: &Path) -> TrackTags {
    match read_inner(path) {
        Some(tags) => tags,
        None => TrackTags { codec: codec_from_extension(path), ..TrackTags::default() },
    }
}

fn read_inner(path: &Path) -> Option<TrackTags> {
    // Relaxed parsing: a frame with a bad length or an unknown version should
    // yield the fields that did parse, not discard the file. `max_junk_bytes`
    // bounds how far lofty will hunt for a frame header in a file that is not
    // really the format its extension claims.
    let options = ParseOptions::new()
        .read_properties(true)
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(1024);

    let file = Probe::open(path).ok()?.options(options).guess_file_type().ok()?.read().ok()?;

    let properties = file.properties();
    let mut out = TrackTags {
        duration: properties.duration().as_secs_f64(),
        sample_rate: properties.sample_rate().unwrap_or(0).into(),
        bit_depth: properties.bit_depth().unwrap_or(0).into(),
        channels: properties.channels().unwrap_or(0).into(),
        codec: codec_name(file.file_type(), path),
        ..TrackTags::default()
    };

    // `primary_tag` is the container's native tag (Vorbis comments in FLAC,
    // ID3v2 in MP3); `first_tag` picks up a file that only carries a foreign
    // one, such as ID3v2 glued onto a FLAC.
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else { return Some(out) };

    out.title = clean(tag.title().as_deref());
    out.artist = clean(tag.artist().as_deref());
    out.album = clean(tag.album().as_deref());
    out.genre = clean(tag.genre().as_deref());
    out.album_artist = clean(tag.get_string(ItemKey::AlbumArtist));
    out.track_no = tag.track().map(i64::from);
    out.disc_no = tag.disk().map(i64::from);
    out.year = tag
        .get_string(ItemKey::Year)
        .and_then(year_from_text)
        .or_else(|| tag.get_string(ItemKey::RecordingDate).and_then(year_from_text));

    // First picture only, and only if it is a plausible size. A file may carry
    // a dozen (front, back, every booklet page); the library shows one.
    out.art = tag
        .pictures()
        .iter()
        .find(|p| !p.data().is_empty() && p.data().len() <= MAX_ART_BYTES)
        .map(|p| p.data().to_vec());

    Some(out)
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
        FileType::Mp4 => "aac".into(),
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
}
