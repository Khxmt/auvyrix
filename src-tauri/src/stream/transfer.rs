//! Ranged HTTP into a cache file, and the map of what is really in it.
//!
//! One [`Transfer`] exists per open track however many decoders read it, so
//! repeat-one and a restarted track share the bytes. A fetch thread asks for
//! the file in ranges that start small and double, which gives three things:
//! a seek costs one small request on a connection already open, a paused
//! listener holds no connection at all, and a whole FLAC still takes about
//! ten requests and not hundreds.
//!
//! Nothing here is called with a promise about time except [`Transfer::look`]
//! and [`Transfer::demand`]: those take a short lock and never touch the
//! network, which is what lets the engine thread use them.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

use crate::library::artwork::art_key;

/// Largest file accepted, whatever the server claims. Four hours of 24/96
/// stereo FLAC is about this.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// Left free on the disk after a file is accepted.
const DISK_MARGIN_BYTES: u64 = 256 * 1024 * 1024;

/// A wanted byte this close behind the fetch's position is waited for: it is
/// arriving anyway, and sooner than a new request would bring it.
const NEAR_BYTES: u64 = 512 * 1024;

/// How often a waiting thread looks up to see whether it is still wanted.
const LOOK_UP: Duration = Duration::from_millis(50);

const CHANGED: &str = "The file at the source changed while it was being fetched";

/// Longest pause between two tries.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);

/// How a transfer behaves. The defaults are the shipped ones; tests shrink
/// the times and allow plain HTTP to a server inside the test process.
#[derive(Debug, Clone)]
pub struct Options {
    pub connect_timeout: Duration,
    /// Longest silence on an open connection.
    pub read_timeout: Duration,
    pub first_retry: Duration,
    /// Without a byte for this long, the transfer has failed.
    pub give_up: Duration,
    /// Refuse anything that is not HTTPS, redirects included.
    pub https_only: bool,
    pub first_chunk: u64,
    pub max_chunk: u64,
    /// How far ahead of the reader to fetch. A listener who skips after ten
    /// seconds should not have cost the source the whole file.
    pub ahead: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(10),
            first_retry: Duration::from_secs(1),
            give_up: Duration::from_secs(30),
            https_only: true,
            first_chunk: 256 * 1024,
            max_chunk: 8 * 1024 * 1024,
            ahead: 16 * 1024 * 1024,
        }
    }
}

/// Byte ranges present in a file: sorted, disjoint, never touching.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ranges(Vec<(u64, u64)>);

impl Ranges {
    /// Add `start..end`, joining whatever it meets.
    pub fn insert(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let first = self.0.partition_point(|range| range.1 < start);
        let last = self.0.partition_point(|range| range.0 <= end);
        let (mut start, mut end) = (start, end);
        if first < last {
            start = start.min(self.0[first].0);
            end = end.max(self.0[last - 1].1);
        }
        self.0.splice(first..last, [(start, end)]);
    }

    /// The first byte at or after `from` that is not present.
    pub fn next_missing(&self, from: u64) -> u64 {
        match self.0.iter().find(|range| range.0 <= from && from < range.1) {
            Some(range) => range.1,
            None => from,
        }
    }

    /// Where the next present range after `from` begins.
    fn next_present(&self, from: u64) -> Option<u64> {
        self.0.iter().map(|range| range.0).find(|start| *start > from)
    }

    fn covers(&self, len: u64) -> bool {
        self.next_missing(0) >= len
    }

    /// Whether a map read back from disk is one [`insert`](Self::insert)
    /// could have made for a file of `len` bytes.
    fn is_sane(&self, len: u64) -> bool {
        self.0.iter().all(|range| range.0 < range.1 && range.1 <= len)
            && self.0.windows(2).all(|pair| pair[0].1 < pair[1].0)
    }
}

/// What kind of end a transfer came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The connection. Trying the same request again could work.
    Lost,
    /// The disk is full. Trying again could work once it is not.
    NoSpace,
    /// The source, or what it sent. Trying again would end the same way.
    Refused,
}

/// Why a transfer stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    /// Written for the listener.
    pub reason: String,
    pub why: Why,
}

#[derive(Debug, Default)]
struct State {
    /// Known from the first response on.
    len: Option<u64>,
    /// The server honours `Range`. Assumed until it shows otherwise.
    unranged: bool,
    present: Ranges,
    /// `host` and `ETag`/`Last-Modified` of the file these bytes are from.
    validator: Option<(String, String)>,
    /// Where the source redirected to, so later ranges skip the redirect.
    resolved: Option<String>,
    /// Where the reader is, or is waiting.
    want: u64,
    /// How many want all of it, wherever the reader is. See [`Keeping`].
    keepers: u32,
    /// Bumped to retire the running fetch thread.
    epoch: u64,
    /// Where the running fetch has got to. `None` when there is none.
    fetching: Option<u64>,
    closed: bool,
    failing_since: Option<Instant>,
    failure: Option<Failure>,
    /// The file on the server is not the one the cache holds the start of.
    changed: bool,
}

/// What a reader needs to know about the bytes at one position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    /// Bytes present from the position on.
    pub ahead: u64,
    /// Those bytes run to the end of the file.
    pub to_end: bool,
}

pub struct Transfer {
    key: String,
    url: String,
    path: PathBuf,
    /// The bytes may outlive the last reader.
    keep: bool,
    agent: ureq::Agent,
    options: Options,
    state: Mutex<State>,
    moved: Condvar,
}

/// The note beside a cache file that says what is in it. Written when the
/// file is closed; a file without one is from a crash and is thrown away.
#[derive(Debug, Serialize, Deserialize)]
struct Note {
    key: String,
    len: u64,
    validator: Option<(String, String)>,
    unranged: bool,
    present: Ranges,
}

