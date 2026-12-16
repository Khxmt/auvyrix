//! Artwork: find a picture for a track, and cache a thumbnail of it.
//!
//! The cache is keyed by a hash of the **picture bytes**, not by track or
//! album. Two consequences, both wanted: every track of an album that embeds
//! the same cover shares one thumbnail file, and re-tagging a file with the
//! same art is free on rescan. A key is a 16-character hex string and the file
//! beside it is `<key>.jpg`.
//!
//! Decoding cover art means handing a parser bytes written by someone else, so
//! the order here is deliberate: reject on size **before** decode, cap the
//! decoder's dimensions and allocation, and only then resize. A 70000×70000
//! PNG that unpacks to 19 GB is a 60 KB file on disk — the size check alone
//! would let it through, which is why the decoder limits are not optional.

use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{ImageReader, Limits};

use super::tags::MAX_ART_BYTES;

/// Edge length of a cached thumbnail, in pixels. Big enough for a 2x album
/// grid tile; small enough that 10k of them is tens of megabytes.
const THUMB_EDGE: u32 = 320;

/// JPEG quality for cached thumbnails. Visually clean at this size, and about
/// a third the bytes of quality 95.
const THUMB_QUALITY: u8 = 82;

/// Hard ceiling on the dimensions of a picture the decoder will unpack, and on
/// what it may allocate doing so. Cover art is square and small; anything past
/// this is either a mistake or an attack.
const MAX_ART_EDGE: u32 = 12_000;
const MAX_ART_ALLOC: u64 = 256 * 1024 * 1024;

/// File names checked for folder artwork, in order of preference. Matched
/// case-insensitively, since a directory written on another system may hold
/// `Folder.JPG`.
const FOLDER_ART_NAMES: [&str; 6] =
    ["cover", "folder", "front", "album", "albumart", "albumartsmall"];

/// Extensions accepted for folder artwork — the two the decoder is built with.
const FOLDER_ART_EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];

/// Where thumbnails live. One flat directory: the keys are hashes, so there is
/// nothing to nest by, and a flat directory of a few thousand files is fine on
/// NTFS.
pub fn cache_dir(app_cache: &Path) -> PathBuf {
    app_cache.join("artwork")
}

/// Hash picture bytes into a cache key.
///
/// FNV-1a, not a cryptographic hash. This is a cache key for the user's own
/// files: a collision shows the wrong cover, it does not cross a trust
/// boundary, and nothing authenticates on it. The property that matters is
/// that it is **stable across runs and builds**, which rules out
/// `DefaultHasher` — its seed is explicitly not guaranteed between releases,
/// so every upgrade would orphan the whole cache.
pub fn art_key(bytes: &[u8]) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x100_0000_01b3;
    let mut hash = OFFSET;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    // Length is mixed in as well, so two files that differ only by trailing
    // padding cannot collide on content alone.
    hash ^= bytes.len() as u64;
    hash = hash.wrapping_mul(PRIME);
    format!("{hash:016x}")
}

/// Look for a picture next to a track, when the file embeds none.
///
/// Only the track's own directory is searched, and only for the handful of
/// conventional names: walking upwards would attach a compilation's cover to
/// everything below it, and accepting any image would attach a photo of the
/// band's van.
pub fn folder_art(track_path: &Path) -> Option<Vec<u8>> {
    let dir = track_path.parent()?;
    let entries = std::fs::read_dir(dir).ok()?;

    let mut best: Option<(usize, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str())?.to_ascii_lowercase();
        let ext =
            path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
        if !FOLDER_ART_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let Some(rank) = FOLDER_ART_NAMES.iter().position(|n| *n == stem) else { continue };
        // Size is checked here, before the file is read into memory at all.
        if entry.metadata().map(|m| m.len() as usize > MAX_ART_BYTES).unwrap_or(true) {
            continue;
        }
        if best.as_ref().is_none_or(|(best_rank, _)| rank < *best_rank) {
            best = Some((rank, path));
        }
    }

    std::fs::read(best?.1).ok()
}

