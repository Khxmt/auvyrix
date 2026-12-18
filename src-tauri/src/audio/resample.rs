//! Sample-rate conversion for the shared-mode path.
//!
//! Shared mode cannot choose its rate: the Windows mixer runs at whatever the
//! user configured, so a 44.1 kHz track played on a 48 kHz endpoint has to be
//! converted by us. This is a windowed-sinc converter — each output frame is
//! the input convolved with a Blackman-windowed sinc kernel centred on the
//! corresponding input position — which holds the passband flat up to the
//! lower of the two rates' Nyquist limits instead of rolling it off the way
//! linear interpolation does (linear is still a large error at 10 kHz on a
//! 44.1→48 kHz conversion). It replaced the phase 1 linear interpolator in
//! phase 5.
//!
//! **Unit ratio is a bypass, not a conversion.** When source and device rates
//! match, samples are copied untouched rather than run through a kernel that
//! would reproduce them to within rounding and still perturb them. Phase 2's
//! bit-perfect check depends on that bypass being exact.
//!
//! **Emission is delayed by the kernel's half-width, and that is deliberate.**
//! An output frame is only produced once every input frame its kernel needs
//! has arrived, which makes the conversion independent of how the stream is
//! blocked: the same stream converts identically whether fed in one block or
//! many, bit for bit. The cost is latency — the last half-width of a track
//! sits in the buffer until [`WindowedSincResampler::flush`] is called at its
//! end (the engine does this before a gapless swap and at EOF, so no tail is
//! lost there; a format-switch reopen keeps its inherent gap either way).

/// Zero crossings of the sinc kernel on each side of its centre. 16 with a
/// Blackman window puts the stopband floor and passband ripple both below
/// audibility for this application, at a cost of 32 multiply-adds per
/// output sample per channel in the worst (equal-rate-cutoff) case.
const ZERO_CROSSINGS: f64 = 16.0;

/// Windowed-sinc resampler over interleaved `f32` frames.
pub struct WindowedSincResampler {
    channels: usize,
    /// Input frames consumed per output frame: `src_rate / dst_rate`.
    ratio: f64,
    /// Cutoff as a fraction of the input rate: `min(1, dst/src)`. Below 1 when
    /// downsampling, which widens the kernel so nothing above the destination
    /// Nyquist folds back into the passband.
    cutoff: f64,
    /// Kernel half-width in input frames: `ZERO_CROSSINGS / cutoff`.
    half_width: f64,
    /// Buffered input, from `start_frame` (absolute) to the newest frame fed.
    buf: Vec<f32>,
    /// Absolute index of `buf`'s first frame.
    start_frame: i64,
    /// Absolute input-frame position of the next output frame to produce.
    next_pos: f64,
    /// Scratch for one output frame's kernel weights, reused across frames.
    weights: Vec<f32>,
    /// Set by `flush`: the tail has been emitted and nothing more is coming
    /// until `reset` (a seek rebuilds the resampler anyway).
    flushed: bool,
}

impl WindowedSincResampler {
    pub fn new(channels: u16, src_rate: u32, dst_rate: u32) -> Self {
        let channels = usize::from(channels.max(1));
        let (ratio, cutoff) = if src_rate == 0 || dst_rate == 0 {
            (1.0, 1.0)
        } else {
            let ratio = f64::from(src_rate) / f64::from(dst_rate);
            (ratio, ratio.recip().min(1.0))
        };
        Self {
            channels,
            ratio,
            cutoff,
            half_width: ZERO_CROSSINGS / cutoff.max(1e-9),
            buf: Vec::new(),
            start_frame: 0,
            next_pos: 0.0,
            weights: Vec::new(),
            flushed: false,
        }
    }

    /// True when source and device rates match, so samples pass through.
    pub fn is_bypass(&self) -> bool {
        self.ratio == 1.0
    }

    /// Drop every buffered frame and restart positions — after a seek, where
    /// the audio either side of the jump is unrelated.
    pub fn reset(&mut self) {
        self.buf.clear();
        self.weights.clear();
        self.start_frame = 0;
        self.next_pos = 0.0;
        self.flushed = false;
    }

    /// How much room `process` needs for `input_samples` of input. An
    /// over-estimate by the latency frames, which is fine for a reserve.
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
    /// engine can reuse one buffer for the life of a track. Output lags input
    /// by the kernel half-width; see the module doc.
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
        self.buf.extend_from_slice(&input[..frames * ch]);
        out.reserve(self.output_capacity(input.len()));