/// How one request ended.
enum Ended {
    Done,
    /// A newer fetch took over, or nobody is listening any more.
    Retired,
    Again {
        reason: String,
        wait: Option<Duration>,
    },
    Never(String),
    NoSpace,
}

const NO_SPACE: &str = "Not enough free disk space";

/// Why waiting for a whole file ended without it.
#[derive(Debug, Clone, PartialEq)]
pub enum Stopped {
    Cancelled,
    Failed(Failure),
}

/// Somebody wants all of a file. While this exists the transfer fetches to the
/// end, and then whatever was skipped before it, instead of staying a little
/// ahead of the listener. The listener still comes first: a jump to a part that
/// is not here moves the fetch there, and it goes on from there.
pub struct Keeping {
    transfer: Arc<Transfer>,
}

impl Keeping {
    /// Wait until every byte is here. Returns how many there are.
    pub fn wait(&self, cancel: &AtomicBool) -> Result<u64, Stopped> {
        let mut state = self.transfer.state.lock();
        loop {
            if let Some(len) = state.len.filter(|len| state.present.covers(*len)) {
                return Ok(len);
            }
            if state.closed || cancel.load(Ordering::Relaxed) {
                return Err(Stopped::Cancelled);
            }
            if let Some(failure) = &state.failure {
                return Err(Stopped::Failed(failure.clone()));
            }
            if state.fetching.is_none() {
                let from = state.present.next_missing(state.want);
                self.transfer.start(&mut state, from);
            }
            self.transfer.moved.wait_for(&mut state, LOOK_UP);
        }
    }
}

impl Drop for Keeping {
    fn drop(&mut self) {
        self.transfer.state.lock().keepers -= 1;
        self.transfer.moved.notify_all();
    }
}

impl Transfer {
    /// What is present at `at`. Never waits on the network.
    pub fn look(&self, at: u64) -> Look {
        let state = self.state.lock();
        let end = state.present.next_missing(at);
        Look { ahead: end - at, to_end: state.len.is_some_and(|len| end >= len) }
    }

    /// Ask for the byte at `at`, starting a fetch there if none is on its way
    /// to it. Never waits on the network.
    pub fn demand(self: &Arc<Self>, at: u64) {
        self.demand_locked(&mut self.state.lock(), at);
    }

    fn demand_locked(self: &Arc<Self>, state: &mut State, at: u64) {
        state.want = at;
        if state.closed || state.failure.is_some() || state.len.is_some_and(|len| at >= len) {
            return;
        }
        let coming = state
            .fetching
            .is_some_and(|now| state.unranged || (now <= at && at - now <= NEAR_BYTES));
        if coming {
            self.moved.notify_all();
            return;
        }
        self.start(state, at);
    }

    /// Start a fetch at `at` and retire the one that is running.
    fn start(self: &Arc<Self>, state: &mut State, at: u64) {
        state.epoch += 1;
        state.fetching = Some(at);
        let (transfer, epoch) = (Arc::clone(self), state.epoch);
        let spawned = std::thread::Builder::new()
            .name("auvyrix-transfer".into())
            .spawn(move || transfer.fetch(epoch, at));
        if let Err(e) = spawned {
            state.fetching = None;
            state.failure = Some(Failure { reason: e.to_string(), why: Why::Lost });
        }
    }

    /// Wait until a byte at `at` is present, the file is known to end before
    /// it, the transfer fails, or `cancel` is set.
    pub fn wait_for(self: &Arc<Self>, at: u64, cancel: &AtomicBool) -> Result<Look, String> {
        let mut state = self.state.lock();
        loop {
            let end = state.present.next_missing(at);
            let to_end = state.len.is_some_and(|len| end >= len);
            if end > at || to_end {
                state.want = at;
                return Ok(Look { ahead: end - at, to_end });
            }
            if let Some(failure) = &state.failure {
                return Err(failure.reason.clone());
            }
            if state.closed || cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            self.demand_locked(&mut state, at);
            self.moved.wait_for(&mut state, LOOK_UP);
        }
    }

    /// Note that the reader has moved on, so the fetch may go further.
    pub fn moved_to(&self, at: u64) {
        self.state.lock().want = at;
        self.moved.notify_all();
    }

    /// Ask for the whole file, for as long as the answer is held.
    pub fn keep(self: &Arc<Self>) -> Keeping {
        self.state.lock().keepers += 1;
        self.moved.notify_all();
        Keeping { transfer: Arc::clone(self) }
    }

    /// Bytes on disk.
    pub fn fetched(&self) -> u64 {
        self.state.lock().present.0.iter().map(|range| range.1 - range.0).sum()
    }

    /// Do not use these bytes again. Whoever is reading them may finish; after
    /// that the file goes, having no note.
    pub fn discard(&self) {
        self.state.lock().changed = true;
    }

    pub fn total(&self) -> Option<u64> {
        self.state.lock().len
    }

    /// Every byte is on disk, so no read can wait.
    pub fn is_complete(&self) -> bool {
        let state = self.state.lock();
        state.len.is_some_and(|len| state.present.covers(len))
    }

    /// Whether a jump to a part not yet fetched can work.
    pub fn is_ranged(&self) -> bool {
        !self.state.lock().unranged
    }

    pub fn failure(&self) -> Option<String> {
        self.state.lock().failure.as_ref().map(|failure| failure.reason.clone())
    }

