//! The explicit play queue, and the playlist files it exchanges with the
//! outside world.
//!
//! This replaces the frontend stand-in that used to decide what plays next.
//! The stand-in lived in whichever webview happened to be playing, which is
//! why Previous and Next from the tray and from the mini player had to be
//! relayed to the main window, and why auto-advancing past the one armed
//! gapless track needed that window's webview to still be running. Both
//! limitations were consequences of the list living in the frontend; here it
//! lives in Rust, behind one mutex, and every surface — main window, mini
//! player, tray, and the state pump that notices a track ending — asks the
//! same object what follows.
//!
//! The queue is **session state**. It is not written to disk: what survives a
//! restart is the saved playlists ([`crate::library::db`] schema v6) and the
//! repeat/shuffle modes (the `playback` settings section). A queue restored
//! from nowhere would be a list the user did not ask to hear again.
//!
//! Shuffle is a *play order*, not a second list. [`PlayQueue`] stores tracks
//! in the order they arrived (`items`) and a permutation (`order`: play
//! position → storage index). Turning shuffle off is therefore just resetting
//! the permutation to the identity — there is no "original list" copy to keep
//! in step, and edits (enqueue, remove, move) apply to the storage list and
//! renumber the permutation, so they cannot desynchronise the two the way a
//! copied list could.
//!
//! Nothing in here touches the audio thread. The engine is told, in order:
//! load this file, then pre-open that one (`hint_path`). The queue never
//! computes playback truth — whether the file actually plays is the engine's
//! to report — it only decides what *should* follow.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::stream::{SourceId, StreamKey};

/// One playable row, from wherever it came — a library track, a folder
/// listing, a playlist file. The webview's `PlaylistItem` is this shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    pub path: String,
    pub title: String,
    /// The artist where the source has one, empty where it does not.
    pub subtitle: String,
    /// Thumbnail cache key, or `None` for a file the scanner has never seen.
    pub artwork_id: Option<String>,
    /// Seconds; 0 when not known without decoding the file.
    pub duration: f64,
}

/// What happens when the current track ends — and, by extension, what the
/// transport's Next key means at the end of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    #[default]
    Off,
    /// Loop the whole queue.
    All,
    /// Loop the current track. The engine can now do this gaplessly — it
    /// pre-opens a second decoder on the same file — where the stand-in
    /// playlist had to reload the file and accept a gap at the loop point.
    One,
}

/// The queue as the webview renders it: tracks already in play order, so the
/// UI never has to reason about the permutation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueueSnapshot {
    /// Where the queue came from — an album name, a folder path, a playlist
    /// name — or `None` before anything has been queued.
    pub source: Option<String>,
    pub items: Vec<QueueItem>,
    /// Position in play order of the playing track, or -1.
    pub index: i32,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub has_next: bool,
    pub has_previous: bool,
}

/// What the queue decided when a track ran out on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Advance {
    /// Load and play this path (the caller then arms the following hint).
    Load(String),
    /// Nothing follows. The caller clears the engine's hint.
    Stop,
}

/// A shuffle toy that is not worth a crate: xorshift64* over a time-seeded
/// state. Fisher–Yates does not care about the quality of the bits, only
/// that they are not the same sequence every launch.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn seeded() -> Self {
        let nanos =
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        // A zero state is a fixed point of xorshift; never hand it one.
        Self(nanos | 1)
    }

    /// A number from 0 up to, not including, `bound`.
    pub(crate) fn below(&mut self, bound: usize) -> usize {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        let value = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (value % bound.max(1) as u64) as usize
    }
}

/// A random play order over `count` tracks, with storage index `first` (when
/// there is one) at the front and everything else behind it.
///
/// The playing track leads because play only runs forwards: a track left in
/// the middle of a shuffled list strands whatever landed ahead of it, and one
/// left at the end is followed by nothing at all.
fn shuffled_order(count: usize, first: Option<usize>, rng: &mut Rng) -> Vec<usize> {
    let mut rest: Vec<usize> = (0..count).filter(|&i| Some(i) != first).collect();
    for i in (1..rest.len()).rev() {
        let j = rng.below(i + 1);
        rest.swap(i, j);
    }
    first.into_iter().chain(rest).collect()
}

fn identity(count: usize) -> Vec<usize> {
    (0..count).collect()
}

#[derive(Debug, Clone)]
pub struct PlayQueue {
    /// Tracks in the order they arrived. Playback order is `order` over this.
    items: Vec<QueueItem>,
    /// Play position → index into `items`.
    order: Vec<usize>,
    /// Play position of the current track, or -1.
    index: i32,
    source: Option<String>,
    repeat: RepeatMode,
    shuffle: bool,
}

