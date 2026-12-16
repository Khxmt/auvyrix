//! Sample-rate conversion for the shared-mode path.
//!
//! Shared mode cannot choose its rate: the Windows mixer runs at whatever the
//! user configured, so a 44.1 kHz track played on a 48 kHz endpoint has to be
//! converted by us. This is linear interpolation, which is cheap and adds
//! audible high-frequency error on large ratios.
//!
//! That is an accepted trade for phase 1 and is confined to a path that can
//! never be bit-perfect anyway — shared mode already traverses the mixer.
//! Phase 5 replaces this with a windowed-sinc resampler under `dsp/`.
//!
//! **Unit ratio is a bypass, not a conversion.** When source and device rates
//! match, samples are copied untouched rather than run through interpolation
//! that would multiply every sample by 1.0 and still perturb it. Phase 2's
//! bit-perfect check depends on that bypass being exact.

/// Linear-interpolating resampler over interleaved `f32` frames.
///
/// Carries one frame of history across calls, so a stream split into blocks
/// converts identically to the same stream converted in one pass. Without that
/// history every block boundary would produce a discontinuity — a click once
/// per buffer.
pub struct LinearResampler {
    channels: usize,
    /// Input frames consumed per output frame: `src_rate / dst_rate`.
    ratio: f64,
    /// Read position in the virtual array `[prev] ++ input`, in frames.
    pos: f64,
    /// Final frame of the previous block, index 0 of the virtual array.
    prev: Vec<f32>,
    has_prev: bool,
}

impl LinearResampler {
    pub fn new(channels: u16, src_rate: u32, dst_rate: u32) -> Self {
        let channels = channels.max(1) as usize;
        let ratio = if src_rate == 0 || dst_rate == 0 {
            1.0
        } else {
            f64::from(src_rate) / f64::from(dst_rate)
        };
        Self { channels, ratio, pos: 0.0, prev: vec![0.0; channels], has_prev: false }
    }

    /// True when source and device rates match, so samples pass through.
    pub fn is_bypass(&self) -> bool {
        self.ratio == 1.0
    }

    /// Drop the carried history, e.g. after a seek, where the previous frame is
    /// from somewhere else entirely and would interpolate across the jump.
    pub fn reset(&mut self) {
        self.pos = 0.0;
        self.has_prev = false;
        self.prev.fill(0.0);
    }

    /// Output samples `process` may produce for `input_samples` of input.
    pub fn output_capacity(&self, input_samples: usize) -> usize {
        if self.is_bypass() {
            return input_samples;
        }
        let frames = input_samples / self.channels;
        ((frames as f64 / self.ratio).ceil() as usize + 2) * self.channels
    }

    /// Convert `input` (interleaved) and append the result to `out`.
    ///
    /// `out` is cleared first. It is passed in rather than returned so the
    /// engine can reuse one buffer for the life of a track.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        out.clear();
        if input.is_empty() {
            return;
        }

        if self.is_bypass() {
            out.extend_from_slice(input);
            return;
        }

        let ch = self.channels;
        let frames = input.len() / ch;
        if frames == 0 {
            return;
        }

        // First block: seed the history from the first frame so the virtual
        // array is well defined without inventing silence before the track.
        if !self.has_prev {
            self.prev.copy_from_slice(&input[..ch]);
            self.has_prev = true;
            self.pos = 0.0;
        }

        out.reserve(self.output_capacity(input.len()));

        // Virtual array: index 0 is `prev`, index i+1 is input frame i.
        // Producing stops at pos == frames, where the right-hand sample of the
        // interpolation would be the first frame of the *next* block.
        let virt = |i: usize, c: usize, prev: &[f32]| -> f32 {
            if i == 0 {
                prev[c]
            } else {
                input[(i - 1) * ch + c]
            }
        };

        while self.pos < frames as f64 {
            let idx = self.pos.floor() as usize;
            let frac = (self.pos - idx as f64) as f32;
            for c in 0..ch {
                let a = virt(idx, c, &self.prev);
                let b = virt(idx + 1, c, &self.prev);
                out.push(a + (b - a) * frac);
            }
            self.pos += self.ratio;
        }

