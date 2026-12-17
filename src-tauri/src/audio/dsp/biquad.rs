//! Second-order IIR sections, and the cookbook formulae that fill them.
//!
//! Every tone-shaping stage in the chain is built from these: the graphic EQ
//! is ten peaking sections in cascade, the tone controls are one shelf each.
//! The transfer function is the textbook one,
//!
//! ```text
//!         b0 + b1 z^-1 + b2 z^-2
//!  H(z) = ----------------------
//!          1 + a1 z^-1 + a2 z^-2
//! ```
//!
//! with the coefficients already divided through by `a0`, because dividing
//! once when they are computed is cheaper than dividing per sample.
//!
//! **Transposed direct form II**, not direct form I. Both realise the same
//! transfer function with fixed coefficients; they do not behave the same way
//! when the coefficients *move*, which here they do on every settings change.
//! The transposed form keeps its state in the output's units, so a coefficient
//! that changes between one sample and the next perturbs the output rather
//! than ringing a state variable that no longer matches it.
//!
//! **Coefficients are ramped, never stepped.** Dropping a new set in on one
//! sample boundary is audible as a click — zipper noise when a slider is
//! dragged, which is exactly when it happens. [`Biquad::set`] therefore aims
//! at the new set and [`Biquad::process`] walks the live set towards it over
//! roughly [`SMOOTHING_MS`], then latches onto it exactly and takes the
//! cheaper settled path until the next change.
//!
//! Nothing here allocates once [`Biquad::prepare`] has sized the per-channel
//! state, and nothing here logs: every one of these runs on the engine thread,
//! inside the decode loop.

/// How long a coefficient change takes to arrive, in milliseconds.
///
/// Long enough that a dragged slider cannot click, short enough that the
/// filter is where the slider is by the time the hand has stopped. The
/// roadmap's figure.
pub const SMOOTHING_MS: f32 = 20.0;

/// Below this total distance the live coefficients are snapped onto the
/// target and the section goes back to its settled path.
///
/// Around `f32`'s own resolution for numbers of this size: chasing further
/// would be chasing rounding error, and the section would never settle.
const SETTLE_EPSILON: f32 = 1e-5;

/// How long a ramp may run before it is snapped onto its target, as a
/// multiple of [`SMOOTHING_MS`].
///
/// An exponential approach never actually arrives, and `is_identity` — which
/// the bit-perfect claim reads — has to be able to become true again after
/// the EQ is flattened. Eight time constants is 0.03% of the change left to
/// snap, which is inaudible, and bounds the ramp at a sixth of a second.
const RAMP_LIMIT: f32 = 8.0;

