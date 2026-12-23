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
use std::io::{Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::audio::well_known::CODEC_ID_ALAC;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{MetadataOptions, RawValue};
use symphonia::core::units::{Time, TimeBase, Timestamp};

use crate::stream::progressive::{Feed, ProgressiveSource};
use crate::stream::{RemoteAsset, TrackLabels};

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
    /// A stream had not arrived as far as the decoder read. The track is not
    /// over; the decoder has lost its place and has to be sought back to it.
    #[error("the stream has not arrived yet")]
    Starved,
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
    /// `None` only after [`Decoder::reopen`] has failed.
    reader: Option<Box<dyn FormatReader>>,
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
    /// The frames that are music, as the first and how many, when the file
    /// also has silence that its encoder added. The rest is not handed out.
    music: Option<(u64, u64)>,
    /// The demuxer has reported the end of the file.
    found_end: bool,
    /// Frames handed to the caller so far, used for position reporting when
    /// the container gives no usable timestamp.
    frames_emitted: u64,
    /// How much of a stream has arrived. `None` for a file.
    feed: Option<Arc<Feed>>,
    /// What a stream calls itself. `None` for a file, whose title comes from
    /// its name and then from the library.
    labels: Option<TrackLabels>,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder").field("spec", &self.spec).finish_non_exhaustive()
    }
}

