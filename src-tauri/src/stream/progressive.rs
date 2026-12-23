//! What the decoder reads: a file that may still be arriving.
//!
//! The same reader is used from two kinds of thread, and the difference is the
//! point of this module. A worker opening or seeking may wait for bytes. The
//! engine thread may not: Pause and Stop are handled there. So on the engine
//! thread a read that finds nothing returns at once and marks the feed
//! *starved*, and the engine asks [`Feed::ready`] before it decodes so that
//! this almost never happens.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use symphonia::core::io::MediaSource;

use super::transfer::Lease;

/// Bounds on the two buffering marks, in bytes. The low one has to hold the
/// largest packet a decoder will ask for in one go, which for a FLAC frame at
/// 24/192 is a little under 64 KB; the ceilings keep a very high bitrate from
/// demanding tens of megabytes before it starts.
const LOW_BYTES: (u64, u64) = (32 * 1024, 512 * 1024);
const HIGH_BYTES: (u64, u64) = (64 * 1024, 4 * 1024 * 1024);

/// Seconds of audio at each mark. Playback starts, and restarts after a stall,
/// at the high one and carries on down to the low one. With a single mark a
/// slow connection would stutter instead of pausing.
const LOW_SECONDS: f64 = 1.0;
const HIGH_SECONDS: f64 = 4.0;

/// The engine's view of a stream that is being decoded.
pub struct Feed {
    lease: Lease,
    /// Where the next read starts.
    at: AtomicU64,
    /// Set while a worker holds the decoder: the flag that ends its waits.
    /// `None` on the engine thread, where reads do not wait.
    waiting: Mutex<Option<Arc<AtomicBool>>>,

    /// A read came back empty-handed, so the decoder has lost its place.
    starved: AtomicBool,
    low: AtomicU64,
    high: AtomicU64,
}

impl Feed {
    pub fn new(lease: Lease) -> Self {
        Self {
            lease,
            at: AtomicU64::new(0),
            waiting: Mutex::new(None),

            starved: AtomicBool::new(false),
            low: AtomicU64::new(LOW_BYTES.1),
            high: AtomicU64::new(HIGH_BYTES.1),
        }
    }

    /// Set the buffering marks from the track's length in seconds.
    pub fn set_duration(&self, seconds: f64) {
        let Some(len) = self.lease.transfer().total().filter(|_| seconds > 0.0) else { return };
        let rate = len as f64 / seconds;
        let mark = |seconds: f64, (min, max): (u64, u64)| ((rate * seconds) as u64).clamp(min, max);
        self.low.store(mark(LOW_SECONDS, LOW_BYTES), Ordering::Relaxed);
        self.high.store(mark(HIGH_SECONDS, HIGH_BYTES), Ordering::Relaxed);
    }

    /// Let reads wait for bytes until [`end_wait`](Self::end_wait) or until
    /// `cancel` is set. Only for a thread that is allowed to wait.
    pub fn begin_wait(&self, cancel: &Arc<AtomicBool>) {
        *self.waiting.lock() = Some(Arc::clone(cancel));
    }

    pub fn end_wait(&self) {
        *self.waiting.lock() = None;
    }

    /// Enough is here to decode the next packet without waiting.
    pub fn ready(&self) -> bool {
        self.has(self.low.load(Ordering::Relaxed))
    }

    /// Enough is here to start playing, or to start again after a stall.
    pub fn comfortable(&self) -> bool {
        self.has(self.high.load(Ordering::Relaxed))
    }

    fn has(&self, wanted: u64) -> bool {
        let at = self.at.load(Ordering::Relaxed);
        let look = self.lease.transfer().look(at);
        if look.to_end || look.ahead >= wanted {
            return true;
        }
        self.lease.transfer().demand(at + look.ahead);
        false
    }

    /// Whether a read came back empty since the last time this was asked.
    pub fn take_starved(&self) -> bool {
        self.starved.swap(false, Ordering::Relaxed)
    }

