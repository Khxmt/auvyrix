//! A synthetic library, for measuring the browse screens at scale.
//!
//! Phase 4's "done when" is a frame-rate claim over a 50k-track library, and
//! most machines a developer has do not have one. This builds one: rows
//! straight into SQLite through the same [`db::upsert_batch`] the scanner
//! uses, and one distinct cover per album through the same
//! [`artwork::cache_thumbnail`]. Nothing here fabricates a measurement — it
//! only produces the library a real measurement needs.
//!
//! **Debug builds only.** The whole module is behind `cfg(debug_assertions)`,
//! so no release binary carries a command that writes invented rows into
//! someone's library.
//!
//! Two properties make it safe to point at a real library:
//!
//! - Every row's path lies under [`SYNTH_ROOT`], a sentinel directory that
//!   does not exist. Real tracks are never under it, so [`clear`] can remove
//!   exactly what [`seed`] wrote and nothing else.
//! - The covers are content-addressed like any other, so they land in the
//!   normal cache beside real thumbnails and are dropped by the same cleanup.
//!
//! The rows are not playable: the paths name no files, so clicking one fails
//! to load the way any deleted track would. That is the point — this measures
//! browsing, not playback.

use std::path::Path;

use rusqlite::Connection;

use super::{artwork, db};

/// Sentinel root for every synthetic path. Chosen to be something no real
/// music folder is: the leading and trailing underscores keep it sorted away
/// from real content and make an accidental hit obvious in a query.
pub const SYNTH_ROOT: &str = r"C:\__auvyrix_bench__";

/// Tracks per album. A twelve-track record is the ordinary case, and it is the
/// ratio that decides how many tiles the album grid has to scroll: 50k tracks
/// become about 4.2k albums, which is the list the frame-rate claim is really
/// about.
const TRACKS_PER_ALBUM: usize = 12;

/// Albums per artist. Four records each puts ~1k rows in the artists list.
const ALBUMS_PER_ARTIST: usize = 4;

/// Rows per transaction. Matches the scanner's own batching rationale: one
/// transaction per row would turn this into 50k fsyncs.
const BATCH: usize = 2_000;

/// Genre names, assigned round-robin per album. A real library has a long tail
/// of near-duplicate genres; this is deliberately a short list, because the
/// genres screen is the one list that is short either way and the point is to
/// keep the albums and artists lists honest.
const GENRES: &[&str] = &[
    "Ambient",
    "Baroque",
    "Bluegrass",
    "Chamber",
    "Downtempo",
    "Drum & Bass",
    "Dub",
    "Folk",
    "Jazz",
    "Krautrock",
    "Minimalism",
    "Post-Rock",
    "Shoegaze",
    "Soul",
    "Techno",
    "Trip-Hop",
];

/// Syllables the generated names are built from. Nonsense on purpose: a
/// generated library that reads like real artist names invites someone to
/// mistake a bench row for a real one.
const SYLLABLES: &[&str] = &[
    "ael", "bor", "cal", "dra", "eli", "fen", "gol", "hal", "ira", "jun", "kor", "lum", "mor",
    "nev", "oss", "pra", "quen", "ris", "sol", "tay", "ula", "ves", "wyn", "xan", "yor", "zel",
];

/// Codecs, cycled per album so the format column is not uniform. Rates and
/// depths travel with the codec, the way they do in a real library.
const CODECS: &[(&str, i64, i64)] =
    &[("FLAC", 44_100, 16), ("FLAC", 96_000, 24), ("ALAC", 44_100, 16), ("MP3", 44_100, 0)];

/// What a seed run produced.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct SeedReport {
    pub tracks: usize,
    pub albums: usize,
    pub artists: usize,
    /// Covers actually written to the thumbnail cache. Lower than `albums`
    /// only if the cache directory could not be written.
    pub covers: usize,
    pub seconds: f64,
}

