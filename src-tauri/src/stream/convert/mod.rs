//! Converting a lossless file while it is saved.
//!
//! Lossless goes through an encoder of our own ([`alac`]) and lossy through the
//! ones Windows has ([`encoder`]), so nothing is added to the build, and a
//! machine without one does not offer the format ([`available`]). What Windows
//! writes is put right afterwards: it adds silence at both ends of a track and
//! says so nowhere that players look, which is a gap between the songs of a
//! concert.
//!
//! No conversion is taken on trust. The new file is decoded and compared with
//! its source before it replaces it: sample for sample when it is lossless, and
//! for its length and its likeness when it is not. One that fails is thrown
//! away, and the source's own file is saved.
//!
//! A lossy file is never converted. It would only get worse.

mod alac;
mod encoder;
mod mp3;
mod mp4;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::audio::decoder::{DecodedBlock, Decoder};
use crate::audio::resample::WindowedSincResampler;
use encoder::{Pcm, Writer};

/// Silence put before the music for AAC. A packet is only whole once the next
/// has been added to it, and Windows' encoder leaves out the one that the first
/// needs: without this, the first 12 ms of a song are damaged.
const AAC_LEAD: u64 = 1024;

/// Frames of silence in front of what Windows' MP3 encoder writes.
const MP3_DELAY: u32 = 672;

/// Silence put after the music. The encoders do not always write the end of what
/// they were given, and the one for MP3 can leave out four packets.
const TAIL: usize = 8 * 1152;

/// What a lossless file can be turned into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Convert {
    /// Apple Lossless in an M4A.
    Alac,
    /// AAC in an M4A.
    Aac,
    Mp3,
}

impl Convert {
    pub const ALL: [Self; 3] = [Self::Alac, Self::Aac, Self::Mp3];

    /// As the database and the webview write it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Alac => "alac",
            Self::Aac => "aac",
            Self::Mp3 => "mp3",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|convert| convert.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Alac => "M4A lossless",
            Self::Aac => "M4A (AAC, 256 kbps)",
            Self::Mp3 => "MP3 (320 kbps)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Alac | Self::Aac => "m4a",
            Self::Mp3 => "mp3",
        }
    }

    fn is_here(self) -> bool {
        self == Self::Alac || encoder::can_make(self)
    }

    /// `None` when lossless.
    pub fn kbps(self) -> Option<u32> {
        match self {
            Self::Alac => None,
            Self::Aac => Some(256),
            Self::Mp3 => Some(320),
        }
    }
}

/// Whether a file with this extension is worth converting.
pub fn is_lossless(extension: &str) -> bool {
    matches!(extension, "flac" | "wav" | "aif" | "aiff")
}

/// What this machine can make. Asks Windows once, which takes a moment.
pub fn available() -> &'static [Convert] {
    static FOUND: OnceLock<Vec<Convert>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let found: Vec<Convert> =
            Convert::ALL.into_iter().filter(|convert| convert.is_here()).collect();
        tracing::info!(?found, "encoders Windows has");
        found
    })
}

/// Why there is no converted file.
#[derive(Debug)]
pub enum Unconverted {
    Cancelled,
    /// For the log and the listener. The source's own file is still good.
    Failed(String),
}

impl<E: std::fmt::Display> From<E> for Unconverted {
    fn from(e: E) -> Self {
        Self::Failed(e.to_string())
    }
}

/// What is still to be written into the converted file, after its tags.
#[derive(Debug, Default, PartialEq)]
pub struct Finish {
    /// The value of an `iTunSMPB` tag: which frames are music.
    pub gapless: Option<String>,
}

/// Convert the lossless file `from` into a new file `to`. No tags are written.
pub fn convert(
    from: &Path,
    to: &Path,
    into: Convert,
    cancel: &AtomicBool,
) -> Result<Finish, Unconverted> {
    let source = Decoder::open(from)?;
    let spec = source.spec();
    if !spec.integer_native || !(1..=32).contains(&spec.bit_depth) {
        return Err(Unconverted::Failed("only whole numbers can be converted".into()));
    }
    if !matches!(spec.channels, 1 | 2) {
        return Err(Unconverted::Failed("only mono and stereo can be converted".into()));
    }
    // A file whose decoder gives up part way must not become a shorter one.
    let declared = (spec.duration * f64::from(spec.sample_rate)).round() as u64;
    let finish = match into {
        Convert::Alac => to_alac(source, from, to, declared, cancel)?,
        Convert::Aac | Convert::Mp3 => to_lossy(source, from, to, into, declared, cancel)?,
    };
    Ok(finish)
}

fn check(cancel: &AtomicBool) -> Result<(), Unconverted> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Unconverted::Cancelled);
    }
    Ok(())
}