/// One section's coefficients, normalised by `a0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coefficients {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl Default for Coefficients {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Coefficients {
    /// Passes the signal through untouched: `y[n] = x[n]`.
    ///
    /// Used for a band whose gain is zero and for one whose centre is above
    /// what the sample rate can represent — see [`Self::peaking`].
    pub const IDENTITY: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    /// A peaking (bell) section: `gain_db` at `freq`, falling away either
    /// side at a rate set by `q`.
    ///
    /// Returns [`Self::IDENTITY`] for a band the sample rate cannot carry.
    /// At 44.1 kHz the 16 kHz band is real; at 8 kHz it is above Nyquist and
    /// the formula below would fold it back down as a resonance somewhere it
    /// has no business being.
    pub fn peaking(rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if gain_db == 0.0 {
            return Self::IDENTITY;
        }
        let Some((sin, cos)) = omega(rate, freq) else { return Self::IDENTITY };
        let a = 10.0_f64.powf(f64::from(gain_db) / 40.0);
        let alpha = sin / (2.0 * f64::from(q).max(0.05));

        normalise(
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        )
    }

    /// A low shelf: `gain_db` below `freq`, unity above it.
    pub fn low_shelf(rate: f32, freq: f32, gain_db: f32) -> Self {
        if gain_db == 0.0 {
            return Self::IDENTITY;
        }
        let Some((sin, cos)) = omega(rate, freq) else { return Self::IDENTITY };
        let a = 10.0_f64.powf(f64::from(gain_db) / 40.0);
        // Shelf slope S = 1: the gentlest the cookbook form allows without
        // the slope overshooting into a resonance at the corner.
        let alpha = sin / 2.0 * std::f64::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        normalise(
            a * ((a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha,
        )
    }

    /// A high shelf: `gain_db` above `freq`, unity below it.
    pub fn high_shelf(rate: f32, freq: f32, gain_db: f32) -> Self {
        if gain_db == 0.0 {
            return Self::IDENTITY;
        }
        let Some((sin, cos)) = omega(rate, freq) else { return Self::IDENTITY };
        let a = 10.0_f64.powf(f64::from(gain_db) / 40.0);
        let alpha = sin / 2.0 * std::f64::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        normalise(
            a * ((a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha,
        )
    }

    /// Response magnitude at `freq`, as a linear ratio.
    ///
    /// Not used by the audio path — it is what the tests assert against the
    /// analytic figure, and what the UI's response curve is drawn from on the
    /// other side of the bridge.
    pub fn magnitude_at(&self, rate: f32, freq: f32) -> f32 {
        let w = 2.0 * std::f64::consts::PI * f64::from(freq) / f64::from(rate.max(1.0));
        let (sin1, cos1) = w.sin_cos();
        let (sin2, cos2) = (2.0 * w).sin_cos();

        let (b0, b1, b2) = (f64::from(self.b0), f64::from(self.b1), f64::from(self.b2));
        let (a1, a2) = (f64::from(self.a1), f64::from(self.a2));

        let num_re = b0 + b1 * cos1 + b2 * cos2;
        let num_im = -(b1 * sin1 + b2 * sin2);
        let den_re = 1.0 + a1 * cos1 + a2 * cos2;
        let den_im = -(a1 * sin1 + a2 * sin2);

        let num = (num_re * num_re + num_im * num_im).sqrt();
        let den = (den_re * den_re + den_im * den_im).sqrt();
        if den == 0.0 {
            return 1.0;
        }
        (num / den) as f32
    }

    fn distance(self, other: Self) -> f32 {
        (self.b0 - other.b0).abs()
            + (self.b1 - other.b1).abs()
            + (self.b2 - other.b2).abs()
            + (self.a1 - other.a1).abs()
            + (self.a2 - other.a2).abs()
    }
}

/// The sine and cosine of `w0`, or `None` when `freq` is not representable at
/// `rate` (at or above Nyquist, or either value nonsensical).
fn omega(rate: f32, freq: f32) -> Option<(f64, f64)> {
    if !(rate.is_finite() && freq.is_finite()) || rate <= 0.0 || freq <= 0.0 {
        return None;
    }
    // 0.49 rather than 0.5: a section centred exactly at Nyquist is a
    // degenerate one, and the band is better absent than wrong.
    if freq >= rate * 0.49 {
        return None;
    }
    let w0 = 2.0 * std::f64::consts::PI * f64::from(freq) / f64::from(rate);
    let (sin, cos) = w0.sin_cos();
    Some((sin, cos))
}

/// Divide through by `a0` and narrow to `f32`.
fn normalise(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Coefficients {
    if a0 == 0.0 || !a0.is_finite() {
        return Coefficients::IDENTITY;
    }
    Coefficients {
        b0: (b0 / a0) as f32,
        b1: (b1 / a0) as f32,
        b2: (b2 / a0) as f32,
        a1: (a1 / a0) as f32,
        a2: (a2 / a0) as f32,
    }
}

/// One section's state for one channel.
#[derive(Debug, Clone, Copy, Default)]
struct State {
    z1: f32,
    z2: f32,
}

/// A biquad section applied across a block of interleaved frames.
///
/// Holds one state per channel, so the channels of a stereo stream are
/// filtered independently while sharing one set of coefficients.
#[derive(Debug, Clone)]
pub struct Biquad {
    target: Coefficients,
    live: Coefficients,
    settled: bool,
    /// One-pole smoothing step per frame, from [`SMOOTHING_MS`].
    alpha: f32,
    /// Frames the current ramp may still run for; see [`RAMP_LIMIT`].
    ramp_left: usize,
    /// What a fresh ramp's budget is, from the stream's rate.
    ramp_frames: usize,
    states: Vec<State>,
}

impl Default for Biquad {
    fn default() -> Self {
        Self::new()
    }
}

impl Biquad {
    pub fn new() -> Self {
        Self {
            target: Coefficients::IDENTITY,
            live: Coefficients::IDENTITY,
            settled: true,
            alpha: 1.0,
            ramp_left: 0,
            ramp_frames: 0,
            states: Vec::new(),
        }
    }

    /// Size the per-channel state and set the smoothing rate for `rate`.
    ///
    /// Allocates, so it is called when a stream opens and never from the
    /// block loop.
    pub fn prepare(&mut self, rate: u32, channels: u16) {
        let channels = usize::from(channels.max(1));
        self.states.clear();
        self.states.resize(channels, State::default());

        let frames = (SMOOTHING_MS * rate as f32 / 1000.0).max(1.0);
        // A one-pole step that covers ~63% of the distance in SMOOTHING_MS.
        self.alpha = 1.0 - (-1.0 / frames).exp();
        self.ramp_frames = (frames * RAMP_LIMIT) as usize;
    }

    /// Clear the filter's memory without touching its tuning.
    ///
    /// Called after a seek: the samples either side of a jump are unrelated,
    /// and state carried across one is a click.
    pub fn reset(&mut self) {
        for state in &mut self.states {
            *state = State::default();
        }
    }

    /// Aim at `coefficients`. The ramp is walked in [`Self::process`].
    pub fn set(&mut self, coefficients: Coefficients) {
        if coefficients == self.target {
            return;
        }
        self.target = coefficients;
        self.settled = false;
        self.ramp_left = self.ramp_frames;
    }

    /// Jump straight to `coefficients`, with no ramp — for a stream that is
    /// not running yet, where there is nothing to click.
    pub fn set_now(&mut self, coefficients: Coefficients) {
        self.target = coefficients;
        self.live = coefficients;
        self.settled = true;
        self.ramp_left = 0;
    }

    /// Whether this section currently passes the signal through untouched.
    pub fn is_identity(&self) -> bool {
        self.settled && self.target == Coefficients::IDENTITY
    }

    /// Filter `buf` in place, interleaved, `channels` per frame.
    pub fn process(&mut self, buf: &mut [f32], channels: usize) {
        if channels == 0 || self.states.len() < channels || self.is_identity() {
            return;
        }

        if self.settled {
            let c = self.live;
            for frame in buf.chunks_mut(channels) {
                for (ch, sample) in frame.iter_mut().enumerate() {
                    *sample = step(&mut self.states[ch], c, *sample);
                }
            }
            return;
        }

        // Ramping: one lerp of five coefficients per *frame*, not per sample,
        // so both channels of a frame are filtered by the same set and a
        // stereo image cannot shear while the ramp runs.
        let alpha = self.alpha;
        for frame in buf.chunks_mut(channels) {
            self.live.b0 += (self.target.b0 - self.live.b0) * alpha;
            self.live.b1 += (self.target.b1 - self.live.b1) * alpha;
            self.live.b2 += (self.target.b2 - self.live.b2) * alpha;
            self.live.a1 += (self.target.a1 - self.live.a1) * alpha;
            self.live.a2 += (self.target.a2 - self.live.a2) * alpha;

            let c = self.live;
            for (ch, sample) in frame.iter_mut().enumerate() {
                *sample = step(&mut self.states[ch], c, *sample);
            }
        }

        self.ramp_left = self.ramp_left.saturating_sub(buf.len() / channels);
        if self.ramp_left == 0 || self.live.distance(self.target) < SETTLE_EPSILON {
            self.live = self.target;
            self.settled = true;
        }
    }
}

/// One sample through one section, transposed direct form II.
#[inline]
fn step(state: &mut State, c: Coefficients, x: f32) -> f32 {
    let y = c.b0 * x + state.z1;
    state.z1 = c.b1 * x - c.a1 * y + state.z2;
    state.z2 = c.b2 * x - c.a2 * y;
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn db(linear: f32) -> f32 {
        20.0 * linear.log10()
    }

    #[test]
    fn a_peaking_section_has_its_gain_at_its_centre() {
        for gain in [-12.0, -6.0, -3.0, 3.0, 6.0, 12.0] {
            let c = Coefficients::peaking(RATE, 1000.0, 1.41, gain);
            let measured = db(c.magnitude_at(RATE, 1000.0));
            assert!((measured - gain).abs() < 0.01, "{gain} dB band measured {measured} dB");
        }
    }

    #[test]
    fn a_peaking_section_is_unity_far_from_its_centre() {
        let c = Coefficients::peaking(RATE, 1000.0, 1.41, 12.0);
        assert!(db(c.magnitude_at(RATE, 20.0)).abs() < 0.2);
        assert!(db(c.magnitude_at(RATE, 20_000.0)).abs() < 0.2);
    }

    #[test]
    fn shelves_reach_their_gain_at_the_ends_and_half_it_at_the_corner() {
        let low = Coefficients::low_shelf(RATE, 120.0, 8.0);
        assert!((db(low.magnitude_at(RATE, 1.0)) - 8.0).abs() < 0.05);
        assert!(db(low.magnitude_at(RATE, 10_000.0)).abs() < 0.2);
        // A cookbook shelf crosses half its gain at the corner frequency.
        assert!((db(low.magnitude_at(RATE, 120.0)) - 4.0).abs() < 0.3);

        let high = Coefficients::high_shelf(RATE, 6000.0, -8.0);
        assert!((db(high.magnitude_at(RATE, 20_000.0)) + 8.0).abs() < 0.3);
        assert!(db(high.magnitude_at(RATE, 60.0)).abs() < 0.2);
    }

    #[test]
    fn a_zero_gain_section_is_exactly_identity() {
        assert_eq!(Coefficients::peaking(RATE, 1000.0, 1.41, 0.0), Coefficients::IDENTITY);
        assert_eq!(Coefficients::low_shelf(RATE, 120.0, 0.0), Coefficients::IDENTITY);
        assert_eq!(Coefficients::high_shelf(RATE, 6000.0, 0.0), Coefficients::IDENTITY);
    }

    #[test]
    fn a_band_above_nyquist_is_identity_rather_than_folded_back() {
        // 16 kHz asked for at 8 kHz: not representable, and a section built
        // for it would resonate somewhere audible instead.
        assert_eq!(Coefficients::peaking(8000.0, 16_000.0, 1.41, 12.0), Coefficients::IDENTITY);
        assert_ne!(Coefficients::peaking(44_100.0, 16_000.0, 1.41, 12.0), Coefficients::IDENTITY);
    }

    #[test]
    fn every_band_at_every_gain_is_stable() {
        // Poles inside the unit circle, by the standard second-order test:
        // |a2| < 1 and |a1| < 1 + a2.
        for freq in [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0] {
            for gain in [-12.0, -7.5, -0.1, 0.1, 7.5, 12.0] {
                for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
                    let c = Coefficients::peaking(rate, freq, 1.41, gain);
                    assert!(c.a2.abs() < 1.0, "{freq} Hz {gain} dB at {rate} unstable");
                    assert!(c.a1.abs() < 1.0 + c.a2, "{freq} Hz {gain} dB at {rate} unstable");
                }
            }
        }
    }

    #[test]
    fn an_identity_section_passes_samples_through_bit_for_bit() {
        let mut filter = Biquad::new();
        filter.prepare(48_000, 2);
        let source: Vec<f32> = (0..256).map(|i| (i as f32 / 128.0) - 1.0).collect();
        let mut buf = source.clone();
        filter.process(&mut buf, 2);
        assert_eq!(buf, source);
    }

    #[test]
    fn a_coefficient_change_is_ramped_rather_than_stepped() {
        let mut filter = Biquad::new();
        filter.prepare(48_000, 1);
        filter.set(Coefficients::peaking(RATE, 1000.0, 1.41, 12.0));

        // A step input: with the new coefficients applied instantly the first
        // output sample already carries most of the boost. Ramped, it starts
        // from the unity response it had and walks up.
        let mut buf = vec![1.0_f32; 8];
        filter.process(&mut buf, 1);
        assert!(buf[0] < 1.05, "first sample jumped to {}", buf[0]);
    }

    #[test]
    fn a_ramp_settles_onto_its_target_within_a_few_smoothing_windows() {
        let mut filter = Biquad::new();
        filter.prepare(48_000, 1);
        filter.set(Coefficients::peaking(RATE, 1000.0, 1.41, 6.0));
        let mut buf = vec![0.0_f32; 48_000 / 4];
        filter.process(&mut buf, 1);
        assert!(filter.settled, "still ramping after 250 ms");
    }

    #[test]
    fn resetting_clears_the_memory_but_not_the_tuning() {
        let mut filter = Biquad::new();
        filter.prepare(48_000, 1);
        filter.set_now(Coefficients::peaking(RATE, 1000.0, 1.41, 12.0));
        let mut buf = vec![1.0_f32; 64];
        filter.process(&mut buf, 1);
        filter.reset();
        assert!(!filter.is_identity(), "reset must not retune the section");

        let mut after = vec![0.0_f32; 4];
        filter.process(&mut after, 1);
        assert_eq!(after, vec![0.0; 4], "silence into a reset filter is silence");
    }
}
