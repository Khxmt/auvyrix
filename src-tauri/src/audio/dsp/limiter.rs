//! The peak limiter at the end of the chain.
//!
//! Everything above it can add gain — a preamp, ten bands of boost, two tone
//! shelves, a widened side signal — and a file that was mastered to the top
//! of the scale has nowhere for that to go. Without this stage the result is
//! a sample that encodes past full scale, which the device clips into
//! distortion that sounds like the music is broken rather than like the
//! settings are.
//!
//! So: a feed-forward peak limiter. Per frame it takes the loudest channel,
//! works out the gain that would bring it under [`THRESHOLD`], and moves the
//! live gain towards it — quickly when it has to come down, slowly when it is
//! allowed back up, which is what makes it sound like a limiter rather than
//! like the volume wobbling.
//!
//! **One gain for every channel in the frame.** Limiting each channel on its
//! own would duck one side of a loud transient and not the other, and the
//! image would move with the drums.
//!
//! There is no lookahead, so the first sample or two of a sharp transient can
//! still pass above the threshold before the gain has arrived. That is the
//! trade: lookahead means delay, delay means the position readout and the
//! gapless boundary are both off by the lookahead, and a couple of samples of
//! a transient at -0.5 dBFS is inaudible where a mistimed track change is
//! not.

/// Ceiling the limiter holds, as a linear amplitude.
///
/// A touch under full scale: an integer encoder rounds, and a sample sitting
/// exactly at 1.0 can round up into the wrap that a limiter exists to avoid.
pub const THRESHOLD: f32 = 0.97;

/// How quickly the gain comes down, in milliseconds.
const ATTACK_MS: f32 = 1.5;

/// How slowly it goes back up, in milliseconds.
const RELEASE_MS: f32 = 120.0;

#[derive(Debug, Clone, Copy)]
pub struct Limiter {
    enabled: bool,
    gain: f32,
    attack: f32,
    release: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}

impl Limiter {
    pub fn new() -> Self {
        Self { enabled: false, gain: 1.0, attack: 1.0, release: 1.0 }
    }

    /// Set the time constants for `rate`. No allocation: the limiter's whole
    /// state is one gain.
    pub fn prepare(&mut self, rate: u32) {
        let per_ms = (rate as f32 / 1000.0).max(1.0);
        self.attack = 1.0 - (-1.0 / (ATTACK_MS * per_ms)).exp();
        self.release = 1.0 - (-1.0 / (RELEASE_MS * per_ms)).exp();
    }

    /// Forget the gain it had arrived at — after a seek, where the audio
    /// either side is unrelated and an inherited duck would be audible.
    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub fn set(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.gain = 1.0;
        }
    }

    /// A limiter that is switched on is never a bypass, even while it happens
    /// not to be reducing anything: it is in the path, and the next loud
    /// frame will prove it.
    pub fn is_bypass(&self) -> bool {
        !self.enabled
    }

    pub fn process(&mut self, buf: &mut [f32], channels: usize) {
        if !self.enabled || channels == 0 {
            return;
        }

        for frame in buf.chunks_mut(channels) {
            let peak = frame.iter().fold(0.0_f32, |acc, s| acc.max(s.abs()));
            let wanted = if peak > THRESHOLD { THRESHOLD / peak } else { 1.0 };

            let coefficient = if wanted < self.gain { self.attack } else { self.release };
            self.gain += (wanted - self.gain) * coefficient;

            if self.gain != 1.0 {
                for sample in frame.iter_mut() {
                    *sample *= self.gain;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disabled_limiter_passes_samples_through_untouched() {
        let mut limiter = Limiter::new();
        limiter.prepare(48_000);
        limiter.set(false);
        assert!(limiter.is_bypass());

        let source = vec![2.0_f32, -2.0, 0.5, -0.5];
        let mut buf = source.clone();
        limiter.process(&mut buf, 2);
        assert_eq!(buf, source);
    }

    #[test]
    fn an_enabled_limiter_is_never_claimed_as_a_bypass() {
        let mut limiter = Limiter::new();
        limiter.set(true);
        assert!(!limiter.is_bypass());
    }

    #[test]
    fn a_quiet_signal_is_left_alone() {
        let mut limiter = Limiter::new();
        limiter.prepare(48_000);
        limiter.set(true);

        let source: Vec<f32> = (0..480).map(|i| (i as f32 / 480.0) * 0.5).collect();
        let mut buf = source.clone();
        limiter.process(&mut buf, 2);
        assert_eq!(buf, source, "nothing above the threshold must mean nothing changed");
    }

    #[test]
    fn a_loud_signal_is_brought_under_the_ceiling() {
        let mut limiter = Limiter::new();
        limiter.prepare(48_000);
        limiter.set(true);

        // Half a second of a signal at twice full scale.
        let mut buf = vec![2.0_f32; 48_000];
        limiter.process(&mut buf, 2);

        // Past the attack, every sample is at the ceiling.
        for (i, sample) in buf.iter().enumerate().skip(4_800) {
            assert!(sample.abs() <= THRESHOLD + 1e-3, "sample {i} is {sample}");
        }
    }

    #[test]
    fn both_channels_of_a_frame_take_the_same_gain() {
        let mut limiter = Limiter::new();
        limiter.prepare(48_000);
        limiter.set(true);

        // Loud left, quiet right: the right channel must duck with the left,
        // or the image moves whenever the left channel peaks.
        let mut buf = vec![0.0_f32; 2 * 4_800];
        for frame in buf.chunks_mut(2) {
            frame[0] = 4.0;
            frame[1] = 0.25;
        }
        limiter.process(&mut buf, 2);

        let last = buf.len() - 2;
        let ratio_left = buf[last] / 4.0;
        let ratio_right = buf[last + 1] / 0.25;
        assert!((ratio_left - ratio_right).abs() < 1e-5, "{ratio_left} != {ratio_right}");
    }

    #[test]
    fn the_gain_recovers_after_the_loud_part_ends() {
        let mut limiter = Limiter::new();
        limiter.prepare(48_000);
        limiter.set(true);

        let mut loud = vec![3.0_f32; 4_800];
        limiter.process(&mut loud, 1);
        assert!(limiter.gain < 0.5);

        let mut quiet = vec![0.1_f32; 48_000];
        limiter.process(&mut quiet, 1);
        assert!(limiter.gain > 0.98, "gain stuck at {}", limiter.gain);
    }
}