fn check_length(frames: u64, declared: u64) -> Result<(), Unconverted> {
    if frames == 0 || (declared > 0 && frames != declared) {
        return Err(Unconverted::Failed(format!("{frames} of {declared} frames could be read")));
    }
    Ok(())
}

// --- lossless ----------------------------------------------------------------

fn to_alac(
    mut source: Decoder,
    from: &Path,
    to: &Path,
    declared: u64,
    cancel: &AtomicBool,
) -> Result<Finish, Unconverted> {
    let spec = source.spec().clone();
    let bits = spec.bit_depth.max(16).next_multiple_of(8);
    let pcm = Pcm { rate: spec.sample_rate, channels: spec.channels.into(), bits };
    let mut writer = alac::Writer::create(to, pcm)?;
    let mut frames = 0u64;
    while let Some(block) = source.next_block()? {
        check(cancel)?;
        let DecodedBlock::Integer(block) = block else {
            return Err(Unconverted::Failed("the file changed from integers to floats".into()));
        };
        writer.write(block)?;
        frames += (block.len() / usize::from(spec.channels)) as u64;
    }
    check_length(frames, declared)?;
    writer.finish()?;
    check_same(from, to, cancel)?;
    Ok(Finish::default())
}

/// That two files decode to exactly the same samples.
fn check_same(a: &Path, b: &Path, cancel: &AtomicBool) -> Result<(), Unconverted> {
    let (mut a, mut b) = (Decoder::open(a)?, Decoder::open(b)?);
    let same_shape = a.spec().sample_rate == b.spec().sample_rate
        && a.spec().channels == b.spec().channels
        && b.spec().integer_native;
    if !same_shape {
        return Err(Unconverted::Failed("the converted file is not like its source".into()));
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    loop {
        check(cancel)?;
        let more = (fill(&mut a, &mut left)?, fill(&mut b, &mut right)?);
        let both = left.len().min(right.len());
        if left[..both] != right[..both] {
            return Err(Unconverted::Failed("the converted samples are not the same".into()));
        }
        left.drain(..both);
        right.drain(..both);
        // What is left of the longer one is looked at below.
        if !more.0 || !more.1 {
            break;
        }
    }
    if !left.is_empty() || !right.is_empty() {
        return Err(Unconverted::Failed("the converted file has another length".into()));
    }
    Ok(())
}

/// Add a block to `out` when it is empty. `false` at the end of the file.
fn fill(decoder: &mut Decoder, out: &mut Vec<i32>) -> Result<bool, Unconverted> {
    if !out.is_empty() {
        return Ok(true);
    }
    match decoder.next_block()? {
        Some(DecodedBlock::Integer(block)) => out.extend_from_slice(block),
        Some(DecodedBlock::Float(_)) => {
            return Err(Unconverted::Failed("the converted file is not lossless".into()))
        }
        None => return Ok(false),
    }
    Ok(true)
}

// --- lossy -------------------------------------------------------------------

fn to_lossy(
    source: Decoder,
    from: &Path,
    to: &Path,
    into: Convert,
    declared: u64,
    cancel: &AtomicBool,
) -> Result<Finish, Unconverted> {
    let rate = lossy_rate(source.spec().sample_rate)
        .ok_or_else(|| format!("{} Hz cannot be converted", source.spec().sample_rate))?;
    let channels = usize::from(source.spec().channels);
    let mut writer = Writer::create(to, into, Pcm { rate, channels: channels as u32, bits: 16 })?;

    let silence = |frames: usize| vec![0u8; frames * channels * 2];
    if into == Convert::Aac {
        writer.write(&silence(AAC_LEAD as usize))?;
    }
    let mut music = Sixteen::new(source, rate);
    let mut frames = 0u64;
    let mut bytes = Vec::new();
    while let Some(block) = music.next_block()? {
        check(cancel)?;
        bytes.clear();
        bytes.extend(block.iter().flat_map(|sample| sample.to_le_bytes()));
        writer.write(&bytes)?;
        frames += (block.len() / channels) as u64;
    }
    check_length(music.read, declared)?;
    writer.write(&silence(TAIL))?;
    writer.finish()?;

    let gapless = if into == Convert::Aac {
        let total = mp4::mark_music(to, AAC_LEAD, frames)?;
        let after = total.checked_sub(AAC_LEAD + frames).ok_or("the converted file is short")?;
        Some(itunes_gapless(AAC_LEAD, after, frames))
    } else {
        mp3::add_header(to, MP3_DELAY, frames)?;
        None
    };
    check_alike(from, to, rate, gapless.as_ref().map(|_| (AAC_LEAD, frames)), frames, cancel)?;
    Ok(Finish { gapless })
}

/// The rate to convert to: the source's own, or the half or quarter of a high
/// one that is a rate every player knows.
fn lossy_rate(rate: u32) -> Option<u32> {
    [44_100, 48_000].into_iter().find(|base| [1, 2, 4].iter().any(|times| base * times == rate))
}

/// iTunes' way to say which frames are music, in hexadecimal: silence before,
/// silence after, frames between.
fn itunes_gapless(before: u64, after: u64, frames: u64) -> String {
    let rest = " 00000000".repeat(8);
    format!(" 00000000 {before:08X} {after:08X} {frames:016X}{rest}")
}

/// A lossless file as 16-bit samples at `rate`, the same every time it is read.
struct Sixteen {
    source: Decoder,
    resampler: WindowedSincResampler,
    /// The samples need more than a shift to become 16 bits.
    dither: bool,
    noise: u64,
    /// Frames read from the source.
    read: u64,
    floats: Vec<f32>,
    resampled: Vec<f32>,
    out: Vec<i16>,
    ended: bool,
}

impl Sixteen {
    fn new(source: Decoder, rate: u32) -> Self {
        let spec = source.spec();
        let resampler = WindowedSincResampler::new(spec.channels, spec.sample_rate, rate);
        Self {
            dither: spec.bit_depth > 16 || !resampler.is_bypass(),
            source,
            resampler,
            noise: 0x9E37_79B9_7F4A_7C15,
            read: 0,
            floats: Vec::new(),
            resampled: Vec::new(),
            out: Vec::new(),
            ended: false,
        }
    }

    fn next_block(&mut self) -> Result<Option<&[i16]>, Unconverted> {
        loop {
            self.out.clear();
            if self.ended {
                return Ok(None);
            }
            let channels = usize::from(self.source.spec().channels);
            match self.source.next_block()? {
                Some(DecodedBlock::Float(_)) => {
                    return Err(Unconverted::Failed("the source is not lossless".into()))
                }
                Some(DecodedBlock::Integer(block)) => {
                    self.read += (block.len() / channels) as u64;
                    if !self.dither {
                        self.out.extend(block.iter().map(|sample| (sample >> 16) as i16));
                        return Ok(Some(&self.out));
                    }
                    self.floats.clear();
                    self.floats.extend(block.iter().map(|s| *s as f32 / 2_147_483_648.0));
                    self.resampler.process(&self.floats, &mut self.resampled);
                }
                None => {
                    self.ended = true;
                    self.resampler.flush(&mut self.resampled);
                }
            }
            for sample in &self.resampled {
                // Triangular noise of one step each way, so that what is
                // rounded off becomes a steady hiss and not distortion.
                let noise = random(&mut self.noise) - random(&mut self.noise);
                let value = (f64::from(*sample) * 32_768.0 + noise).round();
                self.out.push(value.clamp(-32_768.0, 32_767.0) as i16);
            }
            // The resampler can swallow a short block whole.
            if !self.out.is_empty() {
                return Ok(Some(&self.out));
            }
        }
    }
}

/// From 0 to 1.
fn random(state: &mut u64) -> f64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 11) as f64 / (1u64 << 53) as f64
}

