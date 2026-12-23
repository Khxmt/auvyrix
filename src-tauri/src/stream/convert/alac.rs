//! An encoder for Apple Lossless.
//!
//! Windows has one, and it is not used: it writes past its own memory when a
//! packet goes from silence to loud noise, which ends the app that asked. It
//! also fills the last packet up with silence. This one is safe Rust, and what
//! it makes is decoded and compared with its source before it is kept.
//!
//! A packet is 4096 frames. The two channels become their difference and a mix
//! of both, a filter predicts every sample from the eight before it, and what
//! the filter got wrong is written in as few bits as its recent size suggests.
//! The filter learns as it goes, and since the decoder makes the same mistakes
//! it learns the same.

use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use super::encoder::Pcm;
use super::mp4;

/// Frames in every packet but the last.
pub const PACKET: usize = 4096;

/// Samples a prediction is made from.
const ORDER: usize = 8;

/// The filter's weights are in units of 1/512.
const WEIGHT_SHIFT: u32 = 9;

/// Weights to begin with, which suit most music.
const FIRST_WEIGHTS: [i32; ORDER] = [1216, -928, -64, 0, 0, 0, 0, 0];

/// How the size of a sample is guessed from those before it: how fast the guess
/// moves, where it starts, and the most low bits. The decoder reads these from
/// the header of the file, and all encoders write these.
const PACE: u32 = 40;
const START: u32 = 10;
const MAX_LOW_BITS: u32 = 14;

/// As `PACE` is given in every packet: in quarters.
const PACE_QUARTERS: u32 = 4;

/// Most ones before a number is written in full.
const MAX_ONES: u32 = 9;

/// The difference of the channels is mixed in by quarters.
const MIX_SHIFT: u32 = 2;

/// A file being written.
pub struct Writer {
    file: BufWriter<File>,
    pcm: Pcm,
    encoder: Encoder,
    /// Samples that do not fill a packet yet, at the top of 32 bits.
    waiting: Vec<i32>,
    frames: u64,
    sizes: Vec<u32>,
}

impl Writer {
    /// `pcm.bits` is 16, 24 or 32 and `pcm.channels` 1 or 2.
    pub fn create(path: &Path, pcm: Pcm) -> io::Result<Self> {
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&mp4::before_packets())?;
        let encoder = Encoder::new(pcm.channels as usize, pcm.bits);
        Ok(Self { file, pcm, encoder, waiting: Vec::new(), frames: 0, sizes: Vec::new() })
    }

    pub fn write(&mut self, samples: &[i32]) -> io::Result<()> {
        self.waiting.extend_from_slice(samples);
        let full = PACKET * self.pcm.channels as usize;
        let whole = self.waiting.len() / full * full;
        for packet in self.waiting[..whole].chunks_exact(full) {
            let bytes = self.encoder.packet(packet);
            self.file.write_all(&bytes)?;
            self.sizes.push(bytes.len() as u32);
        }
        self.waiting.drain(..whole);
        self.frames += (samples.len() / self.pcm.channels as usize) as u64;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        if !self.waiting.is_empty() {
            let bytes = self.encoder.packet(&self.waiting);
            self.file.write_all(&bytes)?;
            self.sizes.push(bytes.len() as u32);
        }
        let track = mp4::Track {
            rate: self.pcm.rate,
            channels: self.pcm.channels as u16,
            bits: self.pcm.bits as u16,
            config: self.config(),
            frames: self.frames,
            packet: PACKET as u32,
            sizes: &self.sizes,
        };
        let (packets_size, tree) = mp4::after_packets(&track)?;
        self.file.write_all(&tree)?;
        self.file.seek(SeekFrom::Start(mp4::PACKETS_SIZE_AT))?;
        self.file.write_all(&packets_size.to_be_bytes())?;
        self.file.flush()
    }

    /// What a decoder has to know before the first packet.
    fn config(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(24);
        out.extend((PACKET as u32).to_be_bytes());
        out.extend([0, self.pcm.bits as u8, PACE as u8, START as u8, MAX_LOW_BITS as u8]);
        out.push(self.pcm.channels as u8);
        out.extend(255u16.to_be_bytes()); // longest run, which nobody uses
        out.extend(self.sizes.iter().max().copied().unwrap_or(0).to_be_bytes());
        let bytes: u64 = self.sizes.iter().map(|size| u64::from(*size)).sum();
        let bitrate = bytes * 8 * u64::from(self.pcm.rate) / self.frames.max(1);
        out.extend((bitrate as u32).to_be_bytes());
        out.extend(self.pcm.rate.to_be_bytes());
        out
    }
}

/// Turns samples into packets.
pub(super) struct Encoder {
    channels: usize,
    bits: u32,
    /// Where the filter of each channel left off. Any start would do, and this
    /// is a better one than `FIRST_WEIGHTS`.
    weights: [[i32; ORDER]; 2],
    left: Vec<i32>,
    right: Vec<i32>,
}

