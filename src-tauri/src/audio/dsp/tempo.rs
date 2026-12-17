//! Tempo: playing faster or slower without moving the pitch.
//!
//! The naive way to change speed is to resample — play 48 kHz audio as if it
//! were 36 kHz and it takes a third longer. It also drops a fifth in pitch,
//! which is a different feature (a turntable) and not this one. Keeping the
//! pitch means rebuilding the signal out of its own fragments at a different
//! spacing, and that is what this is: **WSOLA**, waveform-similarity
//! overlap-add.
//!
//! One iteration:
//!
//! 1. Take a window of input `W` frames long, starting near the read head.
//! 2. Slide that start over a small search range and keep the position whose
//!    first half correlates best with the half-window of output still
//!    waiting to be crossfaded into. This is the "waveform similarity" part,
//!    and it is the whole reason the result does not sound like a stutter:
//!    the two fragments are joined where their waveforms already agree, so
//!    the join does not land mid-cycle and click.
//! 3. Crossfade that first half onto the pending tail and emit `W/2` frames.
//! 4. Keep the second half as the new tail, and advance the read head by
//!    `W/2 × ratio` — the only place the ratio appears, and why output time
//!    and input time diverge by exactly the factor asked for.
//!
//! The search runs on the **mid** signal (the channels summed), and the
//! chosen offset is applied to every channel together: searching per channel
//! would align left and right at different offsets and tear the image apart.
//!
//! Buffering costs about `W` frames of latency, 50 ms at the default window.
//! That is inside the ring's half second and the position readout accounts
//! for it the same way it accounts for the ring itself — see
//! `engine::heard_position_seconds`.
//!
//! At a ratio of exactly 1.0 none of this runs: the samples are copied, and
//! the copy is what lets the chain's bypass survive an untouched tempo knob.

/// Slowest the knob goes. Below half speed there is not enough overlap left
/// to rebuild a convincing signal from.
pub const MIN_RATIO: f32 = 0.5;

/// Fastest the knob goes. Past double, the search throws away more input
/// than it keeps and the result starts to sound skipped rather than quick.
pub const MAX_RATIO: f32 = 2.0;

/// Half the analysis window, in milliseconds. The synthesis hop: one
/// iteration emits this much audio.
const HOP_MS: f32 = 25.0;

/// How far either side of the nominal read head a segment may be taken from,
/// as a fraction of the hop. A quarter covers a cycle of anything above
/// ~160 Hz at the default hop, which is where the ear is most sensitive to a
/// bad join.
const SEARCH_FRACTION: f32 = 0.25;

/// Candidate offsets are tried every this many frames. Two rather than one
/// halves the correlation work for a join that is, at 48 kHz, 20 µs away
/// from the best one.
const SEARCH_STRIDE: usize = 2;

/// Time-stretch over interleaved frames.
#[derive(Debug)]
pub struct TimeStretch {
    ratio: f32,
    channels: usize,
    /// Synthesis hop in frames; the window is twice this.
    hop: usize,
    search: usize,
    /// Pending input, interleaved, with `search` frames of history kept in
    /// front of `read` so a candidate may look backwards.
    input: Vec<f32>,
    /// Nominal read head, in frames, into `input`.
    read: f64,
    /// The half-window of output waiting to be crossfaded into, interleaved.
    tail: Vec<f32>,
}

impl Default for TimeStretch {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeStretch {
    pub fn new() -> Self {
        Self {
            ratio: 1.0,
            channels: 0,
            hop: 0,
            search: 0,
            input: Vec::new(),
            read: 0.0,
            tail: Vec::new(),
        }
    }

    /// Size the windows for a stream. Allocates; called when one opens.
    pub fn prepare(&mut self, rate: u32, channels: u16) {
        self.channels = usize::from(channels.max(1));
        self.hop = ((rate as f32 * HOP_MS / 1000.0) as usize).max(64);
        self.search = ((self.hop as f32 * SEARCH_FRACTION) as usize).max(8);
        self.reset();
        self.input.reserve(self.channels * (self.hop * 4 + self.search * 2));
        self.tail.reserve(self.channels * self.hop);
    }

    /// Throw away everything in flight — after a seek, where the buffered
    /// input is from before the jump.
    pub fn reset(&mut self) {
        self.input.clear();
        self.tail.clear();
        self.read = 0.0;
    }