    /// The fetch has nothing left to do for the reader: it reached the end, or
    /// is as far ahead as it goes.
    pub fn is_settled(&self) -> bool {
        let state = self.state.lock();
        let end = state.present.next_missing(state.want);
        state.len.is_some_and(|len| end >= len) || end - state.want >= self.options.ahead
    }

    /// Give a transfer that gave up another go. A failure that trying again
    /// cannot mend is left alone.
    pub fn retry(&self) {
        let mut state = self.state.lock();
        if state.failure.as_ref().is_some_and(|failure| failure.why != Why::Refused) {
            state.failure = None;
        }
        state.failing_since = None;
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The fetch thread.
    fn fetch(&self, epoch: u64, mut at: u64) {
        let mut chunk = self.options.first_chunk;
        let mut pause = self.options.first_retry;
        // Went back for a part that had been skipped, on a keeper's account.
        let mut went_back = false;
        loop {
            let end = {
                let mut state = self.state.lock();
                loop {
                    if state.closed || state.epoch != epoch {
                        return;
                    }
                    let kept = state.keepers > 0;
                    if went_back && !kept {
                        // Nobody wants that part any more. The listener does
                        // still want what comes next.
                        went_back = false;
                        at = state.want;
                    }
                    at = state.present.next_missing(at);
                    if kept && state.len.is_some_and(|len| at >= len) {
                        went_back = true;
                        at = state.present.next_missing(0);
                    }
                    if state.failure.is_some() || state.len.is_some_and(|len| at >= len) {
                        state.fetching = None;
                        return;
                    }
                    state.fetching = Some(at);
                    if kept || at.saturating_sub(state.want) < self.options.ahead {
                        break;
                    }
                    self.moved.wait_for(&mut state, Duration::from_millis(200));
                }
                let end = (at + chunk).min(state.len.unwrap_or(u64::MAX));
                state.present.next_present(at).map_or(end, |next| end.min(next))
            };

            let from = at;
            match self.request(epoch, &mut at, end) {
                Ended::Done => {
                    chunk = (chunk * 2).min(self.options.max_chunk);
                    pause = self.options.first_retry;
                }
                Ended::Retired => return,
                Ended::Never(reason) => {
                    self.fail(epoch, Failure { reason, why: Why::Refused });
                    return;
                }
                Ended::NoSpace => {
                    self.fail(epoch, Failure { reason: NO_SPACE.into(), why: Why::NoSpace });
                    return;
                }
                Ended::Again { reason, wait } => {
                    if at > from {
                        pause = self.options.first_retry;
                    }
                    tracing::debug!(key = %self.key, at, reason, "transfer interrupted");
                    if !self.wait_to_retry(epoch, &reason, wait.unwrap_or(pause)) {
                        return;
                    }
                    pause = (pause * 2).min(MAX_RETRY_WAIT);
                }
            }
        }
    }

    /// Sit out `pause`, unless that would pass the giving-up point. Returns
    /// whether to go on.
    fn wait_to_retry(&self, epoch: u64, reason: &str, pause: Duration) -> bool {
        let until = Instant::now() + pause;
        let mut state = self.state.lock();
        let since = *state.failing_since.get_or_insert_with(Instant::now);
        if until.duration_since(since) > self.options.give_up {
            drop(state);
            self.fail(epoch, Failure { reason: reason.to_string(), why: Why::Lost });
            return false;
        }
        while Instant::now() < until {
            if state.closed || state.epoch != epoch {
                return false;
            }
            let left = until.saturating_duration_since(Instant::now());
            self.moved.wait_for(&mut state, left.min(LOOK_UP));
        }
        true
    }

    fn fail(&self, epoch: u64, failure: Failure) {
        let mut state = self.state.lock();
        if state.epoch != epoch {
            return;
        }
        tracing::warn!(key = %self.key, reason = %failure.reason, "transfer failed");
        state.fetching = None;
        state.failure = Some(failure);
        self.moved.notify_all();
    }

    /// One request for `at..end`, written as it arrives. `at` moves with it.
    fn request(&self, epoch: u64, at: &mut u64, end: u64) -> Ended {
        let resolved = self.state.lock().resolved.clone();
        let redirected = resolved.is_some();
        let url = resolved.as_deref().unwrap_or(&self.url);
        let host = host_of(url).to_string();
        let response = self
            .agent
            .get(url)
            .set("User-Agent", &super::user_agent())
            // A compressed range is a range of something else.
            .set("Accept-Encoding", "identity")
            .set("Range", &format!("bytes={at}-{}", end - 1))
            .call();

        let response = match response {
            Ok(response) => response,
            // Being told to wait comes first: going round to another door is
            // not waiting.
            Err(ureq::Error::Status(code @ (429 | 503), response)) => {
                return refused(&host, code, &response)
            }
            Err(ureq::Error::Status(416, _)) => {
                // Asked for a part of the file that is no longer there.
                self.state.lock().changed = true;
                return Ended::Never(CHANGED.into());
            }
            Err(_) if redirected => {
                // The mirror it was sent to last time. Ask the source again
                // before believing that anything is wrong.
                self.state.lock().resolved = None;
                return Ended::Again {
                    reason: format!("{host} stopped answering"),
                    wait: Some(Duration::ZERO),
                };
            }
            Err(ureq::Error::Status(code, response)) => return refused(&host, code, &response),
            Err(ureq::Error::Transport(e)) => {
                if e.kind() == ureq::ErrorKind::InsecureRequestHttpsOnly {
                    return Ended::Never(format!("{host} asked for an insecure connection"));
                }
                return Ended::Again { reason: format!("No connection to {host}"), wait: None };
            }
        };

        let total = match self.accept(epoch, at, &response) {
            Ok(total) => total,
            Err(ended) => return ended,
        };
        self.store(epoch, at, total, response)
    }

    /// Check a response against what is already known of the file, and learn
    /// from it. Returns the position the body runs to, when that is declared.
    fn accept(
        &self,
        epoch: u64,
        at: &mut u64,
        response: &ureq::Response,
    ) -> Result<Option<u64>, Ended> {
        let final_url = response.get_url();
        let host = host_of(final_url).to_string();
        let tag = response.header("ETag").or_else(|| response.header("Last-Modified"));

        let (body_end, len) = if response.status() == 206 {
            let range = response.header("Content-Range").and_then(parse_content_range);
            let Some((first, last, len)) = range else {
                return Err(Ended::Never(format!("{host} sent an answer that makes no sense")));
            };
            if first != *at || last < first || last >= len {
                return Err(Ended::Never(format!("{host} sent a different part of the file")));
            }
            (Some(last + 1), Some(len))
        } else {
            // The whole file, whatever was asked for.
            *at = 0;
            let len = response.header("Content-Length").and_then(|v| v.trim().parse().ok());
            (len, len)
        };

        if len.is_some_and(|len| len > MAX_FILE_BYTES) {
            return Err(Ended::Never("The file is too large".into()));
        }

        let mut state = self.state.lock();
        if state.closed || state.epoch != epoch {
            return Err(Ended::Retired);
        }
        let other_length = state.len.is_some() && len.is_some() && state.len != len;
        // Two mirrors of one file may tag it differently, so tags are only
        // compared when they come from the same host.
        let other_tag = match (&state.validator, tag) {
            (Some((from, old)), Some(new)) => *from == host && old != new,
            _ => false,
        };
        if other_length || other_tag {
            state.changed = true;
            return Err(Ended::Never(CHANGED.into()));
        }
        if state.len.is_none() {
            if let (Some(len), Some(free)) = (len, free_disk_bytes(&self.path)) {
                if free < len + DISK_MARGIN_BYTES {
                    return Err(Ended::NoSpace);
                }
            }
            state.len = len;
        }
        state.unranged = response.status() != 206;
        if state.unranged {
            state.fetching = Some(0);
        }
        if state.validator.is_none() {
            state.validator = tag.map(|tag| (host, tag.to_string()));
        }
        state.resolved = (final_url != self.url).then(|| final_url.to_string());
        self.moved.notify_all();
        Ok(body_end)
    }

    fn store(&self, epoch: u64, at: &mut u64, end: Option<u64>, response: ureq::Response) -> Ended {
        let mut file = match OpenOptions::new().write(true).open(&self.path) {
            Ok(file) => file,
            Err(e) => return Ended::Never(format!("Could not write the cache: {e}")),
        };
        let host = host_of(response.get_url()).to_string();
        let mut body = response.into_reader();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            // Read to the very end even when the count is reached: that last
            // empty read is what gives the connection back for the next range.
            let n = match body.read(&mut buffer) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    return Ended::Again { reason: format!("{host} stopped sending"), wait: None }
                }
            };
            if n == 0 {
                match end {
                    Some(end) if *at < end => {
                        return Ended::Again {
                            reason: format!("{host} closed the connection early"),
                            wait: None,
                        }
                    }
                    Some(_) => {}
                    None => {
                        self.state.lock().len = Some(*at);
                        self.moved.notify_all();
                    }
                }
                return Ended::Done;
            }
            if *at + n as u64 > end.unwrap_or(MAX_FILE_BYTES) {
                return Ended::Never(format!("{host} sent more than it said it would"));
            }
            if self.state.lock().closed {
                return Ended::Retired;
            }
            let written =
                file.seek(SeekFrom::Start(*at)).and_then(|_| file.write_all(&buffer[..n]));
            if let Err(e) = written {
                if e.kind() == io::ErrorKind::StorageFull {
                    return Ended::NoSpace;
                }
                return Ended::Never(format!("Could not write the cache: {e}"));
            }
            let mut state = self.state.lock();
            // Only bytes that were missing count as getting anywhere. A server
            // without ranges sends the start again after every drop.
            if state.present.next_missing(*at) < *at + n as u64 {
                state.failing_since = None;
            }
            state.present.insert(*at, *at + n as u64);
            *at += n as u64;
            let retired = state.epoch != epoch;
            if !retired {
                state.fetching = Some(*at);
            }
            self.moved.notify_all();
            drop(state);
            // A retired fetch finishes a small remainder: the bytes are useful
            // and the connection is kept. A long one is dropped.
            if retired && end.is_none_or(|end| end - *at > self.options.first_chunk) {
                return Ended::Retired;
            }
        }
    }

    /// Whether it failed for a reason that trying again cannot mend.
    pub fn is_refused(&self) -> bool {
        self.state.lock().failure.as_ref().is_some_and(|failure| failure.why == Why::Refused)
    }

    /// Stop fetching, and write the note that makes the bytes reusable, or
    /// delete them when they may not be kept.
    fn close(&self) {
        let mut state = self.state.lock();
        state.closed = true;
        self.moved.notify_all();
        if !self.keep {
            // Under the lock, so that a fetch on its last piece is done with the
            // file or finds it closed. Whatever cannot be deleted now has no
            // note, and goes the next time anything is opened.
            if let Err(e) = fs::remove_file(&self.path) {
                if e.kind() != io::ErrorKind::NotFound {
                    tracing::debug!(error = %e, "could not delete a played stream");
                }
            }
            return;
        }
        let note = match state.len {
            Some(len) if !state.changed => Note {
                key: self.key.clone(),
                len,
                validator: state.validator.clone(),
                unranged: state.unranged,
                present: state.present.clone(),
            },
            // No note, so the next look round the folder deletes it.
            _ => return,
        };
        drop(state);
        let written = serde_json::to_vec(&note)
            .map_err(io::Error::from)
            .and_then(|json| fs::write(note_path(&self.path), json));
        if let Err(e) = written {
            tracing::warn!(error = %e, "could not write a stream cache note");
        }
    }
}

