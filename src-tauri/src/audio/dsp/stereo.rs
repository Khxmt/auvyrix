//! Balance and stereo expand: the two controls that work on the image rather
//! than on the spectrum.
//!
//! **Balance** attenuates one side. It never boosts the other, because the
//! other side is already as loud as the file says it is and raising it is how
//! a balance control starts clipping material that was mastered to the top of
//! the scale.
//!
//! **Stereo expand** is mid/side. The sum of the channels is the middle of
//! the image — vocals, bass, kick — and the difference is everything that
//! sits off to the sides. Raising the difference pushes the image out past
//! the speakers; the mid is left exactly as it was, so the voice stays where
//! it was and does not thin out, which is what happens when width is done by
//! delaying or inverting a channel instead.
//!
//! There is deliberately **no output trim** to pay for the energy widening
//! adds. A trim is a gain on the sum, and a gain on the sum pulls the mid
//! down with it — so a centred vocal would get quieter as the knob turned,
//! which is the one thing this control must not do. Mid passes through
//! untouched at every setting, and what the side gains in peak is the
//! limiter's business: turn it on if a wide master starts to clip. That is an
//! honest division of labour between two stages rather than one stage quietly
//! undoing itself.
//!
//! Both are no-ops on a mono stream — there is no second channel to balance
//! against and no difference signal to widen — and both are skipped on a
//! stream with more channels than two, where "left and right" is not a
//! description of the layout.

/// How much the side signal may be multiplied by at full expand.
///
/// Double is already a wide-sounding mix; past it the centre starts to sound
/// hollow rather than the sides sounding wide, and the peak it adds stops
/// being something the limiter can absorb politely.
const MAX_SIDE_GAIN: f32 = 2.0;

/// Balance and expand, as one stage over a stereo pair.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stereo {
    balance: f32,
    expand: f32,
}

impl Stereo {
    pub fn new() -> Self {
        Self::default()
    }

    /// `balance` is -1 (hard left) to 1 (hard right), `expand` 0 to 1.
    pub fn set(&mut self, balance: f32, expand: f32) {
        self.balance = balance.clamp(-1.0, 1.0);
        self.expand = expand.clamp(0.0, 1.0);
    }

    pub fn is_bypass(&self) -> bool {
        self.balance == 0.0 && self.expand == 0.0
    }

    /// Gains the balance applies to (left, right).
    fn balance_gains(&self) -> (f32, f32) {
        // Cut the far side; never lift the near one.
        (1.0 - self.balance.max(0.0), 1.0 + self.balance.min(0.0))
    }

    pub fn process(&mut self, buf: &mut [f32], channels: usize) {
        if self.is_bypass() || channels != 2 {
            return;
        }

        let (gain_l, gain_r) = self.balance_gains();
        let side_gain = 1.0 + self.expand * (MAX_SIDE_GAIN - 1.0);

        for frame in buf.chunks_mut(2) {
            let [l, r] = frame else { continue };
            if self.expand > 0.0 {
                let mid = (*l + *r) * 0.5;
                let side = (*l - *r) * 0.5 * side_gain;
                *l = mid + side;
                *r = mid - side;
            }
            *l *= gain_l;
            *r *= gain_r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_settings_pass_samples_through_untouched() {
        let mut stereo = Stereo::new();
        stereo.set(0.0, 0.0);
        assert!(stereo.is_bypass());

        let source: Vec<f32> = (0..64).map(|i| i as f32 / 64.0).collect();
        let mut buf = source.clone();
        stereo.process(&mut buf, 2);
        assert_eq!(buf, source);
    }

    #[test]
    fn balance_cuts_one_side_and_never_lifts_the_other() {
        let mut stereo = Stereo::new();
        stereo.set(1.0, 0.0);
        let mut buf = vec![0.5, 0.5];
        stereo.process(&mut buf, 2);
        assert_eq!(buf, vec![0.0, 0.5], "hard right silences left and leaves right alone");

        stereo.set(-0.5, 0.0);
        let mut buf = vec![0.8, 0.8];
        stereo.process(&mut buf, 2);
        assert!((buf[0] - 0.8).abs() < 1e-6);
        assert!((buf[1] - 0.4).abs() < 1e-6);
    }

    #[test]
    fn expand_leaves_a_centred_signal_exactly_where_it_was() {
        // Identical channels are pure mid: there is no side to widen, so the
        // only thing expand could do to them is make them quieter, and it
        // must not.
        let mut stereo = Stereo::new();
        stereo.set(0.0, 1.0);
        let mut buf = vec![0.6, 0.6, -0.3, -0.3];
        stereo.process(&mut buf, 2);
        for (i, sample) in buf.iter().enumerate() {
            let expected = if i < 2 { 0.6 } else { -0.3 };
            assert!((sample - expected).abs() < 1e-6, "{sample} != {expected}");
        }
    }

    #[test]
    fn expand_pushes_a_panned_signal_outwards() {
        let mut stereo = Stereo::new();
        stereo.set(0.0, 1.0);
        // Hard-panned left: mid and side are the same size, which is as far
        // as this stage is ever asked to push.
        let mut buf = vec![1.0_f32, 0.0];
        stereo.process(&mut buf, 2);
        assert!(buf[1] < 0.0, "the opposite channel should be pushed out of phase");
        assert!(buf[0] - buf[1] > 1.0, "the pair should be wider than it was");
        // The peak it adds is real and bounded by the side gain. It is the
        // limiter's to catch, not this stage's to hide — see the module note.
        assert!(buf[0] <= (1.0 + MAX_SIDE_GAIN) / 2.0 + 1e-6, "peak {} out of bounds", buf[0]);
    }

    #[test]
    fn a_mono_or_multichannel_stream_is_left_alone() {
        let mut stereo = Stereo::new();
        stereo.set(1.0, 1.0);
        for channels in [1usize, 6] {
            let source = vec![0.4_f32; 24];
            let mut buf = source.clone();
            stereo.process(&mut buf, channels);
            assert_eq!(buf, source, "{channels} channels should be untouched");
        }
    }
}
