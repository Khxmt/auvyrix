//! Lyrics scanning: embedded tags first-class, sidecar `.lrc` alongside.
//!
//! One entry point — [`scan`] — for every audio format the library can open
//! (MP3, M4A/MP4, FLAC, Ogg, WAV, AIFF, …). The embedded half goes through
//! lofty, the same reader [`super::tags`] uses for titles and artwork, so the
//! container sniffing and the extension fallback live in exactly one place:
//! MP3s carry lyrics in a USLT frame, MP4s in `©lyr`, FLAC/Ogg in their
//! `LYRICS`/`UNSYNCEDLYRICS` comments, and a file too broken to parse simply
//! has no embedded lyrics rather than failing the scan.
//!
//! A sidecar `<stem>.lrc` beside the audio file is the other source, and the
//! one that usually carries `[mm:ss.xx]` timestamps. Embedded text is run
//! through the same parser, because plenty of taggers embed a whole LRC file
//! in the lyrics field — so an embedded LRC and a sidecar LRC come out the
//! same way, and plain embedded text stays plain.
//!
//! Everything here is bounded ([`MAX_LYRICS_BYTES`], [`MAX_LYRIC_LINES`],
//! [`MAX_LINE_CHARS`]): a tag field is a length-prefixed blob in a file some
//! other software wrote, and an untrusted 40 MB "lyrics" string must not grow
//! memory or a DOM node. This runs on a command worker thread (see
//! `commands::lyrics_scan`), never on the audio callback or the engine thread,
//! so allocation and logging are free here.
//!
//! ## Online fallback
//!
//! A track with no local lyrics can be looked up on [LRCLIB](https://lrclib.net)
//! ([`fetch_online`]): `/api/get` by track signature (title, artist, album,
//! duration — the server only answers within ±2 s of the duration), falling
//! back to `/api/search` with the candidates scored here. Nothing is embedded
//! on a weak match — a wrong lyric written into a file is worse than none.
//!
//! Found lyrics are shown synced straight away, *while the track plays*, but
//! writing them into the file waits until that file has unloaded
//! ([`PendingEmbeds`]): rewriting a tag header under the decoder that is
//! streaming the file would shift the very bytes it is reading. The state
//! pump in `lib.rs` flushes the queue when the engine moves to another track
//! or stops, and each write runs on its own thread.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::tags;
use crate::settings::LyricsSettings;

/// Largest lyrics payload kept, from either source, in bytes.
pub(crate) const MAX_LYRICS_BYTES: u64 = 1024 * 1024;

/// Most lines kept from one track's lyrics. Past this the text is not lyrics
/// a viewer should hold, whatever the file claims.
const MAX_LYRIC_LINES: usize = 5000;

/// Longest single line kept, in characters. Well past any sung line.
const MAX_LINE_CHARS: usize = 1000;

/// Which sources a scan may consult, and which wins when both have lyrics.
///
/// Mirrors the persisted lyrics settings; kept as its own type so the scanner
/// stays testable without a settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricsScanOptions {
    /// Read the embedded tag (USLT / `©lyr` / `LYRICS` / `UNSYNCEDLYRICS`).
    pub embedded: bool,
    /// Read a `<stem>.lrc` sidecar beside the audio file.
    pub sidecar: bool,
    /// Embedded lyrics win over a sidecar when both exist. Off means the
    /// sidecar — usually the synced one the user curated — wins.
    pub prefer_embedded: bool,
}

impl Default for LyricsScanOptions {
    fn default() -> Self {
        Self { embedded: true, sidecar: true, prefer_embedded: true }
    }
}

impl From<&LyricsSettings> for LyricsScanOptions {
    fn from(settings: &LyricsSettings) -> Self {
        Self {
            embedded: settings.scan_embedded,
            sidecar: settings.scan_sidecar,
            prefer_embedded: settings.prefer_embedded,
        }
    }
}

/// One word of an enhanced-LRC line, with the second it is sung. `text`
/// keeps any trailing space from the source, so joining a line's words
/// rebuilds the line.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LyricsWord {
    pub time: f64,
    pub text: String,
}

/// One line of lyrics. `time` is seconds into the track for a synced
/// (timestamped) line, or `None` for plain text. `words` is empty unless
/// the source carried per-word `<mm:ss.xx>` tags.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LyricsLine {
    pub time: Option<f64>,
    pub text: String,
    pub words: Vec<LyricsWord>,
}

/// What one scan found. `source` is `"embedded"` or `"sidecar"`, and `None`
/// when neither source had lyrics — an outcome, not an error, so the viewer
/// can say so instead of showing a failure.
#[derive(Debug, Clone, Default, Serialize)]
pub struct LyricsResult {
    pub source: Option<String>,
    /// True when every line carries a timestamp the viewer can follow.
    pub synced: bool,
    pub lines: Vec<LyricsLine>,
}

/// Scan `path` for lyrics: embedded tag and/or sidecar `.lrc`, in the order
/// `options` says. Never fails — a file with no lyrics, or one nothing can
/// parse, comes back as [`LyricsResult::default`].
pub fn scan(path: &Path, options: &LyricsScanOptions) -> LyricsResult {
    let embedded = options.embedded.then(|| tags::embedded_lyrics(path)).flatten();
    let sidecar = options.sidecar.then(|| read_sidecar(path)).flatten();

    let order: [(&str, Option<String>); 2] = if options.prefer_embedded {
        [("embedded", embedded), ("sidecar", sidecar)]
    } else {
        [("sidecar", sidecar), ("embedded", embedded)]
    };

    for (source, text) in order {
        let Some(text) = text else { continue };
        let parsed = parse_lyrics(&text);
        if !parsed.lines.is_empty() {
            return LyricsResult {
                source: Some(source.to_string()),
                synced: parsed.synced,
                lines: parsed.lines,
            };
        }
    }

    LyricsResult::default()
}

