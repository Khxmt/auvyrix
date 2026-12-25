//! Artwork: find a picture for a track, and cache a thumbnail of it.
//!
//! The cache is keyed by a hash of the **picture bytes**, not by track or
//! album. Two consequences, both wanted: every track of an album that embeds
//! the same cover shares one thumbnail file, and re-tagging a file with the
//! same art is free on rescan. A key is a 16-character hex string, and two
//! renditions sit beside it: `<key>.jpg` at 320px for browse screens, and
//! `<key>_720.jpg` at 720px for the player, whose hero cover renders far
//! larger than any grid tile — at 125% display scaling it needs ~525 device
//! pixels, so the 320px thumb upscaled read as blur there.
//!
//! Decoding cover art means handing a parser bytes written by someone else, so
//! the order here is deliberate: reject on size **before** decode, cap the
//! decoder's dimensions and allocation, and only then resize. A 70000×70000
//! PNG that unpacks to 19 GB is a 60 KB file on disk — the size check alone
//! would let it through, which is why the decoder limits are not optional.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use image::imageops::FilterType;
use image::{ImageReader, Limits};
use parking_lot::Mutex;

use super::tags::MAX_ART_BYTES;

/// Edge length of a cached thumbnail, in pixels. Big enough for a 2x album
/// grid tile; small enough that 10k of them is tens of megabytes.
const THUMB_EDGE: u32 = 320;

/// Edge length of the large rendition, for the player screen. The hero cover
/// renders at up to 420 CSS px (`PlayerView`), so 720px keeps it sharp to
/// ~170% display scaling, and the flanking covers (rendered at 88% of that)
/// to ~195%. Past that the player edge cap, not the source, is the limit.
const LARGE_EDGE: u32 = 720;

/// JPEG quality for cached thumbnails. Visually clean at this size, and about
/// a third the bytes of quality 95.
const THUMB_QUALITY: u8 = 82;

/// JPEG quality for the large rendition. Same reasoning as the thumbnail;
/// at 720px a photographic cover is still only ~100–200 KB.
const LARGE_QUALITY: u8 = 82;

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

/// Width and height, read from the header without decoding the picture.
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    reader.into_dimensions().ok()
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
        // One name that is not Unicode is no reason to give up on the others.
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        let stem = stem.to_ascii_lowercase();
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
/// Both renditions (320px and 720px) are written from one decode. Returns
/// `None` when the bytes are not a picture this build can decode, or are past
/// the size and dimension limits — a track with unusable art is a track with
/// no art, not a failed scan. A failed *large* rendition never fails the
/// key: the 320px thumb is the primary rendition, and the sized path falls
/// back to it.
///
/// A key with both renditions already present is returned without decoding
/// anything, which is what makes a rescan of an unchanged library nearly
/// free. (A pre-720 cache holds only the thumb, so the first rescan after
/// the rendition landed decodes once per distinct cover and writes the
/// missing large files — that rescan is forced by the `TAG_REV` bump that
/// accompanied it.)
pub fn cache_thumbnail(cache_dir: &Path, bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() > MAX_ART_BYTES {
        return None;
    }

    let key = art_key(bytes);
    let thumb_target = cache_dir.join(format!("{key}.jpg"));
    let large_target = cache_dir.join(format!("{key}_{LARGE_EDGE}.jpg"));
    let have_thumb = thumb_target.is_file();
    let have_large = large_target.is_file();
    if have_thumb && have_large {
        return Some(key);
    }

    let Some(image) = decode_picture(bytes) else {
        // Undecodable bytes, but a valid thumb is already cached under this
        // key (it got there by decoding successfully once) — serve that.
        return have_thumb.then_some(key);
    };

    std::fs::create_dir_all(cache_dir).ok()?;

    if !have_thumb {
        let rendered = encode_rendition(&image, THUMB_EDGE, THUMB_QUALITY)?;
        if !write_cache_file(&thumb_target, &rendered) && !thumb_target.is_file() {
            return None;
        }
    }
    if !have_large {
        // Best effort: see the doc comment. `thumbnail_path_sized` falls
        // back to the thumb, so a missing large file degrades to the old
        // behaviour rather than to no art.
        if let Some(rendered) = encode_rendition(&image, LARGE_EDGE, LARGE_QUALITY) {
            let _ = write_cache_file(&large_target, &rendered);
        }
    }

    thumb_target.is_file().then_some(key)
}