        // Shift the coordinate system: the last input frame becomes the new
        // history, so the next call continues the same interpolation.
        self.prev.copy_from_slice(&input[(frames - 1) * ch..frames * ch]);
        self.pos -= frames as f64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_rates_pass_through_untouched() {
        let mut r = LinearResampler::new(2, 44_100, 44_100);
        assert!(r.is_bypass());

        let input = [0.1, -0.2, 0.3, -0.4, 0.5, -0.6];
        let mut out = Vec::new();
        r.process(&input, &mut out);

        // Bit-identical, not merely close: phase 2's bit-perfect claim rests
        // on the bypass changing nothing at all.
        assert_eq!(out, input, "unit ratio must not perturb samples");
    }

    #[test]
    fn halving_the_rate_roughly_halves_the_frames() {
        // 44.1k -> 22.05k, ratio 2.0: two input frames per output frame.
        let mut r = LinearResampler::new(1, 44_100, 22_050);
        assert!(!r.is_bypass());

        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);

        assert!((out.len() as i64 - 50).abs() <= 1, "got {} frames", out.len());
    }

    #[test]
    fn doubling_the_rate_roughly_doubles_the_frames() {
        let mut r = LinearResampler::new(1, 22_050, 44_100);
        let input: Vec<f32> = (0..50).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);

        assert!((out.len() as i64 - 100).abs() <= 2, "got {} frames", out.len());
    }

    #[test]
    fn a_ramp_stays_monotonic_through_conversion() {
        // Linear interpolation of a linear signal should stay linear: any
        // non-monotonic output means the indexing is wrong.
        let mut r = LinearResampler::new(1, 48_000, 44_100);
        let input: Vec<f32> = (0..480).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);

        for pair in out.windows(2) {
            assert!(pair[1] >= pair[0], "ramp went backwards: {pair:?}");
        }
    }

    #[test]
    fn channels_stay_in_their_lanes() {
        // Left constant 1.0, right constant -1.0. Interpolation must never mix
        // them, however the frames land.
        let mut r = LinearResampler::new(2, 48_000, 44_100);
        let input: Vec<f32> = (0..200).flat_map(|_| [1.0f32, -1.0f32]).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);

        assert!(out.len() % 2 == 0, "output must be whole frames");
        for frame in out.chunks_exact(2) {
            assert!((frame[0] - 1.0).abs() < 1e-6, "left leaked: {frame:?}");
            assert!((frame[1] + 1.0).abs() < 1e-6, "right leaked: {frame:?}");
        }
    }

    #[test]
    fn block_splitting_matches_a_single_pass() {
        // The property that makes the carried history worth having: the same
        // stream must convert identically whether fed in one block or many.
        let input: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.01).sin()).collect();

        let mut whole = LinearResampler::new(1, 44_100, 48_000);
        let mut expected = Vec::new();
        whole.process(&input, &mut expected);

        let mut split = LinearResampler::new(1, 44_100, 48_000);
        let mut actual = Vec::new();
        let mut chunk_out = Vec::new();
        for chunk in input.chunks(97) {
            split.process(chunk, &mut chunk_out);
            actual.extend_from_slice(&chunk_out);
        }

        assert_eq!(actual.len(), expected.len(), "block splitting changed the frame count");
        for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
            assert!((a - b).abs() < 1e-6, "sample {i} differs: {a} vs {b}");
        }
    }

    #[test]
    fn reset_clears_history_so_a_seek_does_not_interpolate_across_the_jump() {
        let mut r = LinearResampler::new(1, 44_100, 48_000);
        let mut out = Vec::new();
        r.process(&[1.0; 64], &mut out);

        r.reset();
        out.clear();
        r.process(&[-1.0; 64], &mut out);

        // Without the reset the first output frames would ramp down from +1.
        assert!(out.iter().all(|&s| (s + 1.0).abs() < 1e-6), "history bled across the seek");
    }

    #[test]
    fn empty_input_produces_empty_output() {
        let mut r = LinearResampler::new(2, 44_100, 48_000);
        let mut out = vec![1.0, 2.0];
        r.process(&[], &mut out);
        assert!(out.is_empty(), "process must clear its output buffer");
    }

    #[test]
    fn a_zero_rate_degrades_to_bypass_rather_than_dividing_by_zero() {
        let r = LinearResampler::new(2, 0, 48_000);
        assert!(r.is_bypass());
    }
}
