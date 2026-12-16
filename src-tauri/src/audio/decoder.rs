//! Symphonia wrapper: a file path in, interleaved blocks out.
//!
//! Blocks keep the decoder's native sample type. Integer sources (FLAC,
//! ALAC, PCM) arrive as MSB-aligned `i32` — a 16-bit sample in the top 16
//! bits, a 24-bit sample in the top 24, a 32-bit sample untouched — because
//! that is exactly what the FLAC/ALAC decoders produce internally and what
//! lossless widening to a wider container needs. Float sources (MP3, AAC,
//! Vorbis, float WAV) arrive as `f32`, as before.
//!
//! Everything here runs on the engine thread, where allocation is allowed. The
//! scratch buffers grow to the largest packet seen and are then reused for
//! the life of the track — the output callback never sees a decoder, only
//! the ring.
//!
//! The integer path exists so a 32-bit source never takes a float
//! round-trip (which would discard its low eight bits). Whether a given
//! stream may be *called* bit-perfect is still the engine's decision: it
//! also requires exclusive mode, the exact negotiated depth, and every
//! other stage bypassed.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

/// What the source file actually is, as reported by the container.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceSpec {
    pub sample_rate: u32,
    pub channels: u16,
    /// Significant bits per sample, or 0 when the codec is lossy and the
    /// concept does not apply. The UI renders 0 as "no bit depth".
    pub bit_depth: u32,
    /// Short codec name for the format badge, e.g. "flac".
    pub codec: String,
    /// Seconds. 0.0 when the container does not declare a duration.
    pub duration: f64,
    /// Whether the decoder's native output is integer audio.
    ///
    /// Set from the first decoded block, not from container metadata: FLAC
    /// reports a 32-bit sample type carrying (say) 16 significant bits,
    /// which is integer-native with `bit_depth` 16. Lossy decoders produce
    /// `f32` blocks and leave this false. The engine needs it before
    /// negotiating device formats, which is why [`Decoder::open`] decodes
    /// (primes) the first block.
    pub integer_native: bool,
}

/// One decoded block of interleaved samples, borrowed from the decoder's
/// scratch buffers. Consume or copy it before decoding the next block.
#[derive(Debug)]
pub enum DecodedBlock<'a> {
    /// MSB-aligned signed samples: the source's integer values
    /// left-justified in 32 bits.
    Integer(&'a [i32]),
    /// Samples in `[-1, 1]`, as lossy and float decoders produce them.
    Float(&'a [f32]),
}

impl DecodedBlock<'_> {
    /// Interleaved sample count (frames × channels).
    pub fn len(&self) -> usize {
        match self {
            Self::Integer(s) => s.len(),
            Self::Float(s) => s.len(),
        }
    }

    /// Whether the block decoded to no samples at all.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Self::Integer(_))
    }
}

/// Which scratch a decoded packet landed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Integer,
    Float,
}

/// A block decoded ahead of time (the first block, at open).
enum PrimedBlock {
    Integer(Vec<i32>),
    Float(Vec<f32>),
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("cannot open '{path}': {source}")]
    Open { path: String, source: std::io::Error },
    #[error("no audio track in '{0}'")]
    NoAudioTrack(String),
    #[error("unsupported or damaged media: {0}")]
    Unsupported(String),
    #[error("decode failed: {0}")]
    Backend(String),
}

impl From<SymphoniaError> for DecodeError {
    fn from(e: SymphoniaError) -> Self {
        match e {
            SymphoniaError::Unsupported(m) => DecodeError::Unsupported(m.to_string()),
            other => DecodeError::Backend(other.to_string()),
        }
    }
}