fn shown() -> &'static Mutex<HashSet<String>> {
    static SHOWN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SHOWN.get_or_init(Default::default)
}

/// [`cache_thumbnail`] for a cover no table names, which is kept until the app
/// closes: one on the Discover page, or one the tag editor is showing before it
/// is saved. A scan can end at any moment, and its sweep would delete them from
/// under the page.
pub fn cache_unlisted_thumbnail(cache_dir: &Path, bytes: &[u8]) -> Option<String> {
    // Before the file is there, so that no sweep finds it unclaimed.
    shown().lock().insert(art_key(bytes));
    cache_thumbnail(cache_dir, bytes)
}

/// Write `bytes` beside `target` and rename over it: a file half-written
/// when the app is killed must not be served as a valid cache entry on next
/// launch. Returns false when the write or rename failed; a rename that
/// loses a race with an identical write from another scan thread still
/// counts as success if the target is there.
fn write_cache_file(target: &Path, bytes: &[u8]) -> bool {
    let temp = target.with_extension("jpg.tmp");
    if std::fs::write(&temp, bytes).is_err() {
        return false;
    }
    match std::fs::rename(&temp, target) {
        Ok(()) => true,
        Err(_) => {
            let _ = std::fs::remove_file(&temp);
            target.is_file()
        }
    }
}

/// Decode a picture under the size and dimension limits.
fn decode_picture(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;

    // The limits are what stand between a decompression bomb and the heap:
    // a 60 KB PNG can declare 70000x70000 pixels, which the byte-size check
    // above passes and the decoder would otherwise try to allocate.
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_ART_EDGE);
    limits.max_image_height = Some(MAX_ART_EDGE);
    limits.max_alloc = Some(MAX_ART_ALLOC);
    reader.limits(limits);

    reader.decode().ok()
}

/// Resize to fit `edge` and re-encode as JPEG at `quality`.
///
/// The aspect ratio is preserved — a non-square cover stays non-square rather
/// than being stretched; the UI decides how to fit the tile.
fn encode_rendition(image: &image::DynamicImage, edge: u32, quality: u8) -> Option<Vec<u8>> {
    // `thumbnail` is a cheap pre-scale; Lanczos3 on the result keeps the text
    // on an album cover readable at tile size.
    let scaled = if image.width() > edge * 2 || image.height() > edge * 2 {
        image.thumbnail(edge, edge)
    } else {
        image.resize(edge, edge, FilterType::Lanczos3)
    };

    // Alpha is dropped: the output is JPEG, and a transparent cover on a dark
    // UI would otherwise come out with black fringing from premultiplication.
    let rgb = scaled.to_rgb8();
    let mut out: Vec<u8> = Vec::new();
    let encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::Cursor::new(&mut out), quality);
    image::DynamicImage::ImageRgb8(rgb).write_with_encoder(encoder).ok()?;
    Some(out)
}

/// A picture to put inside a saved file: as it is when it is of ordinary size,
/// smaller when it is not, since every track of an album carries a copy. `None`
/// for what is not a picture.
pub fn to_embed(bytes: &[u8]) -> Option<Vec<u8>> {
    const EDGE: u32 = 1200;
    const MAX_BYTES: usize = 1024 * 1024;
    let image = decode_picture(bytes)?;
    if bytes.len() <= MAX_BYTES && image.width().max(image.height()) <= EDGE {
        return Some(bytes.to_vec());
    }
    encode_rendition(&image, EDGE.min(image.width().max(image.height())), 90)
}

/// Largest picture put into a file as it is. A FLAC picture block is counted in
/// 24 bits, so 16 MiB with its header is the most one can hold.
const MAX_EMBED_BYTES: usize = 15 * 1024 * 1024;