/// That a lossy file has the length of its source and sounds like it. Music
/// that is out of place by a few samples already differs from the source by
/// more than there is of it.
fn check_alike(
    from: &Path,
    to: &Path,
    rate: u32,
    music: Option<(u64, u64)>,
    frames: u64,
    cancel: &AtomicBool,
) -> Result<(), Unconverted> {
    let mut source = Sixteen::new(Decoder::open(from)?, rate);
    let mut made = Decoder::open(to)?;
    if let Some((before, frames)) = music {
        // The tag that says so is written later, with the others.
        made.play_only(before, frames)?;
    }
    let channels = usize::from(made.spec().channels.max(1));
    let mut expected: Vec<i16> = Vec::new();
    let (mut signal, mut error, mut count) = (0f64, 0f64, 0usize);
    while let Some(block) = made.next_block()? {
        check(cancel)?;
        let DecodedBlock::Float(block) = block else {
            return Err(Unconverted::Failed("the converted file is not what was asked for".into()));
        };
        while expected.len() < block.len() {
            match source.next_block()? {
                Some(more) => expected.extend_from_slice(more),
                None => break,
            }
        }
        count += block.len();
        for (made, expected) in block.iter().zip(&expected) {
            let expected = f64::from(*expected) / 32_768.0;
            signal += expected * expected;
            error += (f64::from(*made) - expected).powi(2);
        }
        expected.drain(..block.len().min(expected.len()));
    }
    let made = (count / channels) as u64;
    if made != frames {
        return Err(Unconverted::Failed(format!("{made} frames were made out of {frames}")));
    }
    // One step of 16 bits is allowed for, or silence would never pass.
    let floor = count as f64 / 32_768f64.powi(2);
    if error > signal + floor {
        return Err(Unconverted::Failed(
            "the converted file does not sound like its source".into(),
        ));
    }
    Ok(())
}