/// A refusal, in the listener's terms.
fn refused(host: &str, code: u16, response: &ureq::Response) -> Ended {
    match code {
        401 | 403 | 404 | 410 | 451 => {
            Ended::Never("This track is no longer available from its source".into())
        }
        429 | 503 => {
            let wait = response.header("Retry-After").and_then(|v| v.trim().parse::<u64>().ok());
            Ended::Again {
                reason: match wait {
                    Some(seconds) => format!("{host} asked for a pause of {seconds} seconds"),
                    None => format!("{host} is busy"),
                },
                wait: wait.map(Duration::from_secs),
            }
        }
        _ => Ended::Again { reason: format!("{host} answered with error {code}"), wait: None },
    }
}

/// `bytes 0-99/1234` as `(first, last, total)`.
fn parse_content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    Some((first.trim().parse().ok()?, last.trim().parse().ok()?, total.trim().parse().ok()?))
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

fn note_path(data: &Path) -> PathBuf {
    data.with_extension("json")
}

/// Whether the disk holding `path` has room for `bytes` more and a margin. Yes
/// when the system will not say.
pub fn has_room(path: &Path, bytes: u64) -> bool {
    free_disk_bytes(path).is_none_or(|free| free >= bytes.saturating_add(DISK_MARGIN_BYTES))
}