/// A decoded source, positioned at some point in the stream.
pub struct Decoder {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    spec: SourceSpec,
    /// Interleaved scratch, reused across packets. `copy_to_vec_interleaved`
    /// resizes rather than reallocating once capacity is sufficient, so these
    /// settle after the first few packets. Only the one matching the source
    /// kind is used per track.
    scratch_f32: Vec<f32>,
    scratch_i32: Vec<i32>,
    /// First block, decoded at open so the spec's `integer_native` is known
    /// before the engine negotiates a device format — and so a gapless
    /// transition starts from an already-decoded packet.
    primed: Option<PrimedBlock>,
    /// Frames handed to the caller so far, used for position reporting when
    /// the container gives no usable timestamp.
    frames_emitted: u64,
}

impl Decoder {
    /// Open a media file and prepare its default audio track for decoding.
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let display = path.display().to_string();
        let file = File::open(path)
            .map_err(|source| DecodeError::Open { path: display.clone(), source })?;

        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());

        // The extension is only a hint; the probe still sniffs the content, so
        // a mislabelled file is detected rather than trusted.
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let reader = symphonia::default::get_probe().probe(
            &hint,
            mss,
            // `FormatOptions` is #[non_exhaustive]; take the defaults rather than
            // pinning fields this code does not care about.
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;

        Self::from_reader(reader, &display)
    }

    fn from_reader(reader: Box<dyn FormatReader>, display: &str) -> Result<Self, DecodeError> {
        let track = reader
            .default_track(TrackType::Audio)
            .ok_or_else(|| DecodeError::NoAudioTrack(display.to_string()))?;

        let track_id = track.id;
        let time_base = track.time_base;

        let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else {
            return Err(DecodeError::NoAudioTrack(display.to_string()));
        };

        // Duration preference: the track's declared frame count over the
        // container's duration field, because the frame count is what seeking
        // and progress are actually measured in.
        let duration = track
            .num_frames
            .zip(params.sample_rate)
            .filter(|(_, rate)| *rate > 0)
            .map(|(frames, rate)| frames as f64 / rate as f64)
            .or_else(|| {
                track
                    .duration
                    .zip(time_base)
                    .and_then(|(d, tb)| tb.calc_duration(d).map(|t: Time| t.as_secs_f64()))
            })
            .unwrap_or(0.0);

        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())?;

        let spec = SourceSpec {
            sample_rate: params.sample_rate.unwrap_or(0),
            channels: params.channels.as_ref().map_or(0, |c| c.count() as u16),
            // Lossy codecs leave this unset; 0 is the UI's "not applicable".
            bit_depth: params.bits_per_sample.unwrap_or(0),
            codec: decoder.codec_info().short_name.to_string(),
            duration,
            // Provisional: `prime_first_block` below replaces this with the
            // truth from the first decoded packet. Container metadata is not
            // trusted for it — FLAC declares S32 carrying 16 significant
            // bits, and a float WAV declares its floatness honestly only in
            // its codec, both of which the block itself settles.
            integer_native: false,
        };

        let mut decoder = Self {
            reader,
            decoder,
            track_id,
            time_base,
            spec,
            scratch_f32: Vec::new(),
            scratch_i32: Vec::new(),
            primed: None,
            frames_emitted: 0,
        };
        decoder.prime_first_block();
        Ok(decoder)
    }

    pub fn spec(&self) -> &SourceSpec {
        &self.spec
    }

    /// Frames emitted since the last seek or open.
    pub fn frames_emitted(&self) -> u64 {
        self.frames_emitted
    }

    /// Decode the first block ahead of time, so `spec.integer_native` is
    /// known before the engine negotiates a device format. Failures are
    /// left for `next_block` to surface in the usual way; an empty file
    /// simply primes nothing.
    fn prime_first_block(&mut self) {
        match self.decode_one() {
            Ok(Some(BlockKind::Integer)) => {
                self.spec.integer_native = true;
                self.primed = Some(PrimedBlock::Integer(std::mem::take(&mut self.scratch_i32)));
            }
            Ok(Some(BlockKind::Float)) => {
                self.spec.integer_native = false;
                self.primed = Some(PrimedBlock::Float(std::mem::take(&mut self.scratch_f32)));
            }
            Ok(None) => {}
            Err(e) => {
                tracing::debug!(error = %e, "priming the first block failed; decoding will retry");
            }
        }
    }

    /// Decode the next block of interleaved samples.
    ///
    /// `Ok(None)` is end of stream. A corrupt packet is skipped rather than
    /// ending playback: a single bad frame is common in MP3s recovered from
    /// streams, and dropping ~26 ms is a far better outcome than stopping the
    /// track.
    pub fn next_block(&mut self) -> Result<Option<DecodedBlock<'_>>, DecodeError> {
        if let Some(primed) = self.primed.take() {
            let channels = u64::from(self.spec.channels.max(1));
            return Ok(Some(match primed {
                PrimedBlock::Integer(samples) => {
                    self.frames_emitted =
                        self.frames_emitted.wrapping_add(samples.len() as u64 / channels);
                    self.scratch_i32 = samples;
                    DecodedBlock::Integer(&self.scratch_i32)
                }
                PrimedBlock::Float(samples) => {
                    self.frames_emitted =
                        self.frames_emitted.wrapping_add(samples.len() as u64 / channels);
                    self.scratch_f32 = samples;
                    DecodedBlock::Float(&self.scratch_f32)
                }
            }));
        }

        Ok(match self.decode_one()? {
            Some(BlockKind::Integer) => {
                let channels = u64::from(self.spec.channels.max(1));
                self.frames_emitted =
                    self.frames_emitted.wrapping_add(self.scratch_i32.len() as u64 / channels);
                // Borrow-checker: re-borrow after the mutation above.
                Some(DecodedBlock::Integer(&self.scratch_i32))
            }
            Some(BlockKind::Float) => {
                let channels = u64::from(self.spec.channels.max(1));
                self.frames_emitted =
                    self.frames_emitted.wrapping_add(self.scratch_f32.len() as u64 / channels);
                Some(DecodedBlock::Float(&self.scratch_f32))
            }
            None => None,
        })
    }

    /// Decode one packet into the matching scratch buffer.
    fn decode_one(&mut self) -> Result<Option<BlockKind>, DecodeError> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                // Readers signal end of stream as an unexpected EOF.
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(None)
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(e.into()),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            match self.decoder.decode(&packet) {
                Ok(buf) => {
                    if buf.frames() == 0 {
                        continue;
                    }
                    // The block's own variant is the ground truth for its
                    // kind. Integer variants widen to MSB-aligned i32
                    // exactly (a left shift, or the identity for S32 —
                    // which is how FLAC already delivers its samples);
                    // float variants stay float.
                    let kind = match &buf {
                        GenericAudioBufferRef::F32(_) | GenericAudioBufferRef::F64(_) => {
                            buf.copy_to_vec_interleaved(&mut self.scratch_f32);
                            BlockKind::Float
                        }
                        _ => {
                            buf.copy_to_vec_interleaved(&mut self.scratch_i32);
                            BlockKind::Integer
                        }
                    };
                    return Ok(Some(kind));
                }
                Err(SymphoniaError::DecodeError(reason)) => {
                    tracing::debug!(reason, "skipping a corrupt packet");
                    continue;
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Seek to `seconds`, returning the position actually reached.
    ///
    /// Accurate mode, because a seek bar that lands somewhere other than where
    /// it was dropped feels broken even when the error is small.
    pub fn seek(&mut self, seconds: f64) -> Result<f64, DecodeError> {
        let time = Time::try_from_secs_f64(seconds.max(0.0))
            .ok_or_else(|| DecodeError::Backend(format!("seek target out of range: {seconds}")))?;

        let seeked = self
            .reader
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track_id) })?;

        // The decoder holds state from before the jump; keeping it produces a
        // burst of noise at the new position. A primed block is from before
        // the jump too, so it goes the same way.
        self.decoder.reset();
        self.primed = None;

        let reached = self
            .time_base
            .and_then(|tb| tb.calc_time(seeked.actual_ts))
            .map_or(seconds, |t| t.as_secs_f64());

        self.frames_emitted = (reached * self.spec.sample_rate as f64).max(0.0) as u64;
        Ok(reached)
    }
}

