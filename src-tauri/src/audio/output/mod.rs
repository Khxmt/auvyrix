//! Audio output backends.
//!
//! Every backend implements [`AudioSink`], which keeps them swappable and lets
//! the null test substitute a file writer for a real device.
//!
//! | Backend | Use | Bit-perfect |
//! |---|---|---|
//! | [`shared`] (cpal → WASAPI shared) | default | no, goes through the Windows mixer |
//! | `exclusive` (Windows, opt-in) | opt-in | yes, when conditions hold |
//! | `file` | tests only | n/a — it is the test |
//!
//! ## Samples travel as device-format bytes
//!
//! The ring carries **bytes already encoded in the negotiated device format**,
//! not `f32`. The engine thread does every conversion — decode, channel map,
//! resample, gain, and the final encode to i16/i24-in-32/i32/f32 — before a
//! sample enters the ring. A sink's callback or render loop then does exactly
//! one thing: copy bytes. That keeps the real-time path free of float
//! conversions, allocations, and locks by construction, and it is what makes
//! an integer pass-through possible at all: a 32-bit integer sample that has
//! been through `f32` has already lost its low eight bits.
//!
//! ## Thread affinity
//!
//! [`AudioSink`] is deliberately **not** `Send`. On Windows a cpal stream owns
//! COM state bound to the thread that created it, so a sink must be opened,
//! used, and dropped on one thread — the engine thread. The exclusive backend
//! is the exception in shape but not in rule: it is *created* on the engine
//! thread, and the WASAPI objects it creates live on its own render thread,
//! which it spawns and joins itself. Device *enumeration*
//! is separate ([`list_devices`]) and returns plain data, so the UI can query
//! it from any thread.

#[cfg(windows)]
pub mod endpoint_volume;
#[cfg(windows)]
pub mod exclusive;
pub mod file;
pub mod shared;

use serde::{Deserialize, Serialize};

use super::dither::Dither;
use super::ring::Consumer;

/// Sample formats Auvyrix can hand to a device.
///
/// Narrower than cpal's 15-variant enum: these are the formats a lossless
/// player actually encounters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SampleFormat {
    I16,
    /// 24 significant bits in 32 bits of storage.
    I24,
    /// 24 bits in three bytes. The same samples as [`I24`](Self::I24) without
    /// the padding, and the only 24-bit layout some USB drivers accept.
    I24Packed,
    I32,
    F32,
}

impl SampleFormat {
    /// Significant bits per sample.
    pub fn bits(self) -> u32 {
        match self {
            Self::I16 => 16,
            Self::I24 | Self::I24Packed => 24,
            Self::I32 | Self::F32 => 32,
        }
    }

    /// True for the integer formats that can carry a bit-perfect stream.
    ///
    /// `F32` cannot: converting integer source samples to float and back is not
    /// guaranteed to round-trip exactly.
    pub fn is_integer(self) -> bool {
        !matches!(self, Self::F32)
    }
}

/// A concrete stream format: what the device is actually opened at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub format: SampleFormat,
}

impl StreamFormat {
    pub fn new(sample_rate: u32, channels: u16, format: SampleFormat) -> Self {
        Self { sample_rate, channels, format }
    }

    /// Bytes one frame (one sample per channel) occupies.
    pub fn frame_bytes(&self) -> usize {
        let per_sample = match self.format {
            SampleFormat::I16 => 2,
            SampleFormat::I24Packed => 3,
            SampleFormat::I24 | SampleFormat::I32 | SampleFormat::F32 => 4,
        };
        per_sample * self.channels as usize
    }
}