    /// `ratio` is input seconds per output second: above 1 plays faster.
    pub fn set_ratio(&mut self, ratio: f32) {
        let ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
        if ratio == self.ratio {
            return;
        }
        self.ratio = ratio;
        // Going back to unity hands the next block straight through, and the
        // fragments buffered here would arrive after it. Drop them.
        if ratio == 1.0 {
            self.reset();
        }
    }

    pub fn ratio(&self) -> f32 {
        self.ratio
    }

    pub fn is_bypass(&self) -> bool {
        self.ratio == 1.0
    }

    /// Stretch `src` into `out`, which is cleared first.
    ///
    /// The output is not `src.len() / ratio` samples long: whole hops come
    /// out, so a block's worth of input can produce none at all and the next
    /// can produce two hops. Over a track it averages to the ratio, which is
    /// what the position accounting assumes.
    pub fn process(&mut self, src: &[f32], out: &mut Vec<f32>) {
        out.clear();
        if self.is_bypass() || self.channels == 0 || self.hop == 0 {
            out.extend_from_slice(src);
            return;
        }

        self.input.extend_from_slice(src);

        let channels = self.channels;
        let hop = self.hop;
        let window = hop * 2;
        let search = self.search;
        let advance = hop as f64 * f64::from(self.ratio);

        loop {
            let frames = self.input.len() / channels;
            let nominal = self.read as usize;
            // Everything a candidate could need: the furthest start plus a
            // whole window.
            if frames < nominal + search + window {
                break;
            }

            let start =
                if self.tail.is_empty() { nominal } else { self.best_offset(nominal, hop, search) };

            if self.tail.is_empty() {
                // Nothing to join to yet: emit the first half as it is.
                let from = start * channels;
                out.extend_from_slice(&self.input[from..from + hop * channels]);
            } else {
                let from = start * channels;
                for i in 0..hop * channels {
                    let frame = i / channels;
                    // A linear crossfade, not equal-power: WSOLA has already
                    // aligned the two fragments, so they add coherently and
                    // an equal-power curve would bulge where they agree.
                    let w = frame as f32 / hop as f32;
                    out.push(self.tail[i] * (1.0 - w) + self.input[from + i] * w);
                }
            }

            // The second half of the chosen window becomes the next tail.
            let tail_from = (start + hop) * channels;
            self.tail.clear();
            self.tail.extend_from_slice(&self.input[tail_from..tail_from + hop * channels]);

            // The read head advances by the ratio from where it *nominally*
            // was, never from where the search landed: letting the search
            // move it would let small offsets accumulate into drift, and the
            // stretch would stop matching the ratio over a long track.
            self.read += advance;
            self.trim();
        }
    }

    /// Emit what is still held, at the end of a track.
    ///
    /// Only the tail: the input past it is less than a window and cannot be
    /// joined to anything. That is up to one hop of the very end of a track
    /// lost when the tempo is not 1.0, which is the cost of rebuilding the
    /// signal out of overlapping fragments.
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        out.clear();
        if self.is_bypass() {
            return;
        }
        out.extend_from_slice(&self.tail);
        self.reset();
    }

    /// The start frame, within ±`search` of `nominal`, whose first `hop`
    /// frames best match the pending tail.
    fn best_offset(&self, nominal: usize, hop: usize, search: usize) -> usize {
        let channels = self.channels;
        let frames = self.input.len() / channels;
        let lowest = nominal.saturating_sub(search);
        let highest = (nominal + search).min(frames - hop * 2);
        if highest <= lowest {
            return lowest;
        }

        let mut best = nominal.clamp(lowest, highest);
        let mut best_score = f32::NEG_INFINITY;

        let mut candidate = lowest;
        while candidate <= highest {
            let mut score = 0.0_f32;
            let from = candidate * channels;
            // Correlate on the mid signal: one offset has to suit every
            // channel, so the thing being matched must be every channel.
            for frame in 0..hop {
                let a = &self.tail[frame * channels..frame * channels + channels];
                let b = &self.input[from + frame * channels..from + frame * channels + channels];
                let mid_a: f32 = a.iter().sum();
                let mid_b: f32 = b.iter().sum();
                score += mid_a * mid_b;
            }
            if score > best_score {
                best_score = score;
                best = candidate;
            }
            candidate += SEARCH_STRIDE;
        }

        best
    }

