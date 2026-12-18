//! The ten-band graphic equaliser, and the preamp in front of it.
//!
//! Ten peaking sections in cascade on ISO octave centres from 31 Hz to
//! 16 kHz, each ±[`MAX_GAIN_DB`]. The centres are the octave series every
//! graphic EQ has used since they were analogue hardware; the Q is the one
//! that makes neighbouring bands sum to something close to flat when they are
//! set to the same gain, which is what makes a *graphic* EQ graphic — the
//! fader positions should read as the curve you get.
//!
//! The preamp lives here rather than in its own stage because it exists for
//! this stage: boosting four bands by 10 dB is asking for a signal that
//! clips, and the preamp is the headroom you buy back. It is applied
//! **before** the sections, so what the filters see is already scaled and
//! their own internal state cannot be driven into saturation by a signal the
//! preamp was meant to pull down.
//!
//! A band whose centre the sample rate cannot carry turns into a pass-through
//! rather than being folded back down the spectrum — see
//! [`Coefficients::peaking`].

use serde::{Deserialize, Serialize};

use super::biquad::{Biquad, Coefficients};

/// Which centres and Qs the sections use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EqMode {
    /// The ISO octave centres at [`BAND_Q`], whatever per-band values are
    /// stored. The shipped default, and what a settings file written before
    /// parametric mode existed loads as.
    #[default]
    Graphic,
    /// Each band's own stored frequency and Q, for placing a section on the
    /// problem frequency rather than the nearest octave.
    Parametric,
}

/// Range a parametric band centre may be placed in, in hertz. The top is
/// still subject to the coefficient guard: a centre the rate cannot carry
/// becomes a pass-through (see [`Coefficients::peaking`]).
pub const MIN_FREQ_HZ: f32 = 20.0;
pub const MAX_FREQ_HZ: f32 = 20_000.0;

/// Range a parametric band Q may be set in. 0.2 is a shelf-like swell over
/// several octaves; 18 is a surgical notch that rings for a noticeable
/// fraction of a second. Past either end the control stops meaning what the
/// label says.
pub const MIN_Q: f32 = 0.2;
pub const MAX_Q: f32 = 18.0;

/// How many bands the equaliser has. The UI draws exactly this many faders.
pub const BANDS: usize = 10;

