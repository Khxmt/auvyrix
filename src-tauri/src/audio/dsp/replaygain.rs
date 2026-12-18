//! ReplayGain: a per-track loudness correction read from the file's own tags.
//!
//! A tagged file declares two gains — one for the track alone, one for the
//! album it came from — each measured against the same reference loudness, so
//! applying the declared number makes tracks from different masters and
//! different decades sit at roughly one level. The album value is the one that
//! preserves the balance *between* tracks on a record; the track value evens
//! everything out and flattens those differences. Which judgement the listener
//! prefers is a setting ([`ReplayGainMode`]), not something the maths decides.
//!
//! What applying a gain means here, exactly:
//!
//! - The gain is `tag gain + preamp`, in decibels, converted to a multiplier.
//!   The preamp is the listener's own offset on top of the tag's judgement —
//!   the same role the EQ preamp plays for a boosted curve.
//! - **No tag, no gain.** A file without the relevant tag plays at unity, with
//!   no preamp either: the preamp is an adjustment *to* a declared gain, not a
//!   volume control in disguise. Turning volume up is what the level is for.
//! - **Prevent clipping** caps the multiplier at `1 / peak`, where `peak` is
//!   the file's declared top sample for the mode in use. A +6 dB correction on
//!   a track peaking at 0.99 would otherwise drive samples a quarter past
//!   full scale and hard-clip in the float-to-integer encode. The cap uses the
//!   mode's own peak — track gain with track peak, album gain with album peak —
//!   because those are the two pairs a tagger measured together.
//! - A gain change **ramps** over about 20 ms, like every other level change
//!   in the chain. A track boundary is exactly where a step would land in the
//!   middle of the music if the previous track's tail has not finished
//!   sounding, and a dragged mode switch is the same problem in miniature.
//!
//! ## Where it sits, and why not inside `DspChain`
//!
//! Conceptually this is the first stage: a constant multiplier applied to the
//! decoded signal before tempo, EQ, tone and limiter all see it, so the whole
//! chain downstream works on the levelled signal and the limiter only has to
//! catch what the EQ adds back. It is *owned* by the engine rather than by
//! [`super::DspChain`] for one reason: a crossfade mixes two tracks at once,
//! and each side has to carry its own track's gain into the mix. Inside the
//! chain there is only one gain and it would be applied to the sum. The engine
//! therefore applies this stage to each decoded path — the outgoing track's
//! and the incoming one's — immediately before the chain, and
//! `DspChain::is_bypass` is joined by this stage's own in the bit-perfect
//! claim, exactly as a stage inside the chain would be.

use serde::{Deserialize, Serialize};

/// Which declared gain to apply. `Off` is the shipped default: ReplayGain
/// changes the level by up to tens of decibels on badly mastered material,
/// which is a choice to make, not a surprise to ship.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReplayGainMode {
    #[default]
    Off,
    /// The track's own gain: every track at one loudness, album dynamics
    /// between tracks flattened with it.
    Track,
    /// The album's gain, the same number for every track on the record:
    /// relative levels inside the album survive, loud and quiet records agree.
    Album,
}

/// The four numbers a file may declare. All optional: taggers write any
/// subset, and a missing one is unknown rather than zero — `0.0 dB` is a
/// measurement ("this track is already at reference"), which is not the same
/// statement as silence about the question.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ReplayGainTags {
    /// Decibels, as written (e.g. `-6.12`).
    pub track_gain_db: Option<f32>,
    /// Linear peak sample value, as written (e.g. `0.999969`).
    pub track_peak: Option<f32>,
    pub album_gain_db: Option<f32>,
    pub album_peak: Option<f32>,
}

/// The largest correction a tag is believed about. Real ReplayGain values
/// live within roughly ±20 dB; a file claiming +400 dB is corrupt or hostile,
/// and believing it would only produce a multiplier of 10^20 clipped to
/// full-scale noise in one sample. The bound is generous precisely so that no
/// plausible real file is affected by it.
pub const MAX_TAG_GAIN_DB: f32 = 60.0;

/// Range of the listener's own ReplayGain preamp, in decibels. Deliberately
/// the same ±12 dB as the EQ preamp: past that, "offset" stops describing it.
pub const MAX_PREAMP_DB: f32 = 12.0;

/// How long a gain change takes to arrive, in milliseconds — the same figure
/// the biquad coefficient ramp uses, for the same reason (see `super::biquad`).
const RAMP_MS: u32 = 20;