impl Encoder {
    pub(super) fn new(channels: usize, bits: u32) -> Self {
        let weights = [FIRST_WEIGHTS; 2];
        Self { channels, bits, weights, left: Vec::new(), right: Vec::new() }
    }

    /// Up to [`PACKET`] frames, with the samples at the top of 32 bits.
    pub(super) fn packet(&mut self, samples: &[i32]) -> Vec<u8> {
        let plain = self.plain_size(samples);
        match self.compressed(samples) {
            Some(bytes) if bytes.len() < plain => bytes,
            _ => self.plain(samples),
        }
    }

    fn plain_size(&self, samples: &[i32]) -> usize {
        (23 + 32 + 3 + samples.len() * self.bits as usize).div_ceil(8)
    }

    /// The start of a packet. Only a short one says how long it is.
    fn head(&self, samples: &[i32], low_bytes: u32, plain: bool) -> Bits {
        let frames = samples.len() / self.channels;
        let short = frames < PACKET;
        let mut out = Bits::with_capacity(self.plain_size(samples) + 64);
        out.put(self.channels as u32 - 1, 3); // one channel, or a pair
        out.put(0, 4); // the first of its kind
        out.put(0, 12); // reserved
        out.put(short.into(), 1);
        out.put(low_bytes, 2);
        out.put(plain.into(), 1);
        if short {
            out.put(frames as u32, 32);
        }
        out
    }

    fn plain(&self, samples: &[i32]) -> Vec<u8> {
        let mut out = self.head(samples, 0, true);
        for sample in samples {
            out.put(*sample as u32 >> (32 - self.bits), self.bits);
        }
        out.end()
    }

    /// `None` for the rare packet in which a number outgrows what every decoder
    /// agrees on.
    fn compressed(&mut self, samples: &[i32]) -> Option<Vec<u8>> {
        // Below 16 bits there is only noise, which no filter can predict. It is
        // set apart as it is.
        let low_bytes = (self.bits - 16) / 8;
        let low_bits = low_bytes * 8;
        // The difference of two numbers needs one bit more than they do.
        let width = 16 + self.channels as u32 - 1;

        self.left.clear();
        self.right.clear();
        let mut mix = 0;
        if self.channels == 2 {
            mix = best_mix(samples);
            for pair in samples.chunks_exact(2) {
                let (left, right) = (pair[0] >> 16, pair[1] >> 16);
                let (mixed, other) = mixed(left, right, mix);
                self.left.push(mixed);
                self.right.push(other);
            }
        } else {
            self.left.extend(samples.iter().map(|sample| sample >> 16));
        }

        let mut out = self.head(samples, low_bytes, false);
        out.put(if self.channels == 2 { MIX_SHIFT } else { 0 }, 8);
        out.put(mix as u32, 8);
        for weights in &self.weights[..self.channels] {
            out.put(0, 4); // one filter
            out.put(WEIGHT_SHIFT, 4);
            out.put(PACE_QUARTERS, 3);
            out.put(ORDER as u32, 5);
            weights.iter().for_each(|weight| out.put(*weight as u32 & 0xffff, 16));
        }
        if low_bits > 0 {
            for sample in samples {
                out.put(*sample as u32 >> (32 - self.bits) & ((1 << low_bits) - 1), low_bits);
            }
        }
        let mut weights = self.weights;
        predict(&mut self.left, &mut weights[0], width);
        write_errors(&self.left, width, &mut out)?;
        if self.channels == 2 {
            predict(&mut self.right, &mut weights[1], width);
            write_errors(&self.right, width, &mut out)?;
        }
        // A weight moves by one step a sample at most, so one that begins a packet
        // this far from the ends of 16 bits stays within them.
        let far = |weight: &i32| weight.unsigned_abs() < 32_767 - PACKET as u32;
        self.weights = weights.map(|w| if w.iter().all(far) { w } else { FIRST_WEIGHTS });
        Some(out.end())
    }
}

/// Two channels as a mix, in which the left one counts for `mix` quarters, and
/// their difference. At 0 they are left as they are.
fn mixed(left: i32, right: i32, mix: i32) -> (i32, i32) {
    if mix == 0 {
        return (left, right);
    }
    let whole = 1 << MIX_SHIFT;
    ((mix * left + (whole - mix) * right) >> MIX_SHIFT, left - right)
}

/// The mix whose channels change the least from one sample to the next, which
/// is a good sign of how well they can be predicted.
fn best_mix(samples: &[i32]) -> i32 {
    let cost = |mix: i32| -> u64 {
        let mut before = [(0i32, 0i32); 2];
        let mut cost = 0u64;
        for pair in samples.chunks_exact(2) {
            let now = mixed(pair[0] >> 16, pair[1] >> 16, mix);
            let bend = |a: i32, b: i32, c: i32| u64::from((a - 2 * b + c).unsigned_abs());
            cost += bend(now.0, before[0].0, before[1].0) + bend(now.1, before[0].1, before[1].1);
            before = [now, before[0]];
        }
        cost
    };
    (0..=1 << MIX_SHIFT).min_by_key(|mix| cost(*mix)).unwrap_or(0)
}

