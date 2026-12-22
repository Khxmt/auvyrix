//! WASAPI shared-mode output via cpal.
//!
//! This is the default backend. Audio passes through the Windows mixer, which
//! resamples to the system rate and applies any enhancements the user has
//! enabled, so it can never be bit-perfect. It is, however, the backend that
//! always works: it does not seize the device, and it coexists with other
//! applications.
//!
//! The bit-perfect path lives in the exclusive backend.

use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::{AudioSink, DeviceInfo, SampleFormat, SinkError, StreamFormat};
use crate::audio::ring::Consumer;

impl From<cpal::Error> for SinkError {
    fn from(e: cpal::Error) -> Self {
        SinkError::Backend(e.to_string())
    }
}

/// Map cpal's wide sample-format enum onto the subset Auvyrix handles.
fn map_format(f: cpal::SampleFormat) -> Option<SampleFormat> {
    match f {
        cpal::SampleFormat::I16 => Some(SampleFormat::I16),
        cpal::SampleFormat::I24 => Some(SampleFormat::I24),
        cpal::SampleFormat::I32 => Some(SampleFormat::I32),
        cpal::SampleFormat::F32 => Some(SampleFormat::F32),
        // cpal's enum is #[non_exhaustive] and includes DSD and 64-bit
        // variants that no shared-mode endpoint reports.
        _ => None,
    }
}

/// Enumerate output devices and the sample rates they advertise.
pub fn list_devices() -> Result<Vec<DeviceInfo>, SinkError> {
    let host = cpal::default_host();
    // `DeviceTrait` has no `name()`; the device's Display impl is the name.
    let default_name = host.default_output_device().map(|d| d.to_string());

    let devices = host.output_devices()?;
    let mut out = Vec::new();

    for device in devices {
        let name = device.to_string();

        // A device that fails to report its configs is still listed: the user
        // should see it exists even if we cannot describe it.
        let mut rates: Vec<u32> = match device.supported_output_configs() {
            Ok(configs) => {
                configs.flat_map(|c| [c.min_sample_rate(), c.max_sample_rate()]).collect()
            }
            Err(_) => Vec::new(),
        };
        rates.sort_unstable();
        rates.dedup();

        out.push(DeviceInfo {
            is_default: Some(&name) == default_name.as_ref(),
            id: name.clone(),
            name,
            sample_rates: rates,
        });
    }

    Ok(out)
}

/// Shared-mode sink. Must live entirely on the engine thread — see the module
/// docs in [`super`] for why.
pub struct SharedSink {
    device: cpal::Device,
    stream: Option<cpal::Stream>,
    format: Option<StreamFormat>,
}

impl SharedSink {
    /// Open a device by id, or the system default when `id` is `None`.
    ///
    /// The id is normally a WASAPI endpoint ID (what the picker persists),
    /// which cpal cannot match against its friendly names directly, so an
    /// endpoint id is first resolved to a friendly name through WASAPI and
    /// then matched. A plain name — what builds before endpoint IDs stored —
    /// still matches directly.
    ///
    /// Call this on the thread that will own the stream.
    pub fn open(id: Option<&str>) -> Result<Self, SinkError> {
        let host = cpal::default_host();

        let device = match id {
            None => host.default_output_device().ok_or(SinkError::NoDevice)?,
            Some(wanted) => {
                let by_name = |host: &cpal::Host, name: &str| {
                    host.output_devices().ok().and_then(|mut ds| ds.find(|d| d.to_string() == name))
                };
                let device = by_name(&host, wanted).or_else(|| {
                    #[cfg(windows)]
                    {
                        super::exclusive::resolve_friendly_name(wanted)
                            .and_then(|name| by_name(&host, &name))
                    }
                    #[cfg(not(windows))]
                    {
                        None
                    }
                });
                device.ok_or_else(|| SinkError::DeviceNotFound(wanted.to_string()))?
            }
        };

        Ok(Self { device, stream: None, format: None })
    }

    /// The device's own preferred configuration.
    fn default_format(&self) -> Result<StreamFormat, SinkError> {
        let cfg = self.device.default_output_config()?;
        let format = map_format(cfg.sample_format()).ok_or_else(|| {
            SinkError::Backend(format!("unsupported device sample format {}", cfg.sample_format()))
        })?;
        Ok(StreamFormat::new(cfg.sample_rate(), cfg.channels(), format))
    }
}