/// Deterministic full-range sample pattern for test fixtures.
///
/// Every value in the depth's range can occur, low bits included — the
/// property a float round-trip would destroy at 32 bits, which is what the
/// null test exists to catch.
#[cfg(test)]
pub(crate) fn pattern_value(index: usize, bits: u32) -> i64 {
    let mut x =
        (index as u64).wrapping_mul(0x2545_F491_4F6C_DD1D).wrapping_add(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    let raw = x >> (64 - bits);
    let sign = 1u64 << (bits - 1);
    if raw & sign != 0 {
        raw as i64 - (1i64 << bits)
    } else {
        raw as i64
    }
}

/// Write a PCM WAV whose samples are [`pattern_value`]s, for tests.
#[cfg(test)]
pub(crate) fn write_pattern_wav(path: &Path, rate: u32, channels: u16, bits: u32, frames: u32) {
    use std::io::Write;
    let bytes_per_sample = (bits / 8) as usize;
    let data_len = frames as usize * channels as usize * bytes_per_sample;

    let mut f = File::create(path).expect("creating the fixture");
    f.write_all(b"RIFF").unwrap();
    f.write_all(&((36 + data_len) as u32).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
    f.write_all(&channels.to_le_bytes()).unwrap();
    f.write_all(&rate.to_le_bytes()).unwrap();
    f.write_all(&(rate * u32::from(channels) * bits / 8).to_le_bytes()).unwrap();
    f.write_all(&(channels * bits as u16 / 8).to_le_bytes()).unwrap();
    f.write_all(&(bits as u16).to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&(data_len as u32).to_le_bytes()).unwrap();

    for i in 0..frames as usize * channels as usize {
        let v = pattern_value(i, bits);
        f.write_all(&v.to_le_bytes()[..bytes_per_sample]).unwrap();
    }
}

/// Write an IEEE-float WAV whose samples are [`pattern_value`]s scaled to
/// `[-1, 1)`, for tests.
#[cfg(test)]
pub(crate) fn write_float_wav(path: &Path, rate: u32, channels: u16, frames: u32) {
    use std::io::Write;
    let data_len = frames * u32::from(channels) * 4;
    let mut f = File::create(path).expect("creating the fixture");
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + data_len).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&3u16.to_le_bytes()).unwrap(); // IEEE float
    f.write_all(&channels.to_le_bytes()).unwrap();
    f.write_all(&rate.to_le_bytes()).unwrap();
    f.write_all(&(rate * u32::from(channels) * 4).to_le_bytes()).unwrap();
    f.write_all(&(channels * 4).to_le_bytes()).unwrap();
    f.write_all(&32u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&data_len.to_le_bytes()).unwrap();
    for i in 0..frames as usize * channels as usize {
        let v = pattern_value(i, 24) as f32 / 8_388_608.0;
        f.write_all(&v.to_le_bytes()).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collect every sample of a fixture as MSB-aligned i32 (float blocks
    /// converted the way the engine's float path sees them).
    fn collect_i32(decoder: &mut Decoder) -> Vec<i32> {
        let mut got = Vec::new();
        while let Some(block) = decoder.next_block().expect("decoding") {
            match block {
                DecodedBlock::Integer(s) => got.extend_from_slice(s),
                DecodedBlock::Float(_) => panic!("integer fixture must decode as integer"),
            }
        }
        got
    }

    #[test]
    fn reads_spec_from_the_container() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("tone.wav");
        write_pattern_wav(&path, 44_100, 2, 16, 44_100);

        let decoder = Decoder::open(&path).expect("opening the fixture");
        let spec = decoder.spec();
        assert_eq!(spec.sample_rate, 44_100);
        assert_eq!(spec.channels, 2);
        assert_eq!(spec.bit_depth, 16, "PCM declares its depth");
        assert!(spec.integer_native, "16-bit PCM must be integer-native");
        assert!((spec.duration - 1.0).abs() < 0.01, "duration was {}", spec.duration);
    }

    #[test]
    fn integer_depths_arrive_msb_aligned() {
        // The whole point of the integer path: widening is a left shift —
        // exact at 16 and 24 bits, the identity at 32.
        for bits in [16u32, 24, 32] {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("tone.wav");
            let frames = 257u32;
            write_pattern_wav(&path, 44_100, 2, bits, frames);

            let mut decoder = Decoder::open(&path).expect("opening the fixture");
            assert!(decoder.spec().integer_native, "{bits}-bit PCM must be integer-native");
            assert_eq!(decoder.spec().bit_depth, bits);

            let got = collect_i32(&mut decoder);
            let shift = 32 - bits;
            let expected: Vec<i32> = (0..frames as usize * 2)
                .map(|i| (pattern_value(i, bits) as i32) << shift)
                .collect();
            assert_eq!(got, expected, "{bits}-bit samples must widen exactly");
        }
    }

    #[test]
    fn float_wav_arrives_as_float_blocks() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("tone.wav");
        write_float_wav(&path, 44_100, 2, 100);

        let mut decoder = Decoder::open(&path).expect("opening the fixture");
        assert!(!decoder.spec().integer_native, "float WAV is not integer-native");
        match decoder.next_block().expect("decoding") {
            Some(DecodedBlock::Float(samples)) => {
                assert!(!samples.is_empty());
                let expected = pattern_value(0, 24) as f32 / 8_388_608.0;
                assert_eq!(samples[0], expected);
            }
            other => panic!("expected a float block, got {other:?}"),
        }
    }

    #[test]
    fn decodes_every_frame_exactly_once() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("tone.wav");
        write_pattern_wav(&path, 44_100, 2, 16, 44_100);

        let mut decoder = Decoder::open(&path).expect("opening the fixture");
        let mut samples = 0usize;
        while let Some(block) = decoder.next_block().expect("decoding") {
            samples += block.len();
        }

        // One second, stereo: frames * channels interleaved samples.
        assert_eq!(samples, 44_100 * 2);
        assert_eq!(decoder.frames_emitted(), 44_100);
    }

    #[test]
    fn end_of_stream_is_none_not_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("tone.wav");
        write_pattern_wav(&path, 8_000, 2, 16, 8_000);

        let mut decoder = Decoder::open(&path).expect("opening the fixture");
        while decoder.next_block().expect("decoding").is_some() {}
        assert!(decoder.next_block().expect("past EOF").is_none(), "EOF must stay None");
    }

    #[test]
    fn seek_moves_the_reported_position() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("tone.wav");
        write_pattern_wav(&path, 44_100, 2, 16, 44_100 * 4);

        let mut decoder = Decoder::open(&path).expect("opening the fixture");
        let reached = decoder.seek(2.0).expect("seeking");
        assert!((reached - 2.0).abs() < 0.05, "landed at {reached}");
        assert!(decoder.frames_emitted() > 0, "position must advance with the seek");
        // And audio really does come from near the seek target, not the
        // primed first block (which the seek must have discarded). The
        // pattern is pseudorandom per sample, so locate the returned
        // sequence inside the full expected sequence instead of comparing
        // individual values.
        let got = collect_i32(&mut decoder);
        let total_samples = 44_100 * 4 * 2;
        let expected_full: Vec<i32> =
            (0..total_samples).map(|i| (pattern_value(i, 16) as i32) << 16).collect();
        let landed = expected_full
            .windows(8)
            .position(|w| w == &got[..8])
            .expect("post-seek audio must be a slice of the file");
        let target_sample = 2 * 44_100 * 2;
        assert!(
            landed.abs_diff(target_sample) < 8192,
            "seek landed at sample {landed}, target was {target_sample}"
        );
        assert_eq!(&got[..], &expected_full[landed..landed + got.len()]);
    }

    #[test]
    fn a_missing_file_is_an_open_error_not_a_panic() {
        // `Decoder` is not `Debug` (it owns trait objects), so match rather
        // than `expect_err`.
        match Decoder::open(Path::new("no-such-file.flac")) {
            Err(DecodeError::Open { .. }) => {}
            Err(other) => panic!("wrong error: {other:?}"),
            Ok(_) => panic!("opening a missing file should fail"),
        }
    }

    #[test]
    fn a_non_media_file_is_rejected() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, b"this is not audio").expect("writing");
        assert!(Decoder::open(&path).is_err(), "a text file must not probe as media");
    }
}