/// An output device as shown in the UI device picker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Stable-enough handle used to reopen this device.
    ///
    /// On Windows this is the WASAPI endpoint ID (`{0.0.0.00000000}.{...}`),
    /// which survives friendly-name renames and disambiguates identical names.
    /// Where WASAPI enumeration is unavailable it falls back to the device
    /// name, which is also what older builds persisted.
    pub id: String,
    pub name: String,
    pub is_default: bool,
    /// Sample rates the device advertises, for the picker's detail line.
    pub sample_rates: Vec<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum SinkError {
    #[error("no output device available")]
    NoDevice,
    #[error("output device '{0}' not found")]
    DeviceNotFound(String),
    #[error("device does not support {0:?}")]
    UnsupportedFormat(StreamFormat),
    #[error("audio backend error: {0}")]
    Backend(String),
}

/// A destination for device-format bytes.
///
/// Implementations must guarantee that their data callback (or render loop)
/// performs no allocation, takes no lock, and makes no syscall: it copies
/// bytes from the ring to the device and nothing else. See `CONTRIBUTING.md`.
pub trait AudioSink {
    /// Open the device and attach `source` as the sample supply.
    ///
    /// `requested` is a hint at the format the engine wants — for an integer
    /// source in exclusive mode it is the source's exact format. Returns the
    /// format actually negotiated, which may differ from the request: in
    /// shared mode the mixer dictates the rate, and in exclusive mode the
    /// device may only accept a wider integer format. The caller must
    /// encode to the *returned* format.
    fn start(
        &mut self,
        requested: StreamFormat,
        source: Consumer<u8>,
    ) -> Result<StreamFormat, SinkError>;

    /// Begin pulling from the source. Streams open paused.
    fn play(&mut self) -> Result<(), SinkError>;

    /// Stop pulling without tearing the stream down.
    fn pause(&mut self) -> Result<(), SinkError>;

    /// Close the stream and release the device.
    fn stop(&mut self);

    /// The negotiated format, or `None` when not started.
    fn current_format(&self) -> Option<StreamFormat>;

    /// Whether this sink can carry a bit-perfect stream *at all*.
    ///
    /// This is a property of the backend, not a claim about the current
    /// stream. The engine decides the actual bit-perfect status by also
    /// checking that the DSP chain is bypassed and the format matched the
    /// source exactly.
    fn can_be_bit_perfect(&self) -> bool;

    /// Whether this sink is currently engaged in exclusive mode.
    ///
    /// Distinct from [`Self::can_be_bit_perfect`]: the file sink can carry a
    /// bit-perfect stream for the null test but is not an exclusive device,
    /// and an exclusive sink reports `true` here even when it negotiated a
    /// wider format than the source (which is exclusive, but not
    /// bit-perfect).
    fn is_exclusive(&self) -> bool {
        false
    }

    /// Friendly name of the device this sink has open, `None` when nothing
    /// is open or the backend cannot name it.
    ///
    /// The device that answered, not the one that was requested: a sink opens
    /// the system default when the configured id is gone, and the engine
    /// falls back from exclusive to shared on the way. A UI that showed the
    /// requested device would be most wrong exactly when the user is trying
    /// to find out what happened.
    fn device_name(&self) -> Option<String> {
        None
    }

    /// Whether the render path has failed fatally since the last start.
    ///
    /// Checked by the engine on its tick, never on the callback. A WASAPI
    /// device that is invalidated mid-playback (unplugged, format changed by
    /// another application) surfaces here rather than as silence forever.
    fn poll_fatal(&self) -> bool {
        false
    }
}

/// A volume control that belongs to the device, behind the samples rather than
/// in them. See `endpoint_volume`.
pub trait DeviceLevel {
    /// Which endpoint this is the control of.
    fn id(&self) -> &str;

    /// Where it stands, 0 to 1, with a muted device at 0. `None` once the
    /// device has gone.
    fn level(&self) -> Option<f32>;

    /// Set it, 0 to 1. Zero mutes.
    fn set_level(&mut self, level: f32);

    /// Move it by some decibels, as far as its range goes.
    fn shift_db(&mut self, by: f32);
}

/// Where the engine gets a [`DeviceLevel`] from: the device of this id, or the
/// default one. A function so that a test can bring its own, and never turn
/// the volume of the machine it runs on.
pub type LevelSource = fn(Option<&str>) -> Option<Box<dyn DeviceLevel>>;

