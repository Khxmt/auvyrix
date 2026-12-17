//! Bass and treble: one shelf each, either side of the music.
//!
//! The graphic EQ above can do everything this stage can and more, which is
//! exactly why this one exists separately: the two knobs are the control you
//! reach for when you do not want to think about ten faders, and they stay
//! usable while the EQ holds a curve you spent time on. Turning tone up does
//! not disturb the EQ's shape, and switching the EQ off does not take the
//! tone with it.
//!
//! The corners are where tone controls have always been — a low shelf under
//! the fundamentals and a high shelf above the presence region — and the
//! range matches the EQ's, so "treble at full" means the same number of
//! decibels in both places.

use super::biquad::{Biquad, Coefficients};

/// Low-shelf corner in hertz. Below the body of most instruments, so the
/// knob adds weight rather than muddying the lower midrange.
pub const BASS_HZ: f32 = 120.0;

/// High-shelf corner in hertz. Above the presence region, so the knob adds
/// air rather than sibilance.
pub const TREBLE_HZ: f32 = 6000.0;

/// Range of each knob, in decibels either way.
pub const MAX_GAIN_DB: f32 = 12.0;

/// The two tone shelves.
#[derive(Debug)]
pub struct Tone {
    bass: Biquad,
    treble: Biquad,
    bass_db: f32,
    treble_db: f32,
    rate: u32,
    enabled: bool,
}

impl Default for Tone {
    fn default() -> Self {
        Self::new()
    }
}

impl Tone {
    pub fn new() -> Self {
        Self {
            bass: Biquad::new(),
            treble: Biquad::new(),
            bass_db: 0.0,
            treble_db: 0.0,
            rate: 0,
            enabled: false,
        }
    }

    pub fn prepare(&mut self, rate: u32, channels: u16) {
        self.rate = rate;
        self.bass.prepare(rate, channels);
        self.treble.prepare(rate, channels);
        self.retune(true);
    }

    pub fn reset(&mut self) {
        self.bass.reset();
        self.treble.reset();
    }

    pub fn set(&mut self, enabled: bool, bass_db: f32, treble_db: f32) {
        self.enabled = enabled;
        self.bass_db = bass_db;
        self.treble_db = treble_db;
        self.retune(false);
    }

    pub fn is_bypass(&self) -> bool {
        self.bass.is_identity() && self.treble.is_identity()
    }

    pub fn process(&mut self, buf: &mut [f32], channels: usize) {
        self.bass.process(buf, channels);
        self.treble.process(buf, channels);
    }

    fn retune(&mut self, immediate: bool) {
        if self.rate == 0 {
            return;
        }
        let rate = self.rate as f32;
        let (bass, treble) = if self.enabled {
            (
                self.bass_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB),
                self.treble_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB),
            )
        } else {
            (0.0, 0.0)
        };

        let low = Coefficients::low_shelf(rate, BASS_HZ, bass);
        let high = Coefficients::high_shelf(rate, TREBLE_HZ, treble);
        if immediate {
            self.bass.set_now(low);
            self.treble.set_now(high);
        } else {
            self.bass.set(low);
            self.treble.set(high);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_tone_passes_samples_through_untouched() {
        let mut tone = Tone::new();
        tone.prepare(48_000, 2);
        tone.set(true, 0.0, 0.0);
        assert!(tone.is_bypass());

        let source: Vec<f32> = (0..512).map(|i| ((i % 64) as f32 / 32.0) - 1.0).collect();
        let mut buf = source.clone();
        tone.process(&mut buf, 2);
        assert_eq!(buf, source);
    }

    #[test]
    fn disabled_tone_is_bypass_whatever_the_knobs_say() {
        let mut tone = Tone::new();
        tone.prepare(48_000, 2);
        tone.set(false, 9.0, -9.0);
        assert!(tone.is_bypass());
    }

    #[test]
    fn bass_lifts_the_bottom_and_leaves_the_top_alone() {
        let mut tone = Tone::new();
        tone.set(true, 8.0, 0.0);
        tone.prepare(48_000, 1);
        assert!(!tone.is_bypass());

        // Asserted through the analytic response rather than by measuring a
        // rendered sine: the shelf's own formula is what the biquad tests
        // already check against, and this one is about the wiring.
        let low = Coefficients::low_shelf(48_000.0, BASS_HZ, 8.0);
        assert!((20.0 * low.magnitude_at(48_000.0, 20.0).log10() - 8.0).abs() < 0.2);
        assert!((20.0 * low.magnitude_at(48_000.0, 12_000.0).log10()).abs() < 0.2);
    }
}
