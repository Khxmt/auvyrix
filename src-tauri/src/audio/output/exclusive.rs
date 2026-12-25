//! WASAPI exclusive-mode output, event-driven. Windows only.
//!
//! cpal cannot open exclusive streams, so this backend talks to WASAPI
//! directly through the `wasapi` crate. It seizes the endpoint, which is
//! the point: no Windows mixer, no resampling, no enhancements — the bytes
//! the engine encoded are the bytes the DAC receives.
//!
//! ## Threading
//!
//! The sink is created on the engine thread (see the thread-affinity note in
//! [`super`]), but every WASAPI object lives on a render thread this sink
//! spawns from [`AudioSink::start`] and joins from [`AudioSink::stop`]. COM
//! is initialised (MTA) on that thread, the client is opened, negotiated,
//! and initialised there, and the negotiated format is reported back over a
//! reply channel before `start` returns.
//!
//! The render loop waits on the WASAPI buffer event and, per period, calls
//! `GetBuffer`, copies ring bytes straight into the device buffer with
//! `Consumer::read_full`, and calls `ReleaseBuffer`. That is the whole
//! hot path: no allocation (the loop owns preallocated state only), no
//! locks (the ring is the only shared structure), no logging, no staging
//! copy.
//!
//! ## Negotiation
//!
//! Formats are tried in the order [`super::exclusive_candidates`] gives:
//! the source's exact rate and channels (never negotiated away), the exact
//! integer depth first, then wider integer formats. Each candidate goes
//! through `IsFormatSupported` (with the crate's driver-quirk retries for
//! channel masks and the WAVEFORMATEX form) before `Initialize` is
//! attempted. First accepted candidate wins; if none is accepted the start
//! fails and the engine falls back to shared mode for that track rather
//! than failing playback outright.
//!
//! Whether the result may be *called* bit-perfect is the engine's decision,
//! not this module's: it additionally requires the exact source depth and a
//! fully bypassed DSP chain.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender};
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};

use super::{exclusive_candidates, AudioSink, SampleFormat, SinkError, StreamFormat};
use crate::audio::ring::Consumer;

/// Smallest device period (milliseconds) the settings UI offers.
pub const MIN_BUFFER_MS: u32 = 5;
/// Largest device period (milliseconds) the settings UI offers.
pub const MAX_BUFFER_MS: u32 = 1000;

/// Control messages from the engine thread to the render thread.
enum RenderCtrl {
    Play,
    Pause,
}

/// Exclusive sink. Created on the engine thread; owns the render thread.
pub struct ExclusiveSink {
    device_id: Option<String>,
    buffer_ms: u32,
    negotiated: Option<StreamFormat>,
    /// Friendly name of the endpoint the render thread opened, resolved in
    /// `start` once the device answered. Held here rather than looked up on
    /// demand: `device_name` is read from the engine's publish path, which
    /// runs per stream change, and COM enumeration is not free.
    name: Option<String>,
    ctrl: Option<Sender<RenderCtrl>>,
    thread: Option<std::thread::JoinHandle<()>>,
    fatal: Arc<AtomicBool>,
}