/// Write a thumbnail of `bytes` into the cache and return its key.
///
/// Returns `None` when the bytes are not a picture this build can decode, or
/// are past the size and dimension limits — a track with unusable art is a
/// track with no art, not a failed scan.
///
/// A key already present in the cache is returned without decoding anything,
/// which is what makes a rescan of an unchanged library nearly free.
pub fn cache_thumbnail(cache_dir: &Path, bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() > MAX_ART_BYTES {
        return None;
    }

    let key = art_key(bytes);
    let target = cache_dir.join(format!("{key}.jpg"));
    if target.is_file() {
        return Some(key);
    }

    let thumbnail = render_thumbnail(bytes)?;

    std::fs::create_dir_all(cache_dir).ok()?;
    // Write beside the target and rename: a thumbnail half-written when the
    // app is killed must not be served as a valid cache entry on next launch.
    let temp = cache_dir.join(format!("{key}.jpg.tmp"));
    std::fs::write(&temp, &thumbnail).ok()?;
    match std::fs::rename(&temp, &target) {
        Ok(()) => Some(key),
        Err(_) => {
            // Another scan thread won the race with identical content; its
            // file is as good as ours.
            let _ = std::fs::remove_file(&temp);
            target.is_file().then_some(key)
        }
    }
}

/// Decode, square-crop-free resize, and re-encode as JPEG.
///
/// The aspect ratio is preserved — a non-square cover stays non-square rather
/// than being stretched; the UI decides how to fit the tile.
fn render_thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;

    // The limits are what stand between a decompression bomb and the heap:
    // a 60 KB PNG can declare 70000x70000 pixels, which the byte-size check
    // above passes and the decoder would otherwise try to allocate.
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_ART_EDGE);
    limits.max_image_height = Some(MAX_ART_EDGE);
    limits.max_alloc = Some(MAX_ART_ALLOC);
    reader.limits(limits);

    let image = reader.decode().ok()?;
    // `thumbnail` is a cheap pre-scale; Lanczos3 on the result keeps the text
    // on an album cover readable at tile size.
    let scaled = if image.width() > THUMB_EDGE * 2 || image.height() > THUMB_EDGE * 2 {
        image.thumbnail(THUMB_EDGE, THUMB_EDGE)
    } else {
        image.resize(THUMB_EDGE, THUMB_EDGE, FilterType::Lanczos3)
    };

    // Alpha is dropped: the output is JPEG, and a transparent cover on a dark
    // UI would otherwise come out with black fringing from premultiplication.
    let rgb = scaled.to_rgb8();
    let mut out: Vec<u8> = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(
        std::io::Cursor::new(&mut out),
        THUMB_QUALITY,
    );
    image::DynamicImage::ImageRgb8(rgb).write_with_encoder(encoder).ok()?;
    Some(out)
}