/// Read `<stem>.lrc` beside the audio file, bounded to [`MAX_LYRICS_BYTES`].
///
/// The stem comes from the audio path, so `Album/01 Song.flac` looks for
/// `Album/01 Song.lrc`. On Windows the filesystem is case-insensitive, which
/// also finds a `.LRC` the user exported on their phone.
///
/// `pub(crate)` for the tag editor’s load command, which shows the sidecar
/// when the file embeds nothing (saving then writes the editor’s text into
/// the file, which is the point of that tab).
pub(crate) fn read_sidecar(path: &Path) -> Option<String> {
    let candidate = path.with_extension("lrc");
    let mut file = File::open(&candidate).ok()?;
    let mut bytes = Vec::new();
    // `take` caps the read itself, not just the kept prefix: a multi-gigabyte
    // `.lrc` costs one bounded read, not a bounded substring of a huge one.
    Read::by_ref(&mut file).take(MAX_LYRICS_BYTES).read_to_end(&mut bytes).ok()?;
    Some(decode(&bytes))
}

/// Decode lyrics bytes as UTF-8 with replacement, dropping a BOM. LRC files
/// in the wild are overwhelmingly UTF-8; a lossy decode keeps a GBK-encoded
/// file readable-ish rather than dropping it entirely, and names the limit
/// honestly (replacement characters) instead of inventing an encoding guess.
///
/// `pub(crate)` for the lyrics editor’s file import, which reads `.lrc`,
/// `.krc`, `.srt` and `.txt` files through the same lossy decode.
pub(crate) fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_start_matches('\u{feff}').to_string()
}

/// The parsed shape [`scan`] hands back, before a source is attached.
#[derive(Debug, Default)]
struct ParsedLyrics {
    synced: bool,
    lines: Vec<LyricsLine>,
}

/// Parse LRC text (timed, plain, or a mix) into lines.
///
/// Timed lines win as a set: if any line carries a timestamp the result is
/// synced, timed lines are sorted by time, and untimed lines are dropped —
/// an untimed line has no place in playback order. `[offset:+msec]` is
/// applied as *effective time equals tag time minus offset* (a positive
/// offset means the file declares its lyrics run early), clamped at zero.
/// Metadata tags (`[ti:]`, `[ar:]`, …) never become lines. When nothing is
/// timed the text is plain: lines keep their text (blank lines included,
/// leading/trailing ones trimmed) and carry no time.
fn parse_lyrics(text: &str) -> ParsedLyrics {
    // One newline convention: LRC files arrive with CRLF, LF, and the
    // text-in-a-tag sometimes with bare CR. Normalise in two steps so CRLF
    // does not become a blank line.
    let normalised = text.replace("\r\n", "\n").replace('\r', "\n");

    let mut offset_ms: i64 = 0;
    let mut timed: Vec<LyricsLine> = Vec::new();
    let mut plain: Vec<LyricsLine> = Vec::new();

    for raw in normalised.lines() {
        let line = raw.trim();
        if line.is_empty() {
            plain.push(LyricsLine { time: None, text: String::new(), words: Vec::new() });
            continue;
        }

        let (stamps, is_metadata, rest) = leading_tags(line);
        if let Some(ms) = metadata_offset(line) {
            offset_ms = ms;
        }

        if !stamps.is_empty() {
            let (body, words) = word_spans(rest);
            let body = clean_line(&body);
            // Per-word times belong to the first stamp: a line repeated at a
            // second stamp (a chorus) would sing its words at the first
            // chorus's times, so repeats carry the text without words.
            let repeated = stamps.len() > 1;
            for (index, stamp) in stamps.iter().enumerate() {
                let own_words = if repeated && index > 0 { Vec::new() } else { words.clone() };
                timed.push(LyricsLine { time: Some(*stamp), text: body.clone(), words: own_words });
            }
        } else if is_metadata && rest.is_empty() {
            // A `[ti:...]` style line with nothing after it: frame text, not
            // a lyric. The offset tag is handled above and lands here too.
            continue;
        } else {
            let (body, _) = word_spans(rest);
            plain.push(LyricsLine { time: None, text: clean_line(&body), words: Vec::new() });
        }
    }

    if !timed.is_empty() {
        let offset_seconds = offset_ms as f64 / 1000.0;
        for entry in &mut timed {
            if let Some(time) = entry.time {
                entry.time = Some((time - offset_seconds).max(0.0));
            }
            for word in &mut entry.words {
                word.time = (word.time - offset_seconds).max(0.0);
            }
        }
        timed.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        timed.truncate(MAX_LYRIC_LINES);
        return ParsedLyrics { synced: true, lines: timed };
    }

    // Plain text: blank lines between verses are structure worth keeping;
    // the padding a tag carries around the text is not.
    while plain.first().is_some_and(|l| l.text.is_empty()) {
        plain.remove(0);
    }
    while plain.last().is_some_and(|l| l.text.is_empty()) {
        plain.pop();
    }
    plain.truncate(MAX_LYRIC_LINES);
    ParsedLyrics { synced: false, lines: plain }
}

/// The `[offset:+123]` value on this line, if it is an offset tag. Millis,
/// signed; an unparseable value is no offset rather than a failed parse.
fn metadata_offset(line: &str) -> Option<i64> {
    let inner = line.strip_prefix('[')?.split(']').next()?;
    let (key, value) = inner.split_once(':')?;
    key.trim().eq_ignore_ascii_case("offset").then(|| value.trim().parse::<i64>().ok()).flatten()
}

/// Peel the leading `[...]` groups off a line.
///
/// Returns the timestamps found (`[00:12.34]`), whether any leading group was
/// a metadata tag (`[ti:...]` — alphabetic key), and what text is left.
/// A bracket group that is neither stops the peel: `[Chorus]` sung as-is is
/// a lyric, not a tag.
fn leading_tags(line: &str) -> (Vec<f64>, bool, &str) {
    let mut stamps = Vec::new();
    let mut is_metadata = false;
    let mut rest = line;

    while let Some(after_open) = rest.strip_prefix('[') {
        let Some(close) = after_open.find(']') else { break };
        let inner = &after_open[..close];
        if let Some(stamp) = parse_timestamp(inner) {
            stamps.push(stamp);
        } else if is_metadata_tag(inner) {
            is_metadata = true;
        } else {
            break;
        }
        rest = &after_open[close + 1..];
    }

    (stamps, is_metadata, rest)
}

