//! The curve a crossfade follows, and the state that walks along it.
//!
//! The engine owns the hard part — decoding two tracks at once and keeping
//! both of them in the device's format (see `engine::Crossfade`). This module
//! owns the only question that has an audibly right answer: what the two
//! gains should be at each point in the overlap.
//!
//! **Equal power, not equal amplitude.** A linear fade — one track at
//! `1 - t`, the other at `t` — is correct only for two copies of the *same*
//! signal, where the halves add up coherently. Two different tracks do not:
//! they are uncorrelated, their powers add rather than their amplitudes, and
//! a linear pair sums to about 0.7 of full power in the middle. That dip is
//! audible as a sag in the middle of every transition. Sine and cosine keep
//! the sum of the squares at 1 throughout, so the loudness holds steady and
//! only the music changes.
//!
//! The curve runs over whatever length the setting asks for, measured in
//! device frames, and the fade is driven by audio actually produced rather
//! than by a clock: a buffer that arrives late moves the fade late, which is
//! what keeps the two tracks lined up with each other.

/// Shortest crossfade the setting offers, in milliseconds. Below this it is
/// a click-smoother rather than a transition.
pub const MIN_MS: u32 = 200;

/// Longest crossfade the setting offers, in milliseconds.
pub const MAX_MS: u32 = 12_000;

/// Progress along one crossfade, in device frames.
#[derive(Debug, Clone, Copy)]
pub struct Fade {
    total: u64,
    done: u64,
}

impl Fade {
    /// A fade `frames` long. Zero frames is a fade that is over before it
    /// starts, which [`Self::is_done`] reports immediately.
    pub fn new(frames: u64) -> Self {
        Self { total: frames, done: 0 }
    }

    pub fn is_done(&self) -> bool {
        self.done >= self.total
    }

    /// Frames still to fade.
    pub fn remaining(&self) -> u64 {
        self.total.saturating_sub(self.done)
    }

    /// The pair of gains at `position` frames in: outgoing first.
    fn gains(total: u64, position: u64) -> (f32, f32) {
        if total == 0 {
            return (0.0, 1.0);
        }
        let t = (position as f32 / total as f32).clamp(0.0, 1.0);
        let angle = t * std::f32::consts::FRAC_PI_2;
        let (sin, cos) = angle.sin_cos();
        (cos, sin)
    }

    /// Mix `incoming` into `outgoing` in place, advancing the fade by the
    /// frames covered.
    ///
    /// Both buffers are interleaved in the device's format and the shorter
    /// one bounds the work — the caller is expected to have matched them,
    /// and a short incoming block means the next one continues where this
    /// left off rather than the fade jumping.
    pub fn mix(&mut self, outgoing: &mut [f32], incoming: &[f32], channels: usize) {
        if channels == 0 {
            return;
        }
        let frames = (outgoing.len().min(incoming.len())) / channels;
        for frame in 0..frames {
            let (gain_out, gain_in) = Self::gains(self.total, self.done + frame as u64);
            let at = frame * channels;
            for ch in 0..channels {
                outgoing[at + ch] = outgoing[at + ch] * gain_out + incoming[at + ch] * gain_in;
            }
        }
        self.done = (self.done + frames as u64).min(self.total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ends_of_the_curve_are_the_two_tracks_alone() {
        let (out, incoming) = Fade::gains(1000, 0);
        assert!((out - 1.0).abs() < 1e-6 && incoming.abs() < 1e-6);

        let (out, incoming) = Fade::gains(1000, 1000);
        assert!(out.abs() < 1e-6 && (incoming - 1.0).abs() < 1e-6);
    }

    #[test]
    fn power_is_constant_across_the_whole_curve() {
        for step in 0..=100 {
            let (out, incoming) = Fade::gains(100, step);
            let power = out * out + incoming * incoming;
            assert!((power - 1.0).abs() < 1e-5, "power {power} at step {step}");
        }
    }

    #[test]
    fn mixing_walks_the_fade_and_finishes_on_the_incoming_track() {
        let mut fade = Fade::new(8);
        let mut outgoing = vec![1.0_f32; 16];
        let incoming = vec![-1.0_f32; 16];
        fade.mix(&mut outgoing, &incoming, 2);

        assert!(fade.is_done());
        assert!((outgoing[0] - 1.0).abs() < 1e-6, "the first frame is the outgoing track");
        let last = outgoing.len() - 1;
        assert!(outgoing[last] < -0.5, "the last frame is nearly the incoming track");
    }

    #[test]
    fn a_short_incoming_block_only_advances_by_what_it_covered() {
        let mut fade = Fade::new(100);
        let mut outgoing = vec![0.5_f32; 20];
        let incoming = vec![0.25_f32; 8];
        fade.mix(&mut outgoing, &incoming, 2);
        assert_eq!(fade.remaining(), 96);
    }

    #[test]
    fn a_zero_length_fade_is_over_immediately() {
        let fade = Fade::new(0);
        assert!(fade.is_done());
    }
}