/// Absolute path of a cached thumbnail, for the UI to load through the asset
/// protocol. `None` for a key that is not a plain hex key — the key reaches
/// this function from the webview, and `..\\..\\` must never become a path.
pub fn thumbnail_path(cache_dir: &Path, key: &str) -> Option<PathBuf> {
    if key.len() != 16 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let path = cache_dir.join(format!("{key}.jpg"));
    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat;

    /// A tiny PNG, encoded in-test so no binary fixture is committed.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut buffer = image::RgbImage::new(width, height);
        for (x, y, pixel) in buffer.enumerate_pixels_mut() {
            *pixel = image::Rgb([(x % 256) as u8, (y % 256) as u8, 128]);
        }
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(buffer)
            .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
            .expect("encoding the fixture");
        out
    }

    #[test]
    fn the_key_is_stable_and_content_addressed() {
        let a = png(8, 8);
        assert_eq!(art_key(&a), art_key(&a.clone()), "same bytes, same key");
        assert_ne!(art_key(&a), art_key(&png(9, 9)), "different bytes, different key");
        // Pinned: changing the hash would silently orphan every user's cache,
        // so it is a published format, not an implementation detail.
        assert_eq!(art_key(b"auvyrix"), "7afe30e3ddddec02");
        assert_eq!(art_key(b""), "af63bd4c8601b7df");
    }

    #[test]
    fn a_thumbnail_is_cached_once_and_reused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = cache_dir(dir.path());
        let bytes = png(600, 600);

        let key = cache_thumbnail(&cache, &bytes).expect("first cache write");
        let path = thumbnail_path(&cache, &key).expect("thumbnail on disk");
        let written = std::fs::metadata(&path).expect("metadata").modified().expect("mtime");

        let again = cache_thumbnail(&cache, &bytes).expect("second call");
        assert_eq!(again, key, "same art must reuse the same key");
        assert_eq!(
            std::fs::metadata(&path).expect("metadata").modified().expect("mtime"),
            written,
            "a cache hit must not rewrite the file"
        );
    }

    #[test]
    fn a_thumbnail_is_scaled_down_and_is_a_jpeg() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = cache_dir(dir.path());
        let key = cache_thumbnail(&cache, &png(1400, 700)).expect("cache write");
        let path = thumbnail_path(&cache, &key).expect("thumbnail");

        let decoded = image::open(&path).expect("decoding the thumbnail");
        assert!(decoded.width() <= THUMB_EDGE && decoded.height() <= THUMB_EDGE, "not scaled down");
        // Aspect ratio preserved: 2:1 in, 2:1 out.
        assert_eq!(decoded.width(), THUMB_EDGE);
        assert_eq!(decoded.height(), THUMB_EDGE / 2);
        assert_eq!(
            image::ImageReader::open(&path).expect("reader").format(),
            Some(ImageFormat::Jpeg)
        );
    }

    #[test]
    fn bytes_that_are_not_an_image_are_no_art_rather_than_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = cache_dir(dir.path());
        assert!(cache_thumbnail(&cache, b"not an image at all").is_none());
        assert!(cache_thumbnail(&cache, b"").is_none());
    }

    #[test]
    fn a_picture_past_the_byte_limit_is_rejected_before_decoding() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = cache_dir(dir.path());
        let oversized = vec![0u8; MAX_ART_BYTES + 1];
        assert!(cache_thumbnail(&cache, &oversized).is_none());
    }

    #[test]
    fn a_thumbnail_key_from_the_webview_cannot_escape_the_cache_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = cache_dir(dir.path());
        std::fs::create_dir_all(&cache).expect("cache dir");
        std::fs::write(cache.join("secret.jpg"), b"x").expect("decoy");

        for key in ["..\\..\\secret", "../../etc/passwd", "secret", "ZZZZZZZZZZZZZZZZ", ""] {
            assert!(thumbnail_path(&cache, key).is_none(), "key {key:?} must be refused");
        }
    }

    #[test]
    fn folder_art_prefers_cover_and_ignores_unrelated_images() {
        let dir = tempfile::tempdir().expect("temp dir");
        let track = dir.path().join("01.flac");
        std::fs::write(&track, b"x").expect("track");
        std::fs::write(dir.path().join("band-photo.png"), png(4, 4)).expect("decoy");
        std::fs::write(dir.path().join("folder.png"), png(5, 5)).expect("folder art");
        std::fs::write(dir.path().join("cover.png"), png(6, 6)).expect("cover art");

        let found = folder_art(&track).expect("art beside the track");
        assert_eq!(found, png(6, 6), "cover must win over folder");
    }

    #[test]
    fn a_directory_with_no_conventional_art_yields_none() {
        let dir = tempfile::tempdir().expect("temp dir");
        let track = dir.path().join("01.flac");
        std::fs::write(&track, b"x").expect("track");
        std::fs::write(dir.path().join("scan001.png"), png(4, 4)).expect("decoy");
        assert!(folder_art(&track).is_none());
    }
}