/// Bytes free on the disk holding `path`, when the system will say.
#[cfg(windows)]
fn free_disk_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let dir: Vec<u16> = path.parent()?.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `dir` is NUL-terminated and outlives the call, and `free` is a
    // live u64 the function writes once.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(dir.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

#[cfg(not(windows))]
fn free_disk_bytes(_path: &Path) -> Option<u64> {
    None
}

/// The folder of cached streams, and the transfers open in it.
pub struct Cache {
    dir: PathBuf,
    agent: ureq::Agent,
    options: Options,
    limit_bytes: AtomicU64,
    /// Open transfers and how many readers each has.
    open: Mutex<HashMap<String, (Arc<Transfer>, usize)>>,
    /// File stems that eviction leaves alone: parts of files being saved.
    spared: Mutex<HashSet<String>>,
}

impl Cache {
    pub fn new(dir: PathBuf, limit_bytes: u64, options: Options) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(options.connect_timeout)
            .timeout_read(options.read_timeout)
            .timeout_write(options.read_timeout)
            .https_only(options.https_only)
            .max_idle_connections_per_host(3)
            .build();
        Self {
            dir,
            agent,
            options,
            limit_bytes: AtomicU64::new(limit_bytes),
            open: Mutex::new(HashMap::new()),
            spared: Mutex::new(HashSet::new()),
        }
    }

    /// Do not evict what there is of these keys, nor of any others from now on.
    /// They still count towards the limit, so they push other files out.
    pub fn spare<'a>(&self, keys: impl Iterator<Item = &'a str>) {
        *self.spared.lock() = keys.map(|key| art_key(key.as_bytes())).collect();
    }

    /// Delete what may go now, without waiting for the next track to be opened.
    pub fn tidy(&self) {
        self.evict(&self.open.lock(), self.limit());
    }

    /// Delete everything that may go, whatever the limit, which stays as it is.
    /// What is open or spared is left alone.
    pub fn clear(&self) {
        self.evict(&self.open.lock(), 0);
    }

    /// Bytes the cached files take up.
    pub fn size(&self) -> u64 {
        let Ok(entries) = fs::read_dir(&self.dir) else { return 0 };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "part"))
            // Asked of the file: Windows lets the folder's own figure fall
            // behind for one that is still being written.
            .filter_map(|path| fs::metadata(path).ok())
            .map(|meta| meta.len())
            .sum()
    }

    fn limit(&self) -> u64 {
        self.limit_bytes.load(Ordering::Relaxed)
    }

    /// Stop every transfer and write its note, so that what it has survives the
    /// app being closed. Nothing can be fetched through this cache afterwards.
    pub fn close_all(&self) {
        for (transfer, _) in self.open.lock().values() {
            transfer.close();
        }
    }

    /// Change the size limit. Takes effect at once, sparing what is open.
    pub fn set_limit(&self, bytes: u64) {
        self.limit_bytes.store(bytes, Ordering::Relaxed);
        self.evict(&self.open.lock(), bytes);
    }

    /// The transfer for `key`, joined if it is open already and otherwise
    /// picked up from whatever the cache still has.
    pub fn open(self: &Arc<Self>, key: &str, url: &str) -> io::Result<Lease> {
        self.open_as(key, url, true)
    }

    /// [`open`](Self::open), saying whether the file may `keep` its place in the
    /// cache once the last lease is gone.
    pub fn open_as(self: &Arc<Self>, key: &str, url: &str, keep: bool) -> io::Result<Lease> {
        let mut open = self.open.lock();
        if let Some((transfer, readers)) = open.get_mut(key) {
            transfer.retry();
            *readers += 1;
            return Ok(Lease { transfer: Arc::clone(transfer), cache: Arc::clone(self) });
        }

        fs::create_dir_all(&self.dir)?;
        self.evict(&open, self.limit());

        let path = self.dir.join(art_key(key.as_bytes())).with_extension("part");
        let state = resume(&path, key).unwrap_or_default();
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            // What is there is worth keeping only when its note was good.
            .truncate(state.len.is_none())
            .open(&path)?;
        // The last-played time, which is what eviction goes by.
        let _ = file.set_modified(SystemTime::now());
        // From here the file is ahead of any note, so there must not be one.
        let _ = fs::remove_file(note_path(&path));

        let transfer = Arc::new(Transfer {
            key: key.to_string(),
            url: url.to_string(),
            path,
            keep,
            agent: self.agent.clone(),
            options: self.options.clone(),
            state: Mutex::new(state),
            moved: Condvar::new(),
        });
        open.insert(key.to_string(), (Arc::clone(&transfer), 1));
        Ok(Lease { transfer, cache: Arc::clone(self) })
    }

    /// Delete the least recently played files until the rest fit in `limit`
    /// bytes, along with any that have no note. Never one that is open.
    fn evict(&self, open: &HashMap<String, (Arc<Transfer>, usize)>, limit: u64) {
        let Ok(entries) = fs::read_dir(&self.dir) else { return };
        let spared = self.spared.lock();
        let mut total = 0;
        let mut idle = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "part") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let in_use = open.values().any(|(transfer, _)| transfer.path == path);
            if !in_use && !note_path(&path).exists() {
                let _ = fs::remove_file(&path);
                continue;
            }
            total += meta.len();
            let is_spared =
                path.file_stem().and_then(|s| s.to_str()).is_some_and(|stem| spared.contains(stem));
            if !in_use && !is_spared {
                idle.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len(), path));
            }
        }
        idle.sort();
        for (_, size, path) in idle {
            if total <= limit {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                let _ = fs::remove_file(note_path(&path));
                total -= size;
            }
        }
    }
}