/// `[ti:…]`-style: an alphabetic key before the first colon. Keeps a sung
/// `[00:12]`-shaped line from ever being mistaken for metadata — digits are
/// a timestamp attempt, and if the timestamp parse failed the line is text.
fn is_metadata_tag(inner: &str) -> bool {
    match inner.split_once(':') {
        Some((key, _)) => {
            let key = key.trim();
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// `[mm:ss.xx]`, `[mm:ss]`, and `[mm:ss:xx]` (centiseconds after a second
/// colon, as some taggers export). Minutes may run past 59 — a two-hour
/// track's [75:00.00] is not an hours field. The fraction is decimal digits
/// after `.` or `,` in the last field: `.5` is half a second, `.05` a
/// twentieth, `.500` half a second again; after a colon the digits are
/// centiseconds, so `:50` is `.50`.
fn parse_timestamp(inner: &str) -> Option<f64> {
    fn fraction(digits: &str) -> Option<f64> {
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let scale = 10f64.powi(digits.len() as i32);
        Some(digits.parse::<f64>().ok()? / scale)
    }

    let inner = inner.trim();
    let fields: Vec<&str> = inner.split(':').collect();
    let (minutes, secs, frac) = match fields.as_slice() {
        [m, s] => {
            let (whole, frac) = match s.split_once(['.', ',']) {
                Some((whole, digits)) => (whole, fraction(digits)?),
                None => (*s, 0.0),
            };
            (parse_u64(m)?, parse_u64(whole)?, frac)
        }
        [m, s, centis] => (parse_u64(m)?, parse_u64(s)?, fraction(centis)?),
        _ => return None,
    };
    if secs >= 60 {
        return None;
    }

    Some(minutes as f64 * 60.0 + secs as f64 + frac)
}

fn parse_u64(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Split a line into its plain text and any enhanced-LRC word timings.
///
/// `<00:12.34>Blue <00:12.40>Monday` becomes the text `Blue Monday` and two
/// words stamped 12.34 and 12.40 — each tag stamps the chunk of text that
/// follows it, up to the next tag. Only `<…>` groups whose contents parse as
/// a timestamp are tags: a `<` a singer meant stays in the text. Text before
/// the first tag belongs to no word and is kept in the plain text only.
fn word_spans(text: &str) -> (String, Vec<LyricsWord>) {
    let mut plain = String::with_capacity(text.len());
    let mut words: Vec<LyricsWord> = Vec::new();
    let mut rest = text;

    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let tag =
            after.find('>').and_then(|close| parse_timestamp(&after[..close]).map(|t| (t, close)));
        match tag {
            Some((stamp, close)) => {
                plain.push_str(&rest[..open]);
                let body = &after[close + 1..];
                let chunk_end = body.find('<').unwrap_or(body.len());
                // The chunk is a word only if another tag (or the end)
                // bounds it; `find('<')` above may stop at a literal `<`,
                // which the next loop pass then treats as text again.
                words.push(LyricsWord { time: stamp, text: body[..chunk_end].to_string() });
                plain.push_str(&body[..chunk_end]);
                rest = &body[chunk_end..];
            }
            None => {
                plain.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    plain.push_str(rest);
    (plain, words)
}

/// Bound one line: control characters out (a tag's NUL padding is not a
/// lyric), overlong lines cut. Newlines are already gone — they split lines.
fn clean_line(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_LINE_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

// --- online fallback (LRCLIB) ---------------------------------------------
//
// The pattern Tauon, Lollypop and friends settled on: ask LRCLIB for the
// track by signature first (`/api/get` — it only answers when its record is
// within ±2 s of the duration you send), and search when that misses
// (`/api/search`), scoring the candidates locally before believing any of
// them. Synced text is preferred over plain, and an instrumental record is
// an answer ("this track has no words"), not a failure.

/// Largest response body read from LRCLIB, in bytes. A lyrics record is a
/// few kilobytes of text plus a YAML copy of itself; past this the response
/// is not lyrics and reading more of it only costs memory.
const MAX_RESPONSE_BYTES: u64 = 512 * 1024;

/// How long a LRCLIB request may run before it is given up on.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);

/// Client identification LRCLIB asks for: application, version, project page.
fn user_agent() -> String {
    format!("Auvyrix/{} (https://github.com/Khxmt/auvyrix)", env!("CARGO_PKG_VERSION"))
}

/// What LRCLIB needs to find a track: the file's own tags, with the file
/// stem as the title of last resort (the same fallback the scanner stores).
#[derive(Debug, Clone, PartialEq)]
struct TrackSignature {
    title: String,
    artist: String,
    album: String,
    /// Seconds; 0 when the container declares none.
    duration: f64,
}

fn signature_for(path: &Path) -> TrackSignature {
    let read = tags::read(path);
    TrackSignature {
        title: read.title.unwrap_or_else(|| tags::title_from_path(path)),
        artist: read.artist.unwrap_or_default(),
        album: read.album.unwrap_or_default(),
        duration: read.duration,
    }
}

/// One LRCLIB lyrics record, the fields this client uses. `syncedLyrics`
/// is LRC text (line-stamped, occasionally with `<…>` word tags); the
/// record's `lyricsfile` YAML is ignored — the LRC surface is enough.
#[derive(Debug, Clone, Default, Deserialize)]
struct LrcLibRecord {
    #[serde(rename = "trackName", default)]
    track_name: String,
    #[serde(rename = "artistName", default)]
    artist_name: String,
    #[serde(rename = "albumName", default)]
    album_name: String,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    instrumental: bool,
    #[serde(rename = "plainLyrics", default)]
    plain_lyrics: Option<String>,
    #[serde(rename = "syncedLyrics", default)]
    synced_lyrics: Option<String>,
}

impl LrcLibRecord {
    /// The text to show: synced when there is any, else plain. Instrumental
    /// records and empty strings have no text worth showing.
    fn text(&self) -> Option<&str> {
        if self.instrumental {
            return None;
        }
        self.synced_lyrics
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| self.plain_lyrics.as_deref().filter(|t| !t.trim().is_empty()))
    }
}

/// What a fetch came back with, for the viewer to render and narrate.
#[derive(Debug, Clone, Serialize)]
pub struct LyricsFetchOutcome {
    /// `found`, `not_found`, `rate_limited`, `error`, or `disabled` (the
    /// stored setting has auto-search off; the command refuses the work).
    pub status: String,
    /// The lyrics to show now — present on `found`, parsed and ready to
    /// sync. `None` otherwise.
    pub result: Option<LyricsResult>,
    /// Where the found lyrics were put: `embedded` (written into the audio
    /// file's tags), `sidecar` (a `.lrc` written beside it because the
    /// container takes no lyrics tag), `pending` (queued — see
    /// [`PendingEmbeds`]), or `None` when embedding is off or nothing was
    /// found.
    pub saved: Option<String>,
    /// Seconds LRCLIB asked to be left alone for, on `rate_limited`.
    pub retry_after_secs: Option<u64>,
}

impl LyricsFetchOutcome {
    fn bare(status: &str) -> Self {
        Self { status: status.to_string(), result: None, saved: None, retry_after_secs: None }
    }
}

/// Why a fetch did not produce a record. `NotFound` and `RateLimited` are
/// outcomes the viewer reports; `Other` is a failure worth logging.
enum FetchError {
    NotFound,
    RateLimited(u64),
    Other(String),
}

/// Search LRCLIB for `path`'s lyrics and, when `embed` is set, put them in
/// the file — now, or queued if the file is loaded for playback.
///
/// Blocking network I/O: call on a worker (the command handler is `async`),
/// never on the engine or callback thread. `currently_loaded` is the
/// caller's engine snapshot verdict for this path; when it is true the
/// embed is queued on `pending` and flushed by the state pump once the
/// engine has moved off the file.
pub fn fetch_online(
    path: &Path,
    embed: bool,
    currently_loaded: bool,
    pending: &PendingEmbeds,
) -> LyricsFetchOutcome {
    let signature = signature_for(path);
    if signature.title.trim().is_empty() {
        return LyricsFetchOutcome::bare("not_found");
    }

    let record = match fetch_record(&signature) {
        Ok(record) => record,
        Err(FetchError::NotFound) => return LyricsFetchOutcome::bare("not_found"),
        Err(FetchError::RateLimited(secs)) => {
            return LyricsFetchOutcome {
                status: "rate_limited".to_string(),
                result: None,
                saved: None,
                retry_after_secs: Some(secs),
            };
        }
        Err(FetchError::Other(message)) => {
            tracing::warn!(path = %path.display(), error = %message, "LRCLIB lookup failed");
            return LyricsFetchOutcome::bare("error");
        }
    };

    let Some(text) = record.text().map(|t| t.to_string()) else {
        return LyricsFetchOutcome::bare("not_found");
    };
    let parsed = parse_lyrics(&text);
    if parsed.lines.is_empty() {
        return LyricsFetchOutcome::bare("not_found");
    }

    let saved = if !embed {
        None
    } else if currently_loaded {
        pending.queue(path.to_path_buf(), text);
        Some("pending".to_string())
    } else {
        match embed_into_file(path, &text) {
            Ok(where_) => Some(where_.to_string()),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "could not save fetched lyrics");
                None
            }
        }
    };

    LyricsFetchOutcome {
        status: "found".to_string(),
        result: Some(LyricsResult {
            source: Some("lrclib".to_string()),
            synced: parsed.synced,
            lines: parsed.lines,
        }),
        saved,
        retry_after_secs: None,
    }
}

/// The LRCLIB lookup proper: signature first, scored search as the fallback.
fn fetch_record(signature: &TrackSignature) -> Result<LrcLibRecord, FetchError> {
    // `/api/get` needs an artist. Without one the signature lookup cannot
    // run, and the search below is the only honest route.
    if !signature.artist.trim().is_empty() {
        match get_by_signature(signature) {
            Ok(record) => {
                if record_accepted(&record, signature) {
                    return Ok(record);
                }
                tracing::debug!("LRCLIB signature match did not fit; searching instead");
            }
            Err(FetchError::RateLimited(secs)) => return Err(FetchError::RateLimited(secs)),
            Err(e @ FetchError::Other(_)) => return Err(e),
            Err(FetchError::NotFound) => {}
        }
    }

    let mut query = format!("track_name={}", percent_encode(&signature.title));
    if !signature.artist.trim().is_empty() {
        query.push_str(&format!("&artist_name={}", percent_encode(&signature.artist)));
    }
    if !signature.album.trim().is_empty() {
        query.push_str(&format!("&album_name={}", percent_encode(&signature.album)));
    }
    let body = http_get(&format!("https://lrclib.net/api/search?{query}"))?;
    let candidates: Vec<LrcLibRecord> =
        serde_json::from_str(&body).map_err(|e| FetchError::Other(e.to_string()))?;
    choose_best(&candidates, signature).ok_or(FetchError::NotFound)
}

/// `GET /api/get` by track signature. The server answers only for a record
/// within ±2 s of the duration sent, which is most of the matching done —
/// [`record_accepted`] still verifies the title before anything is trusted.
fn get_by_signature(signature: &TrackSignature) -> Result<LrcLibRecord, FetchError> {
    let mut query = format!(
        "track_name={}&artist_name={}",
        percent_encode(&signature.title),
        percent_encode(&signature.artist)
    );
    if !signature.album.trim().is_empty() {
        query.push_str(&format!("&album_name={}", percent_encode(&signature.album)));
    }
    if (1.0..=3600.0).contains(&signature.duration) {
        query.push_str(&format!("&duration={}", signature.duration.round() as i64));
    }
    let body = http_get(&format!("https://lrclib.net/api/get?{query}"))?;
    serde_json::from_str(&body).map_err(|e| FetchError::Other(e.to_string()))
}

/// One bounded GET as text. 404 is LRCLIB's "no such track" — an outcome;
/// 429 carries a `Retry-After` the client must honour; anything else is a
/// failure with the status in the message.
fn http_get(url: &str) -> Result<String, FetchError> {
    let agent = ureq::AgentBuilder::new().timeout(REQUEST_TIMEOUT).build();
    let agent_name = user_agent();
    let response =
        agent.get(url).set("User-Agent", &agent_name).set("Accept", "application/json").call();

    let (status, retry_after, body) = match response {
        Ok(response) => {
            let status = response.status();
            let body = read_bounded(response);
            (status, None, body)
        }
        Err(ureq::Error::Status(code, response)) => {
            let retry_after =
                response.header("Retry-After").and_then(|v| v.trim().parse::<u64>().ok());
            (code, retry_after, read_bounded(response))
        }
        Err(e) => return Err(FetchError::Other(e.to_string())),
    };

    match status {
        200..=299 => Ok(body),
        404 => Err(FetchError::NotFound),
        429 => Err(FetchError::RateLimited(retry_after.unwrap_or(5))),
        other => Err(FetchError::Other(format!("LRCLIB answered {other}: {body}"))),
    }
}

fn read_bounded(response: ureq::Response) -> String {
    let mut bytes = Vec::new();
    let _ = response.into_reader().take(MAX_RESPONSE_BYTES).read_to_end(&mut bytes);
    decode(&bytes)
}

/// Percent-encode one query value: unreserved bytes pass, everything else
/// becomes `%XX` of its UTF-8 bytes. Spaces are `%20`, not `+` — either is
/// legal in a query, and `%20` cannot be misread as a literal plus.
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Lowercase, drop punctuation, collapse whitespace: the shape titles and
/// artists compare in, so `Beyoncé`… stays itself (letters are kept,
/// accents included) while `Song (feat. X)` and `Song feat X` meet.
pub(crate) fn normalise(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut spaced = false;
    for ch in value.chars() {
        if ch.is_alphanumeric() {
            if spaced && !out.is_empty() {
                out.push(' ');
            }
            spaced = false;
            out.extend(ch.to_lowercase());
        } else {
            spaced = true;
        }
    }
    out
}

/// Whether a record may be believed for this track at all: it has text, the
/// title matches, and the durations agree within LRCLIB's own ±2 s when
/// both are known. This is the gate that keeps a wrong lyric out of a file.
fn record_accepted(record: &LrcLibRecord, signature: &TrackSignature) -> bool {
    if record.text().is_none() {
        return false;
    }
    if record.duration > 0.0
        && signature.duration > 0.0
        && (record.duration - signature.duration).abs() > 2.0
    {
        return false;
    }
    let want_title = normalise(&signature.title);
    let got_title = normalise(&record.track_name);
    if want_title.is_empty() || got_title.is_empty() {
        return false;
    }
    if want_title != got_title
        && !got_title.contains(&want_title)
        && !want_title.contains(&got_title)
    {
        return false;
    }
    let want_artist = normalise(&signature.artist);
    if !want_artist.is_empty() {
        let got_artist = normalise(&record.artist_name);
        if want_artist != got_artist
            && !got_artist.contains(&want_artist)
            && !want_artist.contains(&got_artist)
        {
            return false;
        }
    }
    true
}

/// Score a candidate against the signature. Exact normalised title 3,
/// contained 2; artist likewise 2/1 (only when the signature has one);
/// album 1; minus the duration gap so the closest record wins a tie.
fn score_record(record: &LrcLibRecord, signature: &TrackSignature) -> Option<i32> {
    if !record_accepted(record, signature) {
        return None;
    }
    let (want_title, got_title) = (normalise(&signature.title), normalise(&record.track_name));
    let mut score = if want_title == got_title { 3 } else { 2 };

    let want_artist = normalise(&signature.artist);
    if !want_artist.is_empty() {
        let got_artist = normalise(&record.artist_name);
        score += if want_artist == got_artist { 2 } else { 1 };
    }
    let want_album = normalise(&signature.album);
    if !want_album.is_empty() && want_album == normalise(&record.album_name) {
        score += 1;
    }
    if record.duration > 0.0 && signature.duration > 0.0 {
        score -= (record.duration - signature.duration).abs() as i32;
    }
    Some(score)
}

/// The best acceptable candidate, if any. A search that returns twenty
/// near-misses must produce `None`, not the least-wrong of them, when the
/// caller is about to write the winner into someone's audio file.
fn choose_best(candidates: &[LrcLibRecord], signature: &TrackSignature) -> Option<LrcLibRecord> {
    candidates
        .iter()
        .filter_map(|record| score_record(record, signature).map(|s| (s, record)))
        .max_by_key(|(score, _)| *score)
        .map(|(_, record)| record.clone())
}

/// Write fetched lyrics where the next scan will find them: into the audio
/// file's own tag, or — when the container takes no lyrics tag — a `.lrc`
/// sidecar created fresh beside it. Never overwrites an existing sidecar:
/// one that exists was placed deliberately, and is presumably better.
fn embed_into_file(path: &Path, text: &str) -> Result<&'static str, String> {
    match tags::write_embedded_lyrics(path, text) {
        Ok(()) => return Ok("embedded"),
        // The format takes lyrics and will again in a moment; a sidecar would
        // be the wrong place for them.
        Err(e @ tags::TagWriteError::InUse(_)) => return Err(e.to_string()),
        Err(tag_error) => {
            tracing::debug!(path = %path.display(), error = %tag_error, "tag embed unavailable; trying sidecar");
        }
    }

    let sidecar = path.with_extension("lrc");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&sidecar)
        .map_err(|e| format!("writing {}: {e}", sidecar.display()))?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    Ok("sidecar")
}

/// Lyrics fetched online whose write into the audio file is waiting for
/// that file to unload.
///
/// Rewriting a tag header while the decoder streams the file would shift
/// the audio bytes under it (MP3's ID3v2 sits in front of every frame), so
/// a fetch during playback queues here instead. The state pump calls
/// [`flush_ready`](PendingEmbeds::flush_ready) whenever the engine's track
/// or state changes; entries for files no longer loaded are written on
/// their own threads, and [`flush_all`](PendingEmbeds::flush_all) writes the
/// rest as the app closes. An entry stays until its write has landed. Managed
/// by Tauri and reached from the fetch command.
#[derive(Debug, Default, Clone)]
pub struct PendingEmbeds {
    entries: std::sync::Arc<Mutex<Vec<PendingEmbed>>>,
}

#[derive(Debug, Clone)]
struct PendingEmbed {
    path: PathBuf,
    text: String,
    /// Writes already attempted. Bounded so a permanently locked file does
    /// not retry on every track change for the life of the session.
    attempts: u8,
    writing: bool,
}

impl PendingEmbeds {
    /// Queue (or replace) the embed for one file.
    pub fn queue(&self, path: PathBuf, text: String) {
        let mut queue = self.entries.lock();
        queue.retain(|entry| entry.path != path);
        queue.push(PendingEmbed { path, text, attempts: 0, writing: false });
    }

    /// Write one entry, and forget it once it has landed or failed too often.
    /// Newer lyrics queued for the file meanwhile are another entry, and stay.
    fn write_entry(&self, entry: &PendingEmbed) {
        let result = embed_into_file(&entry.path, &entry.text);
        let path = entry.path.display();
        match &result {
            Ok(place) => {
                tracing::info!(%path, saved = place, "fetched lyrics written into file");
            }
            Err(e) if entry.attempts + 1 >= 3 => {
                tracing::warn!(%path, error = %e, "giving up on writing fetched lyrics");
            }
            Err(e) => tracing::debug!(%path, error = %e, "lyrics not written yet"),
        }
        self.entries.lock().retain_mut(|waiting| {
            if waiting.path != entry.path || waiting.text != entry.text {
                return true;
            }
            waiting.writing = false;
            waiting.attempts += 1;
            result.is_err() && waiting.attempts < 3
        });
    }

    /// Write every queued file the engine has unloaded, each on its own
    /// thread so one large FLAC rewrite cannot stall the state pump that
    /// called this. A file still loaded — playing, paused, or the current
    /// track — stays queued. Failed writes get up to two retries.
    pub fn flush_ready(&self, current_path: Option<&str>, stopped: bool) {
        let loaded = current_path.filter(|_| !stopped);
        let ready: Vec<PendingEmbed> = self
            .entries
            .lock()
            .iter_mut()
            .filter(|entry| {
                let path = entry.path.to_string_lossy();
                !entry.writing && !loaded.is_some_and(|current| path.eq_ignore_ascii_case(current))
            })
            .map(|entry| {
                entry.writing = true;
                entry.clone()
            })
            .collect();

        for entry in ready {
            let queue = self.clone();
            let started = entry.clone();
            let spawned = std::thread::Builder::new()
                .name("auvyrix-lyrics-embed".into())
                .spawn(move || queue.write_entry(&entry));
            if spawned.is_err() {
                for waiting in self.entries.lock().iter_mut() {
                    if waiting.path == started.path {
                        waiting.writing = false;
                    }
                }
            }
        }
    }

    /// Write everything that is left, on this thread: the app is closing, and
    /// this queue is the only place these lyrics are.
    pub fn flush_all(&self) {
        let entries = self.entries.lock().clone();
        for entry in &entries {
            self.write_entry(entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timed(text: &str) -> Vec<(f64, String)> {
        parse_lyrics(text)
            .lines
            .iter()
            .map(|l| (l.time.expect("timed line"), l.text.clone()))
            .collect()
    }

    #[test]
    fn a_synced_lrc_parses_timestamps_and_sorts_them() {
        let parsed = parse_lyrics(
            "[ti:Blue Monday]\n[00:12.50]Second line\n[00:05.00]First line\n[ar:New Order]",
        );
        assert!(parsed.synced);
        // Metadata is not a lyric, and the earlier stamp sorts first.
        assert_eq!(
            timed("[00:12.50]Second line\n[00:05.00]First line"),
            [(5.0, "First line".to_string()), (12.5, "Second line".to_string())]
        );
        assert_eq!(parsed.lines.len(), 2);
    }

    #[test]
    fn a_line_with_two_timestamps_appears_at_both() {
        let lines = timed("[00:01.00][00:31.00]Chorus repeats");
        assert_eq!(
            lines,
            [(1.0, "Chorus repeats".to_string()), (31.0, "Chorus repeats".to_string())]
        );
    }

    #[test]
    fn timestamp_spellings_parse() {
        assert_eq!(parse_timestamp("01:30"), Some(90.0));
        assert_eq!(parse_timestamp("01:30.5"), Some(90.5));
        assert_eq!(parse_timestamp("01:30.05"), Some(90.05));
        assert_eq!(parse_timestamp("01:30:50"), Some(90.5), "centiseconds after a colon");
        assert_eq!(parse_timestamp("75:00.00"), Some(4500.0), "minutes run past 59");
        assert_eq!(parse_timestamp("00:12,34"), Some(12.34), "comma fraction");
    }

    #[test]
    fn things_that_are_not_timestamps_stay_text() {
        assert_eq!(parse_timestamp("aa:bb"), None);
        assert_eq!(parse_timestamp("12"), None);
        assert_eq!(parse_timestamp("12:75"), None, "a seconds field past 59 is not a time");
        assert_eq!(parse_timestamp("12:34."), None);
        assert_eq!(parse_timestamp("ti:Title"), None);
    }

    #[test]
    fn the_offset_tag_shifts_every_stamp_earlier_and_clamps_at_zero() {
        // Effective time = tag time − offset: a positive offset declares the
        // lyrics run early, so they are pulled back; nothing goes negative.
        let lines = timed("[offset:+1000]\n[00:00.50]Too early\n[00:10.00]On time");
        assert_eq!(lines, [(0.0, "Too early".to_string()), (9.0, "On time".to_string())]);

        let lines = timed("[offset:-500]\n[00:01.00]Delayed");
        assert_eq!(lines, [(1.5, "Delayed".to_string())]);
    }

    #[test]
    fn enhanced_word_tags_are_stripped_from_the_line() {
        let lines = timed("[00:05.00]<00:05.00>Blue <00:05.40>Monday");
        assert_eq!(lines, [(5.0, "Blue Monday".to_string())]);
    }

    #[test]
    fn plain_text_stays_plain_with_its_blank_lines() {
        let parsed = parse_lyrics("\nFirst line\n\nSecond verse\n\n");
        assert!(!parsed.synced);
        let texts: Vec<&str> = parsed.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["First line", "", "Second verse"]);
        assert!(parsed.lines.iter().all(|l| l.time.is_none()));
    }

    #[test]
    fn a_bracketed_line_that_is_neither_tag_nor_time_is_sung_text() {
        let parsed = parse_lyrics("[Chorus]\nWe sing");
        let texts: Vec<&str> = parsed.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["[Chorus]", "We sing"]);
    }

    #[test]
    fn mixed_text_is_synced_and_drops_the_untimed_lines() {
        let parsed = parse_lyrics("An untimed intro\n[00:03.00]Timed\n[00:04.00]Also timed");
        assert!(parsed.synced);
        assert_eq!(parsed.lines.len(), 2);
    }

    #[test]
    fn metadata_only_text_has_no_lyrics() {
        let parsed = parse_lyrics("[ti:Title]\n[ar:Artist]\n[offset:+100]");
        assert!(parsed.lines.is_empty());
    }

    #[test]
    fn a_sidecar_lrc_is_found_beside_a_dummy_audio_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = dir.path().join("01 Song.mp3");
        std::fs::write(&song, b"not really audio").expect("writing the dummy");
        std::fs::write(dir.path().join("01 Song.lrc"), "[00:01.00]Hello\n[00:02.00]World")
            .expect("writing the sidecar");

        let found = scan(&song, &LyricsScanOptions::default());
        assert_eq!(found.source.as_deref(), Some("sidecar"));
        assert!(found.synced);
        assert_eq!(found.lines.len(), 2);
        assert_eq!(found.lines[0].text, "Hello");
    }

    #[test]
    fn no_source_means_no_lyrics_not_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = dir.path().join("quiet.flac");
        std::fs::write(&song, b"not really audio").expect("writing the dummy");

        let found = scan(&song, &LyricsScanOptions::default());
        assert_eq!(found.source, None);
        assert!(found.lines.is_empty());
    }

    #[test]
    fn turning_sources_off_turns_the_scan_off() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = dir.path().join("01 Song.mp3");
        std::fs::write(&song, b"not really audio").expect("writing the dummy");
        std::fs::write(dir.path().join("01 Song.lrc"), "[00:01.00]Hello").expect("writing");

        let off = LyricsScanOptions { embedded: true, sidecar: false, prefer_embedded: true };
        assert_eq!(scan(&song, &off).source, None);
    }

    /// A minimal but real MP3: an ID3v2.3 tag carrying one USLT frame, then
    /// MPEG-1 Layer III frames — the shape the tag reader already proves on
    /// other fields, here for the lyrics frame.
    fn mp3_with_uslt(dir: &Path, lyrics: &str) -> std::path::PathBuf {
        let mut payload = vec![0x00]; // ISO-8859-1
        payload.extend_from_slice(b"eng"); // language
        payload.extend_from_slice(&[0]); // empty description, terminated
        payload.extend_from_slice(lyrics.as_bytes());

        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(b"USLT");
        body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(&payload);

        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"ID3");
        bytes.extend_from_slice(&[3, 0, 0]);
        let size = body.len() as u32;
        bytes.extend_from_slice(&[
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ]);
        bytes.extend_from_slice(&body);
        for _ in 0..4 {
            bytes.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
            bytes.extend_from_slice(&[0u8; 413]);
        }

        let path = dir.join("tagged.mp3");
        std::fs::write(&path, &bytes).expect("writing the fixture");
        path
    }

    #[test]
    fn embedded_uslt_lyrics_are_scanned_from_an_mp3() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = mp3_with_uslt(dir.path(), "Blue Monday\nHow does it feel");

        let found = scan(&song, &LyricsScanOptions::default());
        assert_eq!(found.source.as_deref(), Some("embedded"));
        assert!(!found.synced, "plain embedded text stays plain");
        let texts: Vec<&str> = found.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Blue Monday", "How does it feel"]);
    }

    #[test]
    fn an_embedded_lrc_text_parses_as_synced() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = mp3_with_uslt(dir.path(), "[00:01.00]Synced in a tag");

        let found = scan(&song, &LyricsScanOptions::default());
        assert_eq!(found.source.as_deref(), Some("embedded"));
        assert!(found.synced);
        assert_eq!(found.lines[0].time, Some(1.0));
    }

    #[test]
    fn embedded_wins_by_default_and_the_sidecar_wins_when_asked() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = mp3_with_uslt(dir.path(), "From the tag");
        std::fs::write(dir.path().join("tagged.lrc"), "From the sidecar").expect("writing");

        let embedded_first = scan(&song, &LyricsScanOptions::default());
        assert_eq!(embedded_first.lines[0].text, "From the tag");

        let sidecar_first = scan(
            &song,
            &LyricsScanOptions { embedded: true, sidecar: true, prefer_embedded: false },
        );
        assert_eq!(sidecar_first.source.as_deref(), Some("sidecar"));
        assert_eq!(sidecar_first.lines[0].text, "From the sidecar");
    }

    #[test]
    fn enhanced_word_tags_become_timed_words() {
        let parsed = parse_lyrics("[00:05.00]<00:05.00>Blue <00:05.40>Monday");
        assert!(parsed.synced);
        let line = &parsed.lines[0];
        assert_eq!(line.text, "Blue Monday");
        assert_eq!(
            line.words,
            [
                LyricsWord { time: 5.0, text: "Blue ".to_string() },
                LyricsWord { time: 5.4, text: "Monday".to_string() }
            ]
        );
    }

    #[test]
    fn a_literal_angle_bracket_stays_in_the_text() {
        let lines = timed("[00:05.00]a < b");
        assert_eq!(lines, [(5.0, "a < b".to_string())]);
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(percent_encode("Blue Monday"), "Blue%20Monday");
        assert_eq!(percent_encode("AC/DC & Co?"), "AC%2FDC%20%26%20Co%3F");
        assert_eq!(percent_encode("Beyoncé"), "Beyonc%C3%A9");
        assert_eq!(percent_encode("plain-_.~9"), "plain-_.~9");
    }

    fn signature() -> TrackSignature {
        TrackSignature {
            title: "Blue Monday".to_string(),
            artist: "New Order".to_string(),
            album: "Power, Corruption & Lies".to_string(),
            duration: 256.0,
        }
    }

    fn records(json: &str) -> Vec<LrcLibRecord> {
        serde_json::from_str(json).expect("fixture parses")
    }

    #[test]
    fn search_prefers_synced_text_over_plain() {
        let found = records(
            r#"[{"trackName":"Blue Monday","artistName":"New Order","albumName":"Power, Corruption & Lies","duration":255.6,"instrumental":false,"plainLyrics":"plain words","syncedLyrics":"[00:01.00]timed words"}]"#,
        );
        let record = choose_best(&found, &signature()).expect("a match");
        assert_eq!(record.text(), Some("[00:01.00]timed words"));
    }

    #[test]
    fn a_candidate_at_the_wrong_duration_is_never_chosen() {
        // Same title and artist, three minutes longer: a different
        // recording. Embedding its lyrics would put the wrong words in the
        // file, so the answer is none.
        let found = records(
            r#"[{"trackName":"Blue Monday","artistName":"New Order","duration":436,"instrumental":false,"plainLyrics":"elsewhere"}]"#,
        );
        assert!(choose_best(&found, &signature()).is_none());
    }

    #[test]
    fn the_closest_match_wins_among_acceptable_candidates() {
        let found = records(
            r#"[
                {"trackName":"Blue Monday","artistName":"Someone Else","duration":256,"plainLyrics":"wrong artist"},
                {"trackName":"Blue Monday","artistName":"New Order","duration":254,"plainLyrics":"the right one"}
            ]"#,
        );
        let record = choose_best(&found, &signature()).expect("a match");
        assert_eq!(record.text(), Some("the right one"));
    }

    #[test]
    fn an_instrumental_record_has_no_text_to_embed() {
        let found = records(
            r#"[{"trackName":"Blue Monday","artistName":"New Order","duration":256,"instrumental":true,"plainLyrics":null,"syncedLyrics":null}]"#,
        );
        assert!(choose_best(&found, &signature()).is_none());
    }

    #[test]
    fn writing_lyrics_into_an_mp3_tag_round_trips_through_the_scan() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = mp3_with_uslt(dir.path(), "old words");

        tags::write_embedded_lyrics(&song, "[00:01.00]written in").expect("writing");

        let found = scan(&song, &LyricsScanOptions::default());
        assert_eq!(found.source.as_deref(), Some("embedded"));
        assert!(found.synced);
        assert_eq!(found.lines[0].text, "written in");
    }

    #[test]
    fn writing_lyrics_into_an_untagged_mp3_creates_the_tag() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut bytes: Vec<u8> = Vec::new();
        for _ in 0..4 {
            bytes.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
            bytes.extend_from_slice(&[0u8; 413]);
        }
        let song = dir.path().join("bare.mp3");
        std::fs::write(&song, &bytes).expect("writing the fixture");

        tags::write_embedded_lyrics(&song, "[00:02.00]brand new").expect("writing");

        let found = scan(&song, &LyricsScanOptions::default());
        assert_eq!(found.source.as_deref(), Some("embedded"));
        assert_eq!(found.lines[0].text, "brand new");
    }

    #[test]
    fn a_queued_embed_lands_when_the_file_unloads() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = mp3_with_uslt(dir.path(), "old words");

        let pending = PendingEmbeds::default();
        pending.queue(song.clone(), "[00:03.00]queued in".to_string());
        // Still loaded: nothing may be written yet.
        let still = song.to_str().expect("utf-8").to_string();
        pending.flush_ready(Some(&still), false);
        let before = scan(&song, &LyricsScanOptions::default());
        assert_eq!(before.lines[0].text, "old words");

        // Unloaded: the write runs on its own thread, so poll briefly.
        pending.flush_ready(None, false);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let found = scan(&song, &LyricsScanOptions::default());
            if found.lines.first().is_some_and(|l| l.text == "queued in") {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "queued embed never landed");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn closing_the_app_writes_the_lyrics_still_waiting() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = mp3_with_uslt(dir.path(), "old words");
        let pending = PendingEmbeds::default();
        pending.queue(song.clone(), "[00:03.00]queued in".to_string());
        pending.flush_all();
        assert_eq!(scan(&song, &LyricsScanOptions::default()).lines[0].text, "queued in");
        assert!(pending.entries.lock().is_empty());
    }
}