impl Default for PlayQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayQueue {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            order: Vec::new(),
            index: -1,
            source: None,
            repeat: RepeatMode::Off,
            shuffle: false,
        }
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            source: self.source.clone(),
            items: self.play_order().collect(),
            index: self.index,
            repeat: self.repeat,
            shuffle: self.shuffle,
            has_next: self.step(1) >= 0,
            has_previous: self.step(-1) >= 0,
        }
    }

    /// Tracks in play order.
    fn play_order(&self) -> impl Iterator<Item = QueueItem> + '_ {
        self.order.iter().filter_map(|&i| self.items.get(i).cloned())
    }

    /// The current track, if the queue is pointed at one.
    pub fn current(&self) -> Option<&QueueItem> {
        self.item_at(self.index)
    }

    fn item_at(&self, position: i32) -> Option<&QueueItem> {
        if position < 0 {
            return None;
        }
        let storage = *self.order.get(position as usize)?;
        self.items.get(storage)
    }

    fn position_of_path(&self, path: &str) -> i32 {
        self.order
            .iter()
            .position(|&i| self.items.get(i).is_some_and(|item| item.path == path))
            .map(|p| p as i32)
            .unwrap_or(-1)
    }

    /// The play position `delta` steps from the current one, wrapping under
    /// repeat-all, or -1 when there is nothing there. One place, so next,
    /// previous, the gapless hint and the rendered list cannot disagree
    /// about where the queue ends.
    ///
    /// Repeat-one does not wrap here: "next" under repeat-one is the current
    /// track again, which is [`Self::hint_path`]'s answer rather than a step.
    pub fn step(&self, delta: i32) -> i32 {
        let count = self.order.len() as i32;
        if self.index < 0 || count == 0 {
            return -1;
        }
        let target = self.index + delta;
        if (0..count).contains(&target) {
            return target;
        }
        if self.repeat != RepeatMode::All {
            return -1;
        }
        target.rem_euclid(count)
    }

    /// Replace the queue without starting playback — what a browse screen
    /// does when it reloads under a playing track. The position is
    /// re-pointed at `playing` if it is still present.
    pub fn set_items(&mut self, source: String, items: Vec<QueueItem>, playing: Option<&str>) {
        self.source = Some(source);
        self.items = items;
        let count = self.items.len();
        let current = playing.and_then(|p| self.items.iter().position(|i| i.path == p));
        self.order = if self.shuffle {
            shuffled_order(count, current, &mut Rng::seeded())
        } else {
            identity(count)
        };
        self.index = match current {
            Some(_) if self.shuffle => 0,
            Some(storage) => storage as i32,
            None => -1,
        };
    }

    /// Refresh the display fields of every row naming `path`, in place.
    ///
    /// What a tag edit needs: the file’s title, artist or cover changed under
    /// the same path, and the queue rows copied from it would otherwise keep —
    /// and keep painting — the old ones. `None` leaves a field alone. Order,
    /// index and modes are untouched (unlike [`Self::set_items`], which
    /// re-derives the play order).
    pub fn update_item(
        &mut self,
        path: &str,
        title: Option<&str>,
        subtitle: Option<&str>,
        artwork_id: Option<Option<&str>>,
    ) {
        for item in self.items.iter_mut().filter(|item| item.path.eq_ignore_ascii_case(path)) {
            if let Some(title) = title {
                item.title = title.to_owned();
            }
            if let Some(subtitle) = subtitle {
                item.subtitle = subtitle.to_owned();
            }
            if let Some(artwork_id) = artwork_id {
                item.artwork_id = artwork_id.map(str::to_owned);
            }
        }
    }

    /// Replace the queue and start it at `position` in one step — what
    /// clicking a track does. Returns the track to load, if the position
    /// named one. The clicked row is the row that plays even with shuffle
    /// on: it goes to the front and the rest are randomised behind it,
    /// because a shuffle that answers a click with a different track reads
    /// as a bug in the shuffle.
    ///
    /// `already_shuffled` is the library-wide shuffle, whose rows arrive
    /// randomised by SQLite. Their given order *is* the play order, and the
    /// queue records shuffle as on with nothing to restore — turning it off
    /// afterwards leaves this list as it arrived.
    pub fn play_list(
        &mut self,
        source: String,
        items: Vec<QueueItem>,
        position: usize,
        already_shuffled: bool,
    ) -> Option<QueueItem> {
        self.source = Some(source);
        self.items = items;
        let count = self.items.len();
        self.index = -1;

        if already_shuffled {
            self.order = identity(count);
            self.shuffle = true;
            return self.play_at(0);
        }
        if position >= count {
            self.order = identity(count);
            return None;
        }
        if self.shuffle {
            self.order = shuffled_order(count, Some(position), &mut Rng::seeded());
            self.play_at(0)
        } else {
            self.order = identity(count);
            self.play_at(position as i32)
        }
    }

    /// Point the queue at a play position and return the track to load.
    pub fn play_at(&mut self, position: i32) -> Option<QueueItem> {
        let item = self.item_at(position)?.clone();
        self.index = position;
        Some(item)
    }

    /// Play the first queued track at `path`, if the queue holds it.
    pub fn play_path(&mut self, path: &str) -> Option<QueueItem> {
        let position = self.position_of_path(path);
        if position < 0 {
            return None;
        }
        self.play_at(position)
    }

    /// The next track, loaded. `None` at the end of a non-looping queue.
    /// Named `next_track`, not `next`: this type is not an iterator, and
    /// clippy is right that the short name would lie about that.
    pub fn next_track(&mut self) -> Option<QueueItem> {
        let target = self.step(1);
        if target < 0 {
            return None;
        }
        self.play_at(target)
    }

    /// The previous track, loaded. Restarting the current track when a few
    /// seconds in is the callers' rule (it needs the engine's position);
    /// this only steps.
    pub fn previous(&mut self) -> Option<QueueItem> {
        let target = self.step(-1);
        if target < 0 {
            return None;
        }
        self.play_at(target)
    }

    pub fn set_repeat(&mut self, repeat: RepeatMode) {
        self.repeat = repeat;
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Turn shuffle on or off over the queue that is playing.
    ///
    /// On: the playing track moves to the front and every other track is
    /// shuffled behind it, so the whole list is still to come wherever in it
    /// shuffle was pressed. Playback itself is not touched. Off: the
    /// permutation resets to the arrival order and the position
    /// follows the playing track into it. For a library-shuffle list the
    /// arrival order is the shuffled list itself, so off changes nothing
    /// visible — which is the honest meaning of "stop shuffling" there.
    pub fn set_shuffle(&mut self, on: bool, playing: Option<&str>) {
        if on == self.shuffle {
            return;
        }
        self.shuffle = on;
        if on {
            // The storage index, not the play position: the two differ once
            // anything has moved, and mixing them up points the queue at a
            // track that is not the one playing.
            let current = usize::try_from(self.index).ok().and_then(|p| self.order.get(p).copied());
            self.order = shuffled_order(self.items.len(), current, &mut Rng::seeded());
            self.index = if current.is_some() { 0 } else { -1 };
        } else {
            // Read the playing track's storage index before the reset: after
            // it, a play position and a storage index are the same number.
            let storage = if self.index >= 0 {
                self.order.get(self.index as usize).copied()
            } else {
                playing.and_then(|p| self.items.iter().position(|i| i.path == p))
            };
            self.order = identity(self.items.len());
            self.index = storage.map(|i| i as i32).unwrap_or(-1);
        }
    }

    /// Append tracks to the end of the queue. They play after everything
    /// already queued, shuffled or not.
    pub fn enqueue(&mut self, items: Vec<QueueItem>) {
        for item in items {
            self.order.push(self.items.len());
            self.items.push(item);
        }
    }

    /// Remove the track at a play position. Removing the playing track
    /// leaves the position at -1: the engine keeps playing the file, but
    /// the queue no longer claims it, so nothing is armed after it.
    pub fn remove_at(&mut self, position: i32) -> bool {
        if position < 0 || position as usize >= self.order.len() {
            return false;
        }
        let storage = self.order.remove(position as usize);
        if position < self.index {
            self.index -= 1;
        } else if position == self.index {
            self.index = -1;
        }
        self.items.remove(storage);
        for entry in &mut self.order {
            if *entry > storage {
                *entry -= 1;
            }
        }
        if self.items.is_empty() {
            self.index = -1;
        }
        true
    }

    /// Move a track to a new play position, keeping the position pointed at
    /// the track that is playing.
    ///
    /// While the list plays in the order it is stored, the move edits that
    /// stored order: it is the order shuffle-off goes back to, and a user who
    /// arranged a list expects to get their arrangement back. A move made in a
    /// shuffled list edits the shuffle, and goes when the shuffle does.
    pub fn move_to(&mut self, from: i32, to: i32) -> bool {
        let count = self.order.len() as i32;
        if from < 0 || to < 0 || from >= count || to >= count || from == to {
            return false;
        }
        if self.order.iter().copied().eq(0..self.items.len()) {
            let item = self.items.remove(from as usize);
            self.items.insert(to as usize, item);
        } else {
            let entry = self.order.remove(from as usize);
            self.order.insert(to as usize, entry);
        }
        if self.index == from {
            self.index = to;
        } else if from < self.index && to >= self.index {
            self.index -= 1;
        } else if from > self.index && to <= self.index {
            self.index += 1;
        }
        true
    }

    /// Empty the queue. The modes survive: they are preferences, not list
    /// state. Playback does not — the engine is told to clear its hint by
    /// the caller, and a playing file keeps playing untracked. The queue
    /// holds paths and display fields only; clearing it never touches files
    /// on disk.
    pub fn clear(&mut self) {
        self.items.clear();
        self.order.clear();
        self.index = -1;
        self.source = None;
    }

    /// What follows the current track when it ends on its own, for the state
    /// pump. Repeat-one reloads the current track only if the gapless loop
    /// did not hold (no hint was armed, or the format switch failed back to
    /// a stop) — the seamless path is the hint, not this.
    pub fn advance_after_end(&mut self) -> Advance {
        if self.repeat == RepeatMode::One {
            if let Some(item) = self.current() {
                return Advance::Load(item.path.clone());
            }
            return Advance::Stop;
        }
        match self.next_track() {
            Some(item) => Advance::Load(item.path),
            None => {
                self.index = -1;
                Advance::Stop
            }
        }
    }

    /// Re-point the position at whatever the engine says is playing.
    /// Returns whether the position moved. Unknown paths land at -1: the
    /// engine is playing something the queue does not hold.
    ///
    /// The following track is tried before the rest of the list. A list may
    /// hold one song twice, and taking the first row with that path would
    /// send the queue back to the earlier copy and round again for good.
    pub fn sync_to_engine(&mut self, playing: &str) -> bool {
        if self.current().is_some_and(|item| item.path == playing) {
            return false;
        }
        self.index =
            self.following_position(playing).unwrap_or_else(|| self.position_of_path(playing));
        true
    }

    /// Follow the engine over a boundary it crossed by itself, onto the track
    /// it had been told comes next.
    ///
    /// Separate from [`Self::sync_to_engine`] because the path alone cannot
    /// say this happened when the same song is queued twice in a row: only
    /// the engine's own count of crossings tells the second copy starting
    /// from the first one still playing. Repeat-one crosses onto itself and
    /// stays where it is.
    pub fn follow_boundary(&mut self, playing: &str) {
        let looping = self.repeat == RepeatMode::One
            && self.current().is_some_and(|item| item.path == playing);
        if looping {
            return;
        }
        match self.following_position(playing) {
            Some(position) => self.index = position,
            None => {
                self.sync_to_engine(playing);
            }
        }
    }

    /// The position after the current one, if that row is `path`.
    fn following_position(&self, path: &str) -> Option<i32> {
        let next = self.step(1);
        self.item_at(next).is_some_and(|item| item.path == path).then_some(next)
    }

    /// The cover of the queued item naming `path`.
    pub fn artwork_of(&self, path: &str) -> Option<String> {
        self.items.iter().find(|item| item.path == path)?.artwork_id.clone()
    }

    /// Give every queued track of one streamed item the same cover, and say
    /// whether any was there. The cover can arrive after the tracks were
    /// queued, and the queue holds a copy.
    pub fn set_stream_cover(&mut self, source: SourceId, item: &str, artwork_id: &str) -> bool {
        let mut found = false;
        for queued in &mut self.items {
            let key = StreamKey::parse(&queued.path);
            if key.is_some_and(|key| key.source == source && key.item == item) {
                queued.artwork_id = Some(artwork_id.to_owned());
                found = true;
            }
        }
        found
    }

    /// The file the engine should pre-open behind the current one.
    ///
    /// Repeat-one names the current file itself: a second decoder on the
    /// same file is independent of the playing one, so the loop crosses the
    /// boundary gaplessly instead of stopping to reload. No current track,
    /// no hint.
    pub fn hint_path(&self) -> Option<String> {
        if self.repeat == RepeatMode::One {
            return self.current().map(|item| item.path.clone());
        }
        let target = self.step(1);
        self.item_at(target).map(|item| item.path.clone())
    }
}