/// Keep the low `width` bits of a number, and its sign in the highest of them.
fn wrap(value: i32, width: u32) -> i32 {
    value << (32 - width) >> (32 - width)
}

/// Put in the place of every sample what the filter got wrong about it.
fn predict(samples: &mut [i32], weights: &mut [i32; ORDER], width: u32) {
    if samples.len() < 2 {
        return;
    }
    // The samples themselves are needed for longer than their places last.
    let source = samples.to_vec();
    let warm = source.len().min(ORDER + 1);
    for at in 1..warm {
        samples[at] = wrap(source[at] - source[at - 1], width);
    }
    for (window, error) in source.windows(ORDER + 2).zip(&mut samples[warm..]) {
        // Everything is counted from the oldest sample.
        let base = window[0];
        let (past, now) = (&window[1..=ORDER], window[ORDER + 1]);
        // The newest first, as the weights are.
        let past = || past.iter().rev();
        let sum = past().zip(weights.iter()).fold(0i32, |sum, (sample, weight)| {
            sum.wrapping_add(weight.wrapping_mul(sample - base))
        });
        let guess = sum.wrapping_add(1 << (WEIGHT_SHIFT - 1)) >> WEIGHT_SHIFT;
        *error = wrap(now.wrapping_sub(base).wrapping_sub(guess), width);

        // Turn each weight one step in the direction that would have helped,
        // from the oldest sample on, until that makes up for the error.
        let mut left = *error;
        let towards = left.signum();
        for (at, (sample, weight)) in past().zip(weights.iter_mut()).enumerate().rev() {
            if left == 0 || left.signum() != towards {
                break;
            }
            let away = base - sample;
            *weight -= towards * away.signum();
            // The oldest counts once, the next twice.
            let share = (ORDER - at) as i32;
            left -= share * ((towards * away.signum() * away) >> WEIGHT_SHIFT);
        }
    }
}

/// Write the errors, each with as many low bits as the size of the last ones
/// asks for, and silence as one number.
fn write_errors(errors: &[i32], width: u32, out: &mut Bits) -> Option<()> {
    let mut size = START;
    // The sample after a run of zeros is not zero, so one less is written.
    let mut after_run = 0;
    let mut at = 0;
    while at < errors.len() {
        let error = errors[at];
        // Small numbers of either sign become small numbers without one.
        let value = (error << 1 ^ error >> 31) as u32;
        let low = (31 - ((size >> 9) + 3).leading_zeros()).min(MAX_LOW_BITS);
        write_number(value - after_run, low, width, out);
        at += 1;
        if value > 0xffff {
            // Decoders differ on whether the one that was taken off counts here.
            if value - after_run <= 0xffff {
                return None;
            }
            size = 0xffff;
        } else {
            size = size + PACE * value - ((PACE * size) >> 9);
        }
        after_run = 0;

        if size < 128 && at < errors.len() {
            let zeros = errors[at..].iter().take(0xfffe).take_while(|error| **error == 0).count();
            let low = size.leading_zeros() - 24 + ((size + 16) >> 6);
            write_number(zeros as u32, low.min(MAX_LOW_BITS), 16, out);
            at += zeros;
            size = 0;
            after_run = 1;
        }
    }
    Some(())
}

/// How many times `2^low - 1` goes into the number, in ones, and the rest in
/// `low` bits. The rest is never as big as that allows, so nothing left over is
/// told apart by being one bit shorter.
fn write_number(value: u32, low: u32, width: u32, out: &mut Bits) {
    let unit = (1 << low) - 1;
    let (ones, rest) = (value / unit, value % unit);
    if ones >= MAX_ONES {
        out.put((1 << MAX_ONES) - 1, MAX_ONES);
        out.put(value, width);
        return;
    }
    out.put(((1 << ones) - 1) << 1, ones + 1);
    if rest == 0 {
        out.put(0, low - 1);
    } else {
        out.put(rest + 1, low);
    }
}

/// Writes numbers of any width, the highest bit first.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    /// Bits that do not fill a byte yet, and how many.
    rest: u64,
    count: u32,
}

impl Bits {
    fn with_capacity(bytes: usize) -> Self {
        Self { bytes: Vec::with_capacity(bytes), rest: 0, count: 0 }
    }

    /// `value` has no bits above `width`, which is at most 32.
    fn put(&mut self, value: u32, width: u32) {
        self.rest = self.rest << width | u64::from(value);
        self.count += width;
        while self.count >= 8 {
            self.count -= 8;
            self.bytes.push((self.rest >> self.count) as u8);
        }
        self.rest &= (1 << self.count) - 1;
    }

    /// The end of a packet, on a whole byte.
    fn end(mut self) -> Vec<u8> {
        self.put(7, 3);
        self.put(0, (8 - self.count) % 8);
        self.bytes
    }
}