/// The hardware volume of an output device, `None` if it has none.
pub fn device_level(id: Option<&str>) -> Option<Box<dyn DeviceLevel>> {
    #[cfg(windows)]
    {
        endpoint_volume::EndpointVolume::open(id).map(|level| Box::new(level) as _)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        None
    }
}

/// `level` moved by some decibels and kept in its range. Anything that is not
/// a number leaves it where it was: the result goes to an amplifier.
pub fn shifted_db(level: f32, by: f32, min: f32, max: f32) -> f32 {
    let wanted = level + by;
    if wanted.is_finite() && min <= max {
        wanted.clamp(min, max)
    } else {
        level
    }
}

/// The narrowest integer [`SampleFormat`] that holds `bits` significant bits.
///
/// Depth 20 (a legal FLAC depth) maps to `I24`: the sample is left-justified
/// in the wider container, which preserves its value exactly — it is simply
/// not the *exact* depth, so the engine will not call it bit-perfect.
pub fn smallest_format_for_bits(bits: u32) -> SampleFormat {
    if bits <= 16 {
        SampleFormat::I16
    } else if bits <= 24 {
        SampleFormat::I24
    } else {
        SampleFormat::I32
    }
}

/// Exclusive-mode formats to try for `requested`, most preferred first.
///
/// The sample rate and channel count are never negotiated away — changing
/// either would resample or remap, and neither is a pass-through. What may
/// change is the integer width, and only upward: widening a left-justified
/// sample preserves its value, narrowing would discard bits. A float request
/// (a lossy source has no native depth to preserve) tries the integer
/// formats widest first.
///
/// Wherever 24 bits is tried it is tried in both layouts, padded and packed.
/// They carry the same samples, and a driver that takes only one of them does
/// not say which.
pub fn exclusive_candidates(requested: StreamFormat) -> Vec<StreamFormat> {
    let order: &[SampleFormat] = match requested.format {
        SampleFormat::F32 => {
            &[SampleFormat::I32, SampleFormat::I24, SampleFormat::I24Packed, SampleFormat::I16]
        }
        SampleFormat::I16 => {
            &[SampleFormat::I16, SampleFormat::I24, SampleFormat::I24Packed, SampleFormat::I32]
        }
        SampleFormat::I24 | SampleFormat::I24Packed => {
            &[SampleFormat::I24, SampleFormat::I24Packed, SampleFormat::I32]
        }
        SampleFormat::I32 => &[SampleFormat::I32],
    };
    order.iter().map(|&f| StreamFormat::new(requested.sample_rate, requested.channels, f)).collect()
}

/// Convert an MSB-aligned `i32` sample to `f32` in `[-1, 1)`.
///
/// The integer pipeline's `i32` values are left-justified (a 16-bit sample
/// occupies the top 16 bits), so full scale is `2^31`. Going through `f64`
/// matches Symphonia's own conversion and avoids a double rounding.
pub fn i32_to_f32(v: i32) -> f32 {
    (f64::from(v) / 2_147_483_648.0) as f32
}