        // Emit only centres whose whole kernel is buffered: floor(p + half)
        // must be a buffered frame, i.e. p + half < end.
        let end = self.end_frame() as f64;
        while self.next_pos + self.half_width < end {
            self.emit_at(self.next_pos, out);
            self.next_pos += self.ratio;
        }
        self.prune();
    }

    /// Emit everything still buffered, kernel clamped to what exists, and
    /// report whether anything came out. For the end of a track, where no
    /// more input is arriving to complete the last kernels.
    ///
    /// Idempotent: a second call emits nothing. Weights renormalise over the
    /// available taps, so a constant signal stays that constant to the last
    /// frame.
    pub fn flush(&mut self, out: &mut Vec<f32>) -> bool {
        out.clear();
        if self.is_bypass() || self.flushed || self.buf.is_empty() {
            self.flushed = true;
            return false;
        }
        let last = (self.end_frame() - 1) as f64;
        let mut emitted = false;
        while self.next_pos <= last + 1e-9 {
            self.emit_at(self.next_pos, out);
            self.next_pos += self.ratio;
            emitted = true;
        }
        self.flushed = true;
        emitted
    }

    /// Absolute index one past the newest buffered frame.
    fn end_frame(&self) -> i64 {
        self.start_frame + (self.buf.len() / self.channels) as i64
    }

    /// Drop frames no future kernel can reach: the next centre is at
    /// `next_pos`, and its kernel starts at `ceil(next_pos - half_width)`.
    fn prune(&mut self) {
        let keep_from = (self.next_pos - self.half_width).ceil() as i64;
        if keep_from > self.start_frame {
            let drop_frames =
                (keep_from - self.start_frame).min(self.end_frame() - self.start_frame);
            if drop_frames > 0 {
                self.buf.drain(..(drop_frames as usize) * self.channels);
                self.start_frame += drop_frames;
            }
        }
    }

    /// One output frame at absolute input position `p`, appended to `out`.
    /// Taps outside the buffered range are skipped and the weights
    /// renormalise over what remains, which is what makes the stream edges
    /// (start, and `flush`) behave without inventing silence.
    fn emit_at(&mut self, p: f64, out: &mut Vec<f32>) {
        let ch = self.channels;
        let first = (p - self.half_width).ceil() as i64;
        let last = (p + self.half_width).floor() as i64;
        let lo = first.max(self.start_frame);
        let hi = last.min(self.end_frame() - 1);

        self.weights.clear();
        let mut sum = 0.0f32;
        let self_start = self.start_frame;
        for k in lo..=hi {
            let t = k as f64 - p;
            let x = t / self.half_width;
            // Blackman window over the kernel's support.
            let window = 0.42
                + 0.5 * (std::f64::consts::PI * x).cos()
                + 0.08 * (2.0 * std::f64::consts::PI * x).cos();
            let u = self.cutoff * t;
            let sinc = if u.abs() < 1e-9 {
                1.0
            } else {
                (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u)
            };
            let w = (self.cutoff * sinc * window) as f32;
            self.weights.push(w);
            sum += w;
        }

        if sum.abs() < 1e-12 {
            out.extend(std::iter::repeat_n(0.0, ch));
            return;
        }
        let base = ((lo - self_start) as usize) * ch;
        for c in 0..ch {
            let mut acc = 0.0f32;
            for (i, w) in self.weights.iter().enumerate() {
                acc += w * self.buf[base + i * ch + c];
            }
            out.push(acc / sum);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_rates_pass_through_untouched() {
        let mut r = WindowedSincResampler::new(2, 44_100, 44_100);
        assert!(r.is_bypass());

        let input = [0.1, -0.2, 0.3, -0.4, 0.5, -0.6];
        let mut out = Vec::new();
        r.process(&input, &mut out);

        // Bit-identical, not merely close: phase 2's bit-perfect claim rests
        // on the bypass changing nothing at all.
        assert_eq!(out, input, "unit ratio must not perturb samples");

        let mut tail = Vec::new();
        assert!(!r.flush(&mut tail) && tail.is_empty(), "a bypass has no tail to flush");
    }

    #[test]
    fn halving_the_rate_roughly_halves_the_frames_once_flushed() {
        // 44.1k -> 22.05k, ratio 2.0: two input frames per output frame. The
        // unflushed count is short by the kernel latency, which is the
        // documented delay emission; `flush` recovers the tail.
        let mut r = WindowedSincResampler::new(1, 44_100, 22_050);
        assert!(!r.is_bypass());

        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        let unflushed = out.len();

        let mut tail = Vec::new();
        assert!(r.flush(&mut tail), "the tail must come out on flush");
        out.extend_from_slice(&tail);

        assert!(unflushed < out.len(), "flush must add the delayed tail");
        assert!((out.len() as i64 - 50).abs() <= 1, "got {} frames", out.len());

        // And a second flush is a no-op, not a replay.
        let mut again = Vec::new();
        assert!(!r.flush(&mut again) && again.is_empty());
    }

    #[test]
    fn doubling_the_rate_roughly_doubles_the_frames_once_flushed() {
        let mut r = WindowedSincResampler::new(1, 22_050, 44_100);
        let input: Vec<f32> = (0..50).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        let mut tail = Vec::new();
        assert!(r.flush(&mut tail));
        out.extend_from_slice(&tail);

        assert!((out.len() as i64 - 100).abs() <= 2, "got {} frames", out.len());
    }

    #[test]
    fn a_ramp_stays_monotonic_through_conversion() {
        // Interior only: at the stream edges the kernel is clamped and
        // renormalised, which is allowed to bend the first and last
        // half-width of outputs. Inside, a symmetric normalised kernel
        // reproduces a ramp exactly, so any reversal means an indexing bug.
        let mut r = WindowedSincResampler::new(1, 48_000, 44_100);
        let input: Vec<f32> = (0..480).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);

        let interior = &out[40..out.len().saturating_sub(40)];
        assert!(interior.len() > 100, "too little converted to judge: {}", out.len());
        for pair in interior.windows(2) {
            assert!(pair[1] >= pair[0], "ramp went backwards: {pair:?}");
        }
    }

    #[test]
    fn channels_stay_in_their_lanes() {
        // Left constant 1.0, right constant -1.0. The kernel must never mix
        // them, however the frames land — constants renormalise exactly.
        let mut r = WindowedSincResampler::new(2, 48_000, 44_100);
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
        // The property that makes delayed emission worth its latency: the
        // same stream must convert identically whether fed in one block or
        // many, bit for bit in practice.
        let input: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.01).sin()).collect();

        let mut whole = WindowedSincResampler::new(1, 44_100, 48_000);
        let mut expected = Vec::new();
        whole.process(&input, &mut expected);

        let mut split = WindowedSincResampler::new(1, 44_100, 48_000);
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
    fn a_passband_sine_keeps_its_amplitude() {
        // The property linear interpolation failed: a 10 kHz sine converted
        // 48k -> 44.1k must come through at (nearly) its own amplitude, not
        // rolled off by the triangles. RMS over the interior, edges aside.
        let rate = 48_000f32;
        let input: Vec<f32> = (0..4800)
            .map(|i| (2.0 * std::f32::consts::PI * 10_000.0 * i as f32 / rate).sin())
            .collect();

        let mut r = WindowedSincResampler::new(1, 48_000, 44_100);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        let mut tail = Vec::new();
        assert!(r.flush(&mut tail));
        out.extend_from_slice(&tail);

        let third = out.len() / 3;
        let interior = &out[third..2 * third];
        let rms = (interior.iter().map(|s| s * s).sum::<f32>() / interior.len() as f32).sqrt();
        let expected = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (rms - expected).abs() < expected * 0.03,
            "10 kHz RMS {rms}, wanted about {expected}"
        );
    }

    #[test]
    fn reset_clears_history_so_a_seek_does_not_interpolate_across_the_jump() {
        let mut r = WindowedSincResampler::new(1, 44_100, 48_000);
        let mut out = Vec::new();
        r.process(&[1.0; 64], &mut out);

        r.reset();
        out.clear();
        r.process(&[-1.0; 64], &mut out);

        // Without the reset the first output frames would be warmed by +1s.
        assert!(!out.is_empty());
        assert!(out.iter().all(|&s| (s + 1.0).abs() < 1e-6), "history bled across the seek");
    }

    #[test]
    fn empty_input_produces_empty_output() {
        let mut r = WindowedSincResampler::new(2, 44_100, 48_000);
        let mut out = vec![1.0, 2.0];
        r.process(&[], &mut out);
        assert!(out.is_empty(), "process must clear its output buffer");
    }

    #[test]
    fn a_zero_rate_degrades_to_bypass_rather_than_dividing_by_zero() {
        let r = WindowedSincResampler::new(2, 0, 48_000);
        assert!(r.is_bypass());
    }
}