/// Band centres in hertz: the ISO octave series.
pub const BAND_FREQS: [f32; BANDS] =
    [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

/// Band Q. One octave of bandwidth, so adjacent bands overlap at their
/// half-gain points and a run of equal gains adds up to a flat shelf rather
/// than a row of bumps.
pub const BAND_Q: f32 = 1.41;

/// Range of a band and of the preamp, in decibels either way.
pub const MAX_GAIN_DB: f32 = 12.0;

/// Ten peaking sections and the preamp that feeds them.
#[derive(Debug)]
pub struct Equalizer {
    sections: Vec<Biquad>,
    gains: [f32; BANDS],
    freqs: [f32; BANDS],
    qs: [f32; BANDS],
    preamp_db: f32,
    preamp: f32,
    rate: u32,
    channels: usize,
    enabled: bool,
}

impl Default for Equalizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Equalizer {
    pub fn new() -> Self {
        Self {
            sections: (0..BANDS).map(|_| Biquad::new()).collect(),
            gains: [0.0; BANDS],
            freqs: BAND_FREQS,
            qs: [BAND_Q; BANDS],
            preamp_db: 0.0,
            preamp: 1.0,
            rate: 0,
            channels: 0,
            enabled: false,
        }
    }

    /// Size the sections for a stream. Allocates; called when one opens.
    ///
    /// The coefficients are set without a ramp: there is no audio in flight
    /// at a format change, so there is nothing for a ramp to protect, and
    /// starting one would mean the first block of the new stream is filtered
    /// by something other than what the user set.
    pub fn prepare(&mut self, rate: u32, channels: u16) {
        self.rate = rate;
        self.channels = usize::from(channels.max(1));
        for section in &mut self.sections {
            section.prepare(rate, channels);
        }
        self.retune(true);
    }

    /// Drop the filter memory after a seek.
    pub fn reset(&mut self) {
        for section in &mut self.sections {
            section.reset();
        }
    }

    /// Apply new band gains, centres, Qs and preamp, ramping onto them.
    /// Centres and Qs are the *effective* ones — the caller resolves graphic
    /// vs parametric mode into arrays — so a mode switch is just a retune.
    pub fn set(
        &mut self,
        enabled: bool,
        preamp_db: f32,
        gains: &[f32; BANDS],
        freqs: &[f32; BANDS],
        qs: &[f32; BANDS],
    ) {
        self.enabled = enabled;
        self.preamp_db = preamp_db;
        self.gains = *gains;
        self.freqs = *freqs;
        self.qs = *qs;
        self.preamp = if enabled { db_to_linear(preamp_db) } else { 1.0 };
        self.retune(false);
    }

    /// Whether the stage passes the signal through untouched.
    ///
    /// Disabled, flat, and *settled* all have to hold: a stage still ramping
    /// back to flat is still touching the samples, and the bit-perfect claim
    /// must not light one block early.
    pub fn is_bypass(&self) -> bool {
        self.preamp == 1.0 && self.sections.iter().all(Biquad::is_identity)
    }

    /// Filter `buf` in place, interleaved, `channels` per frame.
    pub fn process(&mut self, buf: &mut [f32], channels: usize) {
        if self.preamp != 1.0 {
            for sample in buf.iter_mut() {
                *sample *= self.preamp;
            }
        }
        for section in &mut self.sections {
            section.process(buf, channels);
        }
    }

    /// Push the stored gains into the sections.
    fn retune(&mut self, immediate: bool) {
        if self.rate == 0 {
            return;
        }
        for (i, section) in self.sections.iter_mut().enumerate() {
            let gain =
                if self.enabled { self.gains[i].clamp(-MAX_GAIN_DB, MAX_GAIN_DB) } else { 0.0 };
            let c = Coefficients::peaking(self.rate as f32, self.freqs[i], self.qs[i], gain);
            if immediate {
                section.set_now(c);
            } else {
                section.set(c);
            }
        }
    }
}

/// Decibels to a linear multiplier.
pub fn db_to_linear(db: f32) -> f32 {
    if db == 0.0 {
        1.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Energy of `buf` relative to a reference, in decibels.
    fn level_db(buf: &[f32]) -> f32 {
        let sum: f32 = buf.iter().map(|s| s * s).sum();
        10.0 * (sum / buf.len() as f32).log10()
    }

    /// A sine at `freq`, one second of it.
    fn sine(rate: u32, freq: f32) -> Vec<f32> {
        (0..rate)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * 0.25)
            .collect()
    }

    #[test]
    fn the_bands_are_the_iso_octave_series() {
        // Each centre is twice the one below it, give or take the rounding
        // the series itself carries (31 → 62 → 125).
        for pair in BAND_FREQS.windows(2) {
            let ratio = pair[1] / pair[0];
            assert!((ratio - 2.0).abs() < 0.03, "{pair:?} is not an octave apart");
        }
    }

    #[test]
    fn a_flat_equaliser_passes_samples_through_untouched() {
        let mut eq = Equalizer::new();
        eq.prepare(48_000, 2);
        eq.set(true, 0.0, &[0.0; BANDS], &BAND_FREQS, &[BAND_Q; BANDS]);
        assert!(eq.is_bypass());

        let source = sine(48_000, 1000.0);
        let mut buf = source.clone();
        eq.process(&mut buf, 2);
        assert_eq!(buf, source);
    }

    #[test]
    fn a_disabled_equaliser_is_bypass_whatever_its_gains_are() {
        let mut eq = Equalizer::new();
        eq.prepare(48_000, 2);
        eq.set(false, 6.0, &[9.0; BANDS], &BAND_FREQS, &[BAND_Q; BANDS]);
        assert!(eq.is_bypass());
    }

    #[test]
    fn boosting_one_band_raises_a_sine_at_its_centre_by_that_much() {
        let rate = 48_000;
        for (index, boost) in [(2usize, 6.0_f32), (5, -6.0), (7, 9.0)] {
            let mut gains = [0.0; BANDS];
            gains[index] = boost;

            let mut eq = Equalizer::new();
            eq.prepare(rate, 1);
            // `prepare` after `set` would ramp; this is the settled path, so
            // the measurement is of the filter and not of the ramp.
            eq.set(true, 0.0, &gains, &BAND_FREQS, &[BAND_Q; BANDS]);
            eq.prepare(rate, 1);

            let source = sine(rate, BAND_FREQS[index]);
            let mut buf = source.clone();
            eq.process(&mut buf, 1);

            // Skip the filter's settling transient at the head of the block.
            let before = level_db(&source[2000..]);
            let after = level_db(&buf[2000..]);
            assert!(
                (after - before - boost).abs() < 0.6,
                "band {index} at {boost:+} dB moved the level by {:+.2} dB",
                after - before
            );
        }
    }

    #[test]
    fn the_preamp_scales_the_whole_signal() {
        let mut eq = Equalizer::new();
        eq.prepare(48_000, 1);
        eq.set(true, -6.0, &[0.0; BANDS], &BAND_FREQS, &[BAND_Q; BANDS]);
        assert!(!eq.is_bypass());

        let mut buf = vec![0.5_f32; 128];
        eq.process(&mut buf, 1);
        let expected = 0.5 * db_to_linear(-6.0);
        assert!((buf[0] - expected).abs() < 1e-6, "{} != {expected}", buf[0]);
    }

    #[test]
    fn a_band_the_rate_cannot_carry_is_simply_absent() {
        // 8 kHz material: the 8 k and 16 k bands are at or above Nyquist.
        let mut gains = [0.0; BANDS];
        gains[9] = 12.0;
        let mut eq = Equalizer::new();
        eq.prepare(8000, 1);
        eq.set(true, 0.0, &gains, &BAND_FREQS, &[BAND_Q; BANDS]);
        eq.prepare(8000, 1);
        assert!(eq.is_bypass(), "an unrepresentable band must not filter anything");
    }

    #[test]
    fn a_parametric_band_boosts_at_its_placed_centre_not_the_octave_one() {
        // Band 5 is the 1 kHz graphic band. Placed at 300 Hz with a narrow Q
        // and boosted, it must move a 300 Hz sine by the boost and leave a
        // 1 kHz sine (now over two octaves away) essentially alone — the
        // whole point of placing the band yourself.
        let rate = 48_000;
        let mut gains = [0.0; BANDS];
        gains[5] = 8.0;
        let mut freqs = BAND_FREQS;
        freqs[5] = 300.0;
        let mut qs = [BAND_Q; BANDS];
        qs[5] = 4.0;

        let mut eq = Equalizer::new();
        eq.prepare(rate, 1);
        eq.set(true, 0.0, &gains, &freqs, &qs);
        eq.prepare(rate, 1);

        for (freq, want_boost) in [(300.0, 8.0), (1000.0, 0.0)] {
            let source = sine(rate, freq);
            let mut buf = source.clone();
            eq.process(&mut buf, 1);
            let moved = level_db(&buf[2000..]) - level_db(&source[2000..]);
            assert!(
                (moved - want_boost).abs() < 1.0,
                "{freq} Hz moved by {moved:+.2} dB, wanted {want_boost:+} dB"
            );
            // Re-prepare settled between measurements so the second sine is
            // measured on the same settled filter, not a ringing first one.
            eq.prepare(rate, 1);
        }
    }

    #[test]
    fn nothing_in_the_chain_produces_a_non_finite_sample() {
        let mut eq = Equalizer::new();
        eq.prepare(44_100, 2);
        eq.set(true, 12.0, &[12.0; BANDS], &BAND_FREQS, &[BAND_Q; BANDS]);
        let mut buf: Vec<f32> = (0..4410).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        eq.process(&mut buf, 2);
        assert!(buf.iter().all(|s| s.is_finite()));
    }
}