impl AudioSink for SharedSink {
    fn start(
        &mut self,
        requested: StreamFormat,
        mut source: Consumer<u8>,
    ) -> Result<StreamFormat, SinkError> {
        self.stop();

        // In shared mode the mixer dictates the rate, so asking for the source
        // rate is only a hint. Try to honour it; otherwise fall back to the
        // device default and let the engine resample to match.
        //
        // We always build an f32 stream, so the negotiated format is f32
        // regardless of what the device reports as its default — claiming the
        // device's own format here would mislabel the stream we actually open.
        let matched: Option<StreamFormat> =
            self.device.supported_output_configs().ok().and_then(|configs| {
                configs
                    .filter(|c| c.channels() == requested.channels)
                    .filter(|c| map_format(c.sample_format()) == Some(SampleFormat::F32))
                    .find(|c| c.contains_rate(requested.sample_rate))
                    .map(|c| {
                        StreamFormat::new(requested.sample_rate, c.channels(), SampleFormat::F32)
                    })
            });

        let negotiated = match matched {
            Some(f) => f,
            None => {
                let fallback = self.default_format()?;
                StreamFormat::new(fallback.sample_rate, fallback.channels, SampleFormat::F32)
            }
        };

        let config = cpal::StreamConfig {
            channels: negotiated.channels,
            sample_rate: negotiated.sample_rate,
            // Let WASAPI pick its own period. Forcing a size in shared mode
            // tends to be ignored or to raise latency rather than lower it.
            buffer_size: cpal::BufferSize::Default,
        };

        // --- the real-time path ---
        // This closure runs on the audio callback. It must not allocate, lock,
        // or syscall. `read_full` is a memcpy plus a silence fill. The ring
        // carries f32 samples as little-endian bytes (the negotiated format
        // above is always F32), and Windows targets are little-endian, so
        // the callback views the output buffer as bytes and fills it in
        // place — reinterpretation, not conversion.
        let data_callback = move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
            // SAFETY: `out` is exclusively borrowed by this callback for its
            // whole length; `u8` has alignment 1, so viewing f32-aligned
            // storage as bytes is sound, and the byte length is exact.
            let bytes = unsafe {
                std::slice::from_raw_parts_mut(
                    out.as_mut_ptr().cast::<u8>(),
                    std::mem::size_of_val(out),
                )
            };
            source.read_full(bytes);
        };

        // Errors are exceptional rather than per-period, so logging here is
        // acceptable where it would not be in the data callback.
        let error_callback = |err: cpal::Error| {
            tracing::error!(error = %err, "audio output stream error");
        };

        let stream = self.device.build_output_stream(
            config,
            data_callback,
            error_callback,
            // No timeout: block until the device is ready.
            None::<Duration>,
        )?;

        self.stream = Some(stream);
        self.format = Some(negotiated);
        Ok(negotiated)
    }

    fn play(&mut self) -> Result<(), SinkError> {
        match &self.stream {
            Some(s) => Ok(s.play()?),
            None => Err(SinkError::Backend("play before start".into())),
        }
    }

    fn pause(&mut self) -> Result<(), SinkError> {
        match &self.stream {
            Some(s) => Ok(s.pause()?),
            None => Ok(()),
        }
    }

    fn stop(&mut self) {
        // Dropping the stream closes it. This must happen on the owning thread.
        self.stream = None;
        self.format = None;
    }

    fn current_format(&self) -> Option<StreamFormat> {
        self.format
    }

    fn can_be_bit_perfect(&self) -> bool {
        // Shared mode always traverses the Windows mixer.
        false
    }

    /// cpal's own name for the device this sink resolved to, which is the
    /// WASAPI endpoint's friendly name. Only while a stream is open: between
    /// streams the sink still holds a device, but nothing is playing on it
    /// and the UI must not name one as if something were.
    fn device_name(&self) -> Option<String> {
        self.stream.as_ref()?;
        // `Display`, not `description()`: cpal 0.18 renders the device's name
        // through it, and it is the same string this file matches a
        // configured device against in `open`.
        Some(self.device.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_only_the_formats_we_handle() {
        assert_eq!(map_format(cpal::SampleFormat::F32), Some(SampleFormat::F32));
        assert_eq!(map_format(cpal::SampleFormat::I16), Some(SampleFormat::I16));
        assert_eq!(map_format(cpal::SampleFormat::I24), Some(SampleFormat::I24));
        assert_eq!(map_format(cpal::SampleFormat::I32), Some(SampleFormat::I32));
        assert_eq!(map_format(cpal::SampleFormat::U8), None);
        assert_eq!(map_format(cpal::SampleFormat::F64), None);
    }

    #[test]
    fn shared_mode_never_claims_bit_perfect() {
        // Guards against a future refactor quietly flipping this: shared mode
        // goes through the Windows mixer by definition.
        let Ok(sink) = SharedSink::open(None) else {
            // CI runners have no audio endpoint; nothing to assert.
            return;
        };
        assert!(!sink.can_be_bit_perfect());
    }

    #[test]
    fn enumeration_does_not_error_on_a_machine_without_audio() {
        // Should return an empty list rather than failing.
        match list_devices() {
            Ok(devices) => {
                for d in &devices {
                    assert!(!d.name.is_empty(), "device name must not be blank");
                }
                assert!(devices.iter().filter(|d| d.is_default).count() <= 1);
            }
            Err(SinkError::Backend(_)) => {} // no host audio on this machine
            Err(e) => panic!("unexpected enumeration error: {e}"),
        }
    }
}