/// Encode MSB-aligned `i32` samples as little-endian device bytes.
///
/// `out` is cleared first. This is the integer pass-through: for the format
/// that matches the source depth it is a pure narrowing of the storage —
/// `I16` keeps the top two bytes, `I24` keeps the whole 32-bit word (24
/// significant bits left-justified in a 32-bit container, which is the
/// layout WASAPI describes with `wValidBitsPerSample = 24`), `I24Packed` keeps
/// the top three bytes of it, `I32` keeps everything including the low bits a
/// float round-trip would have lost.
pub fn encode_i32_into(src: &[i32], format: SampleFormat, out: &mut Vec<u8>) {
    out.clear();
    match format {
        SampleFormat::I16 => {
            out.reserve(src.len() * 2);
            for &v in src {
                out.extend_from_slice(&((v >> 16) as i16).to_le_bytes());
            }
        }
        SampleFormat::I24Packed => {
            out.reserve(src.len() * 3);
            for &v in src {
                out.extend_from_slice(&v.to_le_bytes()[1..]);
            }
        }
        SampleFormat::I24 | SampleFormat::I32 => {
            out.reserve(src.len() * 4);
            for &v in src {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::F32 => {
            out.reserve(src.len() * 4);
            for &v in src {
                out.extend_from_slice(&i32_to_f32(v).to_le_bytes());
            }
        }
    }
}

/// Encode `f32` samples in `[-1, 1]` as little-endian device bytes.
///
/// `out` is cleared first. Float sources (lossy codecs, float WAV) and any
/// block that went through the float chain land here, so nothing that arrives
/// is still the file's own integer samples: those take [`encode_i32_into`].
///
/// 16 bits is dithered, except for a block that is all zeros, which stays
/// silent. 24 is only rounded: its last step is below what any converter
/// resolves, and `f32` has no more bits than that to give.
pub fn encode_f32_into(src: &[f32], format: SampleFormat, dither: &mut Dither, out: &mut Vec<u8>) {
    /// The nearest 24-bit value, left-justified in 32.
    fn i24(sample: f32) -> i32 {
        let value = (f64::from(sample) * 8_388_608.0).round();
        (value.clamp(-8_388_608.0, 8_388_607.0) as i32) << 8
    }

    out.clear();
    match format {
        SampleFormat::I16 => {
            out.reserve(src.len() * 2);
            let silent = src.iter().all(|&s| s == 0.0);
            for &s in src {
                let v = if silent { 0 } else { dither.to_i16(s) };
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::I24 => {
            out.reserve(src.len() * 4);
            for &s in src {
                out.extend_from_slice(&i24(s).to_le_bytes());
            }
        }
        SampleFormat::I24Packed => {
            out.reserve(src.len() * 3);
            for &s in src {
                out.extend_from_slice(&i24(s).to_le_bytes()[1..]);
            }
        }
        SampleFormat::I32 => {
            out.reserve(src.len() * 4);
            for &s in src {
                let v = (f64::from(s.clamp(-1.0, 1.0)) * 2_147_483_648.0) as i32;
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::F32 => {
            out.reserve(src.len() * 4);
            for &s in src {
                out.extend_from_slice(&s.clamp(-1.0, 1.0).to_le_bytes());
            }
        }
    }
}

/// Enumerate output devices. Safe to call from any thread.
pub fn list_devices() -> Result<Vec<DeviceInfo>, SinkError> {
    let mut devices = shared::list_devices()?;

    // cpal reports friendly names but no stable endpoint ID, and those names
    // are neither unique nor rename-proof. On Windows, replace each cpal
    // entry's id with the WASAPI endpoint ID of the endpoint of the same
    // name, so the id the settings file persists (and the exclusive backend
    // reopens by) survives a rename. A device WASAPI cannot describe keeps
    // its name as its id, which is what older builds stored.
    #[cfg(windows)]
    if let Some(wasapi_devices) = exclusive::list_devices_wasapi() {
        for device in &mut devices {
            if let Some(endpoint) = wasapi_devices.iter().find(|e| e.name == device.name) {
                device.id = endpoint.id.clone();
                device.is_default = endpoint.is_default;
            }
        }
        // Endpoints cpal missed entirely (it can fail on a device WASAPI
        // lists) are still real choices for the picker.
        for endpoint in wasapi_devices {
            if !devices.iter().any(|d| d.id == endpoint.id) {
                devices.push(DeviceInfo {
                    id: endpoint.id,
                    name: endpoint.name,
                    is_default: endpoint.is_default,
                    sample_rates: Vec::new(),
                });
            }
        }
    }

    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_bytes_accounts_for_channels_and_width() {
        assert_eq!(StreamFormat::new(44_100, 2, SampleFormat::I16).frame_bytes(), 4);
        assert_eq!(StreamFormat::new(44_100, 2, SampleFormat::I32).frame_bytes(), 8);
        // I24 is padded to 4 bytes of storage, not packed into 3.
        assert_eq!(StreamFormat::new(96_000, 2, SampleFormat::I24).frame_bytes(), 8);
        // The packed one is.
        assert_eq!(StreamFormat::new(96_000, 2, SampleFormat::I24Packed).frame_bytes(), 6);
        assert_eq!(StreamFormat::new(48_000, 6, SampleFormat::F32).frame_bytes(), 24);
    }

    #[test]
    fn only_integer_formats_can_be_bit_perfect() {
        assert!(SampleFormat::I16.is_integer());
        assert!(SampleFormat::I24.is_integer());
        assert!(SampleFormat::I24Packed.is_integer());
        assert!(SampleFormat::I32.is_integer());
        assert!(!SampleFormat::F32.is_integer(), "float cannot round-trip integer samples exactly");
    }

    #[test]
    fn bit_depth_reports_significant_bits_not_storage() {
        assert_eq!(SampleFormat::I24.bits(), 24, "I24 is 24 significant bits in 32 of storage");
        assert_eq!(SampleFormat::I16.bits(), 16);
        assert_eq!(SampleFormat::I32.bits(), 32);
    }

    #[test]
    fn i32_encoding_is_exact_at_every_integer_width() {
        // MSB-aligned values, the way the decoder hands them over: a 16-bit
        // sample in the top bits, a 32-bit sample using all of them — low
        // bits included, which is exactly what a float round-trip destroys.
        let samples = [0i32, 1 << 16, -1 << 16, i32::MAX, i32::MIN, 0x1234_5678, -0x0fed_cba9];
        let mut out = Vec::new();

        encode_i32_into(&samples, SampleFormat::I32, &mut out);
        let decoded: Vec<i32> =
            out.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(decoded, samples, "I32 must be the identity");

        encode_i32_into(&samples, SampleFormat::I16, &mut out);
        let decoded: Vec<i16> =
            out.chunks_exact(2).map(|c| i16::from_le_bytes(c.try_into().unwrap())).collect();
        let expected: Vec<i16> = samples.iter().map(|&v| (v >> 16) as i16).collect();
        assert_eq!(decoded, expected);

        encode_i32_into(&samples, SampleFormat::I24, &mut out);
        assert_eq!(out.len(), samples.len() * 4, "I24 is 24 valid bits in a 32-bit container");
        let decoded: Vec<i32> =
            out.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(decoded, samples, "the I24 container word is the MSB-aligned i32");

        encode_i32_into(&samples, SampleFormat::I24Packed, &mut out);
        assert_eq!(out.len(), samples.len() * 3);
        let decoded: Vec<i32> =
            out.chunks_exact(3).map(|c| i32::from_le_bytes([0, c[0], c[1], c[2]])).collect();
        let expected: Vec<i32> = samples.iter().map(|&v| v & !0xFF).collect();
        assert_eq!(decoded, expected, "packed is the top 24 bits and nothing else");
    }

    #[test]
    fn i16_samples_survive_widening_to_i32_and_back() {
        // The 16-bit null-test property, at unit scale: every i16 value a
        // decoder can produce, widened the way FLAC/PCM decoding does
        // (<<16), encoded for an I16 device, must be the original bytes.
        let values: Vec<i16> = [0, 1, -1, 32767, -32768, 12345, -22222].into_iter().collect();
        let widened: Vec<i32> = values.iter().map(|&v| i32::from(v) << 16).collect();

        let mut out = Vec::new();
        encode_i32_into(&widened, SampleFormat::I16, &mut out);

        let mut expected = Vec::new();
        for v in &values {
            expected.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(out, expected);
    }

    #[test]
    fn f32_encoding_clamps_and_scales() {
        let mut dither = Dither::default();
        let mut out = Vec::new();
        encode_f32_into(&[0.0, 1.0, -1.0, 2.0, -2.0], SampleFormat::I16, &mut dither, &mut out);
        let decoded: Vec<i32> = out
            .chunks_exact(2)
            .map(|c| i32::from(i16::from_le_bytes(c.try_into().unwrap())))
            .collect();
        for (got, want) in decoded.iter().zip([0, 32767, -32768, 32767, -32768]) {
            assert!((got - want).abs() <= 1, "{got} is more than a step from {want}");
        }

        for (format, bytes) in [(SampleFormat::I24, 4), (SampleFormat::I24Packed, 3)] {
            encode_f32_into(&[0.0, 0.5, -0.5, 1.0, -2.0], format, &mut dither, &mut out);
            let decoded: Vec<i32> = out
                .chunks_exact(bytes)
                .map(|c| i32::from_le_bytes([0, c[bytes - 3], c[bytes - 2], c[bytes - 1]]) >> 8)
                .collect();
            assert_eq!(decoded, [0, 1 << 22, -(1 << 22), 8_388_607, -8_388_608], "{format:?}");
        }

        encode_f32_into(&[0.5, -0.5], SampleFormat::F32, &mut dither, &mut out);
        assert_eq!(out, [0.5f32.to_le_bytes(), (-0.5f32).to_le_bytes()].concat());
    }

    #[test]
    fn a_device_level_moves_within_its_range() {
        assert_eq!(shifted_db(-6.0, -2.5, -65.0, 0.0), -8.5);
        assert_eq!(shifted_db(-6.0, 20.0, -65.0, 0.0), 0.0, "never past the top");
        assert_eq!(shifted_db(-60.0, -20.0, -65.0, 0.0), -65.0);
        assert_eq!(shifted_db(-6.0, f32::INFINITY, -65.0, 0.0), -6.0, "not a level");
        assert_eq!(shifted_db(-6.0, f32::NAN, -65.0, 0.0), -6.0);
    }

    #[test]
    fn silence_is_not_given_a_hiss() {
        let mut out = Vec::new();
        encode_f32_into(&[0.0; 512], SampleFormat::I16, &mut Dither::default(), &mut out);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn candidates_try_exact_first_and_only_widen() {
        let req = StreamFormat::new(44_100, 2, SampleFormat::I16);
        let got: Vec<SampleFormat> = exclusive_candidates(req).iter().map(|f| f.format).collect();
        assert_eq!(
            got,
            [SampleFormat::I16, SampleFormat::I24, SampleFormat::I24Packed, SampleFormat::I32]
        );

        let req = StreamFormat::new(96_000, 2, SampleFormat::I32);
        let got = exclusive_candidates(req);
        assert_eq!(got.len(), 1, "narrowing a 32-bit source is never offered");
        assert_eq!(got[0].format, SampleFormat::I32);

        let req = StreamFormat::new(48_000, 2, SampleFormat::F32);
        let got: Vec<SampleFormat> = exclusive_candidates(req).iter().map(|f| f.format).collect();
        assert_eq!(
            got,
            [SampleFormat::I32, SampleFormat::I24, SampleFormat::I24Packed, SampleFormat::I16]
        );

        let req = StreamFormat::new(48_000, 2, SampleFormat::I24);
        let got: Vec<SampleFormat> = exclusive_candidates(req).iter().map(|f| f.format).collect();
        assert_eq!(got, [SampleFormat::I24, SampleFormat::I24Packed, SampleFormat::I32]);

        for candidate in exclusive_candidates(StreamFormat::new(44_100, 2, SampleFormat::I24)) {
            assert_eq!(candidate.sample_rate, 44_100, "rate is never negotiated away");
            assert_eq!(candidate.channels, 2, "channels are never negotiated away");
        }
    }

    #[test]
    fn smallest_format_never_shrinks_below_the_source() {
        assert_eq!(smallest_format_for_bits(16), SampleFormat::I16);
        assert_eq!(smallest_format_for_bits(20), SampleFormat::I24);
        assert_eq!(smallest_format_for_bits(24), SampleFormat::I24);
        assert_eq!(smallest_format_for_bits(32), SampleFormat::I32);
    }
}