impl Decoder {
    /// Open a media file and prepare its default audio track for decoding.
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let display = path.display().to_string();
        let file = File::open(path)
            .map_err(|source| DecodeError::Open { path: display.clone(), source })?;
        Self::probe(Box::new(file), path.extension().and_then(|e| e.to_str()), &display)
    }

    /// Open a stream. Reads wait for the network, so this belongs on a worker
    /// thread; `feed` says when the engine may take over.
    pub fn open_stream(
        source: ProgressiveSource,
        feed: Arc<Feed>,
        asset: &RemoteAsset,
        display: &str,
    ) -> Result<Self, DecodeError> {
        let mut decoder = Self::probe(Box::new(source), Some(&asset.extension), display)?;
        // Priming hides its errors for `next_block` to find again. A stream
        // that failed while priming cannot be read on from where it stopped.
        if feed.take_starved() {
            return Err(DecodeError::Starved);
        }
        if decoder.spec.duration <= 0.0 {
            decoder.spec.duration = asset.duration;
        }
        decoder.feed = Some(feed);
        decoder.labels = Some(asset.labels.clone());
        Ok(decoder)
    }

    fn probe(
        source: Box<dyn MediaSource>,
        extension: Option<&str>,
        display: &str,
    ) -> Result<Self, DecodeError> {
        let mss = MediaSourceStream::new(source, MediaSourceStreamOptions::default());
        Self::from_reader(Self::demux(mss, extension)?, display)
    }

    fn demux(
        mss: MediaSourceStream<'static>,
        extension: Option<&str>,
    ) -> Result<Box<dyn FormatReader>, DecodeError> {
        // The extension is only a hint; the probe still sniffs the content, so
        // a mislabelled file is detected rather than trusted.
        let mut hint = Hint::new();
        if let Some(ext) = extension {
            hint.with_extension(ext);
        }

        Ok(symphonia::default::get_probe().probe(
            &hint,
            mss,
            // `FormatOptions` is #[non_exhaustive]; take the defaults rather than
            // pinning fields this code does not care about.
            FormatOptions::default(),
            MetadataOptions::default(),
        )?)
    }

    /// Read the container from its beginning again.
    ///
    /// The demuxer for MP4 cannot go back from the end: it seeks, and then fails
    /// to read every packet. The others can.
    fn reopen(&mut self) -> Result<(), DecodeError> {
        let is_mp4 =
            |reader: &mut Box<dyn FormatReader>| reader.format_info().short_name == "isomp4";
        let Some(reader) = self.reader.take_if(is_mp4) else { return Ok(()) };
        let mut mss = reader.into_inner();
        mss.seek(SeekFrom::Start(0)).map_err(|e| DecodeError::Backend(e.to_string()))?;
        self.reader = Some(Self::demux(mss, Some("m4a"))?);
        Ok(())
    }

    fn from_reader(mut reader: Box<dyn FormatReader>, display: &str) -> Result<Self, DecodeError> {
        let marked = marked_music(reader.as_mut());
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

        // MP3s are cut by the demuxer. It leaves AAC alone. A tag that does not
        // add up to what the file has is about another version of it.
        let total = |m: &Marked| m.before.checked_add(m.frames)?.checked_add(m.after);
        let music = marked
            .filter(|_| decoder.codec_info().short_name == "aac")
            .filter(|m| total(m).is_some() && total(m) == track.num_frames)
            .map(|m| (m.before, m.frames));
        let duration = match (music, params.sample_rate) {
            (Some((_, frames)), Some(rate)) if rate > 0 => frames as f64 / f64::from(rate),
            _ => duration,
        };

        let spec = SourceSpec {
            sample_rate: params.sample_rate.unwrap_or(0),
            channels: params.channels.as_ref().map_or(0, |c| c.count() as u16),
            // Lossy codecs leave this unset; 0 is the UI's "not applicable".
            bit_depth: params.bits_per_sample.or_else(|| alac_depth(&params)).unwrap_or(0),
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
            reader: Some(reader),
            decoder,
            track_id,
            time_base,
            spec,
            scratch_f32: Vec::new(),
            scratch_i32: Vec::new(),
            primed: None,
            music,
            found_end: false,
            frames_emitted: 0,
            feed: None,
            labels: None,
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

    /// How much of the stream has arrived, or `None` for a file.
    pub fn feed(&self) -> Option<&Arc<Feed>> {
        self.feed.as_ref()
    }

    pub fn labels(&self) -> Option<&TrackLabels> {
        self.labels.as_ref()
    }

    /// Say what a file is called, when it is played under a name that is not
    /// its path.
    pub fn set_labels(&mut self, labels: TrackLabels) {
        self.labels = Some(labels);
    }

    /// Hand out only `frames` after the first `before`, from the start.
    pub fn play_only(&mut self, before: u64, frames: u64) -> Result<(), DecodeError> {
        self.music = Some((before, frames));
        self.seek(0.0).map(drop)
    }

    /// Whether the next block can be decoded without waiting for a network.
    /// Always, for a file.
    pub fn is_ready(&self) -> bool {
        self.primed.is_some() || self.feed.as_ref().is_none_or(|feed| feed.ready())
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

        let decoded = self.decode_one();
        // Asked before the result is looked at: a demuxer may report a read
        // that found nothing as an error, as the end of the file, or not at
        // all, and none of the three is true.
        if self.feed.as_ref().is_some_and(|feed| feed.take_starved()) {
            return Err(DecodeError::Starved);
        }
        Ok(match decoded? {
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
            let Some(reader) = &mut self.reader else { return Err(lost_reader()) };
            let packet = match reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    self.found_end = true;
                    return Ok(None);
                }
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
                    if let Some(music) = self.music {
                        let at = self.frame_of(packet.pts);
                        let channels = usize::from(self.spec.channels.max(1));
                        match kind {
                            BlockKind::Integer => cut(&mut self.scratch_i32, at, music, channels),
                            BlockKind::Float => cut(&mut self.scratch_f32, at, music, channels),
                        }
                        let empty = match kind {
                            BlockKind::Integer => self.scratch_i32.is_empty(),
                            BlockKind::Float => self.scratch_f32.is_empty(),
                        };
                        if empty {
                            continue;
                        }
                    }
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

    /// The frame a time in the container stands for.
    fn frame_of(&self, at: Timestamp) -> u64 {
        let seconds = self.time_base.and_then(|tb| tb.calc_time(at)).map(|t| t.as_secs_f64());
        (seconds.unwrap_or(0.0) * f64::from(self.spec.sample_rate)).round().max(0.0) as u64
    }

    /// Seek to `seconds`, returning the position actually reached.
    ///
    /// Accurate mode, because a seek bar that lands somewhere other than where
    /// it was dropped feels broken even when the error is small. A stream that
    /// is still arriving is the exception: an accurate seek in an MP3 reads
    /// every frame before the target, which would fetch all of them first. For
    /// FLAC the two modes are the same.
    pub fn seek(&mut self, seconds: f64) -> Result<f64, DecodeError> {
        // Where the music starts, in the container's time.
        let start = self
            .music
            .map_or(0.0, |(before, _)| before as f64 / f64::from(self.spec.sample_rate.max(1)));
        let time = Time::try_from_secs_f64(seconds.max(0.0) + start)
            .ok_or_else(|| DecodeError::Backend(format!("seek target out of range: {seconds}")))?;

        let arriving = self.feed.as_ref().is_some_and(|feed| !feed.is_complete());
        let mode = if arriving { SeekMode::Coarse } else { SeekMode::Accurate };
        if std::mem::take(&mut self.found_end) {
            self.reopen()?;
        }
        let Some(reader) = &mut self.reader else { return Err(lost_reader()) };
        let seeked = reader.seek(mode, SeekTo::Time { time, track_id: Some(self.track_id) });
        if self.feed.as_ref().is_some_and(|feed| feed.take_starved()) {
            return Err(DecodeError::Starved);
        }
        let seeked = seeked?;

        // The decoder holds state from before the jump; keeping it produces a
        // burst of noise at the new position. A primed block is from before
        // the jump too, so it goes the same way.
        self.decoder.reset();
        self.primed = None;

        let reached = self
            .time_base
            .and_then(|tb| tb.calc_time(seeked.actual_ts))
            .map_or(seconds, |t| (t.as_secs_f64() - start).max(0.0));

        self.frames_emitted = (reached * self.spec.sample_rate as f64).max(0.0) as u64;
        Ok(reached)
    }
}

fn lost_reader() -> DecodeError {
    DecodeError::Backend("the file could not be read again".into())
}

/// The depth of an ALAC track, from the block its decoder is set up with. The
/// demuxer for MP4 passes the block on without reading this out of it, and a
/// track without a depth would not take the integer path.
fn alac_depth(params: &AudioCodecParameters) -> Option<u32> {
    let config = params.extra_data.as_ref().filter(|_| params.codec == CODEC_ID_ALAC)?;
    config.get(5).map(|depth| u32::from(*depth)).filter(|depth| matches!(depth, 16 | 20 | 24 | 32))
}

/// Which frames of a file are music, as its encoder wrote it down.
struct Marked {
    before: u64,
    after: u64,
    frames: u64,
}

/// The `iTunSMPB` tag: hexadecimal numbers, the second to the fourth of which
/// are the silence before, the silence after and the frames between. Encoders
/// for AAC have no other place that they all use.
fn marked_music(reader: &mut dyn FormatReader) -> Option<Marked> {
    let mut metadata = reader.metadata();
    let tags = &metadata.skip_to_latest()?.media.tags;
    let tag = tags.iter().find(|tag| tag.raw.key.ends_with(":iTunSMPB"))?;
    let RawValue::String(text) = &tag.raw.value else { return None };
    let mut numbers =
        text.split_whitespace().skip(1).map(|word| u64::from_str_radix(word, 16).ok());
    let (before, after, frames) = (numbers.next()??, numbers.next()??, numbers.next()??);
    (frames > 0).then_some(Marked { before, after, frames })
}

/// Keep of a block that starts at frame `at` only what lies in `music`.
fn cut<T>(block: &mut Vec<T>, at: u64, (first, frames): (u64, u64), channels: usize) {
    let len = (block.len() / channels) as u64;
    let inside = |frame: u64| frame.saturating_sub(at).min(len) as usize * channels;
    block.truncate(inside(first.saturating_add(frames)));
    block.drain(..inside(first).min(block.len()));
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

    // Buffered: this is one write per sample.
    let mut f = std::io::BufWriter::new(File::create(path).expect("creating the fixture"));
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
    f.flush().expect("writing the fixture");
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