/// Pick up a cached file from its note, if both can be believed.
fn resume(path: &Path, key: &str) -> Option<State> {
    let note: Note = serde_json::from_slice(&fs::read(note_path(path)).ok()?).ok()?;
    let on_disk = fs::metadata(path).ok()?.len();
    let written = note.present.0.last().map_or(0, |range| range.1);
    let sane = note.key == key && note.present.is_sane(note.len) && on_disk >= written;
    sane.then(|| State {
        len: Some(note.len),
        unranged: note.unranged,
        present: note.present,
        validator: note.validator,
        ..State::default()
    })
}

/// A share in an open transfer. The last one to go closes it.
pub struct Lease {
    transfer: Arc<Transfer>,
    cache: Arc<Cache>,
}

impl Lease {
    pub fn transfer(&self) -> &Arc<Transfer> {
        &self.transfer
    }

    pub fn open_file(&self) -> io::Result<File> {
        File::open(self.transfer.path())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut open = self.cache.open.lock();
        let Some((_, readers)) = open.get_mut(&self.transfer.key) else { return };
        *readers -= 1;
        if *readers == 0 {
            open.remove(&self.transfer.key);
            // Under the lock, so nobody can open the file before its note.
            self.transfer.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{quick, BadServer, Faults};
    use super::*;

    fn body(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 + i / 251) as u8).collect()
    }

    struct Rig {
        dir: tempfile::TempDir,
        server: BadServer,
        cache: Arc<Cache>,
    }

    fn rig(body: Vec<u8>) -> Rig {
        rig_with(body, quick())
    }

