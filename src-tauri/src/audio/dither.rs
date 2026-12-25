//! Dither for the step down to 16 bits.
//!
//! Rounding a processed signal to 16 bits leaves an error that follows the
//! music, which is distortion. Triangular noise of one step each way makes the
//! error independent of the signal: a steady hiss some 93 dB down instead.
//!
//! Only for samples that something has already changed. The integer
//! pass-through never comes near this, and nothing wider than 16 bits needs it.

/// A source of dither noise that gives the same sequence every time, so that
/// rendering a file twice gives the same file.
#[derive(Debug, Clone)]
pub struct Dither(u64);

impl Default for Dither {
    fn default() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }
}

impl Dither {
    /// `sample`, in `[-1, 1]`, as 16 bits.
    pub fn to_i16(&mut self, sample: f32) -> i16 {
        let noise = self.random() - self.random();
        let value = (f64::from(sample) * 32_768.0 + noise).round();
        value.clamp(-32_768.0, 32_767.0) as i16
    }

    /// From 0 to 1.
    fn random(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_signal_gives_the_same_samples() {
        let render = || {
            let mut dither = Dither::default();
            (0..1000).map(|i| dither.to_i16((i as f32 * 0.01).sin() * 0.5)).collect::<Vec<_>>()
        };
        assert_eq!(render(), render());
    }

    #[test]
    fn a_signal_smaller_than_one_step_survives_on_average() {
        // The point of dither: truncation turns a third of a step into plain
        // silence, and with noise it is still there in the average.
        let mut dither = Dither::default();
        let count = 200_000;
        let sum: i64 = (0..count).map(|_| i64::from(dither.to_i16(0.3 / 32_768.0))).sum();
        let mean = sum as f64 / f64::from(count);
        assert!((mean - 0.3).abs() < 0.02, "the mean was {mean}");
    }

    #[test]
    fn full_scale_does_not_wrap() {
        let mut dither = Dither::default();
        for _ in 0..1000 {
            assert!(dither.to_i16(1.0) > 32_000);
            assert!(dither.to_i16(-1.0) < -32_000);
        }
    }
}