// --- playlist files ---------------------------------------------------------
//
// m3u and pls, read and written. Both are line-oriented formats other
// software has written loosely for decades, so the readers are permissive
// (unknown lines ignored, keys case-insensitive, entries ordered by their
// number where the format numbers them) and the writers are plain and
// predictable. Paths in a file are resolved against the file's folder, and
// written relative to it when the target is inside it — a playlist that
// only works where it was written is not much of a playlist.

/// Largest playlist file read. A library of 50k tracks writes an m3u of
/// roughly 3 MB, so this is headroom, not a limit anyone should reach.
const MAX_PLAYLIST_BYTES: u64 = 16 * 1024 * 1024;

/// Read a playlist file (`.m3u`, `.m3u8` or `.pls`, by extension) into queue
/// items. Bounded: the file is untrusted input like any other the scanner
/// reads.
pub fn read_playlist_file(path: &Path) -> Result<Vec<QueueItem>, String> {
    let extension =
        path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !matches!(extension.as_str(), "m3u" | "m3u8" | "pls") {
        return Err(format!("not a playlist file: {}", path.display()));
    }
    let mut file = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_PLAYLIST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_PLAYLIST_BYTES {
        return Err(format!("playlist file is too large: {}", path.display()));
    }
    let text = String::from_utf8_lossy(&bytes);
    let base = path.parent().unwrap_or_else(|| Path::new(""));
    Ok(match extension.as_str() {
        "pls" => parse_pls(&text, base),
        _ => parse_m3u(&text, base),
    })
}