/// The gain, in decibels, that [`ReplayGainMode`] and these tags produce
/// after the preamp and the clipping cap — or `None` when nothing should be
/// applied: the mode is off, or the file does not carry the gain the mode
/// asks for.
///
/// Returning `None` rather than `Some(0.0)` for "no tag" keeps the two
/// meanings the tags themselves keep: *not measured* and *measured at
/// reference* both play at unity, but only the second is a fact worth
/// reporting to the user as "ReplayGain: 0.0 dB".
pub fn effective_gain_db(
    mode: ReplayGainMode,
    preamp_db: f32,
    prevent_clipping: bool,
    tags: &ReplayGainTags,
) -> Option<f32> {
    let (gain, peak) = match mode {
        ReplayGainMode::Off => return None,
        ReplayGainMode::Track => (tags.track_gain_db?, tags.track_peak),
        ReplayGainMode::Album => (tags.album_gain_db?, tags.album_peak),
    };

    let preamp =
        if preamp_db.is_finite() { preamp_db.clamp(-MAX_PREAMP_DB, MAX_PREAMP_DB) } else { 0.0 };
    let mut db = gain.clamp(-MAX_TAG_GAIN_DB, MAX_TAG_GAIN_DB) + preamp;

    if prevent_clipping {
        if let Some(peak) = peak {
            // `peak` is a linear sample magnitude. A multiplier of 10^(db/20)
            // keeps the loudest sample at or under full scale exactly when
            // db <= -20*log10(peak). A peak above 1.0 (lossy decoding can
            // overshoot the declared peak) makes the cap negative, which is
            // the honest answer: the material already exceeds full scale
            // before any gain is applied.
            if peak.is_finite() && peak > 0.0 {
                let cap_db = -20.0 * peak.log10();
                if db > cap_db {
                    db = cap_db;
                }
            }
        }
    }

    Some(db)
}

/// A smoothed constant gain: the stage itself.
///
/// Holds a current multiplier and a target, and walks between them over
/// [`RAMP_MS`] of audio when the target changes. Settled at 1.0 it is a
/// bypass in the strict sense — [`Self::process`] does not touch a sample,
/// which is what lets the engine keep the integer pass-through (and the
/// bit-perfect claim) for an untagged file with ReplayGain switched on.
#[derive(Debug)]
pub struct ReplayGain {
    /// Multiplier being applied right now.
    current: f32,
    /// Multiplier being walked towards.
    target: f32,
    /// Per-sample increment towards `target` while ramping.
    step: f32,
    /// Samples of ramp left. 0 when settled.
    remaining: u32,
    /// Ramp length in samples, set by [`Self::prepare`].
    ramp_samples: u32,
}

impl Default for ReplayGain {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayGain {
    pub fn new() -> Self {
        Self { current: 1.0, target: 1.0, step: 0.0, remaining: 0, ramp_samples: 1 }
    }

    /// Size the ramp for a stream. Allocates nothing; called when one opens,
    /// alongside `DspChain::prepare`, because the ramp is measured in samples
    /// at the device rate.
    pub fn prepare(&mut self, rate: u32, channels: u16) {
        let frames = (u64::from(rate) * u64::from(RAMP_MS) / 1000).max(1);
        let channels = u32::from(channels.max(1));
        self.ramp_samples =
            u32::try_from(frames.saturating_mul(u64::from(channels))).unwrap_or(u32::MAX).max(1);
        // A rate change mid-ramp would leave `step` sized for the old clock;
        // restart the walk at the new length rather than arriving early or
        // late by the ratio between the two.
        if self.remaining > 0 {
            self.step = (self.target - self.current) / self.ramp_samples as f32;
            self.remaining = self.ramp_samples;
        }
    }

    /// Aim at a new gain. `None` (mode off, or no tag for the mode) means
    /// unity. Re-aiming at the gain already targeted leaves a ramp in flight
    /// alone: the chain's settings are resent on every slider movement, and
    /// restarting a 20 ms walk per message would turn a smooth arrival into a
    /// permanent almost-there.
    pub fn set_target_db(&mut self, gain_db: Option<f32>) {
        let target = match gain_db {
            Some(db) if db.is_finite() => 10f32.powf(db / 20.0),
            _ => 1.0,
        };
        if target == self.target {
            return;
        }
        self.target = target;
        self.step = (target - self.current) / self.ramp_samples as f32;
        self.remaining = self.ramp_samples;
    }