    /// Drop input the search can no longer reach back to.
    fn trim(&mut self) {
        let channels = self.channels;
        let keep_from = (self.read as usize).saturating_sub(self.search);
        if keep_from == 0 {
            return;
        }
        self.input.drain(..keep_from * channels);
        self.read -= keep_from as f64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, freq: f32, frames: usize, channels: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * channels);
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * 0.5;
            for _ in 0..channels {
                out.push(s);
            }
        }
        out
    }

    /// Run a whole signal through in blocks, as the engine does.
    fn stretch(ts: &mut TimeStretch, src: &[f32], channels: usize) -> Vec<f32> {
        let mut out = Vec::new();
        let mut block = Vec::new();
        for chunk in src.chunks(4096 * channels) {
            ts.process(chunk, &mut block);
            out.extend_from_slice(&block);
        }
        ts.flush(&mut block);
        out.extend_from_slice(&block);
        out
    }

    #[test]
    fn unity_is_a_copy_rather_than_a_rebuild() {
        let mut ts = TimeStretch::new();
        ts.prepare(48_000, 2);
        ts.set_ratio(1.0);
        assert!(ts.is_bypass());

        let source = sine(48_000, 440.0, 4096, 2);
        let out = stretch(&mut ts, &source, 2);
        assert_eq!(out, source);
    }

    #[test]
    fn the_ratio_is_out_of_range_values_clamped_rather_than_refused() {
        let mut ts = TimeStretch::new();
        ts.set_ratio(9.0);
        assert_eq!(ts.ratio(), MAX_RATIO);
        ts.set_ratio(0.01);
        assert_eq!(ts.ratio(), MIN_RATIO);
    }

    #[test]
    fn output_length_follows_the_ratio() {
        for ratio in [0.5_f32, 0.75, 1.25, 1.5, 2.0] {
            let mut ts = TimeStretch::new();
            ts.prepare(48_000, 2);
            ts.set_ratio(ratio);

            let frames = 48_000 * 2;
            let source = sine(48_000, 440.0, frames, 2);
            let out = stretch(&mut ts, &source, 2);

            let produced = (out.len() / 2) as f32;
            let expected = frames as f32 / ratio;
            let error = (produced - expected).abs() / expected;
            assert!(error < 0.05, "ratio {ratio} produced {produced} frames, wanted {expected}");
        }
    }

    #[test]
    fn a_stretched_sine_keeps_its_pitch_and_its_level() {
        let rate = 48_000;
        let mut ts = TimeStretch::new();
        ts.prepare(rate, 1);
        ts.set_ratio(1.5);

        let source = sine(rate, 440.0, rate as usize, 1);
        let out = stretch(&mut ts, &source, 1);
        assert!(out.len() > 1000);

        // Zero crossings per second are the pitch: a resampler would move
        // them, a time-stretch must not.
        let crossings = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        let seconds = out.len() as f32 / rate as f32;
        let hz = crossings as f32 / seconds;
        assert!((hz - 440.0).abs() < 12.0, "pitch moved to {hz} Hz");

        // And the crossfades must not have cancelled the signal away.
        let rms = (out.iter().map(|s| s * s).sum::<f32>() / out.len() as f32).sqrt();
        assert!(rms > 0.2, "level collapsed to {rms}");
    }

    #[test]
    fn nothing_it_produces_is_non_finite() {
        let mut ts = TimeStretch::new();
        ts.prepare(44_100, 2);
        ts.set_ratio(0.5);
        let source: Vec<f32> =
            (0..44_100 * 2).map(|i| if i % 3 == 0 { 0.9 } else { -0.9 }).collect();
        let out = stretch(&mut ts, &source, 2);
        assert!(out.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn a_reset_drops_what_was_buffered() {
        let mut ts = TimeStretch::new();
        ts.prepare(48_000, 2);
        ts.set_ratio(1.5);
        let mut out = Vec::new();
        ts.process(&sine(48_000, 440.0, 8192, 2), &mut out);
        ts.reset();
        assert!(ts.input.is_empty() && ts.tail.is_empty());
    }
}
