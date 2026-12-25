//! Playback state machine. Owns the engine thread.
//!
//! The engine thread is the only place that touches a decoder, a sink, or the
//! ring's producer. Commands arrive on a `crossbeam-channel`; state travels
//! back as atomics that a 60 Hz sampler in `lib.rs` turns into **one** coalesced
//! Tauri event. Per-frame IPC would saturate the bridge and jank the UI.
//!
//! ```text
//!  UI ──EngineCommand──▶ ┌──────────────┐ device bytes ┌───────────┐
//!                        │ engine thread│ ───────────▶ │ SPSC ring │
//!  UI ◀───snapshot────── │ decode+encode│              └─────┬─────┘
//!       (60Hz, one event)└──────────────┘                     │ memcpy
//!                                                    ┌────────▼────────┐
//!                                                    │ output callback │
//!                                                    └─────────────────┘
//! ```
//!
//! The ring carries bytes already encoded in the negotiated device format
//! (see `output` module doc): every conversion happens here, on the engine
//! thread, and the callback only copies. Integer sources at unity volume,
//! equal channels, and a matching device rate skip the float chain entirely
//! — that bypass is what the bit-perfect claim rests on.
//!
//! Why the thread owns the sink: [`AudioSink`] is deliberately not `Send`
//! because a cpal stream binds COM state to its creating thread. The sink is
//! therefore opened, used, and dropped here and nowhere else.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use serde::Serialize;

use super::decoder::{DecodeError, DecodedBlock, Decoder, SourceSpec};
use super::dither::Dither;
use super::dsp::crossfade::Fade;
use super::dsp::replaygain::ReplayGain;
use super::dsp::{DspChain, DspConfig};
use super::meter::{Meter, Peak};
use super::output::{
    device_level, encode_f32_into, encode_i32_into, i32_to_f32, smallest_format_for_bits,
    AudioSink, DeviceLevel, LevelSource, SampleFormat, StreamFormat,
};
use super::resample::WindowedSincResampler;
use super::ring::{self, Producer};
use super::scope::{Scope, Waveform};
use crate::library::tags::{self as library_tags, PlaybackFacts};
use crate::stream::opener::{Opened, StreamOpener};
use crate::stream::{is_stream_path, TrackLabels};

/// How much audio the ring holds. Long enough to absorb a slow decode or a
/// scheduling hiccup, short enough that a seek does not have to discard much.
const RING_SECONDS: f64 = 0.5;

/// Frames of silence produced at a time while a crossfade outlives the track
/// it is fading out of. A block rather than the whole remainder: the ring
/// still has to be able to refuse it.
const SILENCE_BLOCK_FRAMES: u64 = 2048;

/// Engine wake-up interval while audio is flowing. The ring is topped up on
/// every tick, so this bounds how late a refill can be.
const ACTIVE_TICK: Duration = Duration::from_millis(4);

/// Wake-up interval when nothing is playing. Only affects command latency.
const IDLE_TICK: Duration = Duration::from_millis(100);

/// How often a stream's progress is published. It is a bar filling up.
const STREAM_STATUS_INTERVAL: Duration = Duration::from_millis(250);

/// How often the device's own volume is read in bit-perfect mode, so that the
/// slider follows the volume keys.
const LEVEL_POLL_INTERVAL: Duration = Duration::from_millis(200);

/// How long the engine goes on keeping waveform history after the last request
/// for one. Requests come once a frame while a visualiser is on screen, and
/// stop without notice when its window is closed or hidden.
const WAVEFORM_LEASE: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
    /// Decoding has not yet produced enough to start cleanly, or a stream has
    /// not arrived as far as it has been heard.
    Buffering,
}

/// What a streamed track can say about itself that a file cannot.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StreamStatus {
    /// How far the track has arrived without a gap, as a fraction of it.
    pub buffered: f64,
    /// Whether the seek bar works. A server that ignores ranges can only be
    /// sought in once everything is here.
    pub can_seek: bool,
    /// Why it stopped, in words for the listener. The track stays on screen
    /// and Play tries it again from where it was.
    pub failure: Option<String>,
}

impl PlayState {
    fn as_u8(self) -> u8 {
        match self {
            Self::Stopped => 0,
            Self::Playing => 1,
            Self::Paused => 2,
            Self::Buffering => 3,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Playing,
            2 => Self::Paused,
            3 => Self::Buffering,
            _ => Self::Stopped,
        }
    }
}

/// What the UI shows about the loaded track.
///
/// Phase 1 takes the title from the file name. Real tag reading is phase 3
/// (`library/tags`), which fills `artist` and `album` too — they are blank here
/// rather than guessed from the path.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrackSnapshot {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Seconds. 0.0 when the container declares no duration.
    pub duration: f64,
    pub sample_rate: u32,
    /// Significant bits, or 0 for a lossy codec.
    pub bit_depth: u32,
    pub codec: String,
    /// Audio bitrate in kbps as the file declares it, 0 when unknown.
    ///
    /// The encoded audio's rate, not the file's size over its duration: tags
    /// and embedded artwork are not part of what was encoded, and counting
    /// them reads a 320 kbps MP3 as 326. Constant for the whole track even
    /// when the encoding is variable — it is the average the container
    /// declares, which is what every other player calls a VBR file's bitrate.
    pub bitrate_kbps: u32,
    /// The file's declared ReplayGain track gain in decibels, as written.
    /// `None` when undeclared — a fact about the file, reported whether or
    /// not ReplayGain mode is on. What is *applied* is `replay_gain_db` on
    /// the snapshot below, and the two differ whenever the mode is off, the
    /// other mode is in use, a preamp is set, or clipping prevention caps it.
    pub replay_gain_track_db: Option<f32>,
    /// The file's declared ReplayGain album gain in decibels, as written.
    pub replay_gain_album_db: Option<f32>,
}

/// One coalesced view of engine state, emitted to the webview at ~60 Hz.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EngineSnapshot {
    pub state: PlayState,
    /// Seconds into the track, corrected for audio still sitting in the ring.
    pub position: f64,
    pub duration: f64,
    pub volume: f32,
    /// Set by the engine only, never inferred by the UI. Always false in
    /// shared mode; the exclusive backend is what can set it true.
    pub bit_perfect: bool,
    /// Everything that keeps `bit_perfect` from being true, by the names in
    /// [`Blockers`]. Empty when it is true, and when nothing is loaded.
    pub bit_perfect_blockers: Vec<&'static str>,
    /// Rate the device was actually opened at, 0 when nothing is open.
    pub device_rate: u32,
    /// Significant bits the device was opened at, 0 when nothing is open.
    /// Reporting an engine fact, like `device_rate` — the UI must still
    /// never derive `bit_perfect` from it.
    pub device_bits: u32,
    /// Whether the stream is engaged in WASAPI exclusive mode right now.
    /// Exclusive is not bit-perfect (the depth may have been widened, or
    /// the DSP chain engaged); this only says the mixer was bypassed.
    pub exclusive: bool,
    /// Friendly name of the device the stream is actually open on, `None`
    /// when nothing is open.
    ///
    /// What was opened, not what was asked for: the settings name a device
    /// that may be gone, and an exclusive attempt that a device refuses
    /// falls back — to shared mode on the same device, then to the system
    /// default. Reporting the configured device would name the wrong one in
    /// exactly the cases where it matters.
    pub device_name: Option<String>,
    /// The ReplayGain actually applied to the track being decoded, in
    /// decibels, after mode, preamp and the clipping cap. `None` when nothing
    /// is applied: mode off, or the file declares no gain for the mode.
    /// An engine-reported fact like `device_rate` — the UI displays it and
    /// must never compute it from the tags on `track`.
    ///
    /// Like `source_spec`, this describes the track being *decoded*, which
    /// runs ahead of the shown track by up to a ring of audio across a
    /// gapless or crossfade boundary.
    pub replay_gain_db: Option<f32>,
    /// Loudest sample on the left and right since the last event, linear, at
    /// the point the listener has reached. Measured on what is handed to the
    /// device, level included; above 1.0 the encoder is clamping it, which is
    /// clipping. Zero unless something is playing.
    pub peak: Peak,
    /// Set while the track is a stream, `None` for a file.
    pub stream: Option<StreamStatus>,
    pub track: Option<TrackSnapshot>,
    /// How many times the engine has moved on to the track it was told comes
    /// next, since launch. Wraps. The path cannot say this when a song
    /// follows itself, and a position that jumped back may be a seek.
    pub advances: u32,
    /// Stopped because [`EngineCommand::Stop`] said so, not because the track
    /// ran out. For the state pump: the two look the same otherwise.
    #[serde(skip)]
    pub stopped_by_request: bool,
}

/// Which output device/mode to open on the next stream start.
///
/// Mirrors the persisted `audio` section of settings. Changing it while a
/// track is loaded reopens the stream at the current position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputConfig {
    /// WASAPI endpoint ID, or `None` for the system default device.
    pub device_id: Option<String>,
    /// Engage WASAPI exclusive mode (falling back to shared for a track the
    /// device cannot open exclusively at its native rate/depth).
    pub exclusive: bool,
    /// Exclusive-mode device period in milliseconds. Clamped to the range
    /// the settings UI offers.
    pub buffer_ms: u32,
    /// Meet every condition of the bit-perfect claim that is the player's to
    /// meet: exclusive output, a bypassed chain, no crossfade, and the level
    /// set on the device instead of in the samples.
    pub bit_perfect: bool,
}

impl OutputConfig {
    /// Whether exclusive output is to be tried first.
    fn wants_exclusive(&self) -> bool {
        self.exclusive || self.bit_perfect
    }

    /// Clamp the buffer period to the offered range (`5..=1000` ms, the
    /// same bounds the exclusive backend enforces).
    pub fn sanitized(mut self) -> Self {
        self.buffer_ms = self.buffer_ms.clamp(5, 1000);
        self
    }
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self { device_id: None, exclusive: false, buffer_ms: 20, bit_perfect: false }
    }
}

#[derive(Debug)]
pub enum EngineCommand {
    Load {
        path: PathBuf,
        play: bool,
    },
    Play,
    Pause,
    TogglePlay,
    Stop,
    Seek(f64),
    SetVolume(f32),
    /// Apply new output settings: reopen the stream at the heard position
    /// if a track is loaded, otherwise take effect on the next load.
    SetOutput(OutputConfig),
    /// Apply new DSP settings. Takes effect on the next decoded block —
    /// filters ramp onto their new coefficients rather than stepping, so a
    /// dragged slider is heard moving and never clicks. No reopen: the chain
    /// sits inside the stream, not around it.
    SetDsp(DspConfig),
    /// Name the track to transition into gaplessly at the end of the
    /// current one (`None` clears the hint). The queue
    /// ([`crate::queue`]) is what decides it; this only tells the engine
    /// early enough to pre-open its decoder. Naming the current file is
    /// allowed: that is repeat-one looping, and a second decoder on the
    /// same file crosses the boundary like any other swap.
    SetNext(Option<PathBuf>),
    /// A worker has opened a stream, or could not. Sent by the engine's own
    /// workers; `ticket` says which request this answers, and one that nobody
    /// is waiting for any more is dropped.
    Opened {
        ticket: u64,
        result: Result<Box<Opened>, String>,
    },
    /// A worker has finished seeking a stream's decoder and hands it back.
    Sought {
        ticket: u64,
        decoder: Box<Decoder>,
        result: Result<f64, String>,
    },
    Shutdown,
}

/// What stands between the current stream and the bit-perfect claim.
///
/// A set of reasons rather than a verdict, and the claim is that the set is
/// empty: the badge and its explanation are one value and cannot disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Blockers(u32);

impl Blockers {
    /// Lossy, or lossless in floating point: no integers to pass through.
    const LOSSY_SOURCE: Self = Self(1);
    /// Shared output, because nobody asked for exclusive.
    const EXCLUSIVE_OFF: Self = Self(1 << 1);
    /// Shared output, because the device refused exclusive for this track.
    const EXCLUSIVE_REFUSED: Self = Self(1 << 2);
    /// The level is applied to the samples.
    const VOLUME: Self = Self(1 << 3);
    const DSP: Self = Self(1 << 4);
    const REPLAY_GAIN: Self = Self(1 << 5);
    const CROSSFADE: Self = Self(1 << 6);
    const RATE: Self = Self(1 << 7);
    const DEPTH: Self = Self(1 << 8);
    const CHANNELS: Self = Self(1 << 9);

    /// Not a reason: there is no stream to have reasons about.
    const NOTHING_LOADED: Self = Self(1 << 31);

    const NAMES: [(Self, &'static str); 10] = [
        (Self::LOSSY_SOURCE, "lossy_source"),
        (Self::EXCLUSIVE_OFF, "exclusive_off"),
        (Self::EXCLUSIVE_REFUSED, "exclusive_refused"),
        (Self::VOLUME, "volume"),
        (Self::DSP, "dsp"),
        (Self::REPLAY_GAIN, "replay_gain"),
        (Self::CROSSFADE, "crossfade"),
        (Self::RATE, "rate"),
        (Self::DEPTH, "depth"),
        (Self::CHANNELS, "channels"),
    ];

    fn add_if(&mut self, blocked: bool, reason: Self) {
        if blocked {
            self.0 |= reason.0;
        }
    }

    fn is_empty(self) -> bool {
        self.0 == 0
    }

    fn names(self) -> Vec<&'static str> {
        let present = Self::NAMES.iter().filter(|(reason, _)| self.0 & reason.0 != 0);
        present.map(|(_, name)| *name).collect()
    }
}

/// State the engine thread publishes and the sampler reads.
///
/// Scalars are atomics so the sampler never blocks the engine. `track` is
/// behind a mutex because it is a few `String`s that change once per track —
/// and it is read on the command thread, never on the output callback, where a
/// lock would be a defect.
/// See [`SharedState::state`].
const BY_REQUEST: u8 = 0x80;

struct SharedState {
    /// A [`PlayState`], with [`BY_REQUEST`] set on a stop that was asked for.
    /// One byte for both, so a stop is never seen without its reason, and any
    /// later state replaces the reason along with the stop.
    state: AtomicU8,
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    volume_milli: AtomicU32,
    /// The [`Blockers`] of the current stream.
    blockers: AtomicU32,
    device_rate: AtomicU32,
    device_bits: AtomicU32,
    exclusive: AtomicBool,
    /// Name of the open device. A mutex rather than an atomic for the same
    /// reason `track` is one: it is a string that changes when a stream
    /// opens, read on the command thread and never on the output callback.
    device_name: Mutex<Option<String>>,
    /// Applied ReplayGain in thousandths of a decibel, or `i32::MIN` for
    /// "nothing applied". An integer milli-unit rather than an atomic float
    /// (there is no stable `AtomicF32`): a decibel is a display value here,
    /// and a thousandth of one is far finer than anything shown.
    replay_gain_milli_db: std::sync::atomic::AtomicI32,
    /// Output peaks since the sampler last took them, left and right, as
    /// `f32` bits. The bits of non-negative floats sort the way the floats
    /// do, which is what lets `fetch_max` keep the loudest.
    peak: [AtomicU32; 2],
    /// The visualiser's request and its answer. A lock for the reason `track`
    /// has one: only the engine thread and the command thread ever take it.
    waveform: Mutex<WaveformSlot>,
    stream: Mutex<Option<StreamStatus>>,
    track: Mutex<Option<TrackSnapshot>>,
    /// See [`EngineSnapshot::advances`]. Raised before the new track is
    /// published and read after it, so no snapshot shows a track the engine
    /// advanced to without also counting the advance.
    advances: AtomicU32,
}

#[derive(Default)]
struct WaveformSlot {
    /// When a waveform was last asked for.
    asked: Option<Instant>,
    /// What is being heard, or `None` while nothing is.
    current: Option<Waveform>,
}

impl SharedState {
    fn new() -> Self {
        Self {
            state: AtomicU8::new(PlayState::Stopped.as_u8()),
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            // Three quarters, matching the engine's own starting level
            // below. Note that this alone means playback is not bit-perfect
            // until the user turns it up: scaling samples is scaling samples,
            // and `bit_perfect_blockers` says so.
            volume_milli: AtomicU32::new(750),
            blockers: AtomicU32::new(Blockers::NOTHING_LOADED.0),
            device_rate: AtomicU32::new(0),
            device_bits: AtomicU32::new(0),
            exclusive: AtomicBool::new(false),
            device_name: Mutex::new(None),
            replay_gain_milli_db: std::sync::atomic::AtomicI32::new(i32::MIN),
            peak: [AtomicU32::new(0), AtomicU32::new(0)],
            waveform: Mutex::new(WaveformSlot::default()),
            stream: Mutex::new(None),
            track: Mutex::new(None),
            advances: AtomicU32::new(0),
        }
    }

    fn raise_peak(&self, peak: Peak) {
        for (held, side) in self.peak.iter().zip(peak) {
            held.fetch_max(side.to_bits(), Ordering::Relaxed);
        }
    }

    /// Read the peaks and start the next interval from silence.
    fn take_peak(&self) -> Peak {
        [0, 1].map(|side| f32::from_bits(self.peak[side].swap(0, Ordering::Relaxed)))
    }

    fn snapshot(&self) -> EngineSnapshot {
        // Before `advances`; the order is the guarantee its field describes.
        let track = self.track.lock().clone();
        let state = self.state.load(Ordering::Relaxed);
        let blockers = Blockers(self.blockers.load(Ordering::Relaxed));
        EngineSnapshot {
            state: PlayState::from_u8(state & !BY_REQUEST),
            stopped_by_request: state & BY_REQUEST != 0,
            position: self.position_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            duration: self.duration_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            volume: self.volume_milli.load(Ordering::Relaxed) as f32 / 1000.0,
            bit_perfect: blockers.is_empty(),
            bit_perfect_blockers: blockers.names(),
            device_rate: self.device_rate.load(Ordering::Relaxed),
            device_bits: self.device_bits.load(Ordering::Relaxed),
            exclusive: self.exclusive.load(Ordering::Relaxed),
            device_name: self.device_name.lock().clone(),
            replay_gain_db: {
                let milli = self.replay_gain_milli_db.load(Ordering::Relaxed);
                if milli == i32::MIN {
                    None
                } else {
                    Some(milli as f32 / 1000.0)
                }
            },
            peak: [0, 1].map(|side| f32::from_bits(self.peak[side].load(Ordering::Relaxed))),
            stream: self.stream.lock().clone(),
            track,
            advances: self.advances.load(Ordering::Acquire),
        }
    }
}