/// A cover the listener chose, ready to be embedded: untouched when it is a JPEG
/// or PNG that fits, since it was chosen for what it looks like. Anything else
/// becomes a JPEG — not every container or player takes WebP or BMP. `None` for
/// what is not a picture.
pub fn for_embedding(bytes: &[u8]) -> Option<Vec<u8>> {
    const EDGE: u32 = 3000;
    if bytes.len() > MAX_ART_BYTES {
        return None;
    }
    let image = decode_picture(bytes)?;
    let common = matches!(
        image::guess_format(bytes),
        Ok(image::ImageFormat::Jpeg | image::ImageFormat::Png)
    );
    if common && bytes.len() <= MAX_EMBED_BYTES {
        return Some(bytes.to_vec());
    }
    encode_rendition(&image, EDGE.min(image.width().max(image.height())), 92)
}

/// The cover the last online search found, as it was downloaded.
///
/// The editor holds only its key. The cache behind the key has reduced copies,
/// and saving one of those would put a thumbnail in the listener's files. One is
/// enough: there is one editor, and a new search replaces what it shows.
#[derive(Debug, Default)]
pub struct FoundCover(Mutex<Option<(String, Vec<u8>)>>);

impl FoundCover {
    pub fn keep(&self, key: &str, bytes: &[u8]) {
        *self.0.lock() = Some((key.to_string(), bytes.to_vec()));
    }

    /// The bytes behind `key`, or the largest copy left of them.
    pub fn bytes(&self, key: &str, cache_dir: &Path) -> Option<Vec<u8>> {
        if let Some((_, bytes)) = self.0.lock().as_ref().filter(|(kept, _)| kept == key) {
            return Some(bytes.clone());
        }
        std::fs::read(thumbnail_path_sized(cache_dir, key, true)?).ok()
    }
}

/// A photo to put behind a window, written out again as a JPEG no larger than a
/// full-HD screen is wide. `None` for what is not a picture.
pub fn to_background(bytes: &[u8]) -> Option<Vec<u8>> {
    const EDGE: u32 = 1920;
    let image = decode_picture(bytes)?;
    encode_rendition(&image, EDGE.min(image.width().max(image.height())), 85)
}

/// Absolute path of a cached thumbnail, for the UI to load through the asset
/// protocol. `None` for a key that is not a plain hex key — the key reaches
/// this function from the webview, and `..\\..\\` must never become a path.
pub fn thumbnail_path(cache_dir: &Path, key: &str) -> Option<PathBuf> {
    thumbnail_path_sized(cache_dir, key, false)
}

/// The sized variant: `large` asks for the 720px rendition the player uses,
/// falling back to the 320px thumb when no large file exists yet (a library
/// whose covers predate the rendition, scanned before its backfill rescan).
/// The webview chooses between two server-owned files with a boolean; the
/// file name itself is never built from anything the webview sends beyond
/// the validated hex key.
pub fn thumbnail_path_sized(cache_dir: &Path, key: &str, large: bool) -> Option<PathBuf> {
    if key.len() != 16 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    if large {
        let path = cache_dir.join(format!("{key}_{LARGE_EDGE}.jpg"));
        if path.is_file() {
            return Some(path);
        }
    }
    let path = cache_dir.join(format!("{key}.jpg"));
    path.is_file().then_some(path)
}

/// Whether a file name is one this cache wrote: `<16 hex digits>.jpg`, or
/// the large rendition `<16 hex digits>_720.jpg`.
///
/// The sweep below deletes files, so it decides what it owns by the name it
/// writes rather than by extension. Anything else in the directory — a user's
/// stray file, a `.tmp` from a crashed write, a future cache's format — is
/// somebody else's and is left alone.
fn is_thumbnail_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".jpg") else {
        return false;
    };
    let key = stem.strip_suffix(&format!("_{LARGE_EDGE}")).unwrap_or(stem);
    key.len() == 16 && key.chars().all(|c| c.is_ascii_hexdigit())
}