/// Write `items` as a playlist file, format by the extension of `path`.
pub fn write_playlist_file(path: &Path, items: &[QueueItem]) -> Result<(), String> {
    let extension =
        path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let base = path.parent().unwrap_or_else(|| Path::new(""));
    let text = match extension.as_str() {
        "m3u" | "m3u8" => write_m3u(items, base),
        "pls" => write_pls(items, base),
        _ => return Err(format!("not a playlist file name: {}", path.display())),
    };
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Resolve a path as written in a playlist file against the file's folder.
/// `file://` URIs (and the `/C:/…` spelling Windows writers produce) are
/// unwrapped; everything else is a filesystem path as-is.
fn resolve(base: &Path, raw: &str) -> String {
    let raw = raw.trim();
    let stripped = raw.strip_prefix("file://").unwrap_or(raw);
    let stripped =
        if stripped.len() >= 3 && stripped.starts_with('/') && stripped.as_bytes()[2] == b':' {
            &stripped[1..]
        } else {
            stripped
        };
    let candidate = PathBuf::from(stripped);
    let resolved = if candidate.is_absolute() { candidate } else { base.join(candidate) };
    resolved.display().to_string()
}

/// The path to write for `item` in a file living in `base`: relative when
/// the target is inside that folder, absolute otherwise. A stream is written
/// as its public address, since no other player knows a stream key.
fn display_path(item: &QueueItem, base: &Path) -> String {
    if let Some(key) = StreamKey::parse(&item.path) {
        return key.public_url();
    }
    let path = Path::new(&item.path);
    match path.strip_prefix(base) {
        Ok(relative) => relative.display().to_string().replace('\\', "/"),
        Err(_) => item.path.clone(),
    }
}

fn file_title(path: &str) -> String {
    Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or(path).to_string()
}

/// Parse m3u/m3u8 text. `#EXTINF:<seconds>,<title>` names the entry that
/// follows it; a bare path is an untitled entry titled by its file name.
fn parse_m3u(text: &str, base: &Path) -> Vec<QueueItem> {
    let mut items = Vec::new();
    let mut pending: Option<(f64, String)> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (title, duration) = match rest.split_once(',') {
                Some((seconds, title)) => {
                    let seconds: f64 = seconds.trim().parse().unwrap_or(-1.0);
                    (title.trim().to_string(), if seconds > 0.0 { seconds } else { 0.0 })
                }
                None => (String::new(), 0.0),
            };
            pending = Some((duration, title));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let path = resolve(base, line);
        let (duration, title) = pending.take().unwrap_or_default();
        items.push(QueueItem {
            title: if title.is_empty() { file_title(&path) } else { title },
            path,
            subtitle: String::new(),
            artwork_id: None,
            duration,
        });
    }
    items
}