/// Handle to the engine thread. Cloneable state, single owner of the thread.
pub struct Engine {
    tx: Sender<EngineCommand>,
    shared: Arc<SharedState>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Start the engine thread with shared output on `device_id` (a WASAPI
    /// endpoint ID, a legacy device name, or `None` for the system default).
    /// The output device is opened lazily, on the first `Load`, so launching
    /// with no audio hardware is not an error.
    pub fn spawn(device_id: Option<String>) -> Self {
        let config = OutputConfig { device_id, ..OutputConfig::default() };
        Self::spawn_inner(config, None, None, device_level)
    }

    /// Start the engine thread with an explicit output configuration, and the
    /// way to open the streams it will be asked to play.
    pub fn spawn_with_output(config: OutputConfig, streams: Arc<dyn StreamOpener>) -> Self {
        Self::spawn_inner(config.sanitized(), None, Some(streams), device_level)
    }

    /// Test-only: start an engine whose sink is a [`FileSink`](super::output::file::FileSink)
    /// writing `path`, so tests can render whole tracks headlessly and
    /// compare the samples — the null test.
    #[cfg(test)]
    pub(crate) fn spawn_with_file_sink(path: PathBuf) -> Self {
        Self::spawn_rendering(OutputConfig::default(), path, false, |_| None)
    }

    /// [`spawn_with_file_sink`](Self::spawn_with_file_sink) that can also play
    /// streams.
    #[cfg(test)]
    pub(crate) fn spawn_streaming_with_file_sink(
        path: PathBuf,
        streams: Arc<dyn StreamOpener>,
    ) -> Self {
        let sink = FileSinkSetup { path, packed: false };
        Self::spawn_inner(OutputConfig::default(), Some(sink), Some(streams), |_| None)
    }

    /// [`spawn_with_file_sink`](Self::spawn_with_file_sink) with a say in the
    /// configuration, the 24-bit layout and the device's volume control.
    #[cfg(test)]
    fn spawn_rendering(
        config: OutputConfig,
        path: PathBuf,
        packed: bool,
        levels: LevelSource,
    ) -> Self {
        Self::spawn_inner(config, Some(FileSinkSetup { path, packed }), None, levels)
    }

    fn spawn_inner(
        config: OutputConfig,
        file_sink: Option<FileSinkSetup>,
        streams: Option<Arc<dyn StreamOpener>>,
        levels: LevelSource,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let shared = Arc::new(SharedState::new());

        let worker = WorkerSetup {
            shared: Arc::clone(&shared),
            config,
            file_sink,
            streams,
            levels,
            tx: tx.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("auvyrix-engine".into())
            .spawn(move || run(rx, worker))
            .expect("spawning the engine thread");

        Self { tx, shared, thread: Some(thread) }
    }

    /// Queue a command. Returns an error only if the thread has gone away.
    pub fn send(&self, command: EngineCommand) -> Result<(), String> {
        self.tx.send(command).map_err(|_| "the audio engine has stopped".to_string())
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        self.shared.snapshot()
    }

    /// A snapshot that also starts the next metering interval.
    ///
    /// For the state pump alone: `peak` is the loudest since the previous
    /// call, so a second caller would take peaks the pump then never sees.
    /// Everyone else reads [`snapshot`](Self::snapshot), which leaves them.
    pub fn sample(&self) -> EngineSnapshot {
        let peak = self.shared.take_peak();
        EngineSnapshot { peak, ..self.shared.snapshot() }
    }

    /// The waveform being heard, or `None` while nothing is playing.
    ///
    /// Asking is also what keeps it coming: the engine starts keeping history
    /// at the first request and stops [`WAVEFORM_LEASE`] after the last, so
    /// there is no switch for a closed window to leave on. The first answers
    /// are therefore `None` or silence, for as long as the ring is.
    pub fn waveform(&self) -> Option<Waveform> {
        let mut slot = self.shared.waveform.lock();
        slot.asked = Some(Instant::now());
        slot.current
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Ask the thread to close the stream itself: a cpal stream must be
        // dropped on the thread that created it.
        let _ = self.tx.send(EngineCommand::Shutdown);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// Render to a file instead of a device. Tests only; `None` in production.
struct FileSinkSetup {
    path: PathBuf,
    packed: bool,
}

/// What the engine thread is started with.
struct WorkerSetup {
    shared: Arc<SharedState>,
    config: OutputConfig,
    file_sink: Option<FileSinkSetup>,
    streams: Option<Arc<dyn StreamOpener>>,
    levels: LevelSource,
    /// For the engine's own workers to answer on.
    tx: Sender<EngineCommand>,
}

fn run(rx: Receiver<EngineCommand>, setup: WorkerSetup) {
    let mut worker = Worker::new(setup);

    loop {
        let tick = if worker.is_active() { ACTIVE_TICK } else { IDLE_TICK };

        match rx.recv_timeout(tick) {
            Ok(EngineCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(command) => worker.handle(command),
            Err(RecvTimeoutError::Timeout) => {}
        }

        worker.pump();
    }

    worker.unload();
    tracing::debug!("engine thread exiting");
}

struct Worker {
    shared: Arc<SharedState>,
    config: OutputConfig,
    /// Test-only sink override; `None` in production.
    file_sink: Option<FileSinkSetup>,
    streams: Option<Arc<dyn StreamOpener>>,
    levels: LevelSource,
    tx: Sender<EngineCommand>,

    /// Number of the last request handed to a worker thread.
    ticket: u64,
    /// The stream being opened to play, while nothing is loaded.
    opening: Option<Opening>,
    /// The stream being opened to follow the current track.
    opening_next: Option<Opening>,
    /// The stream to open behind the current track once the line is free.
    next_wanted: Option<PathBuf>,
    /// The decoder is with a worker, which is seeking it.
    away: Option<Away>,
    /// The last attempt to decode found that the stream had not arrived.
    starved: bool,
    /// Playback is held until the stream is comfortably ahead again. The
    /// device is paused for it, so nothing is lost and no silence is played.
    holding: bool,
    /// The stream that failed, for Play to try again.
    failed: Option<FailedStream>,
    stream_published: Instant,

    sink: Option<Box<dyn AudioSink>>,
    producer: Option<Producer<u8>>,
    decoder: Option<Decoder>,
    /// Pre-opened decoder for the gapless next track, when one was named.
    next_decoder: Option<Decoder>,
    next_path: Option<PathBuf>,
    current_path: PathBuf,
    resampler: Option<WindowedSincResampler>,
    device_format: Option<StreamFormat>,
    /// What was asked for when the stream was opened. The device may have
    /// answered with something else, and will again for the same request.
    opened_for: Option<StreamFormat>,
    /// Exclusive output was tried for this stream and the device said no.
    exclusive_refused: bool,
    /// Streams opened since launch, to tell whether a call opened one.
    streams_opened: u64,
    /// Spec of the track being *decoded* (may be ahead of the shown track
    /// for the ring-tail's worth of audio after a gapless swap).
    source_spec: Option<SourceSpec>,

    /// Everything that happens to the samples between the resampler and the
    /// device. Neutral by default, and a genuine bypass while it is — see
    /// [`DspChain::is_bypass`], which the bit-perfect claim reads.
    dsp: DspChain,
    /// The listener's settings for it, which are not always the ones in
    /// force: see [`Worker::apply_dsp`].
    wanted_dsp: DspConfig,
    /// The current track's ReplayGain stage: applied to this path's decoded
    /// floats immediately before `dsp`, so the chain works on the levelled
    /// signal. Owned here rather than by the chain because a crossfade's
    /// incoming side needs its own — see `dsp::replaygain`.
    replay_gain: ReplayGain,
    /// What the decoded track's file declares — ReplayGain and bitrate —
    /// read when it was opened. Kept so a settings change can re-derive the
    /// gain for the track actually playing without re-reading the file, and
    /// so the badge keeps a bitrate nothing else on the engine thread knows.
    facts: PlaybackFacts,
    /// The pre-opened next track's, read in `set_next` when its decoder was
    /// opened, for the same reason. Promoted to `facts` at the boundary, so
    /// the two can never describe different files.
    next_facts: PlaybackFacts,
    /// The incoming track and the curve, while a crossfade is in flight.
    crossfade: Option<Crossfade>,
    /// Device-format floats decoded ahead of the current track: what the
    /// incoming side of a crossfade had buffered when the fade ended.
    /// Drained before anything new is decoded.
    carry: Vec<f32>,

    /// Float scratch: channel-mapped input, resampler output, and the
    /// i32→f32 conversion staging for integer sources on the float path.
    mapped: Vec<f32>,
    chain: Vec<f32>,
    scratch_f32: Vec<f32>,
    /// Encoded device-format bytes waiting for ring space, and how far in
    /// we have got.
    pending: Vec<u8>,
    pending_at: usize,
    /// Encode scratch. Device bytes are built here and appended to
    /// `pending`, because one call can produce two blocks — the tempo
    /// stage's tail and then the next track's first block — and the
    /// encoders each clear what they are given.
    encoded: Vec<u8>,
    dither: Dither,
    /// Frames of the track's own time that `pending` carries. Equal to its
    /// frame count unless the tempo stage is engaged, which is the whole
    /// reason it is counted separately: at 1.5x an output frame is 1.5
    /// frames of the track, and a position readout counting output frames
    /// would run slow.
    pending_source_frames: f64,
    /// Levels measured on the way into `pending`, held until they are heard.
    meter: Meter,
    /// The samples themselves, kept only while a visualiser is asking.
    scope: Scope,

    /// The level applied to the samples, unless the device has it: see
    /// [`Worker::gain`].
    volume: f32,
    /// The device's own volume control, held for as long as bit-perfect mode
    /// is on and the device has one.
    level: Option<Box<dyn DeviceLevel>>,
    level_polled: Instant,
    state: PlayState,
    eof: bool,
    /// The current decoder has reached the end of its track.
    ///
    /// Kept rather than re-asked, because the end of a track is not one
    /// event any more: the tempo stage has a tail to push out, a crossfade
    /// may still be running, and only then is there a next track to swap in.
    /// Each of those returns to the decode loop, and a decoder is not
    /// required to answer `next_block` the same way twice once it is done.
    decoder_eof: bool,

    /// Shown-track position at the last load/seek/transition, in seconds.
    base_seconds: f64,
    /// Device frames handed to the ring since the stream opened.
    pushed: u64,
    /// Frames of *track* time handed to the ring since the stream opened.
    /// The same number as `pushed` whenever the tempo is 1.0.
    source_pushed: f64,
    /// `source_pushed` value at which the shown track's audio starts.
    shown_track_start_source: f64,
    /// Gapless and crossfade: the `pushed` boundary where the next track
    /// becomes the shown one, the `source_pushed` reading there, and the
    /// snapshot to publish when the listener reaches it.
    boundary_pushed: Option<u64>,
    boundary_source: f64,
    pending_shown: Option<TrackSnapshot>,
    /// The track still being heard, once decoding has moved on from it and
    /// until the listener reaches the boundary. A seek in that time is in
    /// this track: it is the one the seek bar on screen belongs to.
    outgoing: Option<Outgoing>,
}

/// A track that has been decoded to its end but not heard to it.
struct Outgoing {
    decoder: Decoder,
    path: PathBuf,
    spec: SourceSpec,
    facts: PlaybackFacts,
}

/// A stream a worker is opening.
struct Opening {
    ticket: u64,
    path: PathBuf,
    start_at: f64,
    cancel: Arc<AtomicBool>,
}

/// Why a decoder is with a worker.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Errand {
    /// The listener asked for another position. What is buffered is from the
    /// old one and is dropped when the decoder comes back.
    Seek,
    /// A read came up empty and the decoder lost its place. It is being put
    /// back where it was, and what is buffered plays on meanwhile.
    Return,
}

struct Away {
    ticket: u64,
    errand: Errand,
    /// Another seek arrived while this one was running.
    then: Option<f64>,
    /// Where to go back to if the format cannot be sought in after all.
    back: Option<f64>,
    cancel: Arc<AtomicBool>,
}

struct FailedStream {
    path: PathBuf,
    position: f64,
    next: Option<PathBuf>,
}

/// The incoming half of a crossfade: a second decode path, producing the
/// same device format as the outgoing one.
///
/// A whole path and not just a decoder, because the incoming track may be at
/// a different sample rate and channel count and both have to be brought to
/// the device's format *before* they can be added together. Its own
/// resampler and its own scratch, therefore — the current track's are busy
/// with the current track.
struct Crossfade {
    decoder: Decoder,
    spec: SourceSpec,
    path: PathBuf,
    /// The incoming track's own ReplayGain stage, applied in `fill` before
    /// the mix — the outgoing track's gain must not be applied to it, nor
    /// its gain to the outgoing side. Becomes the main stage in
    /// `finish_crossfade`, ramp state included.
    replay_gain: ReplayGain,
    /// The incoming track's own, kept for the same reason the worker keeps
    /// its own: a settings change mid-fade re-derives from these rather than
    /// re-reading the file.
    facts: PlaybackFacts,
    resampler: WindowedSincResampler,
    fade: Fade,
    /// Device-format floats decoded but not yet mixed.
    ready: Vec<f32>,
    scratch_f32: Vec<f32>,
    mapped: Vec<f32>,
    chain: Vec<f32>,
    /// The incoming track ran out before the fade did — a next track shorter
    /// than the crossfade. The rest of the curve is fed silence.
    eof: bool,
    /// The incoming track is a stream and a read of it came up empty. Silence
    /// until the fade is over, and then its decoder is put back in place.
    lost: bool,
}

impl Worker {
    fn new(setup: WorkerSetup) -> Self {
        let WorkerSetup { shared, config, file_sink, streams, levels, tx } = setup;
        // Only read, not lowered to match a digital level as it is when the
        // mode is switched on: it stands where this mode last left it.
        let level = if config.bit_perfect { levels(config.device_id.as_deref()) } else { None };
        let mut worker = Self {
            shared,
            config,
            file_sink,
            streams,
            levels,
            tx,
            ticket: 0,
            opening: None,
            opening_next: None,
            next_wanted: None,
            away: None,
            starved: false,
            holding: false,
            failed: None,
            stream_published: Instant::now(),
            sink: None,
            producer: None,
            decoder: None,
            next_decoder: None,
            next_path: None,
            current_path: PathBuf::new(),
            resampler: None,
            device_format: None,
            opened_for: None,
            exclusive_refused: false,
            streams_opened: 0,
            source_spec: None,
            dsp: DspChain::new(),
            wanted_dsp: DspConfig::default(),
            replay_gain: ReplayGain::new(),
            facts: PlaybackFacts::default(),
            next_facts: PlaybackFacts::default(),
            crossfade: None,
            carry: Vec::new(),
            mapped: Vec::new(),
            chain: Vec::new(),
            scratch_f32: Vec::new(),
            pending: Vec::new(),
            pending_at: 0,
            encoded: Vec::new(),
            dither: Dither::default(),
            pending_source_frames: 0.0,
            meter: Meter::new(),
            scope: Scope::default(),
            volume: 0.75,
            level,
            level_polled: Instant::now(),
            state: PlayState::Stopped,
            eof: false,
            decoder_eof: false,
            base_seconds: 0.0,
            pushed: 0,
            source_pushed: 0.0,
            shown_track_start_source: 0.0,
            boundary_pushed: None,
            boundary_source: 0.0,
            pending_shown: None,
            outgoing: None,
        };
        worker.apply_dsp();
        worker.publish_volume();
        worker
    }

    fn is_active(&self) -> bool {
        matches!(self.state, PlayState::Playing | PlayState::Buffering)
    }

    fn handle(&mut self, command: EngineCommand) {
        match command {
            EngineCommand::Load { path, play } => {
                if let Err(e) = self.load(&path, play) {
                    tracing::error!(path = %path.display(), error = %e, "load failed");
                    self.unload();
                    self.set_state(PlayState::Stopped);
                }
            }
            EngineCommand::Play => self.resume(),
            EngineCommand::Pause => self.pause(),
            EngineCommand::TogglePlay => match self.state {
                PlayState::Playing | PlayState::Buffering => self.pause(),
                _ => self.resume(),
            },
            EngineCommand::Stop => {
                self.unload();
                self.state = PlayState::Stopped;
                let stopped = PlayState::Stopped.as_u8() | BY_REQUEST;
                self.shared.state.store(stopped, Ordering::Relaxed);
            }
            EngineCommand::Seek(seconds) => self.seek(seconds),
            EngineCommand::SetOutput(config) => self.set_output(config),
            EngineCommand::SetDsp(config) => self.set_dsp(config),
            EngineCommand::SetNext(path) => self.set_next(path),
            EngineCommand::Opened { ticket, result } => self.opened(ticket, result),
            EngineCommand::Sought { ticket, decoder, result } => {
                self.sought(ticket, *decoder, result);
            }
            EngineCommand::SetVolume(v) => {
                let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { return };
                match self.level.as_mut() {
                    Some(level) => level.set_level(v),
                    None => self.volume = v,
                }
                self.store_volume(v);
                self.publish_bit_perfect();
            }
            EngineCommand::Shutdown => {}
        }
    }

    fn load(&mut self, path: &std::path::Path, play: bool) -> Result<(), String> {
        // Trying a failed stream again carries on where it failed. The rest of
        // a twenty-minute track should not cost its first nineteen.
        let resume_at =
            self.failed.as_ref().filter(|failed| failed.path == path).map_or(0.0, |f| f.position);
        self.unload();

        if is_stream_path(path) {
            self.open_stream(path, play, resume_at);
            return Ok(());
        }
        let decoder = Decoder::open(path).map_err(|e| e.to_string())?;
        // What this file declares, read here on the engine thread: the file
        // actually playing is the authority, indexed or not, so the library's
        // copy is never consulted for playback.
        let facts = library_tags::playback_facts(path);
        self.install(path, Opened { decoder, facts, position: 0.0 }, play)
    }

    /// Make an opened decoder the current track. Nothing is loaded when this
    /// runs, though a next track may already be named.
    fn install(
        &mut self,
        path: &std::path::Path,
        opened: Opened,
        play: bool,
    ) -> Result<(), String> {
        let Opened { decoder, facts, position } = opened;
        let spec = decoder.spec().clone();
        if spec.sample_rate == 0 || spec.channels == 0 {
            return Err(format!("unusable stream: {spec:?}"));
        }

        self.source_spec = Some(spec.clone());
        let negotiated = self.reopen_stream()?;

        tracing::info!(
            file = %path.display(),
            codec = %spec.codec,
            source_rate = spec.sample_rate,
            source_channels = spec.channels,
            device_rate = negotiated.sample_rate,
            device_channels = negotiated.channels,
            device_bits = negotiated.format.bits(),
            exclusive = self.sink.as_ref().is_some_and(|s| s.is_exclusive()),
            "opened output"
        );

        self.current_path = path.to_path_buf();
        self.decoder = Some(decoder);
        self.eof = false;
        self.base_seconds = position;
        self.pushed = 0;
        self.source_pushed = 0.0;
        self.shown_track_start_source = 0.0;
        self.boundary_pushed = None;
        self.boundary_source = 0.0;
        self.pending_shown = None;
        self.crossfade = None;
        self.carry.clear();
        self.decoder_eof = false;
        self.dsp.reset();
        self.pending.clear();
        self.pending_at = 0;

        self.facts = facts;
        self.refresh_replay_gain(true);

        let track = track_snapshot(path, &spec, &self.facts, self.labels());
        self.shared.duration_ms.store((track.duration * 1000.0) as u64, Ordering::Relaxed);
        self.shared.position_ms.store((position * 1000.0) as u64, Ordering::Relaxed);
        *self.shared.track.lock() = Some(track);

        self.publish_bit_perfect();
        self.set_state(PlayState::Buffering);
        self.prime_ring();
        self.publish_stream();

        if play {
            self.resume();
        } else {
            self.set_state(PlayState::Paused);
        }

        Ok(())
    }

    /// Fill the ring before the device starts, so the first callback finds
    /// audio rather than the silence `read_full` would pad with. A stream is
    /// held instead, until enough of it has arrived.
    fn prime_ring(&mut self) {
        self.starved = false;
        self.holding = self.feed().is_some();
        if !self.holding {
            self.fill_ring();
        }
    }

    fn feed(&self) -> Option<&Arc<crate::stream::progressive::Feed>> {
        self.decoder.as_ref()?.feed()
    }

    fn labels(&self) -> Option<&TrackLabels> {
        self.decoder.as_ref()?.labels()
    }

    /// Have a worker open the stream `path`, and show it as loading.
    fn open_stream(&mut self, path: &std::path::Path, play: bool, start_at: f64) {
        self.opening = self.start_opening(path, start_at);
        let labels = path
            .to_str()
            .zip(self.streams.as_ref())
            .and_then(|(key, streams)| streams.known_labels(key))
            .unwrap_or_default();
        *self.shared.track.lock() = Some(TrackSnapshot {
            path: path.display().to_string(),
            title: labels.title,
            artist: labels.artist,
            album: labels.album,
            duration: 0.0,
            sample_rate: 0,
            bit_depth: 0,
            codec: String::new(),
            bitrate_kbps: 0,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
        });
        self.shared.position_ms.store((start_at * 1000.0) as u64, Ordering::Relaxed);
        *self.shared.stream.lock() = Some(StreamStatus::default());
        if self.opening.is_none() {
            self.fail(path.to_path_buf(), start_at, "Streaming is not available".into());
            return;
        }
        self.set_state(if play { PlayState::Buffering } else { PlayState::Paused });
    }

    /// Start a worker on `path`. Its answer comes back as
    /// [`EngineCommand::Opened`] with this ticket.
    fn start_opening(&mut self, path: &std::path::Path, start_at: f64) -> Option<Opening> {
        let streams = Arc::clone(self.streams.as_ref()?);
        let key = path.to_str()?.to_string();
        self.ticket += 1;
        let (ticket, tx) = (self.ticket, self.tx.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("auvyrix-stream-open".into())
            .spawn(move || {
                let result = streams.open(&key, start_at, &flag).map(Box::new);
                let _ = tx.send(EngineCommand::Opened { ticket, result });
            })
            .map_err(|e| tracing::error!(error = %e, "could not start a stream worker"))
            .ok()?;
        Some(Opening { ticket, path: path.to_path_buf(), start_at, cancel })
    }

    /// A worker's answer to [`start_opening`](Self::start_opening).
    fn opened(&mut self, ticket: u64, result: Result<Box<Opened>, String>) {
        let usable = result.and_then(|opened| {
            let spec = opened.decoder.spec();
            if spec.sample_rate == 0 || spec.channels == 0 {
                return Err("This track cannot be played".to_string());
            }
            Ok(opened)
        });
        if let Some(opening) = self.opening.take_if(|opening| opening.ticket == ticket) {
            let play = self.state == PlayState::Buffering;
            let installed = usable.and_then(|opened| self.install(&opening.path, *opened, play));
            if let Err(reason) = installed {
                self.fail(opening.path, opening.start_at, reason);
            }
        } else if let Some(opening) = self.opening_next.take_if(|next| next.ticket == ticket) {
            match usable {
                Ok(opened) => {
                    self.next_facts = opened.facts;
                    self.next_decoder = Some(opened.decoder);
                    self.next_path = Some(opening.path);
                }
                // Said again when the queue gets there and loads it.
                Err(e) => tracing::warn!(error = %e, "could not pre-open the next stream"),
            }
        }
    }

    /// Stop on a stream that cannot go on, and say why.
    ///
    /// Not [`unload`](Self::unload) and a plain stop, which is what a track's
    /// end looks like: the queue would move on, fail the next track the same
    /// way, and walk itself to the end. The track stays on screen for the
    /// reason to be about, and the next one stays named.
    fn fail(&mut self, path: PathBuf, position: f64, reason: String) {
        tracing::warn!(path = %path.display(), position, reason, "stream failed");
        let track = self.shared.track.lock().clone();
        let next = self
            .next_path
            .take()
            .or_else(|| self.opening_next.as_ref().map(|next| next.path.clone()))
            .or_else(|| self.next_wanted.take());
        self.unload();
        let duration = track.as_ref().map_or(0.0, |track| track.duration);
        self.shared.duration_ms.store((duration * 1000.0) as u64, Ordering::Relaxed);
        self.shared.position_ms.store((position * 1000.0) as u64, Ordering::Relaxed);
        *self.shared.track.lock() = track;
        *self.shared.stream.lock() =
            Some(StreamStatus { failure: Some(reason), ..StreamStatus::default() });
        self.failed = Some(FailedStream { path, position, next });
        self.set_state(PlayState::Stopped);
    }

    /// [`fail`](Self::fail) for the track that is loaded.
    fn fail_current(&mut self, reason: String) {
        let position = self.heard_position_seconds();
        self.fail(self.current_path.clone(), position, reason);
    }

    /// Give the decoder to a worker to put at `seconds`. Its bytes may not be
    /// here, and this thread does not wait for them.
    fn send_away(&mut self, seconds: f64, errand: Errand) {
        let Some(mut decoder) = self.decoder.take() else { return };
        self.ticket += 1;
        let (ticket, tx) = (self.ticket, self.tx.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let spawned =
            std::thread::Builder::new().name("auvyrix-stream-seek".into()).spawn(move || {
                let feed = decoder.feed().map(Arc::clone);
                if let Some(feed) = &feed {
                    feed.begin_wait(&flag);
                }
                let result = decoder.seek(seconds).map_err(|e| {
                    feed.as_ref().and_then(|feed| feed.failure()).unwrap_or(e.to_string())
                });
                if let Some(feed) = &feed {
                    feed.end_wait();
                }
                let _ =
                    tx.send(EngineCommand::Sought { ticket, decoder: Box::new(decoder), result });
            });
        if let Err(e) = spawned {
            self.fail_current(e.to_string());
            return;
        }
        self.away = Some(Away { ticket, errand, then: None, back: None, cancel });
    }

    /// The decoder is back from [`send_away`](Self::send_away).
    fn sought(&mut self, ticket: u64, decoder: Decoder, result: Result<f64, String>) {
        let Some(away) = self.away.take_if(|away| away.ticket == ticket) else { return };
        self.decoder = Some(decoder);
        if let Some(seconds) = away.then {
            self.seek(seconds);
            return;
        }
        let connected = self.feed().is_none_or(|feed| feed.failure().is_none());
        match (result, away.errand, away.back) {
            (Ok(reached), Errand::Seek, _) => self.land(reached),
            (Ok(_), Errand::Return, _) => {}
            (Err(reason), _, Some(back)) if connected => {
                tracing::warn!(reason, back, "seek failed; going back");
                self.send_away(back, Errand::Seek);
            }
            (Err(reason), _, _) => self.fail_current(reason),
        }
    }

    /// Close the stream and release the device. Must run on this thread.
    fn unload(&mut self) {
        // Workers first. They hold no device, but they do hold the network.
        for opening in [self.opening.take(), self.opening_next.take()].into_iter().flatten() {
            opening.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(away) = self.away.take() {
            away.cancel.store(true, Ordering::Relaxed);
        }
        self.next_wanted = None;
        self.starved = false;
        self.holding = false;
        self.failed = None;
        *self.shared.stream.lock() = None;

        if let Some(sink) = self.sink.as_mut() {
            sink.stop();
        }
        self.sink = None;
        self.producer = None;
        self.decoder = None;
        self.outgoing = None;
        self.next_decoder = None;
        self.next_path = None;
        self.current_path.clear();
        self.resampler = None;
        self.device_format = None;
        self.opened_for = None;
        self.exclusive_refused = false;
        self.source_spec = None;
        self.pending.clear();
        self.pending_at = 0;
        self.eof = false;
        self.base_seconds = 0.0;
        self.pushed = 0;
        self.source_pushed = 0.0;
        self.shown_track_start_source = 0.0;
        self.boundary_pushed = None;
        self.boundary_source = 0.0;
        self.pending_shown = None;
        self.crossfade = None;
        self.carry.clear();
        self.decoder_eof = false;
        self.dsp.reset();
        self.replay_gain.reset();
        self.facts = PlaybackFacts::default();
        self.next_facts = PlaybackFacts::default();
        self.shared.replay_gain_milli_db.store(i32::MIN, Ordering::Relaxed);
        self.meter.reset(0, 0);
        self.scope.reset(0, 0);
        self.shared.take_peak();

        *self.shared.track.lock() = None;
        self.shared.position_ms.store(0, Ordering::Relaxed);
        self.shared.duration_ms.store(0, Ordering::Relaxed);
        self.shared.device_rate.store(0, Ordering::Relaxed);
        self.shared.device_bits.store(0, Ordering::Relaxed);
        self.shared.exclusive.store(false, Ordering::Relaxed);
        *self.shared.device_name.lock() = None;
        self.publish_bit_perfect();
    }

    fn resume(&mut self) {
        if let Some((path, next)) = self.failed.as_ref().map(|f| (f.path.clone(), f.next.clone())) {
            // Only a stream ends up here, and opening one cannot fail yet.
            let _ = self.load(&path, true);
            self.set_next(next);
            return;
        }
        let seeking = self.away.as_ref().is_some_and(|away| away.errand == Errand::Seek);
        if self.opening.is_some() || seeking || self.holding {
            // `pump` starts the device when there is something to play.
            self.set_state(PlayState::Buffering);
            return;
        }
        // Away being put back in place counts as loaded: the ring still has
        // the audio that comes before it.
        if self.decoder.is_none() && self.away.is_none() {
            return;
        }
        match self.sink.as_mut().map(|s| s.play()) {
            Some(Ok(())) => self.set_state(PlayState::Playing),
            Some(Err(e)) => {
                tracing::error!(error = %e, "could not start the output stream");
                self.set_state(PlayState::Paused);
            }
            None => {}
        }
    }

    fn pause(&mut self) {
        if let Some(sink) = self.sink.as_mut() {
            if let Err(e) = sink.pause() {
                tracing::error!(error = %e, "could not pause the output stream");
            }
        }
        // What is still waiting belongs to audio not heard yet and stays for
        // the resume; what was heard is over.
        self.shared.take_peak();
        if self.decoder.is_some() || self.opening.is_some() || self.away.is_some() {
            self.set_state(PlayState::Paused);
        }
    }

    fn seek(&mut self, seconds: f64) {
        if let Some(mut outgoing) = self.outgoing.take() {
            let feed = outgoing.decoder.feed().filter(|feed| !feed.is_complete());
            let arriving = feed.is_some();
            if feed.is_some_and(|feed| !feed.can_seek()) {
                tracing::debug!("this stream cannot be sought in until all of it is here");
                self.outgoing = Some(outgoing);
                return;
            }
            // Sought before anything is given up: if it fails, the next track
            // is still there to be played.
            if !arriving {
                match outgoing.decoder.seek(seconds) {
                    Ok(reached) => {
                        self.step_back_to(outgoing);
                        self.land(reached);
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "seek failed");
                        self.outgoing = Some(outgoing);
                    }
                }
                return;
            }
            // Still arriving: a worker seeks it, below, like any other stream.
            self.step_back_to(outgoing);
        }

        if let Some(away) = self.away.as_mut() {
            // One worker has the decoder. It is told to give up, and this is
            // where the decoder goes when it is back.
            away.then = Some(seconds);
            away.cancel.store(true, Ordering::Relaxed);
            self.shared.position_ms.store((seconds.max(0.0) * 1000.0) as u64, Ordering::Relaxed);
            return;
        }
        let Some(decoder) = self.decoder.as_mut() else { return };

        if let Some(feed) = decoder.feed().filter(|feed| !feed.is_complete()) {
            if !feed.can_seek() {
                tracing::debug!("this stream cannot be sought in until all of it is here");
                return;
            }
            feed.retry();
            // The very end is past the last frame of some files.
            let last = (decoder.spec().duration - 0.1).max(0.0);
            let seconds = if last > 0.0 { seconds.min(last) } else { seconds };
            if let Some(sink) = self.sink.as_mut() {
                let _ = sink.pause();
            }
            if self.state == PlayState::Playing {
                self.set_state(PlayState::Buffering);
            }
            let back = self.heard_position_seconds();
            self.shared.position_ms.store((seconds.max(0.0) * 1000.0) as u64, Ordering::Relaxed);
            self.send_away(seconds, Errand::Seek);
            if let Some(away) = self.away.as_mut() {
                away.back = Some(back);
            }
            return;
        }

        match decoder.seek(seconds) {
            Ok(reached) => self.land(reached),
            Err(e) => tracing::warn!(error = %e, "seek failed"),
        }
    }

    /// Hold on to the current track, whose decoder is about to be replaced by
    /// the next one's, until the listener has heard the end of it.
    fn keep_outgoing(&mut self) {
        if self.outgoing.is_some() {
            // Two boundaries inside one ring: the older track is the one
            // being heard.
            return;
        }
        let (Some(decoder), Some(spec)) = (self.decoder.take(), self.source_spec.clone()) else {
            return;
        };
        let path = self.current_path.clone();
        self.outgoing = Some(Outgoing { decoder, path, spec, facts: self.facts });
    }

    /// Make the track still being heard the current one again, and name the
    /// one decoding had moved on to as what follows it. What is buffered is
    /// the caller's to drop.
    fn step_back_to(&mut self, outgoing: Outgoing) {
        let incoming = std::mem::replace(&mut self.current_path, outgoing.path);
        self.decoder = Some(outgoing.decoder);
        self.source_spec = Some(outgoing.spec);
        self.facts = outgoing.facts;
        if let Some(away) = self.away.take() {
            away.cancel.store(true, Ordering::Relaxed);
        }
        self.starved = false;
        self.holding = false;
        self.boundary_pushed = None;
        self.pending_shown = None;
        self.crossfade = None;
        self.carry.clear();
        // A hint that came in the meantime was given for the track on screen,
        // so it already says what follows this one.
        let named =
            self.next_path.is_some() || self.next_wanted.is_some() || self.opening_next.is_some();
        if !named {
            self.set_next(Some(incoming));
        }
    }

    /// Carry on from `reached`, where the decoder has just been put.
    fn land(&mut self, reached: f64) {
        // Everything buffered is from before the jump, and the ring has no
        // producer-side flush: the consumer half lives in the output callback,
        // and rewinding the tail underneath a running callback is a data race.
        //
        // So the stream is torn down and reopened with a fresh, empty ring.
        // That costs a device reopen — a few tens of milliseconds in shared
        // mode — which is the right trade for a seek: the alternative is
        // hearing up to RING_SECONDS of the old position after the jump, and a
        // position readout frozen for just as long while it drains.
        self.pending.clear();
        self.pending_at = 0;

        let was_playing = matches!(self.state, PlayState::Playing | PlayState::Buffering);

        if let Err(e) = self.reopen_stream() {
            tracing::error!(error = %e, "could not reopen the device after a seek");
            self.unload();
            self.set_state(PlayState::Stopped);
            return;
        }

        self.eof = false;
        self.base_seconds = reached;
        self.pushed = 0;
        self.source_pushed = 0.0;
        self.shown_track_start_source = 0.0;
        self.boundary_pushed = None;
        self.boundary_source = 0.0;
        if self.pending_shown.take().is_some() {
            // The decoder had already moved on, and the listener has now
            // been taken to the next track without hearing the boundary.
            self.shared.advances.fetch_add(1, Ordering::Release);
        }
        self.crossfade = None;
        self.carry.clear();
        self.decoder_eof = false;
        self.dsp.reset();
        // Same track, new stream: the gain does not change, but the stage was
        // re-prepared for the reopened rate, so arrive at once rather than
        // walking from wherever it was.
        self.refresh_replay_gain(true);
        if let Some(spec) = self.source_spec.clone() {
            let track = track_snapshot(&self.current_path, &spec, &self.facts, self.labels());
            *self.shared.track.lock() = Some(track);
        }
        self.shared.position_ms.store((reached * 1000.0) as u64, Ordering::Relaxed);

        self.set_state(PlayState::Buffering);
        self.prime_ring();
        self.publish_bit_perfect();
        self.publish_stream();

        if was_playing {
            self.resume();
        } else {
            self.set_state(PlayState::Paused);
        }
    }

    /// One engine tick: top up the ring and republish the position.
    fn pump(&mut self) {
        // A render thread that died (device invalidated, file write failed)
        // must surface as a stop, not as silence with a Playing state.
        if self.sink.as_ref().is_some_and(|s| s.poll_fatal()) {
            tracing::error!("output path failed fatally; stopping playback");
            self.unload();
            self.set_state(PlayState::Stopped);
            return;
        }

        self.poll_level();
        self.renew_waveform();
        if self.stream_published.elapsed() >= STREAM_STATUS_INTERVAL {
            self.publish_stream();
        }
        self.open_next_stream();
        if !self.is_active() || !self.stream_flows() {
            return;
        }
        self.fill_ring();
        self.publish_shown_track();
        self.publish_position();
        // A filter switched off is in the path until it has ramped to flat,
        // which is after the command that switched it off. Not while the
        // listener is still in the track before the one being decoded.
        if self.boundary_pushed.is_none() {
            self.publish_bit_perfect();
        }
        if let Some(peak) = self.meter.heard(self.heard_total_frames(), Instant::now()) {
            self.shared.raise_peak(peak);
        }
        if self.scope.is_running() {
            let waveform = self.scope.heard(self.meter.play_point());
            self.shared.waveform.lock().current = Some(waveform);
        }

        // A next-track hint that arrives after the decoder already hit EOF
        // (a late command, or a fast consumer) can still join gaplessly:
        // the tail is in the ring, the stream is open, and swapping the
        // decoder now appends the new track contiguously behind it. Only
        // a clock change forces the reopen below.
        if self.eof && self.next_decoder.is_some() && self.try_swap_to_next_same_stream() {
            self.fill_ring();
            self.publish_shown_track();
            self.publish_position();
            return;
        }

        if !self.eof && self.starved && self.ring_backlog_frames() == 0 {
            self.stall();
            return;
        }

        if self.eof && self.ring_backlog_frames() == 0 {
            // The next track is a stream that is not open yet. It is loaded
            // like any other, and what its worker has fetched is still there.
            let late = self.opening_next.as_ref().map(|next| next.path.clone());
            if let Some(path) = late.or_else(|| self.next_wanted.take()) {
                self.shared.advances.fetch_add(1, Ordering::Release);
                self.unload();
                self.open_stream(&path, true, 0.0);
                return;
            }
            if self.next_decoder.is_some() {
                // The next track needs the device at a different clock:
                // its decoder was pre-opened, so the switch is a reopen,
                // not a load. That gap is inherent to a format change —
                // WASAPI cannot change an exclusive stream's rate under a
                // playing buffer — and pre-opening keeps it to the reopen.
                if self.switch_to_next() {
                    return;
                }
                tracing::error!("format switch to the next track failed; stopping");
            } else {
                tracing::debug!("track finished");
            }
            self.unload();
            self.set_state(PlayState::Stopped);
        } else if self.state == PlayState::Buffering && self.ring_backlog_frames() > 0 {
            self.set_state(PlayState::Playing);
        }
    }

    /// Whether playback may go on this tick, as far as streaming is concerned.
    /// Always, for a file.
    ///
    /// Everything in here looks and nothing waits: this is the thread that
    /// answers Pause and Stop.
    fn stream_flows(&mut self) -> bool {
        if self.opening.is_some() {
            return false;
        }
        if let Some(away) = &self.away {
            // Put back in place, the decoder has missed nothing and the ring
            // plays on. When that runs dry too, it is a stall like any other.
            return away.errand == Errand::Return && !self.holding;
        }
        if !self.holding {
            return true;
        }
        let Some(decoder) = self.decoder.as_ref() else { return false };
        let Some(feed) = decoder.feed() else {
            self.holding = false;
            return true;
        };
        let incoming = self.crossfade.as_ref().and_then(|fade| fade.decoder.feed());
        if feed.comfortable() && incoming.is_none_or(|feed| feed.comfortable()) {
            self.holding = false;
            self.fill_ring();
            if self.starved && self.ring_backlog_frames() == 0 {
                // The guess was wrong and the decoder is on its way back.
                self.holding = true;
                return false;
            }
            self.resume();
            return true;
        }
        if let Some(reason) = feed.failure().or_else(|| incoming.and_then(|f| f.failure())) {
            self.fail_current(reason);
        }
        false
    }

    /// The listener has heard everything that has arrived.
    fn stall(&mut self) {
        tracing::debug!("stream ran dry; buffering");
        // A transfer that gave up while there was still something to play gets
        // a fresh start now that it matters.
        for feed in [
            self.decoder.as_ref().and_then(|decoder| decoder.feed()),
            self.crossfade.as_ref().and_then(|fade| fade.decoder.feed()),
        ]
        .into_iter()
        .flatten()
        {
            feed.retry();
        }
        if let Some(sink) = self.sink.as_mut() {
            let _ = sink.pause();
        }
        self.holding = true;
        self.set_state(PlayState::Buffering);
        self.publish_stream();
    }

    /// Open the next stream once the current track no longer needs the line.
    /// While paused too: the wait is then over before anyone notices it.
    fn open_next_stream(&mut self) {
        if self.next_wanted.is_none() || self.opening_next.is_some() || self.decoder.is_none() {
            return;
        }
        if self.feed().is_some_and(|feed| !feed.is_settled()) {
            return;
        }
        if let Some(path) = self.next_wanted.take() {
            self.opening_next = self.start_opening(&path, 0.0);
        }
    }

    fn publish_stream(&mut self) {
        self.stream_published = Instant::now();
        // While a worker has the decoder the last answer stands, and so does
        // the reason a stream failed.
        if self.decoder.is_none() {
            return;
        }
        let status = self.feed().map(|feed| StreamStatus {
            buffered: feed.buffered(),
            can_seek: feed.can_seek(),
            failure: None,
        });
        *self.shared.stream.lock() = status;
    }

    /// Start or stop keeping waveform history, by whether anyone still asks.
    ///
    /// A pause does not count against the lease. The picture stops asking when
    /// the sound stops, but the ring still holds audio that was recorded on its
    /// way in, and forgetting it would leave the picture flat for half a second
    /// after every resume.
    fn renew_waveform(&mut self) {
        let active = self.is_active();
        let mut slot = self.shared.waveform.lock();
        if !active {
            slot.current = None;
            if self.scope.is_running() {
                slot.asked = Some(Instant::now());
            }
            return;
        }
        let wanted = slot.asked.is_some_and(|asked| asked.elapsed() < WAVEFORM_LEASE);
        if !wanted {
            slot.current = None;
        }
        drop(slot);
        self.scope.set_running(wanted);
    }

    /// Decode, convert and write until the ring is full or the source ends.
    fn fill_ring(&mut self) {
        self.starved = false;
        loop {
            // Drain whatever is already staged before decoding more.
            if self.pending_at < self.pending.len() {
                let Some(producer) = self.producer.as_mut() else { return };
                // Whole frames only. The ring's size is a power of two, which
                // packed 24-bit frames do not divide: filled to the brim it
                // would end inside one, and an underrun there would leave every
                // sample after it out of step, which is loud noise.
                let frame_bytes = self.device_format.map_or(1, |f| f.frame_bytes().max(1));
                let room = producer.free() / frame_bytes * frame_bytes;
                let end = self.pending.len().min(self.pending_at + room);
                let written = producer.write(&self.pending[self.pending_at..end]);
                self.pending_at += written;

                if self.device_format.is_some() {
                    self.pushed += (written / frame_bytes) as u64;
                    // The track's own time moves with it, in proportion to
                    // how much of the staged block went in: `pending` is
                    // written over several calls when the ring is nearly
                    // full, and the position must not jump to the end of a
                    // block the listener is halfway through.
                    if !self.pending.is_empty() {
                        let share = written as f64 / self.pending.len() as f64;
                        self.source_pushed += self.pending_source_frames * share;
                    }
                }

                // Short write means the ring is full; stop until the device
                // drains some. A busy loop here would spin a whole core.
                if self.pending_at < self.pending.len() {
                    return;
                }
            }

            if self.eof {
                return;
            }

            self.pending.clear();
            self.pending_at = 0;
            self.pending_source_frames = 0.0;

            if !self.decode_into_pending() {
                return;
            }
        }
    }

    /// Whether everything the next block is made from has arrived.
    fn is_fed(&self) -> bool {
        let incoming = self
            .crossfade
            .as_ref()
            .is_none_or(|fade| fade.eof || fade.lost || fade.decoder.is_ready());
        incoming && (self.decoder_eof || self.decoder.as_ref().is_some_and(Decoder::is_ready))
    }

    /// Decode one block into `pending` (device-format bytes). Returns false
    /// at end of stream or on a fatal error, and with `starved` set when a
    /// stream has not arrived that far.
    ///
    /// The end of a track is a sequence rather than an event. In order: what
    /// the tempo stage is still holding, then the rest of a crossfade that
    /// outlived its outgoing track, then the pre-opened next decoder swapped
    /// in on the same stream — that last one is the gapless transition, where
    /// the old track's tail and the new track's head are contiguous in the
    /// ring and the device never starves. Only when none of those apply is
    /// the stream over.
    fn decode_into_pending(&mut self) -> bool {
        // Whatever the incoming side of a finished crossfade had already
        // decoded goes out first, or the transition would skip it.
        if !self.carry.is_empty() {
            let Some(fmt) = self.device_format else { return false };
            let mut carried = std::mem::take(&mut self.carry);
            self.encode_device_floats(&mut carried, fmt);
            carried.clear();
            self.carry = carried;
            return true;
        }

        loop {
            let (Some(fmt), Some(spec)) = (self.device_format, self.source_spec.clone()) else {
                return false;
            };

            self.maybe_begin_crossfade(fmt, &spec);

            if !self.is_fed() {
                self.starved = true;
                return false;
            }

            if self.decoder_eof {
                // The resampler's delayed tail first: those frames still have
                // to pass through the tempo stage, whose own tail is what
                // `flush_dsp_tail` pushes out after them.
                if self.flush_resampler_tail(fmt) {
                    return true;
                }
                if self.flush_dsp_tail(fmt) {
                    return true;
                }
                if self.fade_against_silence(fmt) {
                    return true;
                }
                if self.finish_crossfade() {
                    continue;
                }
                if self.try_swap_to_next_same_stream() {
                    continue;
                }
                self.eof = true;
                return false;
            }

            let gain = self.gain();
            let Some(decoder) = self.decoder.as_mut() else { return false };

            let block = match decoder.next_block() {
                Ok(Some(block)) => block,
                Ok(None) => {
                    self.decoder_eof = true;
                    continue;
                }
                Err(DecodeError::Starved) => {
                    self.starved = true;
                    self.put_back();
                    return false;
                }
                Err(e) => {
                    tracing::error!(error = %e, "decode failed, stopping the track");
                    self.decoder_eof = true;
                    self.eof = true;
                    return false;
                }
            };

            // The integer pass-through: native integer samples, unity gain,
            // no channel remap, native rate, integer device format, every
            // DSP stage neutral, and no transition in flight. Every clause
            // matters — dropping any one of them means a float (or
            // resampling, or a filter, or a second track) touched the
            // samples, and `publish_bit_perfect` accounts for each the same
            // way. The empty-buffer clause is the odd one out: it is not
            // about the audio but about the encoders, which clear what they
            // are given, so a block that follows a flushed tail has to take
            // the appending path instead.
            let integer_passthrough = block.is_integer()
                && spec.integer_native
                && fmt.format.is_integer()
                && fmt.sample_rate == spec.sample_rate
                && fmt.channels == spec.channels
                && gain == 1.0
                && self.dsp.is_bypass()
                && self.replay_gain.is_bypass()
                && self.crossfade.is_none()
                && self.pending.is_empty();

            let mut floats = false;
            match block {
                DecodedBlock::Integer(samples) if integer_passthrough => {
                    self.pending_source_frames +=
                        (samples.len() / usize::from(fmt.channels.max(1))) as f64;
                    // `pending` is empty here, so this block starts exactly
                    // where the ring's writing has got to.
                    self.meter.measure_i32(self.pushed, samples);
                    self.scope.record_i32(self.pushed, samples);
                    encode_i32_into(samples, fmt.format, &mut self.pending);
                }
                DecodedBlock::Integer(samples) => {
                    // Float path for an integer source (gain, remap, a float
                    // device, or anything in the chain): converted on this
                    // thread, where it is allowed to cost something. The
                    // conversion is exact for 16/24-bit sources; at 32 bits
                    // it is lossy, which is precisely why it is not the
                    // pass-through above.
                    self.scratch_f32.clear();
                    self.scratch_f32.extend(samples.iter().copied().map(i32_to_f32));
                    let Some(resampler) = self.resampler.as_mut() else { return false };
                    to_device_floats(
                        &self.scratch_f32,
                        spec.channels,
                        fmt,
                        resampler,
                        &mut self.mapped,
                        &mut self.chain,
                    );
                    floats = true;
                }
                DecodedBlock::Float(samples) => {
                    let Some(resampler) = self.resampler.as_mut() else { return false };
                    to_device_floats(
                        samples,
                        spec.channels,
                        fmt,
                        resampler,
                        &mut self.mapped,
                        &mut self.chain,
                    );
                    floats = true;
                }
            }

            if floats {
                // Out of the field and back again, so the chain and the
                // crossfade can borrow the rest of `self` while they work on
                // it. A `Vec` swap, not a copy.
                let mut produced = std::mem::take(&mut self.chain);
                // This track's gain, applied to this track alone, before the
                // other side of a crossfade is mixed in: the incoming side
                // already carries its own (see `Crossfade::fill`).
                self.replay_gain.process(&mut produced);
                self.mix_crossfade(&mut produced, fmt);
                self.encode_device_floats(&mut produced, fmt);
                produced.clear();
                self.chain = produced;
                self.finish_crossfade();
            }

            return true;
        }
    }

    /// Return a decoder that lost its place to the end of what it has given.
    fn put_back(&mut self) {
        let Some(decoder) = self.decoder.as_ref() else { return };
        let rate = f64::from(decoder.spec().sample_rate.max(1));
        self.send_away(decoder.frames_emitted() as f64 / rate, Errand::Return);
    }

    /// Run `floats` through the chain, apply the level, and append the
    /// device bytes to `pending`.
    ///
    /// Appended rather than written, because one pass of the decode loop can
    /// produce two blocks — the tempo stage's tail and then the next track's
    /// first block — and `encode_f32_into` clears what it is given.
    fn encode_device_floats(&mut self, floats: &mut Vec<f32>, fmt: StreamFormat) {
        if floats.is_empty() {
            return;
        }
        let channels = usize::from(fmt.channels.max(1));
        // Counted before the chain runs, not after: what goes in is the
        // track's own time, what comes out is the device's, and the tempo
        // stage is the difference between them.
        self.pending_source_frames += (floats.len() / channels) as f64;

        self.dsp.process(floats);

        // Ahead of the level: the picture is of the music, and one that went
        // flat when the volume was turned down would be of the knob.
        self.scope.record_f32(self.staged_frames(fmt), floats);

        // Level last, so it applies to exactly what reaches the device.
        let gain = self.gain();
        if gain != 1.0 {
            for sample in floats.iter_mut() {
                *sample *= gain;
            }
        }

        self.meter.measure_f32(self.staged_frames(fmt), floats);
        encode_f32_into(floats, fmt.format, &mut self.dither, &mut self.encoded);
        self.pending.extend_from_slice(&self.encoded);
    }

    /// Push out the fragments the tempo stage is still holding at the end of
    /// a track. Returns whether anything came out.
    ///
    /// Not counted as track time: these frames were counted when they went
    /// into the stage. Skipped entirely during a crossfade — the fade is
    /// already carrying the join, and a tail arriving beside it at full level
    /// would be heard over the top of it.
    fn flush_dsp_tail(&mut self, fmt: StreamFormat) -> bool {
        if self.crossfade.is_some() {
            return false;
        }
        let mut tail = std::mem::take(&mut self.chain);
        tail.clear();
        let produced = self.dsp.flush(&mut tail) > 0;
        if produced {
            // The tail is still this track, so it takes this track's gain —
            // applied here rather than before the chain only because the
            // flush comes out of the chain; a constant gain commutes with
            // every stage after it, the tempo tail's own walk included.
            self.replay_gain.process(&mut tail);
            self.scope.record_f32(self.staged_frames(fmt), &tail);
            let gain = self.gain();
            if gain != 1.0 {
                for sample in tail.iter_mut() {
                    *sample *= gain;
                }
            }
            self.meter.measure_f32(self.staged_frames(fmt), &tail);
            encode_f32_into(&tail, fmt.format, &mut self.dither, &mut self.encoded);
            self.pending.extend_from_slice(&self.encoded);
        }
        tail.clear();
        self.chain = tail;
        produced
    }

    /// Push out the frames the resampler is still holding at the end of a
    /// track. Returns whether anything came out.
    ///
    /// The resampler emits with its kernel half-width of latency, so at EOF
    /// the last fraction of a millisecond of the track is still in its
    /// buffer. Flushed here — through ReplayGain, the crossfade mix if one is
    /// running, and the chain — rather than dropped, which would truncate
    /// every converted track. `flush` is idempotent, so calling this on
    /// every EOF pass is safe.
    fn flush_resampler_tail(&mut self, fmt: StreamFormat) -> bool {
        let Some(resampler) = self.resampler.as_mut() else { return false };
        let mut tail = std::mem::take(&mut self.chain);
        tail.clear();
        let produced = resampler.flush(&mut tail);
        if produced {
            self.replay_gain.process(&mut tail);
            self.mix_crossfade(&mut tail, fmt);
            self.encode_device_floats(&mut tail, fmt);
        }
        tail.clear();
        self.chain = tail;
        produced
    }

    /// Start a crossfade if the current track is within one of its end and a
    /// next track is pre-opened and compatible.
    fn maybe_begin_crossfade(&mut self, fmt: StreamFormat, spec: &SourceSpec) {
        if self.crossfade.is_some() || self.decoder_eof || self.next_decoder.is_none() {
            return;
        }
        // Both sides are decoded during a fade, so it waits for the incoming
        // one to have arrived. Late, it is a shorter overlap; short of bytes,
        // it would stop both.
        let incoming = self.next_decoder.as_ref().and_then(|next| next.feed());
        if incoming.is_some_and(|feed| !feed.comfortable()) {
            return;
        }
        let frames = self.dsp.config().crossfade_frames(fmt.sample_rate);
        if frames == 0 || spec.duration <= 0.0 || spec.sample_rate == 0 {
            return;
        }

        // A crossfade needs both tracks on one stream, for the same reason
        // the gapless swap does: an exclusive stream cannot change its format
        // under a playing buffer, and these two have to be added together
        // inside one. A next track that needs another takes the format-switch
        // path instead — a gap, but the right audio.
        if !self.next_decoder.as_ref().is_some_and(|next| self.stream_suits(next.spec())) {
            return;
        }

        // The fade is a length of device time; how much of the *track* that
        // is depends on the tempo.
        let fade_seconds =
            frames as f64 / f64::from(fmt.sample_rate) * f64::from(self.dsp.time_ratio());
        let Some(decoder) = self.decoder.as_ref() else { return };
        let decoded = decoder.frames_emitted() as f64 / f64::from(spec.sample_rate);
        if spec.duration - decoded > fade_seconds {
            return;
        }

        let decoder = self.next_decoder.take().expect("checked above");
        let next_spec = decoder.spec().clone();
        let path = self.next_path.take().unwrap_or_default();
        let resampler =
            WindowedSincResampler::new(fmt.channels, next_spec.sample_rate, fmt.sample_rate);

        // The incoming track's own time starts here, at the first sample of
        // it that anybody hears. What the *screen* says changes later — see
        // `finish_crossfade`.
        self.boundary_source = self.source_pushed;

        tracing::debug!(
            ms = self.dsp.config().crossfade_ms,
            into = %path.display(),
            "crossfade started"
        );

        // The incoming track enters at its own level from its first sample:
        // it starts under the outgoing track at the bottom of an equal-power
        // curve, so there is no step for a ramp to soften, and by the time
        // the curve hands it the whole signal it has long settled.
        let cfg = self.dsp.config();
        let mut incoming_gain = ReplayGain::new();
        incoming_gain.prepare(fmt.sample_rate, fmt.channels);
        incoming_gain.set_target_db(cfg.replay_gain_db(&self.next_facts.replay));
        incoming_gain.snap_to_target();

        self.crossfade = Some(Crossfade {
            decoder,
            spec: next_spec,
            path,
            replay_gain: incoming_gain,
            facts: self.next_facts,
            resampler,
            fade: Fade::new(frames),
            ready: Vec::new(),
            scratch_f32: Vec::new(),
            mapped: Vec::new(),
            chain: Vec::new(),
            eof: false,
            lost: false,
        });
        // Two tracks added together is processing, so the claim comes off for
        // the length of the transition and goes back on by itself after it.
        self.publish_bit_perfect();
    }

    /// Mix the incoming track into `block`, following the curve.
    fn mix_crossfade(&mut self, block: &mut [f32], fmt: StreamFormat) {
        let channels = usize::from(fmt.channels.max(1));
        let Some(crossfade) = self.crossfade.as_mut() else { return };
        if block.is_empty() {
            return;
        }

        crossfade.fill(block.len(), fmt);
        let wanted = block.len();
        if crossfade.ready.len() < wanted {
            // The incoming track ended inside the fade — a next track shorter
            // than the crossfade. The rest of the curve is fed silence, so
            // the outgoing track still finishes on its own shape instead of
            // being cut.
            crossfade.ready.resize(wanted, 0.0);
        }
        crossfade.fade.mix(block, &crossfade.ready[..wanted], channels);
        crossfade.ready.drain(..wanted);
    }

    /// Carry a fade whose outgoing track has already ended through to its
    /// finish, against silence. Returns whether it produced a block.
    ///
    /// Without this the incoming track would jump from wherever the curve had
    /// got to straight up to full level, which is the click the fade exists
    /// to avoid.
    fn fade_against_silence(&mut self, fmt: StreamFormat) -> bool {
        let Some(crossfade) = self.crossfade.as_ref() else { return false };
        if crossfade.fade.is_done() {
            return false;
        }
        let channels = usize::from(fmt.channels.max(1));
        let frames = crossfade.fade.remaining().min(SILENCE_BLOCK_FRAMES) as usize;
        if frames == 0 {
            return false;
        }

        let mut block = std::mem::take(&mut self.chain);
        block.clear();
        block.resize(frames * channels, 0.0);
        self.mix_crossfade(&mut block, fmt);
        self.encode_device_floats(&mut block, fmt);
        block.clear();
        self.chain = block;
        true
    }

    /// Make the incoming track the current one, once its fade is over.
    /// Returns whether it did.
    fn finish_crossfade(&mut self) -> bool {
        if !self.crossfade.as_ref().is_some_and(|c| c.fade.is_done()) {
            return false;
        }
        let Some(crossfade) = self.crossfade.take() else { return false };

        tracing::debug!(path = %crossfade.path.display(), "crossfade finished");

        self.keep_outgoing();
        self.current_path = crossfade.path;
        self.source_spec = Some(crossfade.spec);
        self.decoder = Some(crossfade.decoder);
        self.resampler = Some(crossfade.resampler);
        // The incoming side's stage becomes the main one, ramp state and all:
        // it has been applying this track's gain since the fade began, and
        // the blocks already decoded past the fade's end carry it. The
        // `carry` below is encoded without the stage for exactly that reason.
        self.facts = crossfade.facts;
        self.replay_gain = crossfade.replay_gain;
        self.refresh_replay_gain(false);

        // The screen changes over here, at the end of the fade, and not at the
        // start of it where the incoming track's audio actually began.
        //
        // During a fade both tracks are playing but only one of them is the
        // one this engine can act on: `decoder`, `current_path` and everything
        // a seek touches are still the outgoing track's until this moment.
        // Showing the incoming title any earlier would put a seek bar on
        // screen that belongs to a track the engine would not seek — drag it
        // and the *other* track would jump. So the title and the seek bar
        // change together, when they become true together.
        //
        // The position is still right: `boundary_source` was recorded when the
        // fade began, so the incoming track's readout picks up a fade's worth
        // in, which is exactly how far into it the listener is.
        if let Some(spec) = self.source_spec.as_ref() {
            self.boundary_pushed = Some(self.pushed);
            self.pending_shown =
                Some(track_snapshot(&self.current_path, spec, &self.facts, self.labels()));
        }
        // Whatever it had decoded past the end of the fade: encoded first,
        // before anything else is pulled from the decoder it came from.
        self.carry = crossfade.ready;
        self.decoder_eof = crossfade.eof;
        self.eof = false;
        if crossfade.lost {
            self.put_back();
        }
        self.publish_bit_perfect();
        true
    }

    /// Output frames produced since the stream opened: those in the ring, and
    /// those still staged in `pending` behind them.
    fn staged_frames(&self, fmt: StreamFormat) -> u64 {
        let pending = (self.pending.len() - self.pending_at) / fmt.frame_bytes().max(1);
        self.pushed + pending as u64
    }

    /// Output frames written but not yet consumed by the device.
    fn ring_backlog_frames(&self) -> u64 {
        let (Some(producer), Some(fmt)) = (self.producer.as_ref(), self.device_format) else {
            return 0;
        };
        let frame_bytes = fmt.frame_bytes().max(1);
        ((producer.capacity() - producer.free()) / frame_bytes) as u64
    }

    /// Frames heard (consumed by the device) since the stream opened.
    fn heard_total_frames(&self) -> u64 {
        self.pushed.saturating_sub(self.ring_backlog_frames())
    }

    /// Position within the *shown* track that the listener has reached.
    ///
    /// Measured in the track's own time rather than in device frames,
    /// because the tempo stage makes the two differ: at 1.5x, three frames
    /// of the track become two frames at the device, and a readout counting
    /// what the device consumed would report a track running slow. Only the
    /// ring's backlog is converted with the *current* ratio, so changing the
    /// tempo can shift the readout by at most a ring — half a second — and
    /// never rescales the minutes already played.
    fn heard_position_seconds(&self) -> f64 {
        let Some(fmt) = self.device_format else { return self.base_seconds };
        if fmt.sample_rate == 0 {
            return self.base_seconds;
        }
        let ratio = f64::from(self.dsp.time_ratio());
        let backlog = self.ring_backlog_frames() as f64 * ratio;
        let heard = (self.source_pushed - backlog).max(0.0);
        let within = (heard - self.shown_track_start_source).max(0.0);
        self.base_seconds + within / f64::from(fmt.sample_rate)
    }

    /// Report where the listener actually is, not where decoding has reached.
    ///
    /// Up to [`RING_SECONDS`] of audio sits between the two; reporting the
    /// decode position would run the seek bar ahead of the sound.
    fn publish_position(&self) {
        if self.device_format.is_none() {
            return;
        }
        let seconds = self.heard_position_seconds();
        self.shared.position_ms.store((seconds.max(0.0) * 1000.0) as u64, Ordering::Relaxed);
    }

    /// Publish the queued next track once the listener actually reaches it.
    ///
    /// Decoding switches tracks at the old track's end-of-stream (while up
    /// to a ring of its tail is still playing); the UI must switch when the
    /// *heard* position crosses the same boundary, or the seek bar would
    /// jump to the new track while the old one is still audible.
    fn publish_shown_track(&mut self) {
        // Taken one at a time, and the boundary read first: a `take` inside a
        // tuple pattern runs before the pattern can fail, and a snapshot taken
        // out for a boundary that is not there would be dropped on the floor.
        let Some(boundary) = self.boundary_pushed else { return };
        let Some(track) = self.pending_shown.take() else { return };
        if self.heard_total_frames() >= boundary {
            self.shown_track_start_source = self.boundary_source;
            self.base_seconds = 0.0;
            self.boundary_pushed = None;
            self.outgoing = None;
            self.shared.duration_ms.store((track.duration * 1000.0) as u64, Ordering::Relaxed);
            self.shared.advances.fetch_add(1, Ordering::Release);
            *self.shared.track.lock() = Some(track);
            self.publish_bit_perfect();
        } else {
            self.pending_shown = Some(track);
        }
    }

    /// Work out again what stands between this stream and the bit-perfect
    /// claim (see [`bit_perfect_blockers`]).
    fn publish_bit_perfect(&self) {
        let blockers = match (&self.source_spec, self.device_format) {
            (Some(spec), Some(device)) => bit_perfect_blockers(&StreamFacts {
                spec,
                device,
                capable: self.sink.as_ref().is_some_and(|s| s.can_be_bit_perfect()),
                exclusive_refused: self.exclusive_refused,
                gain: self.gain(),
                dsp_bypass: self.dsp.is_bypass(),
                // Settled at unity over an untagged file is a genuine bypass.
                // Walking towards a tagged gain, or settled on one, is not.
                replay_gain_bypass: self.replay_gain.is_bypass(),
                // Two tracks added together, for the length of the transition.
                crossfading: self.crossfade.is_some(),
            }),
            _ => Blockers::NOTHING_LOADED,
        };
        self.shared.blockers.store(blockers.0, Ordering::Relaxed);
    }

    /// What the samples are multiplied by: nothing, while the device's own
    /// control has the level.
    fn gain(&self) -> f32 {
        if self.config.bit_perfect && self.level.is_some() {
            1.0
        } else {
            self.volume
        }
    }

    fn store_volume(&self, volume: f32) {
        self.shared.volume_milli.store((volume * 1000.0).round() as u32, Ordering::Relaxed);
    }

    /// Report the level in force, wherever it is applied.
    fn publish_volume(&self) {
        let device = self.level.as_ref().and_then(|level| level.level());
        self.store_volume(device.unwrap_or(self.volume));
    }

    /// Follow the volume keys, which turn the same control as the slider.
    fn poll_level(&mut self) {
        if self.level.is_none() || self.level_polled.elapsed() < LEVEL_POLL_INTERVAL {
            return;
        }
        self.level_polled = Instant::now();
        if self.level.as_ref().is_some_and(|level| level.level().is_none()) {
            tracing::info!("the output device's volume control has gone");
            self.level = None;
            self.publish_bit_perfect();
        }
        self.publish_volume();
    }

    /// Hand the level over to the device that is being played on, in
    /// bit-perfect mode.
    ///
    /// Whatever the samples were being turned down by, the device is turned
    /// down by instead. Without that, full-level samples would arrive at a
    /// device that was set for quieter ones.
    fn hand_level_to(&mut self, device_id: Option<&str>) {
        let found = (self.levels)(device_id);
        let held = self.level.as_ref().map(|level| level.id());
        if found.is_some() && held == found.as_ref().map(|level| level.id()) {
            return;
        }
        if let Some(mut old) = self.level.take() {
            if self.volume > 0.0 {
                old.shift_db(-gain_db(self.volume));
            }
        }
        if let Some(mut new) = found {
            if self.volume > 0.0 {
                new.shift_db(gain_db(self.volume));
            } else {
                new.set_level(0.0);
            }
            self.level = Some(new);
        }
        self.publish_volume();
    }

    /// Take the level back from the device, at the end of bit-perfect mode.
    ///
    /// `raise` turns the device back up by what the samples are now turned
    /// down by. It is false while full-level samples may still be on their way
    /// there, and then the samples stay at full level and the device where it
    /// is: the same loudness, and never a moment of both.
    fn take_level_back(&mut self, raise: bool) {
        let Some(mut level) = self.level.take() else { return };
        if raise && self.volume > 0.0 {
            level.shift_db(-gain_db(self.volume));
        } else {
            self.volume = 1.0;
        }
    }

    /// Put the listener's DSP settings in force, or none of them in
    /// bit-perfect mode.
    fn apply_dsp(&mut self) {
        let mut config = self.wanted_dsp;
        if self.config.bit_perfect {
            config.enabled = false;
            // Not in the chain, so its switch does not reach this one.
            config.crossfade_ms = 0;
        }
        self.dsp.set_config(config);
    }

    /// Whether `next` can follow on the stream that is open.
    fn stream_suits(&self, next: &SourceSpec) -> bool {
        match (self.device_format, self.opened_for) {
            (Some(device), Some(opened_for)) => {
                can_continue_same_stream(device, opened_for, next, &self.config)
            }
            _ => false,
        }
    }

    /// Apply new DSP settings.
    ///
    /// No reopen and no flush: the chain lives inside the stream, and its
    /// filters ramp onto the new coefficients over about 20 ms, so a slider
    /// being dragged is heard moving rather than clicking its way across. The
    /// bit-perfect claim is republished because the chain is one of the
    /// things it rests on.
    fn set_dsp(&mut self, config: DspConfig) {
        self.wanted_dsp = config;
        self.apply_dsp();
        // The ReplayGain target is derived from the chain's settings plus the
        // playing file's tags, so it is re-derived here rather than stored in
        // the config: the same settings mean a different gain on every track.
        self.refresh_replay_gain(false);
        if let Some(crossfade) = self.crossfade.as_mut() {
            let effective = self.dsp.config().replay_gain_db(&crossfade.facts.replay);
            crossfade.replay_gain.set_target_db(effective);
        }
        self.publish_bit_perfect();
    }

    /// Point the current track's ReplayGain stage at the gain the current
    /// settings produce for it, and publish that gain as an engine fact.
    ///
    /// `instant` arrives rather than ramps: at a load, a seek or a format
    /// switch there is no previous audio sounding for a ramp to protect, and
    /// the first samples of a track should already be at its level. At a
    /// gapless boundary the walk runs, because the outgoing tail may still
    /// be in the ring when the new track's first block is encoded.
    fn refresh_replay_gain(&mut self, instant: bool) {
        let effective = self.dsp.config().replay_gain_db(&self.facts.replay);
        self.replay_gain.set_target_db(effective);
        if instant {
            self.replay_gain.snap_to_target();
        }
        let milli = match effective {
            Some(db) => (db * 1000.0).round() as i32,
            None => i32::MIN,
        };
        self.shared.replay_gain_milli_db.store(milli, Ordering::Relaxed);
    }

    /// Apply new output settings. With a track loaded, reopen the stream
    /// at the heard position (a seek to here, which now opens with the new
    /// configuration); without one, the settings apply on the next load.
    fn set_output(&mut self, config: OutputConfig) {
        // Before the settings change: the tempo is part of the answer.
        let heard = self.heard_position_seconds();
        let was_on = std::mem::replace(&mut self.config, config.sanitized()).bit_perfect;
        let is_on = self.config.bit_perfect;
        if is_on && !was_on {
            let device_id = self.config.device_id.clone();
            self.hand_level_to(device_id.as_deref());
        }
        if is_on != was_on {
            self.apply_dsp();
            self.refresh_replay_gain(false);
        }

        let opened_before = self.streams_opened;
        if self.decoder.is_some() || self.away.is_some() {
            self.seek(heard);
        }

        if was_on && !is_on {
            // A stream that cannot be sought in yet has not been reopened, and
            // what is buffered for it is still at full level.
            self.take_level_back(!self.is_active() || self.streams_opened != opened_before);
        }
        self.publish_volume();
        self.publish_bit_perfect();
    }

    /// Pre-open the next track's decoder so its transition — gapless or
    /// format-switch — starts from an opened, primed decoder rather than a
    /// cold file probe at the boundary.
    fn set_next(&mut self, path: Option<PathBuf>) {
        // Kept for when the listener tries the failed track again.
        if let Some(failed) = self.failed.as_mut() {
            failed.next = path;
            return;
        }
        let on_its_way = path.is_some()
            && (path == self.next_wanted
                || path == self.opening_next.as_ref().map(|next| next.path.clone()));
        if on_its_way {
            return;
        }
        self.next_wanted = None;
        if let Some(opening) = self.opening_next.take() {
            opening.cancel.store(true, Ordering::Relaxed);
        }
        let Some(path) = path else {
            self.next_path = None;
            self.next_decoder = None;
            self.next_facts = PlaybackFacts::default();
            return;
        };
        // The current file itself is a legitimate hint — repeat-one (and a
        // one-track queue under repeat-all) loops on it. A second decoder on
        // the same file is independent of the playing one, so the boundary
        // crosses exactly like any other gapless swap; the refusal this used
        // to carry is what forced repeat-one to stop, reload and gap.
        if self.next_path.as_deref() == Some(path.as_path()) && self.next_decoder.is_some() {
            return;
        }
        if is_stream_path(&path) {
            self.next_path = None;
            self.next_decoder = None;
            self.next_facts = PlaybackFacts::default();
            self.next_wanted = Some(path);
            return;
        }
        match Decoder::open(&path) {
            Ok(decoder) => {
                let spec = decoder.spec();
                if spec.sample_rate == 0 || spec.channels == 0 {
                    tracing::warn!(path = %path.display(), "next track has an unusable spec; ignoring it");
                    self.next_path = None;
                    self.next_decoder = None;
                    self.next_facts = PlaybackFacts::default();
                    return;
                }
                // Read now, alongside opening the decoder: the transition
                // that consumes these runs inside the decode loop, where a
                // file read for tags would stall the ring refill.
                self.next_facts = library_tags::playback_facts(&path);
                self.next_path = Some(path);
                self.next_decoder = Some(decoder);
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "could not pre-open the next track");
                self.next_path = None;
                self.next_decoder = None;
                self.next_facts = PlaybackFacts::default();
            }
        }
    }

    /// Swap the pre-opened next decoder in at the current track's EOF, on
    /// the same device stream. Returns false when there is no next track
    /// or it needs a different device format (the format-switch path in
    /// `pump` handles that one once the ring has drained).
    fn try_swap_to_next_same_stream(&mut self) -> bool {
        let (Some(next), Some(devfmt)) = (self.next_decoder.as_ref(), self.device_format) else {
            return false;
        };
        if !self.stream_suits(next.spec()) {
            return false;
        }

        let next = self.next_decoder.take().expect("checked above");
        let spec = next.spec().clone();
        let path = self.next_path.take().unwrap_or_default();

        // The old resampler's delayed tail belongs to the old track and is
        // encoded into `pending` before the swap replaces it — otherwise a
        // converted track would lose its last fraction of a millisecond at
        // every boundary. (On the decode-loop path this already ran at EOF;
        // `flush` is idempotent, so running it here covers the pump path too.)
        self.flush_resampler_tail(devfmt);

        // Snapshot the boundary before any frame of the new track is pushed:
        // everything already pushed belongs to the old track — including the
        // flushed tail above, which is in `pending` but not yet counted in
        // `pushed`, so it is added here.
        self.boundary_pushed = Some(self.staged_frames(devfmt));
        self.boundary_source = self.source_pushed;
        self.keep_outgoing();
        // The incoming track's tags become the current ones, and its gain is
        // walked to over the usual ramp: the outgoing tail may still be
        // sounding from the ring when the new track's first block encodes.
        self.facts = self.next_facts;
        self.next_facts = PlaybackFacts::default();
        self.refresh_replay_gain(false);
        self.pending_shown = Some(track_snapshot(&path, &spec, &self.facts, next.labels()));

        self.current_path = path;
        self.source_spec = Some(spec.clone());
        self.decoder = Some(next);
        // Rebuild rather than reset the resampler: the new source may be at
        // a different rate (shared mode), and carrying the old ratio would
        // retune the whole track.
        self.resampler =
            Some(WindowedSincResampler::new(devfmt.channels, spec.sample_rate, devfmt.sample_rate));
        self.eof = false;
        self.decoder_eof = false;
        true
    }

    /// Transition to the pre-opened next track across a device-format
    /// change: the ring has drained, so tear the stream down and reopen it
    /// at the new track's native format.
    fn switch_to_next(&mut self) -> bool {
        let Some(next) = self.next_decoder.take() else { return false };
        let spec = next.spec().clone();
        let path = self.next_path.take().unwrap_or_default();
        let was_playing = matches!(self.state, PlayState::Playing | PlayState::Buffering);

        self.outgoing = None;
        self.current_path = path.clone();
        self.source_spec = Some(spec.clone());
        self.decoder = Some(next);

        if self.reopen_stream().is_err() {
            return false;
        }

        self.base_seconds = 0.0;
        self.pushed = 0;
        self.source_pushed = 0.0;
        self.shown_track_start_source = 0.0;
        self.boundary_pushed = None;
        self.boundary_source = 0.0;
        self.pending_shown = None;
        self.crossfade = None;
        self.carry.clear();
        self.decoder_eof = false;
        self.dsp.reset();
        self.eof = false;
        self.pending.clear();
        self.pending_at = 0;

        // The stream was torn down to switch clocks, so there is no tail for
        // a ramp to protect: arrive at this track's gain in its first sample.
        self.facts = self.next_facts;
        self.next_facts = PlaybackFacts::default();
        self.refresh_replay_gain(true);

        let track = track_snapshot(&path, &spec, &self.facts, self.labels());
        self.shared.duration_ms.store((track.duration * 1000.0) as u64, Ordering::Relaxed);
        self.shared.advances.fetch_add(1, Ordering::Release);
        *self.shared.track.lock() = Some(track);

        self.publish_bit_perfect();
        self.set_state(PlayState::Buffering);
        self.prime_ring();
        if was_playing {
            self.resume();
        } else {
            self.set_state(PlayState::Paused);
        }
        true
    }

    /// Tear down the current stream and open a fresh one for the current
    /// `source_spec` under the current output configuration. Returns the
    /// negotiated format. The old sink is stopped and dropped *before* the
    /// new one opens — an exclusive device cannot be opened twice.
    fn reopen_stream(&mut self) -> Result<StreamFormat, String> {
        if let Some(mut sink) = self.sink.take() {
            sink.stop();
        }
        self.producer = None;
        self.device_format = None;
        self.opened_for = None;
        self.exclusive_refused = false;
        self.dither = Dither::default();
        self.meter.reset(0, 0);
        self.scope.reset(0, 0);
        self.shared.take_peak();
        self.publish_output_facts();

        let spec = self.source_spec.clone().ok_or("reopen without a source spec")?;
        let requested = requested_format(&spec);

        let mut last_err = String::new();
        // The attempt chain, in order:
        //
        // 1. The configured backend on the configured device.
        // 2. Exclusive only: shared mode on the same device, for a device
        //    that refuses exclusive mode at this format, or is busy.
        //    Pretending otherwise would turn a busy device into a silent
        //    player; falling back at least plays, and the snapshot reports
        //    exclusive=false, bit_perfect=false.
        // 3. Shared mode on the system default device, when a specific
        //    device was configured. A saved endpoint ID can outlive the
        //    device it named (unplugged, docked away, default reassigned),
        //    and retrying shared mode against that same missing ID -- what
        //    this chain did before -- fails the load outright. The default
        //    device exists precisely for "the named one is not here".
        let exclusive_first = self.config.wants_exclusive() && self.file_sink.is_none();
        let mut attempts: Vec<(bool, Option<String>)> =
            vec![(exclusive_first, self.config.device_id.clone())];
        if exclusive_first {
            attempts.push((false, self.config.device_id.clone()));
        }
        if self.config.device_id.is_some() && self.file_sink.is_none() {
            attempts.push((false, None));
        }
        let attempt_count = attempts.len();

        // Sink construction as a fallible closure, deliberately: `open` is
        // where a missing device fails, and a `?` there used to propagate
        // straight out of `reopen`, skipping every later attempt. Returning
        // the error here lets the loop treat a failed open exactly like a
        // failed start -- record it, fall through to the next attempt.
        let make_sink =
            |exclusive: bool, device_id: &Option<String>| -> Result<Box<dyn AudioSink>, String> {
                if let Some(FileSinkSetup { path, packed }) = &self.file_sink {
                    return Ok(Box::new(super::output::file::FileSink::new(path, *packed)));
                }
                if exclusive {
                    #[cfg(windows)]
                    {
                        return Ok(Box::new(super::output::exclusive::ExclusiveSink::new(
                            device_id.clone(),
                            self.config.buffer_ms,
                        )));
                    }
                    #[cfg(not(windows))]
                    {
                        return Ok(Box::new(
                            super::output::shared::SharedSink::open(device_id.as_deref())
                                .map_err(|e| e.to_string())?,
                        ));
                    }
                }
                Ok(Box::new(
                    super::output::shared::SharedSink::open(device_id.as_deref())
                        .map_err(|e| e.to_string())?,
                ))
            };

        for (index, (exclusive, device_id)) in attempts.into_iter().enumerate() {
            let mut sink = match make_sink(exclusive, &device_id) {
                Ok(sink) => sink,
                Err(e) => {
                    if exclusive {
                        tracing::warn!(
                            error = %e,
                            "could not open exclusive output; falling back to shared mode"
                        );
                        last_err = e;
                        continue;
                    }
                    if index + 1 < attempt_count {
                        tracing::warn!(
                            error = %e,
                            "configured output device unavailable; trying the next output"
                        );
                        last_err = e;
                        continue;
                    }
                    last_err = e;
                    break;
                }
            };

            // Sized from the requested format because the negotiated one is
            // not known until `start` returns; the two are close enough
            // that the buffer still holds roughly RING_SECONDS either way.
            let frames = (f64::from(spec.sample_rate) * RING_SECONDS) as usize;
            let (producer, consumer) = ring::ring::<u8>(frames * requested.frame_bytes().max(1));

            match sink.start(requested, consumer) {
                Ok(negotiated) => {
                    self.sink = Some(sink);
                    self.producer = Some(producer);
                    self.device_format = Some(negotiated);
                    self.opened_for = Some(requested);
                    self.exclusive_refused = exclusive_first && !exclusive;
                    self.streams_opened += 1;
                    if self.config.bit_perfect {
                        self.hand_level_to(device_id.as_deref());
                    }
                    self.resampler = Some(WindowedSincResampler::new(
                        negotiated.channels,
                        spec.sample_rate,
                        negotiated.sample_rate,
                    ));
                    // Filter state is per channel and the smoothing rate is
                    // per sample rate, so the chain is sized here, with the
                    // stream, and never from the block loop.
                    self.dsp.prepare(negotiated.sample_rate, negotiated.channels);
                    self.replay_gain.prepare(negotiated.sample_rate, negotiated.channels);
                    self.meter.reset(negotiated.sample_rate, negotiated.channels);
                    self.scope.reset(negotiated.sample_rate, negotiated.channels);
                    self.publish_output_facts();
                    return Ok(negotiated);
                }
                Err(e) => {
                    last_err = e.to_string();
                    if exclusive {
                        tracing::warn!(
                            error = %e,
                            "could not open exclusive output; falling back to shared mode"
                        );
                        continue;
                    }
                    if index + 1 < attempt_count {
                        tracing::warn!(
                            error = %e,
                            "configured output device unavailable; trying the next output"
                        );
                        continue;
                    }
                    break;
                }
            }
        }
        Err(last_err)
    }

    /// Publish the negotiated device facts (rate/bits/exclusive) the UI is
    /// allowed to display. Never computes bit-perfect — that is
    /// `publish_bit_perfect`'s job, from the full condition set.
    fn publish_output_facts(&self) {
        match self.device_format {
            Some(f) => {
                self.shared.device_rate.store(f.sample_rate, Ordering::Relaxed);
                self.shared.device_bits.store(f.format.bits(), Ordering::Relaxed);
            }
            None => {
                self.shared.device_rate.store(0, Ordering::Relaxed);
                self.shared.device_bits.store(0, Ordering::Relaxed);
            }
        }
        let exclusive = self.sink.as_ref().is_some_and(|s| s.is_exclusive());
        self.shared.exclusive.store(exclusive, Ordering::Relaxed);
        // From the sink, so it names the device that answered rather than the
        // one the settings asked for — the two differ on every fallback.
        *self.shared.device_name.lock() = self.sink.as_ref().and_then(|s| s.device_name());
    }

    fn set_state(&mut self, state: PlayState) {
        self.state = state;
        self.shared.state.store(state.as_u8(), Ordering::Relaxed);
    }
}

impl Crossfade {
    /// Decode and convert until `ready` holds at least `wanted` samples, or
    /// the incoming track runs out.
    fn fill(&mut self, wanted: usize, fmt: StreamFormat) {
        while self.ready.len() < wanted && !self.eof && !self.lost {
            let block = match self.decoder.next_block() {
                Ok(Some(block)) => block,
                Err(DecodeError::Starved) => {
                    self.lost = true;
                    break;
                }
                Ok(None) => {
                    self.eof = true;
                    break;
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "the incoming track failed to decode; finishing the fade against silence"
                    );
                    self.eof = true;
                    break;
                }
            };

            match block {
                DecodedBlock::Integer(samples) => {
                    self.scratch_f32.clear();
                    self.scratch_f32.extend(samples.iter().copied().map(i32_to_f32));
                    to_device_floats(
                        &self.scratch_f32,
                        self.spec.channels,
                        fmt,
                        &mut self.resampler,
                        &mut self.mapped,
                        &mut self.chain,
                    );
                }
                DecodedBlock::Float(samples) => {
                    to_device_floats(
                        samples,
                        self.spec.channels,
                        fmt,
                        &mut self.resampler,
                        &mut self.mapped,
                        &mut self.chain,
                    );
                }
            }

            // This track's gain before it joins the mix: the outgoing side
            // carries its own, applied in `decode_into_pending`.
            self.replay_gain.process(&mut self.chain);
            self.ready.extend_from_slice(&self.chain);
        }
    }
}

/// The format to *ask* for when opening `spec`.
///
/// An integer-native source asks for its exact depth (the exclusive backend
/// may widen it if the device refuses, and the engine will then not call
/// it bit-perfect). A float source asks for F32, which no exclusive device is
/// opened at: it means "no depth of its own", and is offered every integer
/// width there is. Shared ignores all of this; its stream is always float.
fn requested_format(spec: &SourceSpec) -> StreamFormat {
    let format = if spec.integer_native && spec.bit_depth > 0 {
        smallest_format_for_bits(spec.bit_depth)
    } else {
        SampleFormat::F32
    };
    StreamFormat::new(spec.sample_rate, spec.channels, format)
}

/// A level as decibels. Only for one above zero.
fn gain_db(gain: f32) -> f32 {
    20.0 * gain.log10()
}

/// Whether the next track can continue on the already-open device stream.
///
/// An exclusive stream cannot change its rate mid-buffer, nor its depth, and a
/// stream narrower than the track would drop the low bits of every sample. A
/// wider one is only turned down in bit-perfect mode, which wants the track's
/// own depth and accepts the short gap of opening another.
///
/// A shared stream has none of these limits: it is float, and the resampler
/// bridges rates. But when it is only a fallback, for a track the device
/// refused, the next track gets its own chance at exclusive output.
fn can_continue_same_stream(
    device: StreamFormat,
    opened_for: StreamFormat,
    next: &SourceSpec,
    config: &OutputConfig,
) -> bool {
    let wanted = requested_format(next);
    if wanted == opened_for {
        return true;
    }
    if device.format == SampleFormat::F32 {
        return !config.wants_exclusive();
    }
    if wanted.sample_rate != device.sample_rate {
        return false;
    }
    let (has, needs) = (device.format.bits(), wanted.format.bits());
    let fits = if config.bit_perfect { has == needs } else { has >= needs };
    // A lossy track has no low bits to lose. The second is the device that
    // answered this same request with another depth, and would again.
    !wanted.format.is_integer() || wanted.format == opened_for.format || fits
}

/// What the bit-perfect claim is judged on.
struct StreamFacts<'a> {
    spec: &'a SourceSpec,
    device: StreamFormat,
    /// The backend hands samples over untouched. Never true of shared output.
    capable: bool,
    exclusive_refused: bool,
    gain: f32,
    dsp_bypass: bool,
    replay_gain_bypass: bool,
    crossfading: bool,
}

/// Everything that keeps a stream from being bit-perfect, as a pure function
/// of the engine's facts. The claim is that there is nothing.
///
/// Nothing only when **all** of these hold:
///
/// 1. The backend can be bit-perfect and exclusive is engaged (shared mode
///    traverses the Windows mixer and fails here unconditionally).
/// 2. The DSP chain is fully bypassed: the source decoded natively as
///    integer, unity gain, no resampling, no channel remap, and every stage
///    of `dsp` neutral *and settled* — a filter still ramping back towards
///    flat is still filtering.
/// 3. The device accepted the source's exact rate, channel count, and
///    bit depth.
///
/// Exclusive mode alone satisfies only the first clause's mode half. A
/// widened depth (16-bit source on a 24-bit-only device) plays perfectly
/// and is *not* claimed: the samples are preserved, but condition 3 is
/// about the exact format, and the badge must not light on a technicality.
fn bit_perfect_blockers(facts: &StreamFacts<'_>) -> Blockers {
    let StreamFacts { spec, device, .. } = facts;
    let mut blockers = Blockers::default();
    blockers.add_if(!spec.integer_native, Blockers::LOSSY_SOURCE);
    blockers.add_if(!facts.capable && facts.exclusive_refused, Blockers::EXCLUSIVE_REFUSED);
    blockers.add_if(!facts.capable && !facts.exclusive_refused, Blockers::EXCLUSIVE_OFF);
    blockers.add_if(facts.gain != 1.0, Blockers::VOLUME);
    blockers.add_if(!facts.dsp_bypass, Blockers::DSP);
    blockers.add_if(!facts.replay_gain_bypass, Blockers::REPLAY_GAIN);
    blockers.add_if(facts.crossfading, Blockers::CROSSFADE);
    blockers.add_if(device.sample_rate != spec.sample_rate, Blockers::RATE);
    // Left out where one of the first three has already said it: the mixer's
    // float is not a depth the track was refused, and a lossy track has none.
    let has_depth = facts.capable && spec.integer_native;
    let exact = device.format.is_integer() && device.format.bits() == spec.bit_depth;
    blockers.add_if(has_depth && !exact, Blockers::DEPTH);
    blockers.add_if(device.channels != spec.channels, Blockers::CHANNELS);
    blockers
}

/// Channel-map and resample `src` into `chain`: the device's layout and rate,
/// but still floats.
///
/// Everything that follows — the DSP chain, the level, the encoder — works on
/// what this produces, and anything that goes through here is by construction
/// not a bit-perfect candidate, which is why `publish_bit_perfect` mirrors
/// every clause of the integer pass-through test in `decode_into_pending`.
fn to_device_floats(
    src: &[f32],
    src_channels: u16,
    device_format: StreamFormat,
    resampler: &mut WindowedSincResampler,
    mapped: &mut Vec<f32>,
    chain: &mut Vec<f32>,
) {
    map_channels(src, src_channels, device_format.channels, mapped);
    resampler.process(mapped, chain);
}

/// Snapshot for a path/spec pair. A stream brings its own `labels`; a file's
/// artist and album come from the library, and inventing them from the path
/// would show wrong data rather than no data.
fn track_snapshot(
    path: &std::path::Path,
    spec: &SourceSpec,
    facts: &PlaybackFacts,
    labels: Option<&TrackLabels>,
) -> TrackSnapshot {
    let labels = labels.cloned().unwrap_or_else(|| TrackLabels {
        title: path.file_stem().and_then(|s| s.to_str()).unwrap_or("Unknown").to_string(),
        ..TrackLabels::default()
    });
    TrackSnapshot {
        path: path.display().to_string(),
        title: labels.title,
        artist: labels.artist,
        album: labels.album,
        duration: spec.duration,
        sample_rate: spec.sample_rate,
        bit_depth: spec.bit_depth,
        codec: spec.codec.to_uppercase(),
        bitrate_kbps: facts.bitrate_kbps,
        replay_gain_track_db: facts.replay.track_gain_db,
        replay_gain_album_db: facts.replay.album_gain_db,
    }
}

/// Rearrange interleaved frames from `src_ch` channels to `dst_ch`.
///
/// Deliberately simple: duplicate a mono source, average a multi-channel source
/// down to mono, otherwise copy the channels that exist and leave the rest
/// silent. Proper downmix coefficients are a phase 5 concern.
fn map_channels(input: &[f32], src_ch: u16, dst_ch: u16, out: &mut Vec<f32>) {
    let src = usize::from(src_ch).max(1);
    let dst = usize::from(dst_ch).max(1);

    out.clear();
    if input.is_empty() {
        return;
    }

    if src == dst {
        out.extend_from_slice(input);
        return;
    }

    let frames = input.len() / src;
    out.reserve(frames * dst);

    for f in 0..frames {
        let frame = &input[f * src..(f + 1) * src];
        if src == 1 {
            for _ in 0..dst {
                out.push(frame[0]);
            }
        } else if dst == 1 {
            let sum: f32 = frame.iter().sum();
            out.push(sum / src as f32);
        } else {
            for c in 0..dst {
                out.push(frame.get(c).copied().unwrap_or(0.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_state_survives_the_atomic_round_trip() {
        for state in
            [PlayState::Stopped, PlayState::Playing, PlayState::Paused, PlayState::Buffering]
        {
            assert_eq!(PlayState::from_u8(state.as_u8()), state);
        }
    }

    #[test]
    fn an_unknown_state_byte_reads_as_stopped() {
        // Defensive: a torn or future value must not panic the sampler.
        assert_eq!(PlayState::from_u8(200), PlayState::Stopped);
    }

    #[test]
    fn identical_channel_counts_are_copied_verbatim() {
        let mut out = Vec::new();
        let input = [1.0, 2.0, 3.0, 4.0];
        map_channels(&input, 2, 2, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn mono_is_duplicated_across_the_device_channels() {
        let mut out = Vec::new();
        map_channels(&[0.5, -0.5], 1, 2, &mut out);
        assert_eq!(out, [0.5, 0.5, -0.5, -0.5]);
    }

    #[test]
    fn a_stereo_source_averages_down_to_mono() {
        let mut out = Vec::new();
        map_channels(&[1.0, 0.0, 0.5, 0.5], 2, 1, &mut out);
        assert_eq!(out, [0.5, 0.5]);
    }

    #[test]
    fn extra_device_channels_are_silent_not_garbage() {
        let mut out = Vec::new();
        map_channels(&[1.0, -1.0], 2, 4, &mut out);
        assert_eq!(out, [1.0, -1.0, 0.0, 0.0]);
    }

    #[test]
    fn surround_is_truncated_to_the_channels_the_device_has() {
        let mut out = Vec::new();
        map_channels(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 6, 2, &mut out);
        assert_eq!(out, [1.0, 2.0]);
    }

    #[test]
    fn empty_input_clears_the_output() {
        let mut out = vec![9.0];
        map_channels(&[], 2, 2, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_fresh_engine_reports_stopped_and_nothing_loaded() {
        // Spawning must not require an audio device: the sink opens lazily on
        // the first Load, so this is safe on a CI runner with no endpoint.
        let engine = Engine::spawn(None);
        let snap = engine.snapshot();
        assert_eq!(snap.state, PlayState::Stopped);
        assert!(snap.track.is_none());
        assert_eq!(snap.position, 0.0);
        assert!(!snap.bit_perfect, "nothing is loaded, so nothing can be bit-perfect");
    }

    #[test]
    fn shared_mode_never_reports_bit_perfect() {
        // The claim is load-bearing, so assert it at the engine boundary and
        // not only in the sink.
        let engine = Engine::spawn(None);
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending");
        std::thread::sleep(Duration::from_millis(50));
        assert!(!engine.snapshot().bit_perfect);
    }

    #[test]
    fn volume_is_clamped_and_reported_back() {
        let engine = Engine::spawn(None);
        engine.send(EngineCommand::SetVolume(5.0)).expect("sending");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(engine.snapshot().volume, 1.0, "volume above unity must clamp");

        engine.send(EngineCommand::SetVolume(-1.0)).expect("sending");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(engine.snapshot().volume, 0.0);
    }

    #[test]
    fn loading_a_missing_file_stops_rather_than_panicking() {
        let engine = Engine::spawn(None);
        engine
            .send(EngineCommand::Load { path: PathBuf::from("nope.flac"), play: true })
            .expect("sending");
        std::thread::sleep(Duration::from_millis(100));

        let snap = engine.snapshot();
        assert_eq!(snap.state, PlayState::Stopped);
        assert!(snap.track.is_none(), "a failed load must not leave a phantom track");
    }

    #[test]
    fn dropping_the_engine_joins_its_thread() {
        // Drop sends Shutdown and joins; if that deadlocked this test would
        // hang rather than fail, which is the signal we want.
        let engine = Engine::spawn(None);
        engine.send(EngineCommand::Stop).expect("sending");
        drop(engine);
    }
}

/// Null test and gapless transition, rendered through the file sink.
///
/// These run the whole engine pipeline (decode → encode → ring → sink) with
/// no audio hardware, exactly as exclusive playback would — the only
/// substitute is the destination. With DSP bypassed the written samples
/// must be the decoded source samples, bit for bit.
#[cfg(test)]
mod null_and_gapless {
    use super::*;
    use crate::audio::decoder::{pattern_value, write_pattern_wav};
    use crate::stream::convert::{convert, Convert};

    fn wait_for(
        engine: &Engine,
        timeout: Duration,
        predicate: impl Fn(&EngineSnapshot) -> bool,
    ) -> Option<EngineSnapshot> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let snapshot = engine.snapshot();
            if predicate(&snapshot) {
                return Some(snapshot);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Parse the file sink's fixed 44-byte-header WAV into (rate, channels,
    /// stored bits, data bytes).
    fn read_output_wav(path: &std::path::Path) -> (u32, u16, u16, Vec<u8>) {
        let bytes = std::fs::read(path).expect("reading the rendered output");
        assert!(bytes.len() >= 44, "output too short for a WAV header");
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let channels = u16::from_le_bytes(bytes[22..24].try_into().unwrap());
        let rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
        let bits = u16::from_le_bytes(bytes[34..36].try_into().unwrap());
        let declared = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
        assert_eq!(declared, bytes.len() - 44, "data size must be patched by stop");
        (rate, channels, bits, bytes[44..].to_vec())
    }

    /// Source samples at their significant depth, as i64.
    fn expected_samples(bits: u32, count: usize) -> Vec<i64> {
        (0..count).map(|i| pattern_value(i, bits)).collect()
    }

    /// Output-container words narrowed back to the source depth.
    fn output_samples(data: &[u8], bits: u32) -> Vec<i64> {
        match bits {
            16 => data
                .chunks_exact(2)
                .map(|c| i64::from(i16::from_le_bytes(c.try_into().unwrap())))
                .collect(),
            24 => data
                .chunks_exact(4)
                .map(|c| i64::from(i32::from_le_bytes(c.try_into().unwrap())) >> 8)
                .collect(),
            32 => data
                .chunks_exact(4)
                .map(|c| i64::from(i32::from_le_bytes(c.try_into().unwrap())))
                .collect(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn null_test_integer_sources_round_trip_exactly() {
        for (bits, alac) in [(16u32, false), (24, false), (32, false), (16, true), (24, true)] {
            let dir = tempfile::tempdir().expect("temp dir");
            let mut src = dir.path().join("source.wav");
            let out_path = dir.path().join("rendered.wav");
            let frames = 44_100 * 2;
            write_pattern_wav(&src, 44_100, 2, bits, frames);
            if alac {
                let made = dir.path().join("source.m4a");
                let go = std::sync::atomic::AtomicBool::new(false);
                convert(&src, &made, Convert::Alac, &go).expect("converting");
                src = made;
            }

            let engine = Engine::spawn_with_file_sink(out_path.clone());
            // Sample-exactness is a unity-gain property, and the engine no
            // longer starts at unity: it starts at three quarters, because
            // that is the level the player ships at. Ask for unity rather
            // than inheriting it, so this test says what it depends on and a
            // change to that default cannot quietly weaken the claim.
            engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");
            engine
                .send(EngineCommand::Load { path: src.clone(), play: false })
                .expect("sending Load");

            // Paused right after load: deterministic point to assert the
            // claim, before playback races to the end of the file.
            let loaded = wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
                .unwrap_or_else(|| {
                    panic!("{bits}-bit fixture never loaded: {:?}", engine.snapshot())
                });
            assert!(loaded.bit_perfect, "{bits}-bit integer source at unity must be bit-perfect");
            assert_eq!(loaded.device_bits, bits);
            assert_eq!(loaded.device_rate, 44_100);
            assert!(!loaded.exclusive, "the file sink is not an exclusive device");

            engine.send(EngineCommand::Play).expect("sending Play");
            wait_for(&engine, Duration::from_secs(15), |s| {
                s.state == PlayState::Stopped && s.track.is_none()
            })
            .unwrap_or_else(|| panic!("{bits}-bit render never finished: {:?}", engine.snapshot()));

            let (rate, channels, stored_bits, data) = read_output_wav(&out_path);
            assert_eq!((rate, channels), (44_100, 2));
            let expected_count = frames as usize * 2;
            let rendered = output_samples(&data, bits);
            let expected = expected_samples(bits, expected_count);
            let first_mismatch =
                rendered.iter().zip(&expected).position(|(a, b)| a != b).unwrap_or(
                    if rendered.len() == expected.len() {
                        usize::MAX
                    } else {
                        rendered.len().min(expected.len())
                    },
                );
            assert_eq!(
                rendered.len(),
                expected.len(),
                "{bits}-bit render length: first mismatch at {first_mismatch}"
            );
            assert!(
                first_mismatch == usize::MAX,
                "{bits}-bit samples must round-trip exactly; first mismatch at sample \
                 {first_mismatch}: got {:?}, want {:?}",
                rendered.get(first_mismatch),
                expected.get(first_mismatch)
            );

            // For 16/32 the container *is* the source layout, so the raw
            // bytes must match too. For 24 the device container is
            // 24-in-32 where the file layout is packed 3-byte; the values
            // above are the identity and every low byte must be zero.
            if bits == 24 {
                assert!(
                    data.chunks_exact(4).all(|c| c[0] == 0),
                    "24-in-32 container words must be left-justified"
                );
            } else {
                let mut expected_bytes = Vec::new();
                for v in expected_samples(bits, expected_count) {
                    expected_bytes.extend_from_slice(&v.to_le_bytes()[..(bits / 8) as usize]);
                }
                assert_eq!(data, expected_bytes, "{bits}-bit data bytes must be identical");
            }
            assert_eq!(stored_bits, if bits == 24 { 32 } else { bits as u16 });
        }
    }

    #[test]
    fn gapless_next_track_continues_without_a_stop() {
        let dir = tempfile::tempdir().expect("temp dir");
        let a_path = dir.path().join("a.wav");
        let b_path = dir.path().join("b.wav");
        let out_path = dir.path().join("rendered.wav");
        let a_frames = 44_100 * 2;
        let b_frames = 44_100;
        write_pattern_wav(&a_path, 44_100, 2, 16, a_frames);
        write_pattern_wav(&b_path, 44_100, 2, 16, b_frames);

        let engine = Engine::spawn_with_file_sink(out_path.clone());
        // Unity gain, explicitly: this test compares rendered bytes against the
        // source, and the engine's default level is three quarters.
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");
        let a_shown = a_path.display().to_string();
        let b_shown = b_path.display().to_string();

        // Record every shown-track transition from a polling thread. The
        // file render is unpaced (decode-bound), so a casual poll in the
        // test body could miss a short B entirely; the recorder cannot
        // miss a transition that lasts longer than its poll interval.
        let transitions = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
        let recorder = {
            let shared = Arc::clone(&engine.shared);
            let transitions = Arc::clone(&transitions);
            std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(30);
                let mut last: Option<Option<String>> = None;
                let mut seen_track = false;
                while std::time::Instant::now() < deadline {
                    let snap = shared.snapshot();
                    let shown = snap.track.as_ref().map(|t| t.path.clone());
                    if shown.is_some() {
                        seen_track = true;
                    }
                    // Record from the first real track onward, so the
                    // pre-load None does not masquerade as a mid-playback stop.
                    if seen_track && last.as_ref() != Some(&shown) {
                        transitions.lock().expect("transitions lock").push(shown.clone());
                        last = Some(shown);
                    }
                    if seen_track && snap.state == PlayState::Stopped && snap.track.is_none() {
                        break;
                    }
                    std::thread::sleep(Duration::from_micros(200));
                }
            })
        };

        // Load paused, name the next track, then play. Paused, the engine
        // cannot race to EOF before the hint is processed (the unpaced
        // file render would otherwise occasionally win that race, which
        // is a test-harness artifact, not a playback behaviour).
        engine.send(EngineCommand::Load { path: a_path, play: false }).expect("sending Load");
        wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .unwrap_or_else(|| panic!("track A never loaded: {:?}", engine.snapshot()));
        engine.send(EngineCommand::SetNext(Some(b_path.clone()))).expect("sending SetNext");
        engine.send(EngineCommand::Play).expect("sending Play");

        let _ = recorder.join();
        let transitions = transitions.lock().expect("transitions lock").clone();
        assert_eq!(
            transitions.first().map(|t| t.as_deref()),
            Some(Some(a_shown.as_str())),
            "first shown track must be A, transitions: {transitions:?}"
        );
        assert!(
            transitions.iter().any(|t| t.as_deref() == Some(b_shown.as_str())),
            "engine never showed track B: {transitions:?}"
        );
        // No None between A and B: going through Stopped/None there would
        // be exactly the audible gap this test exists to rule out.
        let pos_b =
            transitions.iter().position(|t| t.as_deref() == Some(b_shown.as_str())).unwrap();
        assert!(
            !transitions[..pos_b].iter().any(|t| t.is_none()),
            "engine went through no-track before B — that is a gap: {transitions:?}"
        );

        let (_, _, _, data) = read_output_wav(&out_path);
        let mut expected = expected_samples(16, a_frames as usize * 2);
        expected.extend(expected_samples(16, b_frames as usize * 2));
        let rendered = output_samples(&data, 16);
        let first_mismatch = rendered.iter().zip(&expected).position(|(a, b)| a != b).unwrap_or(
            if rendered.len() == expected.len() {
                usize::MAX
            } else {
                rendered.len().min(expected.len())
            },
        );
        assert_eq!(
            rendered.len(),
            expected.len(),
            "gapless render length (junction at {}, first mismatch at {})",
            a_frames as usize * 2,
            first_mismatch
        );
        assert!(
            first_mismatch == usize::MAX,
            "rendered audio must be A immediately followed by B; first mismatch at sample \
             {first_mismatch} (junction at {}): got {:?} want {:?}",
            a_frames as usize * 2,
            rendered.get(first_mismatch.saturating_sub(2)..first_mismatch + 3),
            expected.get(first_mismatch.saturating_sub(2)..first_mismatch + 3)
        );
    }

    /// Decoding runs half a second ahead of what is heard, so near the end of
    /// a track the engine is already in the next one. A seek then is still a
    /// seek in the track on screen, and the next track still follows it whole.
    #[test]
    fn a_seek_near_the_end_stays_in_the_track_being_heard() {
        for crossfade_ms in [0, 500] {
            let dir = tempfile::tempdir().expect("temp dir");
            let (a_path, b_path) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
            let out_path = dir.path().join("rendered.wav");
            let (a_frames, b_frames) = (44_100 * 2, 44_100);
            write_pattern_wav(&a_path, 44_100, 2, 16, a_frames);
            write_pattern_wav(&b_path, 44_100, 2, 16, b_frames);

            let engine = Engine::spawn_with_file_sink(out_path.clone());
            let send = |command| engine.send(command).expect("sending");
            send(EngineCommand::SetVolume(1.0));
            send(EngineCommand::SetDsp(DspConfig { crossfade_ms, ..DspConfig::default() }));
            send(EngineCommand::Load { path: a_path.clone(), play: false });
            send(EngineCommand::SetNext(Some(b_path)));
            for to in [1.7, 0.5] {
                send(EngineCommand::Seek(to));
                let there = wait_for(&engine, Duration::from_secs(5), |s| {
                    s.track.is_some() && (s.position - to).abs() < 0.1
                })
                .unwrap_or_else(|| panic!("never reached {to}: {:?}", engine.snapshot()));
                let shown = there.track.expect("a track").path;
                assert_eq!(shown, a_path.display().to_string(), "fade {crossfade_ms}, to {to}");
                assert_eq!(there.advances, 0);
            }
            send(EngineCommand::Play);
            let end = wait_for(&engine, Duration::from_secs(30), |s| s.state == PlayState::Stopped)
                .expect("the render never finished");
            assert_eq!(end.advances, 1, "the next track is still armed, once");
            if crossfade_ms != 0 {
                continue;
            }

            let (_, _, _, data) = read_output_wav(&out_path);
            let rendered = output_samples(&data, 16);
            let mut expected = expected_samples(16, a_frames as usize * 2);
            expected.extend(expected_samples(16, b_frames as usize * 2));
            let skipped = expected.len() - rendered.len();
            assert!(skipped.abs_diff(44_100) < 8_820, "from about half a second in: {skipped}");
            assert!(rendered == expected[skipped..], "the rest of A, then all of B");
        }
    }

    /// A Stop that finds nothing playing must not be remembered: held over, it
    /// was taken for the reason the next track to run out had stopped.
    #[test]
    fn a_stop_while_paused_does_not_outlive_the_next_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let a_path = dir.path().join("a.wav");
        write_pattern_wav(&a_path, 44_100, 2, 16, 44_100);
        let engine = Engine::spawn_with_file_sink(dir.path().join("rendered.wav"));
        let send = |command| engine.send(command).expect("sending");

        send(EngineCommand::Load { path: a_path.clone(), play: false });
        let paused = wait_for(&engine, Duration::from_secs(5), |s| s.state == PlayState::Paused)
            .expect("loading");
        let playing = EngineSnapshot { state: PlayState::Playing, ..paused };
        // Twice: the second finds the engine already stopped.
        send(EngineCommand::Stop);
        send(EngineCommand::Stop);
        let stopped = wait_for(&engine, Duration::from_secs(5), |s| s.state == PlayState::Stopped)
            .expect("stopping");
        assert!(!crate::track_ended(&playing, &stopped), "asked for, so the queue stays put");

        send(EngineCommand::Load { path: a_path, play: false });
        wait_for(&engine, Duration::from_secs(5), |s| s.state == PlayState::Paused)
            .expect("loading again");
        send(EngineCommand::Play);
        let ended = wait_for(&engine, Duration::from_secs(30), |s| s.state == PlayState::Stopped)
            .expect("the render never finished");
        assert!(crate::track_ended(&playing, &ended), "ran out, so the queue moves on");
    }

    /// The queue moves on when `advances` does, so a jump back inside a track
    /// that is also its own next track must not look like the loop.
    #[test]
    fn seeking_back_is_not_counted_as_an_advance() {
        let dir = tempfile::tempdir().expect("temp dir");
        let a_path = dir.path().join("a.wav");
        write_pattern_wav(&a_path, 44_100, 2, 16, 88_200);
        let engine = Engine::spawn_with_file_sink(dir.path().join("rendered.wav"));
        engine
            .send(EngineCommand::Load { path: a_path.clone(), play: false })
            .expect("sending Load");
        engine.send(EngineCommand::SetNext(Some(a_path))).expect("sending SetNext");
        // The first is close enough to the end that filling the ring reaches
        // it, so the loop has been decoded into when the second one comes.
        for (to, low, high) in [(1.7, 1.6, 1.8), (0.0, 0.0, 0.1)] {
            engine.send(EngineCommand::Seek(to)).expect("sending Seek");
            wait_for(&engine, Duration::from_secs(5), |s| {
                s.track.is_some() && (low..=high).contains(&s.position)
            })
            .unwrap_or_else(|| panic!("never reached {to}: {:?}", engine.snapshot()));
        }
        assert_eq!(engine.snapshot().advances, 0);
    }

    /// Repeat-one: naming the playing file as its own next track loops it
    /// gaplessly. A second decoder on the same file starts at zero while
    /// the first finishes, so the render is the track twice through with no
    /// stop between — the boundary the frontend stand-in used to cross by
    /// stopping and reloading.
    #[test]
    fn naming_the_playing_file_as_next_loops_it_without_a_stop() {
        let dir = tempfile::tempdir().expect("temp dir");
        let a_path = dir.path().join("a.wav");
        let out_path = dir.path().join("rendered.wav");
        let a_frames = 44_100;
        write_pattern_wav(&a_path, 44_100, 2, 16, a_frames);

        let engine = Engine::spawn_with_file_sink(out_path.clone());
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");

        // Load paused, name the file itself, then play — the same ordering
        // as the gapless test, so the unpaced render cannot race the hint.
        engine
            .send(EngineCommand::Load { path: a_path.clone(), play: false })
            .expect("sending Load");
        wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .unwrap_or_else(|| panic!("track never loaded: {:?}", engine.snapshot()));
        engine.send(EngineCommand::SetNext(Some(a_path.clone()))).expect("sending SetNext");
        engine.send(EngineCommand::Play).expect("sending Play");

        // No hint is re-armed, so the second pass ends the playback: the
        // engine stops with nothing loaded, same as any track's end.
        wait_for(&engine, Duration::from_secs(30), |s| {
            s.state == PlayState::Stopped && s.track.is_none()
        })
        .unwrap_or_else(|| panic!("looped playback never stopped: {:?}", engine.snapshot()));
        assert_eq!(engine.snapshot().advances, 1, "the loop is counted, the end is not");

        let (_, _, _, data) = read_output_wav(&out_path);
        let one_pass = expected_samples(16, a_frames as usize * 2);
        let mut expected = one_pass.clone();
        expected.extend(one_pass);
        let rendered = output_samples(&data, 16);
        assert_eq!(
            rendered.len(),
            expected.len(),
            "two passes rendered ({} samples, want {})",
            rendered.len(),
            expected.len()
        );
        let first_mismatch = rendered.iter().zip(&expected).position(|(a, b)| a != b);
        assert!(
            first_mismatch.is_none(),
            "the loop must be the track again sample for sample; first mismatch at {:?}",
            first_mismatch
        );
    }

    /// A next track at a rate the open stream cannot carry: the engine must
    /// reopen the device at the new rate and keep playing.
    ///
    /// The reopen itself is audible as a brief gap on real hardware — an
    /// exclusive device cannot change its clock mid-stream, so there is no
    /// gapless path across a rate change. What must not happen is playback
    /// ending, or the new track being resampled to the old rate.
    #[test]
    fn a_rate_change_reopens_the_stream_rather_than_stopping() {
        let dir = tempfile::tempdir().expect("temp dir");
        let a_path = dir.path().join("a44.wav");
        let b_path = dir.path().join("b48.wav");
        let out_path = dir.path().join("rendered.wav");
        let b_frames = 48_000;
        write_pattern_wav(&a_path, 44_100, 2, 16, 44_100);
        write_pattern_wav(&b_path, 48_000, 2, 16, b_frames);

        let engine = Engine::spawn_with_file_sink(out_path.clone());
        // Unity gain, explicitly: see the gapless test above.
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");
        let a_shown = a_path.display().to_string();
        let b_shown = b_path.display().to_string();

        // Same recorder as the gapless test: the file render is unpaced, so a
        // poll from the test body could miss the whole of B.
        let transitions = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
        let recorder = {
            let shared = Arc::clone(&engine.shared);
            let transitions = Arc::clone(&transitions);
            std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(30);
                let mut last: Option<Option<String>> = None;
                let mut seen_track = false;
                while std::time::Instant::now() < deadline {
                    let snap = shared.snapshot();
                    let shown = snap.track.as_ref().map(|t| t.path.clone());
                    if shown.is_some() {
                        seen_track = true;
                    }
                    if seen_track && last.as_ref() != Some(&shown) {
                        transitions.lock().expect("transitions lock").push(shown.clone());
                        last = Some(shown);
                    }
                    if seen_track && snap.state == PlayState::Stopped && snap.track.is_none() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_micros(200));
                }
            })
        };

        engine.send(EngineCommand::Load { path: a_path, play: false }).expect("sending Load");
        wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .unwrap_or_else(|| panic!("track A never loaded: {:?}", engine.snapshot()));
        engine.send(EngineCommand::SetNext(Some(b_path.clone()))).expect("sending SetNext");
        engine.send(EngineCommand::Play).expect("sending Play");

        let _ = recorder.join();
        let transitions = transitions.lock().expect("transitions lock").clone();
        assert_eq!(
            transitions.first().map(|t| t.as_deref()),
            Some(Some(a_shown.as_str())),
            "first shown track must be A, transitions: {transitions:?}"
        );
        let pos_b = transitions
            .iter()
            .position(|t| t.as_deref() == Some(b_shown.as_str()))
            .unwrap_or_else(|| panic!("engine never reached track B: {transitions:?}"));
        // Reaching B without passing through no-track means the engine
        // reopened the stream instead of treating the rate change as an end.
        assert!(
            !transitions[..pos_b].iter().any(|t| t.is_none()),
            "engine stopped before B instead of reopening: {transitions:?}"
        );

        // The file sink truncates on restart, so the rendered file holds B
        // alone — which is the point: its header carries the rate the stream
        // was reopened at, and its samples are B's, unresampled.
        let (rate, channels, bits, data) = read_output_wav(&out_path);
        assert_eq!(rate, 48_000, "stream must have reopened at the new track's rate");
        assert_eq!((channels, bits), (2, 16));
        let expected = expected_samples(16, b_frames as usize * 2);
        let rendered = output_samples(&data, 16);
        assert_eq!(rendered.len(), expected.len(), "B must render in full after the reopen");
        let first_mismatch = rendered.iter().zip(&expected).position(|(a, b)| a != b);
        assert!(
            first_mismatch.is_none(),
            "B must be sample-exact after the reopen; first mismatch at {:?}",
            first_mismatch
        );
    }

    /// A 24-bit track after a 16-bit one at the same rate. The stream that is
    /// open has 16 bits, and carrying on with it would drop the low 8 of every
    /// sample without a word: the rate matches, and only the depth says no.
    #[test]
    fn a_deeper_next_track_keeps_all_its_bits() {
        let dir = tempfile::tempdir().expect("temp dir");
        let a_path = dir.path().join("a16.wav");
        let b_path = dir.path().join("b24.wav");
        let out_path = dir.path().join("rendered.wav");
        let b_frames = 44_100;
        write_pattern_wav(&a_path, 44_100, 2, 16, 44_100);
        write_pattern_wav(&b_path, 44_100, 2, 24, b_frames);

        let engine = Engine::spawn_with_file_sink(out_path.clone());
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");
        engine.send(EngineCommand::Load { path: a_path, play: false }).expect("sending Load");
        wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .expect("track A never loaded");
        engine.send(EngineCommand::SetNext(Some(b_path))).expect("sending SetNext");
        engine.send(EngineCommand::Play).expect("sending Play");
        wait_for(&engine, Duration::from_secs(30), |s| s.state == PlayState::Stopped)
            .expect("the render never finished");
        drop(engine);

        // The file sink starts over on a reopen, so what is left is B alone.
        let (_, _, stored_bits, data) = read_output_wav(&out_path);
        assert_eq!(stored_bits, 32, "the 24-in-32 container, not A's 16 bits");
        assert_eq!(output_samples(&data, 24), expected_samples(24, b_frames as usize * 2));
    }

    /// A lossy source has no depth of its own, so a device is offered every
    /// integer width. Asking for 32 bits alone is refused by most hardware and
    /// sent every MP3 through the Windows mixer.
    #[test]
    fn a_float_source_is_offered_at_every_width() {
        let spec = SourceSpec {
            sample_rate: 44_100,
            channels: 2,
            bit_depth: 0,
            codec: "mp3".into(),
            duration: 1.0,
            integer_native: false,
        };
        let offered: Vec<u32> = crate::audio::output::exclusive_candidates(requested_format(&spec))
            .iter()
            .map(|f| f.format.bits())
            .collect();
        for bits in [32, 24, 16] {
            assert!(offered.contains(&bits), "{bits} bits never offered: {offered:?}");
        }
    }

    /// The DSP chain in the path, rendered end to end.
    ///
    /// Two things have to be true at once for the chain to be wired in
    /// honestly, and one without the other is a bug the unit tests cannot
    /// see: the samples must actually change, and the claim must come off.
    #[test]
    fn a_dsp_stage_changes_the_samples_and_takes_the_claim_with_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source_path = dir.path().join("source.wav");
        let out_path = dir.path().join("rendered.wav");
        let frames = 44_100 / 2;
        write_pattern_wav(&source_path, 44_100, 2, 16, frames);

        let engine = Engine::spawn_with_file_sink(out_path.clone());
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");
        // A preamp alone: no filter to ring, no tempo to resample, so the
        // output is the source at a known gain and nothing else.
        engine
            .send(EngineCommand::SetDsp(DspConfig {
                eq_enabled: true,
                preamp_db: -6.0,
                ..DspConfig::default()
            }))
            .expect("sending SetDsp");
        engine.send(EngineCommand::Load { path: source_path, play: true }).expect("sending Load");

        let playing = wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .expect("the track never loaded");
        assert!(
            !playing.bit_perfect,
            "a preamp in the path is not bit-perfect, whatever the device accepted"
        );

        wait_for(&engine, Duration::from_secs(30), |s| s.state == PlayState::Stopped)
            .expect("the render never finished");
        drop(engine);

        let (rate, channels, bits, data) = read_output_wav(&out_path);
        assert_eq!((rate, channels, bits), (44_100, 2, 16));

        let expected = expected_samples(16, frames as usize * 2);
        let rendered = output_samples(&data, 16);
        assert_eq!(rendered.len(), expected.len(), "a gain must not change the length");

        // -6 dB is half, and the pattern is loud enough that halving it is
        // unambiguous. Compared loosely: the sample path is float here, and
        // the point is that the stage ran, not that it rounded a particular
        // way.
        let gain = 10.0_f64.powf(-6.0 / 20.0);
        let mut checked = 0;
        for (got, want) in rendered.iter().zip(&expected) {
            let target = *want as f64 * gain;
            if target.abs() < 64.0 {
                continue;
            }
            assert!(
                (*got as f64 - target).abs() < target.abs() * 0.02 + 2.0,
                "sample {got} is not {target:.1}"
            );
            checked += 1;
        }
        assert!(checked > 1000, "the pattern gave too few loud samples to judge by");
    }

    /// The loudest either side read over a whole render.
    fn loudest_over_a_render(volume: f32, dsp: DspConfig) -> f32 {
        let dir = tempfile::tempdir().expect("temp dir");
        let source_path = dir.path().join("source.wav");
        write_pattern_wav(&source_path, 44_100, 2, 16, 44_100 * 10);

        let engine = Engine::spawn_with_file_sink(dir.path().join("rendered.wav"));
        engine.send(EngineCommand::SetVolume(volume)).expect("sending SetVolume");
        engine.send(EngineCommand::SetDsp(dsp)).expect("sending SetDsp");
        engine.send(EngineCommand::Load { path: source_path, play: true }).expect("sending Load");
        wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .expect("the track never loaded");

        let deadline = Instant::now() + Duration::from_secs(30);
        let mut loudest = 0.0_f32;
        loop {
            let sampled = engine.sample();
            loudest = sampled.peak.into_iter().fold(loudest, f32::max);
            if sampled.state == PlayState::Stopped {
                assert_eq!(sampled.peak, [0.0; 2], "a stopped engine has no level");
                return loudest;
            }
            assert!(Instant::now() < deadline, "the render never finished");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The meter reads what leaves the engine: the untouched samples on the
    /// pass-through, the level's effect on the float path, and more than full
    /// scale when a boost drives the samples past what the device can take.
    #[test]
    fn the_meter_follows_the_output_and_knows_when_it_clips() {
        let untouched = loudest_over_a_render(1.0, DspConfig::default());
        assert!(untouched > 0.5 && untouched <= 1.0, "pass-through read {untouched}");

        let quiet = loudest_over_a_render(0.25, DspConfig::default());
        assert!((quiet - untouched * 0.25).abs() < 0.01, "a quarter of the level read {quiet}");

        let boosted = DspConfig { eq_enabled: true, preamp_db: 12.0, ..DspConfig::default() };
        let clipped = loudest_over_a_render(1.0, boosted);
        assert!(clipped > 1.0, "a boost past full scale read {clipped}");
    }

    /// A visualiser watching changes nothing it watches: the badge stays lit
    /// and every sample still arrives as it left the file. The level is not in
    /// the picture either, which is what the second render is for.
    #[test]
    fn being_watched_leaves_the_output_exact() {
        for volume in [1.0_f32, 0.1] {
            let dir = tempfile::tempdir().expect("temp dir");
            let source_path = dir.path().join("source.wav");
            let out_path = dir.path().join("rendered.wav");
            let frames = 44_100 * 20;
            write_pattern_wav(&source_path, 44_100, 2, 16, frames);

            let engine = Engine::spawn_with_file_sink(out_path.clone());
            assert!(engine.waveform().is_none(), "nothing is playing");
            engine.send(EngineCommand::SetVolume(volume)).expect("sending SetVolume");
            engine
                .send(EngineCommand::Load { path: source_path, play: false })
                .expect("sending Load");

            wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
                .expect("the track never loaded");
            // Watching from before the first sample, or a render this fast is
            // over before it has been looked at.
            engine.waveform();
            engine.send(EngineCommand::Play).expect("sending Play");
            let deadline = Instant::now() + Duration::from_secs(30);
            let mut loudest = 0;
            loop {
                let watched = engine.waveform();
                let snapshot = engine.snapshot();
                if snapshot.state == PlayState::Stopped {
                    break;
                }
                assert_eq!(snapshot.bit_perfect, volume == 1.0);
                for byte in watched.iter().flatten() {
                    loudest = loudest.max(byte.abs_diff(128));
                }
                assert!(Instant::now() < deadline, "the render never finished");
                std::thread::sleep(Duration::from_millis(1));
            }

            assert!(loudest > 64, "at volume {volume} the waveform only reached {loudest}");
            wait_for(&engine, Duration::from_secs(1), |_| engine.waveform().is_none())
                .expect("a stopped engine has no waveform");
            if volume == 1.0 {
                let (.., data) = read_output_wav(&out_path);
                assert!(
                    output_samples(&data, 16) == expected_samples(16, frames as usize * 2),
                    "the render changed while it was being watched"
                );
            }
        }
    }

    #[test]
    fn pausing_puts_the_meter_out() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source_path = dir.path().join("source.wav");
        write_pattern_wav(&source_path, 44_100, 2, 16, 44_100 * 60);

        let engine = Engine::spawn_with_file_sink(dir.path().join("rendered.wav"));
        engine.send(EngineCommand::Load { path: source_path, play: true }).expect("sending Load");
        wait_for(&engine, Duration::from_secs(5), |s| s.peak[0] > 0.0)
            .expect("the meter never moved");

        engine.send(EngineCommand::Pause).expect("sending Pause");
        wait_for(&engine, Duration::from_secs(5), |s| s.state == PlayState::Paused)
            .expect("the engine never paused");
        assert_eq!(engine.sample().peak, [0.0; 2]);
    }

    /// ReplayGain engaged on an untagged file applies nothing.
    ///
    /// A WAV written by the fixture carries no ReplayGain tags, so Track mode
    /// must resolve to no gain at all — not to the preamp alone, and not to
    /// the album numbers' absence filled in with a guess. The render is the
    /// source sample for sample, and the snapshot says the same thing the
    /// samples do: no declared gain (`replay_gain_track_db`), none applied
    /// (`replay_gain_db`). The tagged-file direction is covered where the
    /// gain is computed and ramped (`dsp::replaygain`) and where tags are
    /// read (`library::tags`); no fixture here can carry both decodable
    /// audio and a tag.
    #[test]
    fn replaygain_on_an_untagged_file_is_the_identity() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source_path = dir.path().join("source.wav");
        let out_path = dir.path().join("rendered.wav");
        let frames = 44_100 / 2;
        write_pattern_wav(&source_path, 44_100, 2, 16, frames);

        let engine = Engine::spawn_with_file_sink(out_path.clone());
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");
        engine
            .send(EngineCommand::SetDsp(DspConfig {
                replay_gain_mode: crate::audio::dsp::replaygain::ReplayGainMode::Track,
                replay_gain_preamp_db: 3.0,
                ..DspConfig::default()
            }))
            .expect("sending SetDsp");
        engine.send(EngineCommand::Load { path: source_path, play: true }).expect("sending Load");

        let playing = wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .expect("the track never loaded");
        let track = playing.track.as_ref().expect("a loaded engine reports its track");
        assert_eq!(track.replay_gain_track_db, None, "the fixture declares no gain");
        assert_eq!(playing.replay_gain_db, None, "no tag means nothing applied, preamp included");

        wait_for(&engine, Duration::from_secs(30), |s| s.state == PlayState::Stopped)
            .expect("the render never finished");
        drop(engine);

        let (_rate, _channels, _bits, data) = read_output_wav(&out_path);
        let expected = expected_samples(16, frames as usize * 2);
        let rendered = output_samples(&data, 16);
        assert_eq!(rendered, expected, "an untagged file must render untouched");
    }

    /// A crossfade renders as an overlap, not as a join.
    ///
    /// The length is the proof and it needs no ear: two tracks butted
    /// together are as long as both of them, and two tracks crossfaded are
    /// shorter by the length of the fade, because the fade is time they
    /// spend on top of each other.
    #[test]
    fn a_crossfade_overlaps_the_two_tracks_rather_than_joining_them() {
        let dir = tempfile::tempdir().expect("temp dir");
        let a_path = dir.path().join("a.wav");
        let b_path = dir.path().join("b.wav");
        let out_path = dir.path().join("rendered.wav");
        let rate = 44_100_u32;
        let a_frames = rate * 2;
        let b_frames = rate * 2;
        let fade_ms = 1000_u32;
        write_pattern_wav(&a_path, rate, 2, 16, a_frames);
        write_pattern_wav(&b_path, rate, 2, 16, b_frames);

        let engine = Engine::spawn_with_file_sink(out_path.clone());
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending SetVolume");
        engine
            .send(EngineCommand::SetDsp(DspConfig {
                crossfade_ms: fade_ms,
                ..DspConfig::default()
            }))
            .expect("sending SetDsp");

        // Loaded paused and the next track named before play, for the same
        // reason as the gapless test: the file render is unpaced and would
        // otherwise sometimes reach the end of A before the hint arrived.
        engine.send(EngineCommand::Load { path: a_path, play: false }).expect("sending Load");
        wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .expect("track A never loaded");
        engine.send(EngineCommand::SetNext(Some(b_path))).expect("sending SetNext");
        engine.send(EngineCommand::Play).expect("sending Play");

        wait_for(&engine, Duration::from_secs(60), |s| s.state == PlayState::Stopped)
            .expect("the render never finished");
        drop(engine);

        let (out_rate, channels, bits, data) = read_output_wav(&out_path);
        assert_eq!((out_rate, channels, bits), (rate, 2, 16));

        let rendered_frames = (data.len() / 4) as u32;
        let butted = a_frames + b_frames;
        let overlapped = butted - rate * fade_ms / 1000;

        assert!(
            rendered_frames < butted - rate / 4,
            "rendered {rendered_frames} frames: no overlap happened at all"
        );
        // Within a tenth of a second of the arithmetic. The fade starts at a
        // block boundary rather than at an exact sample, so the overlap is
        // the length asked for give or take one decoded block.
        let slack = rate / 10;
        assert!(
            rendered_frames.abs_diff(overlapped) < slack,
            "rendered {rendered_frames} frames, expected about {overlapped}"
        );
    }

    fn flac(bit_depth: u32, sample_rate: u32) -> SourceSpec {
        SourceSpec {
            sample_rate,
            channels: 2,
            bit_depth,
            codec: "flac".into(),
            duration: 1.0,
            integer_native: true,
        }
    }

    fn mp3(sample_rate: u32) -> SourceSpec {
        let codec = "mp3".into();
        SourceSpec { bit_depth: 0, codec, integer_native: false, ..flac(0, sample_rate) }
    }

    /// Every reason on its own, by the name the interface knows it by, and the
    /// claim that holds only without any.
    #[test]
    fn each_condition_blocks_the_claim_and_says_so() {
        let cd = flac(16, 44_100);
        let lossy = mp3(44_100);
        let exact = || StreamFacts {
            spec: &cd,
            device: StreamFormat::new(44_100, 2, SampleFormat::I16),
            capable: true,
            exclusive_refused: false,
            gain: 1.0,
            dsp_bypass: true,
            replay_gain_bypass: true,
            crossfading: false,
        };
        let opened = |rate, channels, format| StreamFormat::new(rate, channels, format);
        let names = |facts: StreamFacts<'_>| bit_perfect_blockers(&facts).names();

        assert!(bit_perfect_blockers(&exact()).is_empty(), "all conditions met");
        let packed = opened(44_100, 2, SampleFormat::I24Packed);
        let deep = flac(24, 44_100);
        assert!(names(StreamFacts { spec: &deep, device: packed, ..exact() }).is_empty());

        let shared = opened(44_100, 2, SampleFormat::F32);
        for (facts, reason) in [
            (StreamFacts { spec: &lossy, ..exact() }, "lossy_source"),
            (StreamFacts { capable: false, device: shared, ..exact() }, "exclusive_off"),
            (
                StreamFacts { capable: false, device: shared, exclusive_refused: true, ..exact() },
                "exclusive_refused",
            ),
            (StreamFacts { gain: 0.75, ..exact() }, "volume"),
            (StreamFacts { dsp_bypass: false, ..exact() }, "dsp"),
            (StreamFacts { replay_gain_bypass: false, ..exact() }, "replay_gain"),
            (StreamFacts { crossfading: true, ..exact() }, "crossfade"),
            (StreamFacts { device: opened(48_000, 2, SampleFormat::I16), ..exact() }, "rate"),
            // Exact playback, but not the exact format: not claimed.
            (StreamFacts { device: opened(44_100, 2, SampleFormat::I24), ..exact() }, "depth"),
            (StreamFacts { device: shared, ..exact() }, "depth"),
            (StreamFacts { device: opened(44_100, 1, SampleFormat::I16), ..exact() }, "channels"),
        ] {
            assert_eq!(names(facts), [reason]);
        }

        assert!(!Blockers::NOTHING_LOADED.is_empty(), "nothing loaded is not bit-perfect");
        assert!(Blockers::NOTHING_LOADED.names().is_empty(), "and there is nothing to explain");
    }

    #[test]
    fn a_stream_is_kept_only_for_a_track_it_can_carry() {
        let open = |rate, format| StreamFormat::new(rate, 2, format);
        let exclusive = OutputConfig { exclusive: true, ..OutputConfig::default() };
        let exact = OutputConfig { bit_perfect: true, ..OutputConfig::default() };
        let cd = open(44_100, SampleFormat::I16);
        let deep = open(44_100, SampleFormat::I24);

        for config in [&exclusive, &exact] {
            assert!(can_continue_same_stream(cd, cd, &flac(16, 44_100), config));
            assert!(!can_continue_same_stream(cd, cd, &flac(16, 48_000), config), "the clock");
            assert!(!can_continue_same_stream(cd, cd, &flac(24, 44_100), config), "8 bits lost");
            assert!(can_continue_same_stream(cd, cd, &mp3(44_100), config), "nothing to lose");
            // A device that widened 16 bits would do the same again.
            assert!(can_continue_same_stream(deep, cd, &flac(16, 44_100), config));
        }
        // Wide enough for the samples, but not the track's own depth.
        assert!(can_continue_same_stream(deep, deep, &flac(16, 44_100), &exclusive));
        assert!(!can_continue_same_stream(deep, deep, &flac(16, 44_100), &exact));

        // Shared mode is float at the mixer's rate, and the resampler bridges
        // any other, so the stream can always continue.
        let mixer = open(48_000, SampleFormat::F32);
        let shared = OutputConfig::default();
        assert!(can_continue_same_stream(mixer, cd, &flac(24, 96_000), &shared));
        // As a fallback it ends with the track the device refused.
        let refused = open(96_000, SampleFormat::I24);
        assert!(!can_continue_same_stream(mixer, refused, &flac(16, 44_100), &exact));
        assert!(can_continue_same_stream(mixer, refused, &flac(24, 96_000), &exact));
    }

    /// A device volume that is a number in a static, so that no test turns the
    /// volume of the machine it runs on.
    struct FakeLevel(&'static Mutex<f32>);

    impl DeviceLevel for FakeLevel {
        fn id(&self) -> &str {
            "fake"
        }
        fn level(&self) -> Option<f32> {
            Some(10.0_f32.powf(*self.0.lock() / 20.0))
        }
        fn set_level(&mut self, level: f32) {
            *self.0.lock() = gain_db(level.max(1e-3));
        }
        fn shift_db(&mut self, by: f32) {
            let mut db = self.0.lock();
            *db = crate::audio::output::shifted_db(*db, by, -60.0, 0.0);
        }
    }

    /// Everything the DSP section can do to a track, all of it on.
    fn everything_on() -> DspConfig {
        DspConfig {
            eq_enabled: true,
            preamp_db: -2.0,
            bands_db: [4.0; crate::audio::dsp::eq::BANDS],
            tone_enabled: true,
            bass_db: 3.0,
            limiter: true,
            tempo: 1.25,
            crossfade_ms: 500,
            replay_gain_mode: crate::audio::dsp::replaygain::ReplayGainMode::Track,
            ..DspConfig::default()
        }
    }

    /// The mode's whole promise, for both 24-bit layouts: with every effect
    /// configured and the slider nowhere near the top, two tracks come out as
    /// they are in their files, one after the other and not over each other.
    #[test]
    fn bit_perfect_mode_renders_the_file_whatever_the_settings_say() {
        static LEVEL: Mutex<f32> = Mutex::new(-6.0);
        for (bits, packed) in [(16u32, false), (24, false), (24, true)] {
            *LEVEL.lock() = -6.0;
            let dir = tempfile::tempdir().expect("temp dir");
            let (a, b) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
            let out = dir.path().join("rendered.wav");
            let frames = 44_100;
            write_pattern_wav(&a, 44_100, 2, bits, frames);
            write_pattern_wav(&b, 44_100, 2, bits, frames);

            let config = OutputConfig { bit_perfect: true, ..OutputConfig::default() };
            let engine = Engine::spawn_rendering(config, out.clone(), packed, |_| {
                Some(Box::new(FakeLevel(&LEVEL)))
            });
            engine.send(EngineCommand::SetDsp(everything_on())).expect("sending SetDsp");
            engine.send(EngineCommand::SetVolume(0.5)).expect("sending SetVolume");
            engine.send(EngineCommand::Load { path: a, play: false }).expect("sending Load");
            let loaded = wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
                .expect("track A never loaded");
            assert!(loaded.bit_perfect, "blocked by {:?}", loaded.bit_perfect_blockers);
            assert!((loaded.volume - 0.5).abs() < 0.01, "the slider shows the device's level");
            assert!((*LEVEL.lock() + 6.02).abs() < 0.01, "and turned it");

            engine.send(EngineCommand::SetNext(Some(b))).expect("sending SetNext");
            engine.send(EngineCommand::Play).expect("sending Play");
            wait_for(&engine, Duration::from_secs(30), |s| s.state == PlayState::Stopped)
                .expect("the render never finished");
            drop(engine);

            let (_, _, stored, data) = read_output_wav(&out);
            assert_eq!(stored, if packed { 24 } else { [16, 32][usize::from(bits == 24)] });
            let rendered = if packed {
                let whole = |c: &[u8]| i64::from(i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8);
                data.chunks_exact(3).map(whole).collect()
            } else {
                output_samples(&data, bits)
            };
            let track = expected_samples(bits, frames as usize * 2);
            assert!(rendered == [track.clone(), track].concat(), "{bits} bits, packed {packed}");
        }
    }

    /// Switching the mode moves the level between the samples and the device
    /// without changing what the two make together, and gives the listener's
    /// effects back afterwards.
    #[test]
    fn switching_the_mode_hands_the_level_over_and_the_effects_back() {
        static LEVEL: Mutex<f32> = Mutex::new(-10.0);
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("source.wav");
        write_pattern_wav(&source, 44_100, 2, 16, 44_100);

        let off = OutputConfig::default();
        let on = OutputConfig { bit_perfect: true, ..off.clone() };
        let engine =
            Engine::spawn_rendering(off.clone(), dir.path().join("out.wav"), false, |_| {
                Some(Box::new(FakeLevel(&LEVEL)))
            });
        engine.send(EngineCommand::SetVolume(0.5)).expect("sending SetVolume");
        engine.send(EngineCommand::SetDsp(everything_on())).expect("sending SetDsp");
        engine.send(EngineCommand::Load { path: source, play: false }).expect("sending Load");
        let wait = |what: &str, is: &dyn Fn(&EngineSnapshot) -> bool| {
            wait_for(&engine, Duration::from_secs(5), is)
                .unwrap_or_else(|| panic!("{what}: {:?}", engine.snapshot()))
        };

        let before = wait("never loaded", &|s| s.track.is_some());
        for reason in ["volume", "dsp"] {
            assert!(before.bit_perfect_blockers.contains(&reason), "{before:?}");
        }
        assert_eq!(*LEVEL.lock(), -10.0, "the device is not touched outside the mode");

        engine.send(EngineCommand::SetOutput(on)).expect("sending SetOutput");
        wait("the mode never took", &|s| s.bit_perfect);
        assert!((*LEVEL.lock() + 16.02).abs() < 0.01, "lowered by what the samples were");

        engine.send(EngineCommand::SetOutput(off)).expect("sending SetOutput");
        let after = wait("the mode never ended", &|s| !s.bit_perfect && s.volume == 0.5);
        assert!((*LEVEL.lock() + 10.0).abs() < 0.01, "and raised by the same");
        assert_eq!(after.bit_perfect_blockers, before.bit_perfect_blockers);
    }

    /// Without a hardware volume the samples are still scaled, because the
    /// alternative is full level. It costs the claim, and it says so.
    #[test]
    fn a_device_without_a_volume_keeps_the_level_in_the_samples() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("source.wav");
        write_pattern_wav(&source, 44_100, 2, 16, 44_100);
        let config = OutputConfig { bit_perfect: true, ..OutputConfig::default() };
        let out = dir.path().join("out.wav");
        let engine = Engine::spawn_rendering(config, out, false, |_| None);
        engine.send(EngineCommand::Load { path: source, play: false }).expect("sending Load");
        let loaded = wait_for(&engine, Duration::from_secs(5), |s| s.track.is_some())
            .expect("the track never loaded");
        assert_eq!(loaded.volume, 0.75);
        assert_eq!(loaded.bit_perfect_blockers, ["volume"]);
    }
}

/// Exclusive-mode badge verification on a real endpoint, without making a
/// sound: the track is loaded paused, so the exclusive stream is opened
/// and negotiated but never started. The snapshot must then report the
/// engine's own verdict — exclusive engaged, the negotiated depth, and
/// bit-perfect only when device depth equals source depth.
///
/// **Hardware-dependent.** Skipped unless `AUVYRIX_EXCLUSIVE_TEST=1`.
/// On the machine this was verified on (2026-12-16), the default endpoint
/// accepts 48 kHz/16-bit stereo exclusively (and rejected 44.1/96/192 kHz
/// and 24/32-bit at 48 kHz), so a 48/16 source lights the badge and a
/// 44.1/16 source honestly falls back to shared.
#[cfg(test)]
mod exclusive_hardware {
    use super::*;
    use crate::audio::decoder::write_pattern_wav;

    fn exclusive_engine() -> Engine {
        let config = OutputConfig {
            device_id: None,
            exclusive: true,
            buffer_ms: 50,
            ..OutputConfig::default()
        };
        Engine::spawn_inner(config.sanitized(), None, None, device_level)
    }

    fn load_paused(engine: &Engine, path: &std::path::Path) -> EngineSnapshot {
        engine
            .send(EngineCommand::Load { path: path.to_path_buf(), play: false })
            .expect("sending Load");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let snap = engine.snapshot();
            if snap.track.is_some() {
                return snap;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "paused exclusive load never reported a track: {snap:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn badge_lights_only_for_an_exact_native_format() {
        if std::env::var_os("AUVYRIX_EXCLUSIVE_TEST").is_none() {
            eprintln!("AUVYRIX_EXCLUSIVE_TEST not set; skipping");
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");

        // The format this machine's endpoint accepts exclusively: the
        // badge must light, from the engine's snapshot alone.
        let native_path = dir.path().join("native48.wav");
        write_pattern_wav(&native_path, 48_000, 2, 16, 48_000);
        let engine = exclusive_engine();
        let snap = load_paused(&engine, &native_path);
        eprintln!("48k/16 exclusive load: {snap:?}");
        assert!(
            snap.exclusive,
            "endpoint accepted 48k/16 in the probe; engine must engage exclusive"
        );
        assert_eq!(snap.device_rate, 48_000);
        assert_eq!(snap.device_bits, 16);
        assert!(
            snap.bit_perfect,
            "exact rate + depth, integer source, unity gain: badge must light"
        );
        drop(engine);

        // A format the probe rejected at every depth: no badge, and the
        // fallback is shared playback facts, not silence or a false claim.
        let rejected_path = dir.path().join("rejected44.wav");
        write_pattern_wav(&rejected_path, 44_100, 2, 16, 44_100);
        let engine = exclusive_engine();
        let snap = load_paused(&engine, &rejected_path);
        eprintln!("44.1k/16 exclusive load: {snap:?}");
        assert!(!snap.bit_perfect, "a rejected format must never light the badge");
        drop(engine);
    }

    /// Audible path: a quiet sine through the exclusive engine must play,
    /// advance position, and pause cleanly. Gated like the badge test.
    #[test]
    fn exclusive_playback_advances_position() {
        if std::env::var_os("AUVYRIX_EXCLUSIVE_TEST").is_none() {
            eprintln!("AUVYRIX_EXCLUSIVE_TEST not set; skipping");
            return;
        }
        use std::io::Write;
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("sine48.wav");
        {
            let mut f = std::fs::File::create(&path).expect("creating the sine fixture");
            let frames: u32 = 48_000 * 3;
            let data_len: u32 = frames * 2 * 2;
            f.write_all(b"RIFF").unwrap();
            f.write_all(&(36 + data_len).to_le_bytes()).unwrap();
            f.write_all(b"WAVEfmt ").unwrap();
            f.write_all(&16u32.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&2u16.to_le_bytes()).unwrap();
            f.write_all(&48_000u32.to_le_bytes()).unwrap();
            f.write_all(&192_000u32.to_le_bytes()).unwrap();
            f.write_all(&4u16.to_le_bytes()).unwrap();
            f.write_all(&16u16.to_le_bytes()).unwrap();
            f.write_all(b"data").unwrap();
            f.write_all(&data_len.to_le_bytes()).unwrap();
            for i in 0..frames {
                let t = i as f64 / 48_000.0;
                let v = ((t * 440.0 * std::f64::consts::TAU).sin() * 0.05 * 32_767.0) as i16;
                f.write_all(&v.to_le_bytes()).unwrap();
                f.write_all(&v.to_le_bytes()).unwrap();
            }
        }

        let engine = exclusive_engine();
        engine.send(EngineCommand::Load { path, play: true }).expect("sending Load");

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut playing = None;
        while std::time::Instant::now() < deadline {
            let snap = engine.snapshot();
            if snap.state == PlayState::Playing && snap.position > 0.05 {
                playing = Some(snap);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let snap = playing
            .unwrap_or_else(|| panic!("exclusive playback never started: {:?}", engine.snapshot()));
        eprintln!("exclusive playing: {snap:?}");
        assert!(
            snap.exclusive && snap.bit_perfect,
            "playing snapshot must carry the badge: {snap:?}"
        );

        let before = engine.snapshot().position;
        std::thread::sleep(Duration::from_millis(400));
        assert!(engine.snapshot().position > before, "position stalled during exclusive playback");

        engine.send(EngineCommand::Pause).expect("sending Pause");
        std::thread::sleep(Duration::from_millis(300));
        let paused_at = engine.snapshot().position;
        std::thread::sleep(Duration::from_millis(300));
        let still = engine.snapshot().position;
        assert!(
            (still - paused_at).abs() < 0.2,
            "position moved while paused: {paused_at} -> {still}"
        );
        engine.send(EngineCommand::Stop).expect("sending Stop");
    }
}

/// End-to-end playback against a real music folder and a real output device.
///
/// **Hardware-dependent.** These open the default WASAPI endpoint and push
/// audio to it, so they are skipped unless `AUVYRIX_SAMPLE_DIR` points at a
/// directory. CI has neither music nor an audio device and must never run
/// them; a green CI says nothing about whether these pass.
///
/// ```sh
/// AUVYRIX_SAMPLE_DIR="C:/Users/me/Music/Sample" \
///   cargo test --manifest-path src-tauri/Cargo.toml sample_playback -- --nocapture
/// ```
#[cfg(test)]
mod sample_playback {
    use super::*;

    /// Give the engine time to open a device, decode and start the stream.
    const START_TIMEOUT: Duration = Duration::from_secs(5);

    fn sample_dir() -> Option<std::path::PathBuf> {
        let dir = std::env::var_os("AUVYRIX_SAMPLE_DIR")?;
        let path = std::path::PathBuf::from(dir);
        path.is_dir().then_some(path)
    }

    /// First file with the given extension, so each codec can be exercised.
    fn first_with_extension(dir: &std::path::Path, want: &str) -> Option<std::path::PathBuf> {
        let mut found: Vec<_> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(want))
            })
            .collect();
        found.sort();
        found.into_iter().next()
    }

    /// Poll until `predicate` holds or the timeout expires.
    fn wait_for(
        engine: &Engine,
        timeout: Duration,
        predicate: impl Fn(&EngineSnapshot) -> bool,
    ) -> Option<EngineSnapshot> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let snapshot = engine.snapshot();
            if predicate(&snapshot) {
                return Some(snapshot);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn play_one(path: &std::path::Path) {
        let engine = Engine::spawn(None);
        engine
            .send(EngineCommand::Load { path: path.to_path_buf(), play: true })
            .expect("sending Load");

        let started = wait_for(&engine, START_TIMEOUT, |s| {
            s.state == PlayState::Playing && s.position > 0.05
        });

        let Some(snapshot) = started else {
            panic!("{} never started playing: {:?}", path.display(), engine.snapshot());
        };

        let track = snapshot.track.as_ref().expect("a playing engine must report a track");
        eprintln!(
            "  {} -> {} {}Hz {}bit, device {}Hz",
            path.file_name().unwrap_or_default().to_string_lossy(),
            track.codec,
            track.sample_rate,
            track.bit_depth,
            snapshot.device_rate
        );

        assert!(track.duration > 0.0, "duration should be known for a file on disk");
        assert!(snapshot.device_rate > 0, "a playing engine must have an open device");
        assert!(!snapshot.bit_perfect, "shared mode is never bit-perfect");

        // Position must keep advancing: a stalled ring would leave it frozen
        // while the state still reads Playing.
        let before = engine.snapshot().position;
        std::thread::sleep(Duration::from_millis(400));
        let after = engine.snapshot().position;
        assert!(after > before, "position stalled at {before} — audio is not flowing");

        // Pause must actually stop the clock.
        engine.send(EngineCommand::Pause).expect("sending Pause");
        wait_for(&engine, Duration::from_secs(2), |s| s.state == PlayState::Paused)
            .unwrap_or_else(|| panic!("never paused: {:?}", engine.snapshot()));

        let paused_at = engine.snapshot().position;
        std::thread::sleep(Duration::from_millis(300));
        let still = engine.snapshot().position;
        assert!(
            (still - paused_at).abs() < 0.2,
            "position moved from {paused_at} to {still} while paused"
        );
    }

    #[test]
    fn plays_an_mp3_from_the_sample_folder() {
        let Some(dir) = sample_dir() else {
            eprintln!("AUVYRIX_SAMPLE_DIR not set; skipping");
            return;
        };
        let Some(path) = first_with_extension(&dir, "mp3") else {
            eprintln!("no mp3 in the sample folder; skipping");
            return;
        };
        play_one(&path);
    }

    #[test]
    fn plays_a_flac_from_the_sample_folder() {
        let Some(dir) = sample_dir() else {
            eprintln!("AUVYRIX_SAMPLE_DIR not set; skipping");
            return;
        };
        let Some(path) = first_with_extension(&dir, "flac") else {
            eprintln!("no flac in the sample folder; skipping");
            return;
        };
        play_one(&path);
    }

    #[test]
    fn plays_an_m4a_from_the_sample_folder() {
        let Some(dir) = sample_dir() else {
            eprintln!("AUVYRIX_SAMPLE_DIR not set; skipping");
            return;
        };
        let Some(path) = first_with_extension(&dir, "m4a") else {
            eprintln!("no m4a in the sample folder; skipping");
            return;
        };
        play_one(&path);
    }

    #[test]
    fn seeking_moves_playback_and_it_keeps_running() {
        let Some(dir) = sample_dir() else {
            eprintln!("AUVYRIX_SAMPLE_DIR not set; skipping");
            return;
        };
        let Some(path) = first_with_extension(&dir, "mp3") else { return };

        let engine = Engine::spawn(None);
        engine.send(EngineCommand::Load { path, play: true }).expect("sending Load");

        let snapshot = wait_for(&engine, START_TIMEOUT, |s| {
            s.state == PlayState::Playing && s.position > 0.05
        })
        .unwrap_or_else(|| panic!("never started: {:?}", engine.snapshot()));

        let target = (snapshot.duration * 0.5).max(5.0);
        engine.send(EngineCommand::Seek(target)).expect("sending Seek");

        let landed =
            wait_for(&engine, Duration::from_secs(3), |s| (s.position - target).abs() < 1.5)
                .unwrap_or_else(|| {
                    panic!("seek to {target}s never landed: {:?}", engine.snapshot())
                });

        // And it must keep playing from there, not stall at the seek point.
        let before = landed.position;
        std::thread::sleep(Duration::from_millis(400));
        assert!(engine.snapshot().position > before, "playback stalled after seeking to {target}s");
    }
}