    /// The fetch is as far ahead as it goes, so another may have the line.
    pub fn is_settled(&self) -> bool {
        self.lease.transfer().is_settled()
    }

    pub fn is_complete(&self) -> bool {
        self.lease.transfer().is_complete()
    }

    /// A server that ignores ranges can only be sought in once all is here.
    pub fn can_seek(&self) -> bool {
        self.lease.transfer().is_ranged() || self.is_complete()
    }

    pub fn failure(&self) -> Option<String> {
        self.lease.transfer().failure()
    }

    /// Whether it failed for a reason that trying again cannot mend.
    pub fn is_refused(&self) -> bool {
        self.lease.transfer().is_refused()
    }

    pub fn retry(&self) {
        self.lease.transfer().retry();
    }

    /// How much of the file is here without a gap, counted from the reader's
    /// place and given as a fraction of the whole.
    pub fn buffered(&self) -> f64 {
        let at = self.at.load(Ordering::Relaxed);
        let ahead = self.lease.transfer().look(at).ahead;
        match self.lease.transfer().total() {
            Some(len) if len > 0 => ((at + ahead) as f64 / len as f64).min(1.0),
            _ => 0.0,
        }
    }
}

/// The reader itself.
pub struct ProgressiveSource {
    feed: Arc<Feed>,
    file: File,
    /// Something has been read. See `byte_len`.
    begun: bool,
}

impl ProgressiveSource {
    pub fn new(feed: Arc<Feed>) -> io::Result<Self> {
        let file = feed.lease.open_file()?;
        Ok(Self { feed, file, begun: false })
    }
}

impl Read for ProgressiveSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let transfer = self.feed.lease.transfer();
        let at = self.feed.at.load(Ordering::Relaxed);
        let mut look = transfer.look(at);
        if look.ahead == 0 && !look.to_end {
            let cancel = self.feed.waiting.lock().clone();
            let Some(cancel) = cancel else {
                transfer.demand(at);
                self.feed.starved.store(true, Ordering::Relaxed);
                return Err(io::ErrorKind::TimedOut.into());
            };
            look = transfer.wait_for(at, &cancel).map_err(|reason| {
                self.feed.starved.store(true, Ordering::Relaxed);
                io::Error::other(reason)
            })?;
        }
        if look.ahead == 0 {
            return Ok(0);
        }
        let n = buf.len().min(usize::try_from(look.ahead).unwrap_or(usize::MAX));
        self.file.seek(SeekFrom::Start(at))?;
        self.file.read_exact(&mut buf[..n])?;
        self.begun = true;
        self.feed.at.store(at + n as u64, Ordering::Relaxed);
        transfer.moved_to(at + n as u64);
        Ok(n)
    }
}

impl Seek for ProgressiveSource {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = self.feed.at.load(Ordering::Relaxed);
        let target = match to {
            SeekFrom::Start(target) => Some(target),
            SeekFrom::Current(by) => at.checked_add_signed(by),
            SeekFrom::End(by) => {
                self.feed.lease.transfer().total().and_then(|len| len.checked_add_signed(by))
            }
        };
        let target = target.ok_or(io::ErrorKind::InvalidInput)?;
        self.feed.at.store(target, Ordering::Relaxed);
        Ok(target)
    }
}

impl MediaSource for ProgressiveSource {
    fn is_seekable(&self) -> bool {
        self.feed.can_seek()
    }

    /// Not known until something has been read.
    ///
    /// Told the length up front, Symphonia's probe looks for tags at the far
    /// end before it looks at the front. On a stream that is a second place to
    /// fetch from and a second wait, for tags that nobody reads. The format
    /// readers ask later, and need the answer: an MP3 without a frame count
    /// can only be sought in by its length.
    fn byte_len(&self) -> Option<u64> {
        self.feed.lease.transfer().total().filter(|_| self.begun)
    }
}