/// Build `tracks` synthetic rows, with one cover per album.
///
/// Takes its own `Connection` rather than borrowing the library's: this writes,
/// and [`super::Library::query`] hands out a shared reference. WAL mode makes a
/// second connection safe, which is the same reason the scanner opens one.
pub fn seed(
    conn: &mut Connection,
    cache_dir: &Path,
    tracks: usize,
) -> Result<SeedReport, db::DbError> {
    let started = std::time::Instant::now();
    let albums = tracks.div_ceil(TRACKS_PER_ALBUM);

    // Covers first, and in parallel: encoding a few thousand JPEGs is the
    // expensive half, and it is pure CPU with no database involved.
    let keys = cover_keys(cache_dir, albums);
    let covers = keys.iter().filter(|key| key.is_some()).count();

    let mut written = 0usize;
    let mut batch: Vec<db::TrackRecord> = Vec::with_capacity(BATCH);

    for index in 0..tracks {
        let album_index = index / TRACKS_PER_ALBUM;
        batch.push(record(index, album_index, keys[album_index].clone()));

        if batch.len() == BATCH {
            written += db::upsert_batch(conn, &batch)?;
            batch.clear();
        }
    }
    if !batch.is_empty() {
        written += db::upsert_batch(conn, &batch)?;
    }

    Ok(SeedReport {
        tracks: written,
        albums,
        artists: albums.div_ceil(ALBUMS_PER_ARTIST),
        covers,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// Remove every row [`seed`] wrote, and nothing else.
///
/// Matches on the sentinel root, so a real track is out of reach of this by
/// construction. The thumbnails are left behind: they are content-addressed
/// and indistinguishable from real ones in shape, and deleting by key risks
/// taking a real cover that happens to be referenced elsewhere.
pub fn clear(conn: &Connection) -> Result<usize, db::DbError> {
    db::delete_under(conn, &format!(r"{SYNTH_ROOT}\"))
}

/// One synthetic track.
fn record(index: usize, album_index: usize, artwork_id: Option<String>) -> db::TrackRecord {
    let artist_index = album_index / ALBUMS_PER_ARTIST;
    let artist = name(artist_index, 2);
    let album = name(album_index.wrapping_mul(7).wrapping_add(3), 3);
    let track_no = (index % TRACKS_PER_ALBUM) + 1;
    let title = name(index.wrapping_mul(13).wrapping_add(5), 2);

    let (codec, sample_rate, bit_depth) = CODECS[album_index % CODECS.len()];
    let folder = format!(r"{SYNTH_ROOT}\{artist}\{album}");
    let extension = if codec == "MP3" { "mp3" } else { "flac" };

    db::TrackRecord {
        path: format!(r"{folder}\{track_no:02} {title}.{extension}"),
        folder,
        title,
        artist: artist.clone(),
        album_artist: artist,
        album,
        genre: GENRES[album_index % GENRES.len()].to_string(),
        // Spread over a few decades so the year column is not uniform.
        year: Some(1963 + (album_index % 60) as i64),
        track_no: Some(track_no as i64),
        track_total: Some(TRACKS_PER_ALBUM as i64),
        disc_no: Some(1),
        disc_total: Some(1),
        // 2:30 to about 6:00, varying per track.
        duration: 150.0 + (index % 210) as f64,
        sample_rate,
        bit_depth,
        channels: 2,
        codec: codec.to_string(),
        size_bytes: 24_000_000 + (index % 9_000_000) as i64,
        mtime: 1_700_000_000 + index as i64,
        artwork_id,
        replay_track_gain: None,
        replay_track_peak: None,
        replay_album_gain: None,
        replay_album_peak: None,
        composer: String::new(),
        comment: String::new(),
        // Seeded rows claim the current reader, so a scan over a real folder
        // alongside them is not dragged into re-reading synthetic paths.
        tag_rev: super::tags::TAG_REV,
    }
}

/// A pronounceable, capitalised nonsense name of `syllables` syllables.
///
/// Deterministic in `seed` so two runs produce the same library and two
/// measurements are comparable.
fn name(seed: usize, syllables: usize) -> String {
    // Multiplied by a large odd constant before slicing so consecutive seeds
    // do not produce consecutive names — an alphabetically clumped library
    // would make the fast-scroller look better than it is.
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut out = String::with_capacity(syllables * 4);
    for _ in 0..syllables {
        let syllable = SYLLABLES[state % SYLLABLES.len()];
        state /= SYLLABLES.len();
        out.push_str(syllable);
    }
    // Capitalise the first letter; every syllable is ASCII, so this is safe.
    out[..1].make_ascii_uppercase();
    out
}

/// Render and cache one cover per album, in parallel.
///
/// Goes through [`artwork::cache_thumbnail`] rather than writing JPEGs
/// directly, so the cache this builds is byte-for-byte the shape the scanner
/// would have built — same key derivation, same thumbnail size, same quality.
/// A `None` means that album's cover could not be cached and its tiles will
/// draw the placeholder, which is also what a real library does for a track
/// with no art.
fn cover_keys(cache_dir: &Path, albums: usize) -> Vec<Option<String>> {
    use rayon::prelude::*;

    (0..albums)
        .into_par_iter()
        .map(|index| artwork::cache_thumbnail(cache_dir, &cover_source(index)))
        .collect()
}

/// A distinct source picture for album `index`, as encoded PNG bytes.
///
/// Two flat bands rather than one: a single colour compresses to so few bytes
/// that the decode stops resembling a real cover's, and the band gives the eye
/// something to track when watching a scroll by hand.
fn cover_source(index: usize) -> Vec<u8> {
    use image::{ImageEncoder, RgbImage};

    const EDGE: u32 = 320;

    // Golden-ratio hue stepping: consecutive albums land far apart on the
    // wheel, so a scrolling grid visibly changes rather than fading through a
    // gradient.
    let hue = (index as f32 * 137.507_76) % 360.0;
    let (top, bottom) = (hsv_rgb(hue, 0.52, 0.80), hsv_rgb((hue + 24.0) % 360.0, 0.62, 0.42));

    let mut image = RgbImage::new(EDGE, EDGE);
    for (_, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgb(if y < EDGE * 2 / 3 { top } else { bottom });
    }

    let mut out = Vec::new();
    let encoded = image::codecs::png::PngEncoder::new(&mut out).write_image(
        image.as_raw(),
        EDGE,
        EDGE,
        image::ExtendedColorType::Rgb8,
    );
    if encoded.is_err() {
        return Vec::new();
    }
    out
}

/// HSV to 8-bit RGB. `hue` in degrees, `saturation` and `value` in 0..=1.
fn hsv_rgb(hue: f32, saturation: f32, value: f32) -> [u8; 3] {
    let chroma = value * saturation;
    let sector = hue / 60.0;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let base = value - chroma;
    [
        ((r + base) * 255.0).round() as u8,
        ((g + base) * 255.0).round() as u8,
        ((b + base) * 255.0).round() as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded(tracks: usize) -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut conn = db::open_in_memory().expect("in-memory db");
        seed(&mut conn, &dir.path().join("artwork"), tracks).expect("seed");
        (dir, conn)
    }

    #[test]
    fn a_seeded_library_has_the_shape_the_browse_screens_expect() {
        let (_dir, conn) = seeded(600);

        let stats = db::stats(&conn).expect("stats");
        assert_eq!(stats.tracks, 600);
        assert_eq!(stats.albums, 50, "600 tracks at 12 per album");
        // 50 albums at 4 per artist, rounded up.
        assert_eq!(stats.artists, 13);

        let albums = db::albums(&conn, 1000, 0).expect("albums");
        assert_eq!(albums.len(), 50);
        assert!(
            albums.iter().all(|album| album.track_count == 12),
            "every album should be full: {:?}",
            albums.iter().map(|a| a.track_count).collect::<Vec<_>>()
        );
    }

    #[test]
    fn every_album_gets_its_own_cover() {
        let (dir, conn) = seeded(240);
        let albums = db::albums(&conn, 1000, 0).expect("albums");

        let keys: std::collections::HashSet<_> =
            albums.iter().filter_map(|album| album.artwork_id.clone()).collect();
        assert_eq!(keys.len(), 20, "20 albums, 20 distinct covers");

        // The key must resolve through the same lookup the UI uses, or the
        // grid would measure placeholders rather than real image loads.
        let cache = dir.path().join("artwork");
        for key in &keys {
            assert!(
                artwork::thumbnail_path(&cache, key).is_some(),
                "cover {key} is not in the cache"
            );
        }
    }

    #[test]
    fn seeding_twice_updates_in_place_rather_than_duplicating() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("artwork");
        let mut conn = db::open_in_memory().expect("in-memory db");

        seed(&mut conn, &cache, 120).expect("first seed");
        seed(&mut conn, &cache, 120).expect("second seed");

        assert_eq!(db::stats(&conn).expect("stats").tracks, 120, "paths are deterministic");
    }

    #[test]
    fn clear_removes_the_synthetic_rows_and_leaves_real_ones() {
        let (_dir, mut conn) = seeded(120);

        let real = db::TrackRecord {
            path: r"D:\Music\Real Artist\Real Album\01 Real Track.flac".to_string(),
            folder: r"D:\Music\Real Artist\Real Album".to_string(),
            title: "Real Track".to_string(),
            ..Default::default()
        };
        db::upsert_batch(&mut conn, &[real]).expect("insert the real row");
        assert_eq!(db::stats(&conn).expect("stats").tracks, 121);

        let removed = clear(&conn).expect("clear");
        assert_eq!(removed, 120);

        let left = db::stats(&conn).expect("stats");
        assert_eq!(left.tracks, 1, "the real track must survive");
    }

    #[test]
    fn generated_names_spread_across_the_alphabet() {
        // The fast-scroller is built from the browse list's first letters. A
        // library whose names all start with one letter would make the strip
        // look like it works when it does not.
        let letters: std::collections::HashSet<char> =
            (0..400).map(|i| name(i, 2).chars().next().expect("non-empty")).collect();
        assert!(letters.len() >= 10, "only {} distinct initials", letters.len());
    }

    /// The database half of phase 4's "done when", at the phase's own size.
    ///
    /// The frame-rate half needs a window and cannot run here. What *can* run
    /// here is the half that would make 60 fps impossible regardless of how
    /// good the virtual list is: if the aggregate `GROUP BY` behind the album
    /// grid takes half a second at 50k tracks, no amount of row recycling
    /// saves the screen. This pins that it does not.
    ///
    /// `#[ignore]`d because it writes a 50k-row database and encodes ~4.2k
    /// JPEGs, which is tens of seconds. Run it explicitly:
    ///
    /// ```sh
    /// cargo test --manifest-path src-tauri/Cargo.toml --lib     ///   fifty_thousand -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "seeds 50k tracks and ~4.2k covers; run explicitly to check the phase 4 target"]
    fn a_fifty_thousand_track_library_answers_every_browse_query_quickly() {
        use std::time::Instant;

        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("artwork");
        // On disk, not in memory: an in-memory database would measure SQLite
        // without the page cache and WAL behaviour the real one has.
        let mut conn = db::open(&dir.path().join("library.db")).expect("db");

        let seeded = seed(&mut conn, &cache, 50_000).expect("seed");
        println!(
            "seeded {} tracks / {} albums / {} artists / {} covers in {:.1}s",
            seeded.tracks, seeded.albums, seeded.artists, seeded.covers, seeded.seconds
        );
        assert_eq!(seeded.tracks, 50_000);

        /// Time one query and print it.
        fn timed<T>(what: &str, f: impl FnOnce() -> T) -> (T, f64) {
            let started = Instant::now();
            let value = f();
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            println!("  {what:<28} {ms:>8.1} ms");
            (value, ms)
        }

        // The album grid pages at 1000 rows; time the first page, which is
        // what the screen waits on before it can paint anything.
        let (albums, albums_ms) =
            timed("albums page 1 (1000)", || db::albums(&conn, 1000, 0).expect("albums"));
        let (artists, artists_ms) =
            timed("artists page 1 (1000)", || db::artists(&conn, 1000, 0).expect("artists"));
        let (genres, genres_ms) =
            timed("genres page 1 (1000)", || db::genres(&conn, 1000, 0).expect("genres"));
        let (stats, stats_ms) = timed("stats", || db::stats(&conn).expect("stats"));
        let (hits, search_ms) =
            timed("search", || db::search(&conn, &albums[0].album, 2000).expect("search"));
        let (tracks, tracks_ms) = timed("album tracks", || {
            db::album_tracks(&conn, &albums[0].album, &albums[0].artist, 2_000)
                .expect("album tracks")
        });

        assert_eq!(albums.len(), 1000, "a full first page");
        assert_eq!(stats.tracks, 50_000);
        assert!(
            !genres.is_empty() && !artists.is_empty() && !hits.is_empty() && !tracks.is_empty()
        );

        // 120 ms is not a frame budget — these run once per browse, not once
        // per frame, and the UI shows "Loading…" while they do. It is the
        // point past which opening a screen feels like it hesitated, and it is
        // deliberately loose: the assertion is here to catch a query that went
        // from milliseconds to seconds, not to police tens of milliseconds on
        // whatever machine happens to run it.
        for (what, ms) in [
            ("albums", albums_ms),
            ("artists", artists_ms),
            ("genres", genres_ms),
            ("stats", stats_ms),
            ("search", search_ms),
            ("album tracks", tracks_ms),
        ] {
            assert!(ms < 120.0, "{what} took {ms:.1} ms at 50k tracks");
        }
    }

    #[test]
    fn a_seeded_library_is_searchable() {
        let (_dir, conn) = seeded(120);
        let albums = db::albums(&conn, 10, 0).expect("albums");
        let wanted = &albums.first().expect("at least one album").album;

        let hits = db::search(&conn, wanted, 50).expect("search");
        assert!(!hits.is_empty(), "FTS should find the seeded album {wanted}");
    }
}