    /// Arrive immediately. For the start of a stream — a load, a seek, a
    /// format switch — where there is no previous audio for a ramp to protect
    /// and the first samples should already be at the track's level.
    pub fn snap_to_target(&mut self) {
        self.current = self.target;
        self.step = 0.0;
        self.remaining = 0;
    }

    /// Back to unity, settled. Called when the track that owned the gain goes
    /// away, so a stale correction can never leak into the next file.
    pub fn reset(&mut self) {
        self.current = 1.0;
        self.target = 1.0;
        self.step = 0.0;
        self.remaining = 0;
    }

    /// Whether the stage is passing samples through untouched: settled, at
    /// unity. Half-way back to 1.0 still scales samples, so it is not.
    pub fn is_bypass(&self) -> bool {
        self.remaining == 0 && self.current == 1.0 && self.target == 1.0
    }

    /// Run `buf` through the gain, in place. Interleaved samples all carry
    /// the same multiplier; the ramp is counted in samples, so it covers
    /// [`RAMP_MS`] of audio whatever the channel count.
    pub fn process(&mut self, buf: &mut [f32]) {
        if self.is_bypass() {
            return;
        }
        if self.remaining == 0 {
            let gain = self.current;
            for sample in buf.iter_mut() {
                *sample *= gain;
            }
            return;
        }
        for sample in buf.iter_mut() {
            *sample *= self.current;
            if self.remaining > 0 {
                self.remaining -= 1;
                if self.remaining == 0 {
                    self.current = self.target;
                } else {
                    self.current += self.step;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(tg: Option<f32>, tp: Option<f32>, ag: Option<f32>, ap: Option<f32>) -> ReplayGainTags {
        ReplayGainTags { track_gain_db: tg, track_peak: tp, album_gain_db: ag, album_peak: ap }
    }

    #[test]
    fn off_applies_no_gain_whatever_the_file_declares() {
        let t = tags(Some(-6.0), Some(0.5), Some(-3.0), Some(0.5));
        assert_eq!(effective_gain_db(ReplayGainMode::Off, 3.0, true, &t), None);
    }

    #[test]
    fn a_missing_tag_for_the_mode_is_no_gain_not_zero_gain() {
        // Album gain tagged, track gain not: Track mode must not fall back
        // to the album number, because that is a different measurement than
        // the one the listener asked for.
        let t = tags(None, None, Some(-3.0), Some(0.9));
        assert_eq!(effective_gain_db(ReplayGainMode::Track, 0.0, false, &t), None);
        assert_eq!(effective_gain_db(ReplayGainMode::Album, 0.0, false, &t), Some(-3.0));
    }

    #[test]
    fn the_preamp_is_added_to_the_tag_and_clamped_to_its_range() {
        let t = tags(Some(-6.0), None, None, None);
        assert_eq!(effective_gain_db(ReplayGainMode::Track, 2.0, false, &t), Some(-4.0));
        assert_eq!(
            effective_gain_db(ReplayGainMode::Track, 99.0, false, &t),
            Some(-6.0 + MAX_PREAMP_DB)
        );
        assert_eq!(
            effective_gain_db(ReplayGainMode::Track, f32::NAN, false, &t),
            Some(-6.0),
            "a NaN preamp must not reach the multiplier"
        );
    }

    #[test]
    fn an_absurd_tagged_gain_is_bounded_rather_than_believed() {
        let t = tags(Some(400.0), None, None, None);
        assert_eq!(effective_gain_db(ReplayGainMode::Track, 0.0, false, &t), Some(MAX_TAG_GAIN_DB));
    }

    #[test]
    fn prevent_clipping_caps_the_gain_at_the_declared_peak() {
        // +12 dB on a track peaking at 0.5 (which allows +6.02 dB) must come
        // out at the cap, not 6 dB into clipping.
        let t = tags(Some(12.0), Some(0.5), None, None);
        let capped = effective_gain_db(ReplayGainMode::Track, 0.0, true, &t).expect("tagged");
        assert!((capped - 6.0206).abs() < 0.001, "cap was {capped}");

        // The same numbers with the cap off keep the tag's word.
        assert_eq!(effective_gain_db(ReplayGainMode::Track, 0.0, false, &t), Some(12.0));

        // A cut is never capped: turning down cannot clip.
        let t = tags(Some(-12.0), Some(0.99), None, None);
        assert_eq!(effective_gain_db(ReplayGainMode::Track, 0.0, true, &t), Some(-12.0));
    }

    #[test]
    fn the_cap_uses_the_modes_own_peak() {
        // Track peak allows plenty, album peak (0.99) allows almost nothing.
        // Album mode must obey the album peak, not borrow the track's.
        let t = tags(Some(12.0), Some(0.25), Some(12.0), Some(0.99));
        let album = effective_gain_db(ReplayGainMode::Album, 0.0, true, &t).expect("tagged");
        assert!(album < 0.1, "album gain {album} ignored the album peak");
        let track = effective_gain_db(ReplayGainMode::Track, 0.0, true, &t).expect("tagged");
        assert!((track - 12.0).abs() < 0.001, "track gain {track} was capped by the wrong peak");
    }

    #[test]
    fn a_missing_peak_means_no_cap_rather_than_a_guessed_one() {
        let t = tags(Some(12.0), None, None, None);
        assert_eq!(effective_gain_db(ReplayGainMode::Track, 0.0, true, &t), Some(12.0));
    }

    #[test]
    fn bypass_is_exactly_the_identity() {
        let mut stage = ReplayGain::new();
        assert!(stage.is_bypass());
        let source: Vec<f32> = (0..512).map(|i| i as f32 / 512.0 - 0.5).collect();
        let mut buf = source.clone();
        stage.process(&mut buf);
        assert_eq!(buf, source, "a bypass must not perturb a single sample");
    }

    #[test]
    fn a_settled_gain_scales_every_sample_by_the_tag() {
        let mut stage = ReplayGain::new();
        stage.prepare(48_000, 2);
        stage.set_target_db(Some(-6.0206)); // a multiplier of 0.5
        stage.snap_to_target();
        let mut buf = vec![0.8f32, -0.4, 0.2, -1.0];
        stage.process(&mut buf);
        assert!(
            buf.iter().zip([0.4f32, -0.2, 0.1, -0.5]).all(|(g, w)| (g - w).abs() < 1e-6),
            "{buf:?}"
        );
        assert!(!stage.is_bypass(), "a settled half-gain is still a gain, not a bypass");
    }

    #[test]
    fn a_gain_change_ramps_rather_than_stepping() {
        let mut stage = ReplayGain::new();
        stage.prepare(48_000, 1);
        stage.set_target_db(Some(-6.0206));
        assert!(!stage.is_bypass());

        let mut buf = vec![1.0f32; 48_000];
        stage.process(&mut buf);
        // Monotonic walk from 1.0 down to 0.5: no sample jumps by more than
        // the ramp's own step, and the tail sits exactly on the target.
        assert!(buf.windows(2).all(|w| w[1] <= w[0] + 1e-9), "gain did not fall monotonically");
        let step = buf[0] - buf[1];
        assert!(step < 0.01, "step of {step} is a click, not a ramp");
        assert!((buf[buf.len() - 1] - 0.5).abs() < 1e-6, "tail at {}", buf[buf.len() - 1]);
        assert!(!stage.is_bypass());
    }

    #[test]
    fn returning_to_unity_is_not_a_bypass_until_it_arrives() {
        let mut stage = ReplayGain::new();
        stage.prepare(48_000, 1);
        stage.set_target_db(Some(-6.0206));
        stage.snap_to_target();

        stage.set_target_db(None);
        assert!(!stage.is_bypass(), "claimed a bypass while still walking back");

        let mut buf = vec![1.0f32; 48_000];
        stage.process(&mut buf);
        assert!(stage.is_bypass(), "settled back at unity should be a bypass");
        assert!((buf[buf.len() - 1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn reaiming_at_the_same_target_does_not_restart_the_ramp() {
        let mut stage = ReplayGain::new();
        stage.prepare(48_000, 1);
        stage.set_target_db(Some(-6.0206));
        let mut half = vec![1.0f32; 480];
        stage.process(&mut half);

        // The settings are resent constantly while a slider moves; the same
        // target again must continue the walk, not restart it.
        stage.set_target_db(Some(-6.0206));
        let mut rest = vec![1.0f32; 48_000];
        stage.process(&mut rest);
        assert!((rest[rest.len() - 1] - 0.5).abs() < 1e-6, "ramp restarted and never arrived");
    }

    #[test]
    fn reset_forgets_the_previous_tracks_gain() {
        let mut stage = ReplayGain::new();
        stage.prepare(48_000, 2);
        stage.set_target_db(Some(6.0));
        stage.snap_to_target();
        stage.reset();
        assert!(stage.is_bypass());
        let mut buf = vec![0.25f32, -0.25];
        stage.process(&mut buf);
        assert_eq!(buf, [0.25, -0.25]);
    }
}