fn write_m3u(items: &[QueueItem], base: &Path) -> String {
    let mut out = String::from("#EXTM3U\n");
    for item in items {
        let seconds = if item.duration > 0.0 { item.duration.round() as i64 } else { -1 };
        // One line, whatever the title claims: a newline in it would be a
        // second entry to every other reader of this file.
        let title: String = item.title.chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
        out.push_str(&format!("#EXTINF:{seconds},{title}\n"));
        out.push_str(&format!("{}\n", display_path(item, base)));
    }
    out
}

/// Parse pls text. Entries are numbered (`File1`, `Title1`, `Length1`) and
/// come back in number order; gaps and duplicates keep the last write.
fn parse_pls(text: &str, base: &Path) -> Vec<QueueItem> {
    let mut files: BTreeMap<usize, String> = BTreeMap::new();
    let mut titles: BTreeMap<usize, String> = BTreeMap::new();
    let mut lengths: BTreeMap<usize, f64> = BTreeMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        let digits: String = key.chars().filter(|c| c.is_ascii_digit()).collect();
        let Ok(number) = digits.parse::<usize>() else { continue };
        if key.starts_with("file") {
            files.insert(number, value.to_string());
        } else if key.starts_with("title") {
            titles.insert(number, value.to_string());
        } else if key.starts_with("length") {
            let seconds: f64 = value.parse().unwrap_or(-1.0);
            lengths.insert(number, if seconds > 0.0 { seconds } else { 0.0 });
        }
    }
    files
        .into_iter()
        .map(|(number, raw)| {
            let path = resolve(base, &raw);
            let title = titles.get(&number).cloned().unwrap_or_default();
            QueueItem {
                title: if title.is_empty() { file_title(&path) } else { title },
                path,
                subtitle: String::new(),
                artwork_id: None,
                duration: lengths.get(&number).copied().unwrap_or(0.0),
            }
        })
        .collect()
}