/// Delete cached thumbnails no track refers to any more, and report how many.
///
/// The cache is content-addressed, so nothing ever overwrites an entry: a
/// re-tagged file writes a **new** key and abandons the old one, and a removed
/// folder abandons every key only it used. Left alone the directory only grows
/// — 1167 files for the 181 covers in use, here, after one bench run.
///
/// Run at the end of a scan, on the scan thread's connection. Failing to delete
/// one file is not an error: it stays, the next sweep tries again, and a scan
/// must not fail over housekeeping.
pub fn sweep_orphans(cache_dir: &Path, conn: &rusqlite::Connection) -> rusqlite::Result<usize> {
    let mut live = HashSet::new();
    {
        let mut stmt =
            conn.prepare("SELECT DISTINCT artwork_id FROM tracks WHERE artwork_id IS NOT NULL")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for key in rows.flatten() {
            live.insert(key);
        }
        // A stream has no row in `tracks`, so its cover is only named by the
        // playlist, the history or the list of downloads it is in.
        let mut stmt = conn.prepare(
            "SELECT artwork_id FROM playlist_tracks
             WHERE artwork_id IS NOT NULL AND path LIKE 'stream:%'
             UNION SELECT artwork_id FROM recent_tracks
             WHERE artwork_id IS NOT NULL AND path LIKE 'stream:%'
             UNION SELECT artwork_id FROM downloads WHERE artwork_id IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for key in rows.flatten() {
            live.insert(key);
        }
    }

    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return Ok(0);
    };

    live.extend(shown().lock().iter().cloned());

    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_thumbnail_name(name) {
            continue;
        }
        // The name is `<key>.jpg`, and the check above proved the stem's shape.
        if live.contains(&name[..16]) {
            continue;
        }
        if std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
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
    fn a_large_rendition_is_cached_beside_the_thumbnail() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = cache_dir(dir.path());

        let key = cache_thumbnail(&cache, &png(1400, 700)).expect("cache write");

        let large = thumbnail_path_sized(&cache, &key, true).expect("large path");
        assert_eq!(large.file_name().unwrap().to_str().unwrap(), format!("{key}_{LARGE_EDGE}.jpg"));
        let decoded = image::open(&large).expect("decoding the large rendition");
        assert_eq!((decoded.width(), decoded.height()), (LARGE_EDGE, LARGE_EDGE / 2));

        // And the thumb is still the 320px file the browse screens ask for.
        let thumb = thumbnail_path(&cache, &key).expect("thumbnail path");
        assert_eq!(thumb.file_name().unwrap().to_str().unwrap(), format!("{key}.jpg"));
        let decoded = image::open(&thumb).expect("decoding the thumbnail");
        assert_eq!((decoded.width(), decoded.height()), (THUMB_EDGE, THUMB_EDGE / 2));
    }

    #[test]
    fn the_sized_path_falls_back_to_the_thumbnail_without_a_large_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = cache_dir(dir.path());
        let key = cache_thumbnail(&cache, &png(600, 600)).expect("cache write");

        // A pre-rendition cache: thumb only. Asking for large must still
        // serve art, not none.
        std::fs::remove_file(cache.join(format!("{key}_{LARGE_EDGE}.jpg"))).expect("remove large");
        let fallback = thumbnail_path_sized(&cache, &key, true).expect("fallback path");
        assert_eq!(fallback.file_name().unwrap().to_str().unwrap(), format!("{key}.jpg"));

        // The key validation does not relax for the sized variant.
        for key in ["..\\..\\secret", "ZZZZZZZZZZZZZZZZ", ""] {
            assert!(thumbnail_path_sized(&cache, key, true).is_none(), "key {key:?} refused");
        }
    }

    #[test]
    fn the_sweep_recognises_both_renditions_and_only_ours() {
        let key = "0123456789abcdef";
        assert!(is_thumbnail_name(&format!("{key}.jpg")));
        assert!(is_thumbnail_name(&format!("{key}_{LARGE_EDGE}.jpg")));
        // The sweep keeps a file by its first 16 bytes being a live key;
        // both renditions must slice to that key.
        assert_eq!(&format!("{key}_{LARGE_EDGE}.jpg")[..16], key);

        assert!(!is_thumbnail_name("secret.jpg"));
        assert!(!is_thumbnail_name(&format!("{key}_800.jpg")));
        assert!(!is_thumbnail_name(&format!("{key}_{LARGE_EDGE}.jpg.tmp")));
        assert!(!is_thumbnail_name(&format!("{key}_{LARGE_EDGE}.png")));
        assert!(!is_thumbnail_name("0123456789abcdeg.jpg"));
    }

    #[test]
    fn the_sweep_spares_covers_only_a_stream_uses() {
        let dir = tempfile::tempdir().expect("temp dir");
        let conn = crate::library::db::open_in_memory().expect("a database");
        let keys = ["00000000000000aa", "00000000000000bb", "00000000000000cc"];
        for key in keys {
            std::fs::write(dir.path().join(format!("{key}.jpg")), b"x").expect("a cover");
        }
        // One in the history of a stream, one of a file the library has since
        // forgotten, one of nothing at all.
        for (path, key) in [("stream:archive/a/b.mp3", keys[0]), ("C:\\gone.mp3", keys[1])] {
            conn.execute(
                "INSERT INTO recent_tracks (path, title, subtitle, artwork_id, duration, played_at)
                 VALUES (?1, '', '', ?2, 0, 0)",
                [path, key],
            )
            .expect("a row");
        }
        sweep_orphans(dir.path(), &conn).expect("sweeping");
        let left = keys.map(|key| dir.path().join(format!("{key}.jpg")).exists());
        assert_eq!(left, [true, false, false]);
    }

    #[test]
    fn the_sweep_spares_covers_shown_since_the_app_started() {
        let dir = tempfile::tempdir().expect("temp dir");
        let conn = crate::library::db::open_in_memory().expect("a database");
        let shown = cache_unlisted_thumbnail(dir.path(), &png(31, 17)).expect("a cover");
        let other = cache_thumbnail(dir.path(), &png(17, 31)).expect("a cover");
        sweep_orphans(dir.path(), &conn).expect("sweeping");
        assert!(thumbnail_path(dir.path(), &shown).is_some());
        assert!(thumbnail_path(dir.path(), &other).is_none());
    }

    #[test]
    fn a_background_is_cut_to_screen_width_and_never_enlarged() {
        let size = |bytes: &[u8]| dimensions(&to_background(bytes).expect("a picture"));
        assert_eq!(size(&png(3000, 2000)), Some((1920, 1280)));
        assert_eq!(size(&png(600, 400)), Some((600, 400)));
        assert!(to_background(b"<html>not a picture</html>").is_none());
    }

    #[test]
    fn a_directory_with_no_conventional_art_yields_none() {
        let dir = tempfile::tempdir().expect("temp dir");
        let track = dir.path().join("01.flac");
        std::fs::write(&track, b"x").expect("track");
        std::fs::write(dir.path().join("scan001.png"), png(4, 4)).expect("decoy");
        assert!(folder_art(&track).is_none());
    }

    #[test]
    fn a_chosen_cover_is_embedded_as_it_is_or_as_a_jpeg() {
        let original = png(900, 900);
        assert_eq!(for_embedding(&original), Some(original.clone()), "untouched");
        let picture = image::load_from_memory(&original).expect("decoding");
        for format in [ImageFormat::WebP, ImageFormat::Bmp] {
            let mut bytes = Vec::new();
            picture.write_to(&mut std::io::Cursor::new(&mut bytes), format).expect("encoding");
            let embedded = for_embedding(&bytes).expect("a picture");
            assert_eq!(image::guess_format(&embedded).ok(), Some(ImageFormat::Jpeg), "{format:?}");
            assert_eq!(dimensions(&embedded), Some((900, 900)), "at its own size");
        }
        assert!(for_embedding(b"<html>").is_none());
    }

    #[test]
    fn a_found_cover_is_saved_as_downloaded_not_as_its_thumbnail() {
        let dir = tempfile::tempdir().expect("temp dir");
        let bytes = png(1000, 1000);
        let key = cache_unlisted_thumbnail(dir.path(), &bytes).expect("a cover");
        let found = FoundCover::default();
        found.keep(&key, &bytes);
        assert_eq!(found.bytes(&key, dir.path()), Some(bytes));

        found.keep("another", b"x");
        let rest = found.bytes(&key, dir.path()).expect("the large copy");
        assert_eq!(dimensions(&rest), Some((LARGE_EDGE, LARGE_EDGE)));
        assert_eq!(found.bytes("..\\..\\secret", dir.path()), None);
    }
}