impl ExclusiveSink {
    /// Configure a sink. No device is touched until [`AudioSink::start`].
    pub fn new(device_id: Option<String>, buffer_ms: u32) -> Self {
        Self {
            device_id,
            buffer_ms: buffer_ms.clamp(MIN_BUFFER_MS, MAX_BUFFER_MS),
            negotiated: None,
            name: None,
            ctrl: None,
            thread: None,
            fatal: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl AudioSink for ExclusiveSink {
    fn start(
        &mut self,
        requested: StreamFormat,
        source: Consumer<u8>,
    ) -> Result<StreamFormat, SinkError> {
        self.stop();
        self.fatal.store(false, Ordering::Relaxed);

        let (ctrl_tx, ctrl_rx) = crossbeam_channel::unbounded::<RenderCtrl>();
        let (result_tx, result_rx) =
            crossbeam_channel::bounded::<Result<StreamFormat, SinkError>>(1);
        let fatal = Arc::clone(&self.fatal);
        let device_id = self.device_id.clone();
        let buffer_ms = self.buffer_ms;

        let handle = std::thread::Builder::new()
            .name("auvyrix-exclusive-render".into())
            .spawn(move || {
                render_main(device_id, buffer_ms, requested, source, ctrl_rx, result_tx, fatal)
            })
            .map_err(|e| SinkError::Backend(e.to_string()))?;

        // The render thread always replies (or its channel closes if it
        // panicked), so this cannot wait forever on a merely busy device.
        match result_rx.recv() {
            Ok(Ok(negotiated)) => {
                self.ctrl = Some(ctrl_tx);
                self.thread = Some(handle);
                self.negotiated = Some(negotiated);
                // After the device answered, not before: a configured id that
                // no longer resolves fails the start, and naming it then would
                // be naming a device that is not playing anything.
                self.name = endpoint_name(self.device_id.as_deref());
                Ok(negotiated)
            }
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err(SinkError::Backend("the exclusive render thread stopped".into()))
            }
        }
    }

    fn play(&mut self) -> Result<(), SinkError> {
        match &self.ctrl {
            Some(ctrl) => ctrl
                .send(RenderCtrl::Play)
                .map_err(|_| SinkError::Backend("the exclusive render thread has stopped".into())),
            None => Err(SinkError::Backend("play before start".into())),
        }
    }

    fn pause(&mut self) -> Result<(), SinkError> {
        match &self.ctrl {
            Some(ctrl) => {
                let _ = ctrl.send(RenderCtrl::Pause);
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn stop(&mut self) {
        // Dropping the sender disconnects the control channel, which is the
        // render loop's exit signal; joining it here means every WASAPI
        // object is dropped on the thread that created it.
        self.ctrl = None;
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.negotiated = None;
        self.name = None;
    }

    fn current_format(&self) -> Option<StreamFormat> {
        self.negotiated
    }

    fn can_be_bit_perfect(&self) -> bool {
        // Capability only: exclusive mode *can* carry a bit-perfect stream.
        // Whether this stream is one depends on the negotiated depth
        // matching the source and the DSP chain being bypassed.
        true
    }

    fn is_exclusive(&self) -> bool {
        self.negotiated.is_some()
    }

    fn device_name(&self) -> Option<String> {
        self.name.clone()
    }

    fn poll_fatal(&self) -> bool {
        self.fatal.load(Ordering::Relaxed)
    }
}

impl Drop for ExclusiveSink {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Initialise COM (MTA) on the calling thread if it is not initialised
/// already. `S_FALSE` (already MTA) and `RPC_E_CHANGED_MODE` (already STA,
/// calls marshal) are both usable; anything else is logged at debug and the
/// caller proceeds best-effort — the COM call that follows will fail
/// properly if the apartment really is unusable.
pub(super) fn ensure_com() {
    let hr = wasapi::initialize_mta();
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
    if hr.0 != 0 && hr.0 != 1 && hr.0 != RPC_E_CHANGED_MODE {
        tracing::debug!(code = hr.0, "COM initialisation returned an unexpected HRESULT");
    }
}

/// One WASAPI endpoint, as enumerated for [`super::list_devices`].
#[derive(Debug, Clone)]
pub struct WasapiEndpoint {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Enumerate WASAPI render endpoints, or `None` if COM enumeration is
/// unavailable on this thread/machine (the caller falls back to cpal).
pub fn list_devices_wasapi() -> Option<Vec<WasapiEndpoint>> {
    ensure_com();
    let enumerator = DeviceEnumerator::new().ok()?;
    let default_id =
        enumerator.get_default_device(Direction::Render).ok().and_then(|d| d.get_id().ok());
    let collection = enumerator.get_device_collection(Direction::Render).ok()?;
    let count = collection.get_nbr_devices().ok()?;

    let mut out = Vec::new();
    for index in 0..count {
        if let Ok(device) = collection.get_device_at_index(index) {
            if let (Ok(id), Ok(name)) = (device.get_id(), device.get_friendlyname()) {
                let is_default = default_id.as_deref() == Some(id.as_str());
                out.push(WasapiEndpoint { id, name, is_default });
            }
        }
    }
    Some(out)
}

/// Friendly name of the endpoint an exclusive stream opened: the one `id`
/// names, or the system default when the sink was configured without one.
///
/// `None` when COM enumeration is unavailable or the endpoint has gone, which
/// the UI renders as "no device named" rather than as a guess.
fn endpoint_name(id: Option<&str>) -> Option<String> {
    match id {
        Some(id) => resolve_friendly_name(id),
        None => list_devices_wasapi()?.into_iter().find(|e| e.is_default).map(|e| e.name),
    }
}

/// Friendly name for an endpoint ID, used to find the same device through
/// cpal for shared mode.
pub fn resolve_friendly_name(id: &str) -> Option<String> {
    ensure_com();
    let enumerator = DeviceEnumerator::new().ok()?;
    enumerator.get_device(id).ok()?.get_friendlyname().ok()
}

/// Map one of our formats onto a WASAPI wave format.
///
/// "24-bit" is two formats to a driver: 24 valid bits in a 32-bit container
/// (`I24`), which HD Audio drivers list, and three packed bytes (`I24Packed`),
/// which is all that many USB ones do. Neither implies the other, so each is
/// its own candidate.
fn wave_format_for(format: StreamFormat) -> WaveFormat {
    let (store_bits, valid_bits) = match format.format {
        SampleFormat::I16 => (16, 16),
        SampleFormat::I24 => (32, 24),
        SampleFormat::I24Packed => (24, 24),
        SampleFormat::I32 | SampleFormat::F32 => (32, 32),
    };
    WaveFormat::new(
        store_bits,
        valid_bits,
        SampleType::Int,
        format.sample_rate as usize,
        format.channels as usize,
        None,
    )
}

/// The calling thread's place in the multimedia scheduler, given back on drop.
///
/// Without it the render thread competes with every other thread on the
/// machine at normal priority, and a busy moment longer than the device period
/// is heard as a dropout.
struct ProAudioPriority(windows::Win32::Foundation::HANDLE);

impl ProAudioPriority {
    /// `None` when Windows refuses, which costs headroom and not the stream.
    fn claim() -> Option<Self> {
        let mut task = 0u32;
        // SAFETY: a static, terminated string and a local the call writes to.
        let claimed =
            unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &raw mut task) };
        claimed
            .map(Self)
            .map_err(|e| tracing::warn!(error = %e, "no real-time priority for the render thread"))
            .ok()
    }
}

impl Drop for ProAudioPriority {
    fn drop(&mut self) {
        // SAFETY: the handle is from the claim above, on this same thread: the
        // guard is a local of the thread's main function.
        let _ = unsafe { AvRevertMmThreadCharacteristics(self.0) };
    }
}

/// Everything the render loop needs, created on the render thread.
struct StartedStream {
    client: AudioClient,
    render: windows::Win32::Media::Audio::IAudioRenderClient,
    event: wasapi::Handle,
    negotiated: StreamFormat,
}

/// Copy one device buffer's worth of frames from the ring.
///
/// This is the hot path. It allocates nothing, locks nothing, and logs
/// nothing; on underrun `read_full` pads with silence (zero bytes are
/// silence in every format we negotiate).
fn fill_buffer(
    client: &AudioClient,
    render: &windows::Win32::Media::Audio::IAudioRenderClient,
    consumer: &mut Consumer<u8>,
    frame_bytes: usize,
) -> Result<(), SinkError> {
    let frames = client
        .get_available_space_in_frames()
        .map_err(|e| SinkError::Backend(e.to_string()))? as usize;
    if frames == 0 {
        return Ok(());
    }
    let ptr = unsafe { render.GetBuffer(frames as u32) }
        .map_err(|e| SinkError::Backend(e.to_string()))?;
    if ptr.is_null() {
        return Err(SinkError::Backend("device returned a null render buffer".into()));
    }
    // SAFETY: GetBuffer handed us exclusive ownership of `frames *
    // frame_bytes` bytes of device buffer until ReleaseBuffer; the ring
    // consumer only writes into the slice we hand it.
    let buf = unsafe { std::slice::from_raw_parts_mut(ptr, frames * frame_bytes) };
    consumer.read_full(buf);
    unsafe { render.ReleaseBuffer(frames as u32, 0) }
        .map_err(|e| SinkError::Backend(e.to_string()))?;
    Ok(())
}

fn render_main(
    device_id: Option<String>,
    buffer_ms: u32,
    requested: StreamFormat,
    source: Consumer<u8>,
    ctrl_rx: Receiver<RenderCtrl>,
    result_tx: Sender<Result<StreamFormat, SinkError>>,
    fatal: Arc<AtomicBool>,
) {
    ensure_com();

    let started = match start_stream(device_id, buffer_ms, requested) {
        Ok(started) => started,
        Err(e) => {
            let _ = result_tx.send(Err(e));
            return;
        }
    };
    let negotiated = started.negotiated;
    let frame_bytes = negotiated.frame_bytes();

    // Handshake: the engine thread blocks in `start` waiting for this. The
    // bounded channel has room for exactly this one send.
    if result_tx.send(Ok(negotiated)).is_err() {
        return;
    }

    let StartedStream { client, render, event, .. } = started;
    let mut consumer = source;
    let mut playing = false;
    // Claimed before the loop, which must not make calls like this one.
    let _priority = ProAudioPriority::claim();

    loop {
        match ctrl_rx.try_recv() {
            Ok(RenderCtrl::Play) => {
                if !playing {
                    // Fill before starting, so the first period renders
                    // audio rather than the silence padding would give.
                    if fill_buffer(&client, &render, &mut consumer, frame_bytes).is_err() {
                        fatal.store(true, Ordering::Relaxed);
                        break;
                    }
                    if client.start_stream().is_err() {
                        fatal.store(true, Ordering::Relaxed);
                        break;
                    }
                    playing = true;
                }
            }
            Ok(RenderCtrl::Pause) => {
                if playing {
                    let _ = client.stop_stream();
                    playing = false;
                }
            }
            Err(crossbeam_channel::TryRecvError::Disconnected) => break,
            Err(crossbeam_channel::TryRecvError::Empty) => {}
        }

        if playing {
            // Event-driven: only fill when the device signals its buffer
            // was consumed. A timeout just loops back to poll control.
            if event.wait_for_event(100).is_ok()
                && fill_buffer(&client, &render, &mut consumer, frame_bytes).is_err()
            {
                fatal.store(true, Ordering::Relaxed);
                break;
            }
        } else {
            // Stopped: the buffer event does not fire, so the wait timeout
            // is the control-poll interval. This thread is not the output
            // callback, so waiting here cannot underrun the DAC — the
            // device is stopped and rendering nothing.
            let _ = event.wait_for_event(20);
        }
    }

    if playing {
        let _ = client.stop_stream();
    }
    tracing::debug!("exclusive render thread exiting");
}

/// Open and initialise the device, negotiating the format on the way.
/// Runs on the render thread; returns everything the loop needs.
fn start_stream(
    device_id: Option<String>,
    buffer_ms: u32,
    requested: StreamFormat,
) -> Result<StartedStream, SinkError> {
    let enumerator = DeviceEnumerator::new().map_err(|e| SinkError::Backend(e.to_string()))?;
    let device = match &device_id {
        Some(id) => enumerator.get_device(id).map_err(|e| SinkError::Backend(e.to_string()))?,
        None => enumerator
            .get_default_device(Direction::Render)
            .map_err(|e| SinkError::Backend(e.to_string()))?,
    };

    let mut client = device.get_iaudioclient().map_err(|e| SinkError::Backend(e.to_string()))?;

    // --- negotiate: first candidate IsFormatSupported accepts wins ---
    let mut chosen: Option<(WaveFormat, StreamFormat)> = None;
    for candidate in exclusive_candidates(requested) {
        let wave_format = wave_format_for(candidate);
        match client.is_supported_exclusive_with_quirks(&wave_format) {
            Ok(accepted) => {
                tracing::debug!(
                    rate = candidate.sample_rate,
                    channels = candidate.channels,
                    format = ?candidate.format,
                    accepted = %accepted,
                    "exclusive format accepted"
                );
                chosen = Some((accepted, candidate));
                break;
            }
            Err(e) => {
                tracing::debug!(?candidate, error = %e, "exclusive format rejected");
            }
        }
    }
    let (wave_format, negotiated) = chosen.ok_or(SinkError::UnsupportedFormat(requested))?;

    // --- initialise (event-driven, exclusive) ---
    let desired_hns = i64::from(buffer_ms) * 10_000;
    let period_hns = client
        .calculate_aligned_period_near(desired_hns, Some(128), &wave_format)
        .unwrap_or(desired_hns.max(10_000));
    let mode = StreamMode::EventsExclusive { period_hns };
    if let Err(e) = client.initialize_client(&wave_format, Direction::Render, mode, None) {
        // AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED recovery, per the WASAPI docs:
        // the failed client reports the next aligned buffer size; retry
        // once on a fresh client with the matching period.
        const BUFFER_SIZE_NOT_ALIGNED: i32 = 0x8889_0008u32 as i32;
        let code = match &e {
            wasapi::WasapiError::Windows(w) => w.code().0,
            _ => 0,
        };
        if code != BUFFER_SIZE_NOT_ALIGNED {
            return Err(SinkError::Backend(e.to_string()));
        }
        let aligned_frames =
            client.get_buffer_size().map_err(|e| SinkError::Backend(e.to_string()))?;
        let aligned_period =
            wasapi::calculate_period_100ns(aligned_frames as i64, negotiated.sample_rate as i64);
        client = device.get_iaudioclient().map_err(|e| SinkError::Backend(e.to_string()))?;
        let mode = StreamMode::EventsExclusive { period_hns: aligned_period };
        client
            .initialize_client(&wave_format, Direction::Render, mode, None)
            .map_err(|e| SinkError::Backend(e.to_string()))?;
    }

    let event = client.set_get_eventhandle().map_err(|e| SinkError::Backend(e.to_string()))?;

    // Raw render client, not the crate's write helper, so the hot path is
    // GetBuffer/read_full/ReleaseBuffer with no staging copy and no
    // logging between them.
    let render = {
        unsafe {
            client
                .as_iaudioclient()
                .GetService::<windows::Win32::Media::Audio::IAudioRenderClient>()
        }
        .map_err(|e| SinkError::Backend(e.to_string()))?
    };

    tracing::info!(
        rate = negotiated.sample_rate,
        channels = negotiated.channels,
        format = ?negotiated.format,
        buffer_ms,
        "exclusive stream open"
    );

    Ok(StartedStream { client, render, event, negotiated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_formats_describe_our_containers() {
        let i16 = wave_format_for(StreamFormat::new(44_100, 2, SampleFormat::I16));
        assert_eq!(i16.get_bitspersample(), 16);
        assert_eq!(i16.get_validbitspersample(), 16);
        assert_eq!(i16.get_blockalign(), 4, "2 channels x 2 bytes");

        let i24 = wave_format_for(StreamFormat::new(96_000, 2, SampleFormat::I24));
        assert_eq!(i24.get_bitspersample(), 32, "24 valid bits ride in a 32-bit container");
        assert_eq!(i24.get_validbitspersample(), 24);
        assert_eq!(i24.get_blockalign(), 8, "2 channels x 4 bytes");

        let packed = wave_format_for(StreamFormat::new(96_000, 2, SampleFormat::I24Packed));
        assert_eq!(packed.get_bitspersample(), 24);
        assert_eq!(packed.get_validbitspersample(), 24);
        assert_eq!(packed.get_blockalign(), 6, "2 channels x 3 bytes");

        let i32 = wave_format_for(StreamFormat::new(48_000, 2, SampleFormat::I32));
        assert_eq!(i32.get_validbitspersample(), 32);
        assert!(matches!(i32.get_subformat(), Ok(SampleType::Int)));
    }

    #[test]
    fn buffer_size_is_clamped_to_the_offered_range() {
        let sink = ExclusiveSink::new(None, 0);
        assert_eq!(sink.buffer_ms, MIN_BUFFER_MS);
        let sink = ExclusiveSink::new(None, 99_999);
        assert_eq!(sink.buffer_ms, MAX_BUFFER_MS);
    }

    /// **Hardware-dependent, non-seizing.** Probes `IsFormatSupported` for
    /// the default endpoint without opening an exclusive stream. Skipped
    /// unless `AUVYRIX_EXCLUSIVE_PROBE=1`, so CI never touches COM audio.
    #[test]
    fn probes_exclusive_formats_on_the_default_device() {
        if std::env::var_os("AUVYRIX_EXCLUSIVE_PROBE").is_none() {
            eprintln!("AUVYRIX_EXCLUSIVE_PROBE not set; skipping");
            return;
        }
        ensure_com();
        let endpoints = list_devices_wasapi().expect("WASAPI enumeration");
        eprintln!("{} WASAPI render endpoints", endpoints.len());
        for e in &endpoints {
            eprintln!("  {}{} {}", if e.is_default { "*" } else { " " }, e.id, e.name);
        }
        assert!(endpoints.iter().any(|e| e.is_default), "no default render device");

        let enumerator = DeviceEnumerator::new().expect("enumerator");
        let device = enumerator.get_default_device(Direction::Render).expect("default device");
        let client = device.get_iaudioclient().expect("audio client");
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for format in
                [SampleFormat::I16, SampleFormat::I24, SampleFormat::I24Packed, SampleFormat::I32]
            {
                let candidate = StreamFormat::new(rate, 2, format);
                let ok =
                    client.is_supported_exclusive_with_quirks(&wave_format_for(candidate)).is_ok();
                eprintln!(
                    "  {rate} Hz stereo {format:?}: {}",
                    if ok { "accepted" } else { "rejected" }
                );
            }
        }
    }

    /// **Hardware-dependent.** Opens the default endpoint exclusively,
    /// renders silence for a few periods, and releases it. No audible
    /// output (the ring stays empty, so every period is silence). Skipped
    /// unless `AUVYRIX_EXCLUSIVE_TEST=1`.
    #[test]
    fn opens_renders_silence_and_releases() {
        if std::env::var_os("AUVYRIX_EXCLUSIVE_TEST").is_none() {
            eprintln!("AUVYRIX_EXCLUSIVE_TEST not set; skipping");
            return;
        }
        let (_producer, consumer) = crate::audio::ring::ring::<u8>(8192);
        let mut sink = ExclusiveSink::new(None, 50);
        let negotiated = sink
            .start(StreamFormat::new(48_000, 2, SampleFormat::I16), consumer)
            .expect("opening exclusive stream");
        eprintln!("negotiated {negotiated:?}");
        assert_eq!(negotiated.sample_rate, 48_000, "rate must not be negotiated away");
        assert!(negotiated.format.is_integer());
        assert!(sink.is_exclusive());

        sink.play().expect("playing silence");
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!sink.poll_fatal(), "render thread reported a fatal error");
        sink.pause().expect("pausing");
        std::thread::sleep(std::time::Duration::from_millis(100));
        sink.stop();
    }
}