    fn rig_with(body: Vec<u8>, options: Options) -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = Arc::new(Cache::new(dir.path().to_path_buf(), 1 << 30, options));
        Rig { dir, server: BadServer::serving(body), cache }
    }

    impl Rig {
        fn open(&self, key: &str) -> Lease {
            self.cache.open(key, &format!("{}/file", self.server.base)).expect("opening")
        }
    }

    /// Read a transfer to its end, the way a patient reader does.
    fn read_all(lease: &Lease) -> Result<Vec<u8>, String> {
        let cancel = AtomicBool::new(false);
        let mut file = lease.open_file().expect("the cache file");
        let mut out = Vec::new();
        loop {
            let look = lease.transfer().wait_for(out.len() as u64, &cancel)?;
            if look.ahead == 0 {
                return Ok(out);
            }
            let mut piece = vec![0; look.ahead as usize];
            file.seek(SeekFrom::Start(out.len() as u64)).expect("seeking");
            file.read_exact(&mut piece).expect("what is marked present must be there");
            out.extend(piece);
        }
    }

    #[test]
    fn keeping_fetches_the_rest_and_what_a_seek_skipped() {
        let content = body(600_000);
        let options = Options { ahead: 32 * 1024, ..quick() };
        let rig = rig_with(content.clone(), options);
        let lease = rig.open("a");
        let cancel = AtomicBool::new(false);
        lease.transfer().wait_for(0, &cancel).expect("the start");
        lease.transfer().wait_for(400_000, &cancel).expect("the seek");
        assert!(lease.transfer().fetched() < 600_000, "it stays near the listener");

        let len = lease.transfer().keep().wait(&cancel).expect("all of it");
        assert_eq!((len, lease.transfer().fetched()), (600_000, 600_000));
        assert_eq!(fs::read(lease.transfer().path()).expect("the file"), content);

        cancel.store(true, Ordering::Relaxed);
        let other = rig.open("b");
        rig.server.misbehave(Faults { silent_from: Some(0), ..Faults::default() });
        assert_eq!(other.transfer().keep().wait(&cancel), Err(Stopped::Cancelled));
    }

    #[test]
    fn a_spared_file_is_not_evicted_and_a_discarded_one_is() {
        let rig = rig(body(10_000));
        for key in ["a", "b"] {
            read_all(&rig.open(key)).expect("reading");
        }
        let there = |key: &str| rig.dir.path().join(art_key(key.as_bytes()) + ".part").exists();
        rig.cache.spare(["a"].into_iter());
        rig.cache.set_limit(1);
        assert!(there("a") && !there("b"));

        let lease = rig.open("a");
        lease.transfer().discard();
        rig.cache.tidy();
        assert!(there("a"), "somebody has it open");
        drop(lease);
        rig.cache.tidy();
        assert!(!there("a"));
    }

    #[test]
    fn ranges_join_split_and_answer() {
        let mut ranges = Ranges::default();
        ranges.insert(10, 20);
        ranges.insert(30, 40);
        ranges.insert(5, 5);
        assert_eq!(ranges.0, [(10, 20), (30, 40)]);
        assert_eq!((ranges.next_missing(0), ranges.next_missing(10)), (0, 20));
        assert_eq!((ranges.next_present(0), ranges.next_present(35)), (Some(10), None));
        ranges.insert(20, 30);
        assert_eq!(ranges.0, [(10, 40)], "touching ranges are one");
        ranges.insert(0, 100);
        assert_eq!(ranges.0, [(0, 100)], "a range swallows what is inside it");
        assert!(ranges.covers(100) && !ranges.covers(101));
        assert!(!Ranges(vec![(5, 3)]).is_sane(10) && !Ranges(vec![(0, 11)]).is_sane(10));
    }

    #[test]
    fn a_dropped_connection_is_picked_up_where_it_broke() {
        let sent = body(500_000);
        let rig = rig(sent.clone());
        rig.server.misbehave(Faults { drop_at: vec![3, 70_001, 300_000], ..Faults::default() });
        let lease = rig.open("a");
        assert_eq!(read_all(&lease).expect("reading"), sent);
        let starts: Vec<u64> = rig.server.requests().iter().map(|r| r.1).collect();
        assert!(
            starts.contains(&3) && starts.contains(&70_001),
            "resumed at the break: {starts:?}"
        );
    }

    #[test]
    fn a_whole_file_takes_few_requests() {
        let rig = rig_with(body(20_000_000), Options { https_only: false, ..Options::default() });
        let lease = rig.open("a");
        read_all(&lease).expect("reading");
        let count = rig.server.requests().len();
        assert!(count <= 8, "{count} requests for 20 MB");
    }

    #[test]
    fn a_server_without_ranges_still_delivers_and_says_it_cannot_jump() {
        let sent = body(300_000);
        let rig = rig(sent.clone());
        rig.server.misbehave(Faults {
            ignore_range: true,
            drop_at: vec![100_000],
            ..Faults::default()
        });
        let lease = rig.open("a");
        assert_eq!(read_all(&lease).expect("reading"), sent);
        assert!(!lease.transfer().is_ranged());
    }

    #[test]
    fn silence_and_a_false_length_end_in_a_reason_and_not_a_hang() {
        for faults in [
            Faults { silent_from: Some(50_000), ..Faults::default() },
            Faults { overstate: 1000, ..Faults::default() },
        ] {
            let rig = rig(body(100_000));
            rig.server.misbehave(faults.clone());
            let lease = rig.open("a");
            let started = Instant::now();
            let reason = read_all(&lease).expect_err("nothing more is coming");
            assert!(reason.contains("127.0.0.1"), "{reason}");
            assert!(started.elapsed() < Duration::from_secs(10), "{faults:?}");

            // The same transfer, once the server behaves.
            if faults.overstate == 0 {
                rig.server.misbehave(Faults::default());
                lease.transfer().retry();
                assert_eq!(read_all(&lease).expect("a second go"), body(100_000));
            }
        }
    }

    #[test]
    fn a_missing_file_is_not_asked_for_again() {
        let rig = rig(body(1000));
        rig.server.misbehave(Faults { refuse: Some((404, None)), ..Faults::default() });
        let lease = rig.open("a");
        assert!(read_all(&lease).expect_err("gone").contains("no longer available"));
        lease.transfer().retry();
        assert!(read_all(&lease).is_err());
        assert_eq!(rig.server.requests().len(), 1);
    }

    #[test]
    fn a_wait_the_server_asks_for_is_kept() {
        let patient = Options { give_up: Duration::from_secs(5), ..quick() };
        let rig = rig_with(body(1000), patient);
        rig.server.misbehave(Faults { refuse: Some((429, Some(1))), ..Faults::default() });
        let lease = rig.open("a");
        lease.transfer().demand(0);
        std::thread::sleep(Duration::from_millis(500));
        rig.server.misbehave(Faults::default());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(rig.server.requests().len(), 1, "asked again before the second was up");
        assert_eq!(read_all(&lease).expect("after the wait"), body(1000));
    }

    #[test]
    fn a_longer_wait_than_anyone_would_sit_through_is_passed_on() {
        let rig = rig(body(1000));
        rig.server.misbehave(Faults { refuse: Some((429, Some(120))), ..Faults::default() });
        let reason = read_all(&rig.open("a")).expect_err("too long");
        assert!(reason.contains("120 seconds"), "{reason}");
    }

    #[test]
    fn a_file_that_changes_halfway_is_never_joined_to_its_old_half() {
        let rig = rig(body(400_000));
        rig.server.misbehave(Faults { silent_from: Some(100_000), ..Faults::default() });
        let lease = rig.open("a");
        lease.transfer().wait_for(0, &AtomicBool::new(false)).expect("the first part");
        rig.server.replace(vec![7; 400_000], "\"two\"");
        rig.server.misbehave(Faults::default());
        // Whatever was in flight may finish; the next range must be refused.
        let reason = read_all(&lease).expect_err("two files, one track");
        assert!(reason.contains("changed"), "{reason}");

        // And the old half is not kept for next time.
        drop(lease);
        assert_eq!(read_all(&rig.open("a")).expect("afresh"), vec![7; 400_000]);
    }

    #[test]
    fn a_track_still_in_the_cache_is_not_fetched_again() {
        let sent = body(200_000);
        let rig = rig(sent.clone());
        drop(read_all(&rig.open("a")).expect("the first time"));
        // Closing is what writes the note, and opening reads it back.
        let before = rig.server.requests().len();
        assert_eq!(read_all(&rig.open("a")).expect("the second time"), sent);
        assert_eq!(rig.server.requests().len(), before);
    }

    #[test]
    fn what_may_not_be_kept_is_gone_with_its_last_reader() {
        let sent = body(200_000);
        let rig = rig(sent.clone());
        let url = format!("{}/file", rig.server.base);
        let left = || fs::read_dir(rig.dir.path()).expect("the cache").count();
        let one = rig.cache.open_as("a", &url, false).expect("opening");
        let two = rig.cache.open_as("a", &url, false).expect("opening");
        assert_eq!(read_all(&one).expect("reading"), sent);
        drop(one);
        // Another track being opened tidies the folder, and this one is in use.
        drop(rig.open("b"));
        assert_eq!(read_all(&two).expect("still there"), sent);
        // A decoder has the file open to the last.
        let held = two.open_file().expect("the cache file");
        drop(two);
        drop(held);
        rig.cache.set_limit(0);
        assert_eq!(left(), 0);

        // Halfway through too, and when the app is closed.
        rig.server.misbehave(Faults { silent_from: Some(50_000), ..Faults::default() });
        let half = rig.cache.open_as("a", &url, false).expect("opening");
        half.transfer().wait_for(0, &AtomicBool::new(false)).expect("the start");
        rig.cache.close_all();
        assert_eq!(left(), 0);
        drop(half);
        assert_eq!(left(), 0);
    }

    #[test]
    fn half_a_track_is_picked_up_from_its_map() {
        let sent = body(400_000);
        let rig = rig(sent.clone());
        rig.server.misbehave(Faults { silent_from: Some(150_000), ..Faults::default() });
        let lease = rig.open("a");
        let cancel = AtomicBool::new(false);
        for at in [0, 149_999] {
            lease.transfer().wait_for(at, &cancel).expect("the first part");
        }
        drop(lease);
        rig.server.misbehave(Faults::default());
        let before = rig.server.requests().len();
        assert_eq!(read_all(&rig.open("a")).expect("the rest"), sent);
        let first = rig.server.requests()[before].1;
        assert_eq!(first, 150_000, "started over instead of carrying on");
    }

    #[test]
    fn two_readers_share_one_transfer() {
        let rig = rig(body(100_000));
        let (one, two) = (rig.open("a"), rig.open("a"));
        assert!(Arc::ptr_eq(one.transfer(), two.transfer()));
        drop(one);
        assert_eq!(read_all(&two).expect("the other is still open"), body(100_000));
    }

    #[test]
    fn eviction_takes_the_oldest_and_spares_what_is_open() {
        let rig = rig(body(100_000));
        for (key, age) in [("old", 300), ("older", 600), ("open", 900)] {
            let lease = rig.open(key);
            read_all(&lease).expect("filling the cache");
            let file = OpenOptions::new().write(true).open(lease.transfer().path()).expect("file");
            drop(lease);
            file.set_modified(SystemTime::now() - Duration::from_secs(age)).expect("ageing");
        }
        let held = rig.open("open");
        fs::write(rig.dir.path().join("stray.part"), b"from a crash").expect("a stray");
        rig.cache.set_limit(200_000);

        let left = |key: &str| {
            rig.dir.path().join(art_key(key.as_bytes())).with_extension("part").exists()
        };
        assert!(left("open") && left("old") && !left("older"));
        assert!(!rig.dir.path().join("stray.part").exists());
        rig.cache.set_limit(0);
        assert!(left("open") && !left("old"));
        drop(held);
    }

    #[test]
    fn clearing_spares_what_is_in_use_and_leaves_the_limit_alone() {
        let rig = rig(body(10_000));
        for key in ["idle", "saving", "open"] {
            read_all(&rig.open(key)).expect("filling the cache");
        }
        let path = |key: &str| rig.dir.path().join(art_key(key.as_bytes())).with_extension("part");
        rig.cache.spare(["saving"].into_iter());
        let held = rig.open("open");
        assert_eq!(rig.cache.size(), 30_000);

        rig.cache.clear();
        assert!(!path("idle").exists() && !note_path(&path("idle")).exists());
        assert!(path("saving").exists() && note_path(&path("saving")).exists());
        assert_eq!(read_all(&held).expect("still there"), body(10_000));
        assert_eq!(rig.cache.size(), 20_000);

        // What is played next is kept as before.
        read_all(&rig.open("next")).expect("reading");
        rig.cache.tidy();
        assert!(path("next").exists());
    }

    #[test]
    fn a_cache_that_was_never_used_has_no_size() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = Cache::new(dir.path().join("streams"), 1 << 30, quick());
        cache.clear();
        assert_eq!(cache.size(), 0);
    }

    #[test]
    fn plain_http_is_refused_where_https_is_required() {
        let rig = rig_with(body(1000), Options { https_only: true, ..quick() });
        let reason = read_all(&rig.open("a")).expect_err("not over HTTP");
        assert!(reason.contains("insecure"), "{reason}");
        assert!(rig.server.requests().is_empty());
    }
}