fn write_pls(items: &[QueueItem], base: &Path) -> String {
    let mut out = String::from("[playlist]\n");
    for (i, item) in items.iter().enumerate() {
        let n = i + 1;
        out.push_str(&format!("File{n}={}\n", display_path(item, base)));
        let title: String = item.title.chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
        out.push_str(&format!("Title{n}={title}\n"));
        let seconds = if item.duration > 0.0 { item.duration.round() as i64 } else { -1 };
        out.push_str(&format!("Length{n}={seconds}\n"));
    }
    out.push_str(&format!("NumberOfEntries={}\nVersion=2\n", items.len()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> QueueItem {
        QueueItem {
            path: path.to_string(),
            title: file_title(path),
            subtitle: String::new(),
            artwork_id: None,
            duration: 0.0,
        }
    }

    fn numbered(count: usize) -> Vec<QueueItem> {
        (0..count).map(|i| item(&format!("C:\\music\\track{i}.flac"))).collect()
    }

    fn paths(queue: &PlayQueue) -> Vec<String> {
        queue.snapshot().items.iter().map(|i| i.path.clone()).collect()
    }

    /// No other player knows a stream key, so an exported list has the address
    /// the key stands for, wherever the list is saved.
    #[test]
    fn an_exported_stream_is_a_public_address() {
        let key = "stream:archive/gd77-05-08/d1%20t01.flac";
        assert_eq!(
            display_path(&item(key), Path::new("C:\\music")),
            "https://archive.org/download/gd77-05-08/d1%20t01.flac"
        );
        // The address of the file would have the listener's own ID in it.
        assert_eq!(
            display_path(&item("stream:jamendo/a104336/887202"), Path::new("C:\\music")),
            "https://www.jamendo.com/track/887202"
        );
        let mut queue = PlayQueue::new();
        let covered = QueueItem { artwork_id: Some("cover".into()), ..item(key) };
        queue.play_list("x".to_string(), vec![covered], 0, false);
        assert_eq!(queue.artwork_of(key).as_deref(), Some("cover"));
        assert_eq!(queue.artwork_of("stream:archive/other/x.flac"), None);
    }

    /// A tag save refreshes the copied display fields in place: rows naming
    /// the file (in whatever casing) take the new title and cover, every
    /// other row and the play order stay exactly as they were.
    #[test]
    fn update_item_refreshes_matching_rows_only() {
        let mut q = PlayQueue::new();
        q.play_list("src".into(), numbered(3), 1, false).expect("starts");

        let cover = Some(Some("0123456789abcdef"));
        q.update_item(r"c:\MUSIC\TRACK1.flac", Some("Edited Title"), Some("Edited Artist"), cover);
        q.update_item(r"C:\music\track1.flac", None, None, None);
        q.update_item(r"C:\music\absent.flac", Some("x"), Some("y"), None);

        let snap = q.snapshot();
        assert_eq!(snap.index, 1, "the position does not move");
        assert_eq!(snap.items[0].title, "track0", "other rows are untouched");
        assert_eq!(snap.items[1].title, "Edited Title");
        assert_eq!(snap.items[1].subtitle, "Edited Artist");
        assert_eq!(snap.items[1].artwork_id.as_deref(), Some("0123456789abcdef"));
    }

    #[test]
    fn a_late_cover_reaches_the_tracks_of_its_item_and_no_others() {
        let mut q = PlayQueue::new();
        let mut items = numbered(3);
        items[0].path = "stream:archive/a1/1.flac".into();
        // The same name at another source is another album.
        items[1].path = "stream:jamendo/a1/1".into();
        q.play_list("src".into(), items, 0, false).expect("starts");
        assert!(q.set_stream_cover(SourceId::Archive, "a1", "00000000000000aa"));
        let covers: Vec<_> = q.snapshot().items.iter().map(|i| i.artwork_id.clone()).collect();
        assert_eq!(covers, [Some("00000000000000aa".to_string()), None, None]);
        assert!(!q.set_stream_cover(SourceId::Archive, "absent", "00000000000000aa"));
    }

    #[test]
    fn step_wraps_only_under_repeat_all() {
        let mut q = PlayQueue::new();
        q.play_list("src".into(), numbered(3), 2, false).expect("starts");
        assert_eq!(q.step(1), -1, "off: the end is the end");
        q.set_repeat(RepeatMode::One);
        assert_eq!(q.step(1), -1, "one: stepping is not looping, the hint is");
        q.set_repeat(RepeatMode::All);
        assert_eq!(q.step(1), 0, "all: the ends join up");
        assert_eq!(q.step(-1), 1);
    }

    #[test]
    fn play_list_with_shuffle_plays_the_clicked_track_first() {
        let mut q = PlayQueue::new();
        q.set_shuffle(true, None);
        let played = q.play_list("album".into(), numbered(10), 7, false).expect("plays");
        assert_eq!(played.path, "C:\\music\\track7.flac");
        assert_eq!(q.snapshot().index, 0);
        let mut sorted = paths(&q);
        sorted.sort();
        assert_eq!(sorted.len(), 10, "shuffle permutes, it does not drop");
        q.set_shuffle(false, Some("C:\\music\\track7.flac"));
        assert_eq!(
            q.snapshot().index,
            7,
            "unshuffle restores arrival order around the playing track"
        );
        assert_eq!(paths(&q)[0], "C:\\music\\track0.flac");
    }

    #[test]
    fn clearing_the_queue_leaves_every_audio_file_on_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths: Vec<String> = ["one.flac", "two.flac"]
            .iter()
            .map(|name| {
                let path = dir.path().join(name);
                std::fs::write(&path, b"audio data").expect("writing a file");
                path.to_string_lossy().into_owned()
            })
            .collect();
        let items: Vec<QueueItem> = paths.iter().map(|p| item(p)).collect();
        let mut q = PlayQueue::new();
        q.play_list("src".into(), items, 0, false).expect("plays");

        q.clear();

        assert!(q.snapshot().items.is_empty(), "the queue itself is empty");
        for raw in &paths {
            let path = PathBuf::from(raw);
            assert!(path.exists(), "clearing the queue must leave {} on disk", path.display());
            assert_eq!(std::fs::read(&path).expect("reading the file"), b"audio data");
        }
    }

    #[test]
    fn shuffle_on_keeps_the_playing_track_put() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(20), 5, false).expect("plays");
        q.set_shuffle(true, Some("C:\\music\\track5.flac"));
        let snap = q.snapshot();
        assert_eq!(snap.items[snap.index as usize].path, "C:\\music\\track5.flac");
    }

    /// Play from the current track to the end the way the engine does: take
    /// the armed hint, cross onto it, repeat. Stops after `limit` crossings.
    fn play_through(q: &mut PlayQueue, limit: usize) -> Vec<String> {
        let mut heard = vec![q.current().expect("playing").path.clone()];
        for _ in 0..limit {
            let Some(next) = q.hint_path() else { break };
            q.follow_boundary(&next);
            heard.push(next);
        }
        heard
    }

    #[test]
    fn shuffle_turned_on_at_the_last_track_still_plays_the_whole_list() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(12), 11, false).expect("plays");
        q.set_shuffle(true, None);
        let mut heard = play_through(&mut q, 50);
        assert_eq!(heard[0], "C:\\music\\track11.flac", "the playing track is not interrupted");
        heard.sort();
        heard.dedup();
        assert_eq!(heard.len(), 12, "every track is still to come");
    }

    #[test]
    fn shuffle_after_a_reorder_follows_the_playing_track_and_off_keeps_the_reorder() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(8), 0, false).expect("plays");
        assert!(q.move_to(0, 4));
        let arranged = paths(&q);
        q.set_shuffle(true, None);
        assert_eq!(q.current().expect("playing").path, "C:\\music\\track0.flac");
        q.set_shuffle(false, None);
        assert_eq!(paths(&q), arranged, "the order the user arranged comes back");
        assert_eq!(q.snapshot().index, 4);
    }

    #[test]
    fn a_move_in_a_shuffled_list_goes_when_the_shuffle_does() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(3), 0, false).expect("plays");
        q.shuffle = true;
        q.order = vec![0, 2, 1];
        assert!(q.move_to(0, 2));
        assert_eq!(q.current().expect("playing").path, "C:\\music\\track0.flac");
        q.set_shuffle(false, None);
        let arrival: Vec<String> = numbered(3).into_iter().map(|i| i.path).collect();
        assert_eq!(paths(&q), arrival);
        assert_eq!(q.snapshot().index, 0);
    }

    #[test]
    fn set_items_under_shuffle_leaves_the_whole_list_to_come() {
        let mut q = PlayQueue::new();
        q.set_shuffle(true, None);
        q.set_items("s".into(), numbered(10), Some("C:\\music\\track6.flac"));
        assert_eq!(q.snapshot().index, 0);
        assert_eq!(q.current().expect("playing").path, "C:\\music\\track6.flac");
    }

    #[test]
    fn a_song_queued_twice_does_not_trap_the_queue() {
        for list in [vec!["a", "b", "a", "c"], vec!["a", "a", "b"], vec!["a", "b", "b", "a", "c"]] {
            let mut q = PlayQueue::new();
            q.play_list("s".into(), list.iter().map(|p| item(p)).collect(), 0, false);
            assert_eq!(play_through(&mut q, 20), list, "each row once, in order");
            // The pump can see the crossing a tick before the track changes.
            q.play_at(0).expect("plays");
            for next in &list[1..] {
                let shown = q.current().expect("playing").path.clone();
                q.follow_boundary(&shown);
                q.sync_to_engine(next);
            }
            assert_eq!(q.snapshot().index as usize, list.len() - 1, "{list:?}");
        }
    }

    #[test]
    fn repeat_one_stays_on_its_own_row_beside_a_duplicate() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), vec![item("a"), item("a"), item("b")], 0, false).expect("plays");
        q.set_repeat(RepeatMode::One);
        assert_eq!(play_through(&mut q, 3), ["a", "a", "a", "a"]);
        assert_eq!(q.snapshot().index, 0);
    }

    #[test]
    fn shuffle_with_repeat_all_plays_each_track_once_per_pass() {
        let mut q = PlayQueue::new();
        q.set_shuffle(true, None);
        q.set_repeat(RepeatMode::All);
        q.play_list("s".into(), numbered(10), 6, false).expect("plays");
        let heard = play_through(&mut q, 10);
        let mut pass = heard[..10].to_vec();
        pass.sort();
        pass.dedup();
        assert_eq!(pass.len(), 10);
        assert_eq!(heard[10], heard[0], "then round again");
    }

    #[test]
    fn a_library_shuffle_arrives_shuffled_and_off_keeps_it() {
        let mut q = PlayQueue::new();
        let played = q.play_list("Library shuffle".into(), numbered(10), 0, true).expect("plays");
        assert_eq!(played.path, "C:\\music\\track0.flac");
        assert!(q.shuffle(), "recorded as shuffling");
        let before = paths(&q);
        q.set_shuffle(false, Some("C:\\music\\track0.flac"));
        assert_eq!(paths(&q), before, "nothing to restore: the list never had another order");
    }

    #[test]
    fn advance_after_end_follows_repeat() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(2), 0, false).expect("plays");
        assert_eq!(q.advance_after_end(), Advance::Load("C:\\music\\track1.flac".into()));
        assert_eq!(q.advance_after_end(), Advance::Stop);
        assert_eq!(q.snapshot().index, -1);

        q.set_repeat(RepeatMode::All);
        q.play_at(1).expect("plays");
        assert_eq!(
            q.advance_after_end(),
            Advance::Load("C:\\music\\track0.flac".into()),
            "all wraps"
        );

        q.set_repeat(RepeatMode::One);
        assert_eq!(
            q.advance_after_end(),
            Advance::Load("C:\\music\\track0.flac".into()),
            "one replays the current track (the fallback when the gapless loop did not hold)"
        );
        assert_eq!(q.snapshot().index, 0);
    }

    #[test]
    fn the_hint_is_the_current_file_under_repeat_one() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(3), 2, false).expect("plays");
        assert_eq!(q.hint_path(), None, "off at the end: nothing follows");
        q.set_repeat(RepeatMode::One);
        assert_eq!(
            q.hint_path(),
            Some("C:\\music\\track2.flac".to_string()),
            "the loop names itself"
        );
        q.set_repeat(RepeatMode::All);
        assert_eq!(
            q.hint_path(),
            Some("C:\\music\\track0.flac".to_string()),
            "all wraps the hint too"
        );
    }

    #[test]
    fn edits_keep_the_position_pointed_at_the_playing_track() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(5), 2, false).expect("plays");

        q.enqueue(vec![item("C:\\music\\extra.flac")]);
        assert_eq!(q.snapshot().items.len(), 6);

        assert!(q.remove_at(0), "removing before the playing track");
        assert_eq!(q.current().expect("still playing").path, "C:\\music\\track2.flac");
        assert_eq!(q.snapshot().index, 1);

        assert!(q.move_to(4, 0), "moving a later track to the front");
        assert_eq!(q.current().expect("still playing").path, "C:\\music\\track2.flac");
        assert_eq!(q.snapshot().index, 2);

        assert!(q.remove_at(2), "removing the playing track itself");
        assert_eq!(q.snapshot().index, -1, "the file plays on, untracked");
        assert_eq!(q.hint_path(), None);
    }

    #[test]
    fn sync_to_engine_follows_the_engine_and_forgets_unknown_files() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(3), 0, false).expect("plays");
        assert!(q.sync_to_engine("C:\\music\\track2.flac"));
        assert_eq!(q.snapshot().index, 2);
        assert!(!q.sync_to_engine("C:\\music\\track2.flac"), "no move, no change");
        assert!(q.sync_to_engine("D:\\elsewhere\\other.flac"));
        assert_eq!(q.snapshot().index, -1);
    }

    #[test]
    fn set_items_repoints_at_the_playing_track() {
        let mut q = PlayQueue::new();
        q.play_list("s".into(), numbered(3), 1, false).expect("plays");
        q.set_items("s".into(), numbered(3), Some("C:\\music\\track1.flac"));
        assert_eq!(q.snapshot().index, 1);
        q.set_items("s".into(), numbered(3), Some("C:\\music\\absent.flac"));
        assert_eq!(q.snapshot().index, -1);
    }

    #[test]
    fn m3u_round_trips_and_resolves_relative_paths() {
        let base = Path::new("C:\\music");
        let text = "#EXTM3U\n\
            #EXTINF:187,Artist - Title, With Comma\n\
            album\\one.flac\n\
            #EXTINF:-1,\n\
            C:\\elsewhere\\two.flac\n\
            three.flac\n";
        let items = parse_m3u(text, base);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].title, "Artist - Title, With Comma", "only the first comma separates");
        assert_eq!(items[0].duration, 187.0);
        assert!(items[0].path.ends_with("one.flac") && items[0].path.starts_with("C:\\music"));
        assert_eq!(items[1].title, "two", "an empty EXTINF title falls back to the file name");
        assert_eq!(items[1].duration, 0.0, "a -1 length is unknown, not negative");
        assert_eq!(items[2].title, "three");

        let written = write_m3u(&items, base);
        let reparsed = parse_m3u(&written, base);
        assert_eq!(reparsed.len(), 3);
        assert_eq!(reparsed[0].title, items[0].title);
        assert!(
            written.contains("album/one.flac"),
            "inside the folder, written relative:\n{written}"
        );
        assert!(
            written.contains("C:\\elsewhere\\two.flac"),
            "outside it, written absolute:\n{written}"
        );
    }

    #[test]
    fn pls_round_trips_in_number_order() {
        let base = Path::new("C:\\music");
        let text = "[playlist]\nNumberOfEntries=2\nFile2=b.flac\nTitle2=Second\nLength2=61\n\
            file1=a.flac\nTITLE1=First\nLength1=-1\nVersion=2\n";
        let items = parse_pls(text, base);
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0].title, "First",
            "numbered order, not file order; keys are case-insensitive"
        );
        assert_eq!(items[1].title, "Second");
        assert_eq!(items[1].duration, 61.0);
        assert_eq!(items[0].duration, 0.0);

        let written = write_pls(&items, base);
        assert!(written.starts_with("[playlist]"));
        assert!(written.contains("NumberOfEntries=2"));
        assert!(
            written.contains("File1=a.flac"),
            "written relative to the playlist folder:\n{written}"
        );
        let reparsed = parse_pls(&written, base);
        assert_eq!(reparsed[1].title, "Second");
    }

    #[test]
    fn playlist_files_round_trip_through_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let m3u = dir.path().join("list.m3u");
        let items = vec![item("one.flac"), item("sub/two.flac")];
        write_playlist_file(&m3u, &items).expect("writing");
        let read_back = read_playlist_file(&m3u).expect("reading");
        assert_eq!(read_back.len(), 2);
        assert!(read_back[0].path.ends_with("one.flac"));

        let bogus = dir.path().join("list.txt");
        assert!(
            read_playlist_file(&bogus).is_err(),
            "an unknown extension is refused, not guessed"
        );
    }
}