/// Opt-in checks against a real music folder.
///
/// Skipped unless `AUVYRIX_SAMPLE_DIR` points at a directory, so CI — which has
/// no music and no right to any — never runs them. Point it at a library to
/// check that every file in it actually decodes:
///
/// ```sh
/// AUVYRIX_SAMPLE_DIR="C:/Users/me/Music/Sample" \
///   cargo test --manifest-path src-tauri/Cargo.toml sample_library -- --nocapture
/// ```
#[cfg(test)]
mod sample_library {
    use super::*;
    use std::collections::BTreeMap;

    fn sample_dir() -> Option<std::path::PathBuf> {
        let dir = std::env::var_os("AUVYRIX_SAMPLE_DIR")?;
        let path = std::path::PathBuf::from(dir);
        path.is_dir().then_some(path)
    }

    fn audio_files(dir: &Path) -> Vec<std::path::PathBuf> {
        const EXTS: [&str; 7] = ["flac", "mp3", "m4a", "wav", "aiff", "aif", "ogg"];
        let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut files: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .is_some_and(|e| EXTS.contains(&e.as_str()))
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn every_file_opens_and_reports_a_usable_spec() {
        let Some(dir) = sample_dir() else {
            eprintln!("AUVYRIX_SAMPLE_DIR not set; skipping");
            return;
        };

        let files = audio_files(&dir);
        assert!(!files.is_empty(), "no audio files under {}", dir.display());

        let mut by_codec: BTreeMap<String, usize> = BTreeMap::new();
        let mut by_rate: BTreeMap<u32, usize> = BTreeMap::new();
        let mut failures = Vec::new();

        for path in &files {
            match Decoder::open(path) {
                Ok(d) => {
                    let spec = d.spec().clone();
                    // A spec the engine cannot act on is as bad as a failure:
                    // rate 0 or no channels means we cannot open an output.
                    if spec.sample_rate == 0 || spec.channels == 0 {
                        failures.push(format!("{}: unusable spec {spec:?}", path.display()));
                        continue;
                    }
                    *by_codec.entry(spec.codec.clone()).or_default() += 1;
                    *by_rate.entry(spec.sample_rate).or_default() += 1;
                }
                Err(e) => failures.push(format!("{}: {e}", path.display())),
            }
        }

        eprintln!("{} files under {}", files.len(), dir.display());
        for (codec, n) in &by_codec {
            eprintln!("  codec {codec:<6} {n}");
        }
        for (rate, n) in &by_rate {
            eprintln!("  rate  {rate:<6} {n}");
        }

        assert!(failures.is_empty(), "{} file(s) failed:\n{}", failures.len(), failures.join("\n"));
    }

    #[test]
    fn a_sampling_of_files_decodes_real_audio() {
        let Some(dir) = sample_dir() else {
            eprintln!("AUVYRIX_SAMPLE_DIR not set; skipping");
            return;
        };

        // Decoding every file in full would take minutes. Decode the first
        // second of a spread across the folder, which still exercises every
        // codec present without turning the suite into a batch job.
        let files = audio_files(&dir);
        let step = (files.len() / 12).max(1);

        for path in files.iter().step_by(step) {
            let mut decoder = Decoder::open(path).expect("opening");
            let want = decoder.spec().sample_rate as usize * decoder.spec().channels as usize;

            let mut got = 0usize;
            while got < want {
                match decoder.next_block().expect("decoding") {
                    Some(block) => got += block.len(),
                    None => break,
                }
            }

            assert!(got > 0, "{} decoded no audio at all", path.display());
        }
    }
}
