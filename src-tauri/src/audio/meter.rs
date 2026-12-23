//! Output level metering: how loud each side is, at the moment it is heard.
//!
//! The engine encodes up to a ring of audio ahead of the listener, so a level
//! published as it was measured would light the meter as much as half a second
//! before the sound that lit it. Measurements are therefore taken per short
//! window, stamped with the output frame the window ends on, and held here
//! until playback has reached that frame.
//!
//! Lives on the engine thread with everything else that is allowed to cost
//! something. The output callback knows nothing about it, and it only ever
//! reads the samples: metering cannot take a stream off the bit-perfect path.

use std::collections::VecDeque;
use std::time::Instant;

/// Peak amplitude of the left and right channels, linear. 1.0 is full scale;
/// anything above it is a sample the encoder is about to clamp, which is what
/// clipping is.
pub type Peak = [f32; 2];

/// Windows per second. Finer than the ~60 Hz the state pump samples at, so
/// every event has a fresh reading, and no finer than that needs.
const WINDOWS_PER_SECOND: u32 = 100;

/// Highest peak reported. Far past anything a meter distinguishes; it is here
/// so that a runaway filter cannot put an infinity in the state event, which
/// JSON has no way to write.
const MAX_PEAK: f32 = 16.0;

#[derive(Debug, Clone, Copy)]
struct Window {
    /// Output frame, counted from the opening of the stream, this one ends on.
    end: u64,
    peak: Peak,
}

/// Peaks waiting to be heard, and the clock that says when they are.
#[derive(Debug)]
pub struct Meter {
    rate: u32,
    channels: usize,
    waiting: VecDeque<Window>,
    /// The device takes audio a period at a time — up to a second of it in
    /// exclusive mode — and plays each one over the period that follows. So
    /// the frames consumed so far move in steps, ahead of the sound, and the
    /// play point is walked from the last step to this one in real time.
    step_from: u64,
    step_to: u64,
    step_at: Instant,
    play_point: u64,
}

impl Meter {
    pub fn new() -> Self {
        Self {
            rate: 0,
            channels: 0,
            waiting: VecDeque::new(),
            step_from: 0,
            step_to: 0,
            step_at: Instant::now(),
            play_point: 0,
        }
    }

    /// Start over for a stream just opened, or for none.
    pub fn reset(&mut self, rate: u32, channels: u16) {
        self.rate = rate;
        self.channels = usize::from(channels);
        self.waiting.clear();
        self.step_from = 0;
        self.step_to = 0;
        self.step_at = Instant::now();
        self.play_point = 0;
    }

    /// The output frame being heard, as of the last call to [`heard`](Self::heard).
    pub fn play_point(&self) -> u64 {
        self.play_point
    }

    /// Measure a block of interleaved floats, before they are clamped, whose
    /// first frame is output frame `start`.
    pub fn measure_f32(&mut self, start: u64, samples: &[f32]) {
        self.measure(start, samples, |s| s.abs());
    }

    /// The same for the MSB-aligned integers of the pass-through. These cannot
    /// exceed full scale, so they never read as clipping.
    pub fn measure_i32(&mut self, start: u64, samples: &[i32]) {
        self.measure(start, samples, |s| (f64::from(s.unsigned_abs()) / 2_147_483_648.0) as f32);
    }

    fn measure<S: Copy>(&mut self, start: u64, samples: &[S], amplitude: impl Fn(S) -> f32) {
        if self.channels == 0 {
            return;
        }
        let window = (self.rate / WINDOWS_PER_SECOND).max(1) as usize;
        // A mono stream is what both speakers are playing.
        let right = usize::from(self.channels > 1);
        let mut end = start;
        for chunk in samples.chunks(window * self.channels) {
            let mut peak = [0.0_f32; 2];
            for frame in chunk.chunks_exact(self.channels) {
                peak[0] = peak[0].max(amplitude(frame[0]));
                peak[1] = peak[1].max(amplitude(frame[right]));
            }
            end += (chunk.len() / self.channels) as u64;
            self.waiting.push_back(Window { end, peak: peak.map(|p| p.min(MAX_PEAK)) });
        }
    }

    /// The loudest each side has been since the last call, given that the
    /// device has consumed `consumed` frames as of `now`. `None` when playback
    /// has not reached another window yet.
    pub fn heard(&mut self, consumed: u64, now: Instant) -> Option<Peak> {
        if consumed != self.step_to {
            self.step_from = self.step_to.min(consumed);
            self.step_to = consumed;
            self.step_at = now;
        }
        let elapsed = now.saturating_duration_since(self.step_at).as_secs_f64();
        let walked = (elapsed * f64::from(self.rate)) as u64;
        let play_point = self.step_from.saturating_add(walked).min(self.step_to);
        self.play_point = play_point;

        let mut loudest: Option<Peak> = None;
        while let Some(window) = self.waiting.front().copied() {
            if window.end > play_point {
                break;
            }
            self.waiting.pop_front();
            let so_far = loudest.unwrap_or_default();
            loudest = Some([so_far[0].max(window.peak[0]), so_far[1].max(window.peak[1])]);
        }
        loudest
    }
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// 1 kHz, so a window is 10 frames and a frame is a millisecond.
    fn meter(channels: u16) -> Meter {
        let mut meter = Meter::new();
        meter.reset(1000, channels);
        meter
    }

    /// What is heard once the device has taken `consumed` frames and has had
    /// all the time it needs to play them.
    fn settle(meter: &mut Meter, consumed: u64) -> Option<Peak> {
        let now = Instant::now();
        let first = meter.heard(consumed, now);
        let rest = meter.heard(consumed, now + Duration::from_secs(60));
        match (first, rest) {
            (Some(a), Some(b)) => Some([a[0].max(b[0]), a[1].max(b[1])]),
            (a, b) => a.or(b),
        }
    }

    #[test]
    fn the_two_sides_are_measured_apart() {
        let mut m = meter(2);
        m.measure_f32(0, &[0.5, -0.25].repeat(10));
        assert_eq!(settle(&mut m, 10), Some([0.5, 0.25]));
    }

    #[test]
    fn mono_reads_on_both_sides() {
        let mut m = meter(1);
        m.measure_f32(0, &[-0.5; 10]);
        assert_eq!(settle(&mut m, 10), Some([0.5, 0.5]));
    }

    #[test]
    fn channels_past_the_front_pair_are_not_the_right_side() {
        let mut m = meter(4);
        m.measure_f32(0, &[0.1, 0.2, 0.9, 0.9].repeat(10));
        assert_eq!(settle(&mut m, 10), Some([0.1, 0.2]));
    }

    #[test]
    fn a_level_waits_until_its_audio_is_reached() {
        let mut m = meter(1);
        m.measure_f32(0, &[0.1; 10]);
        m.measure_f32(10, &[0.9; 10]);
        assert_eq!(settle(&mut m, 9), None, "nothing whole has been heard yet");
        assert_eq!(settle(&mut m, 19), Some([0.1, 0.1]), "the loud window is still to come");
        assert_eq!(settle(&mut m, 20), Some([0.9, 0.9]));
        assert_eq!(settle(&mut m, 20), None, "and is reported once");
    }

    #[test]
    fn a_long_device_period_is_walked_rather_than_jumped() {
        let mut m = meter(1);
        m.measure_f32(0, &[0.1; 100]);
        m.measure_f32(100, &[0.9; 100]);
        let taken = Instant::now();
        // The device takes all 200 ms at once, and then plays them.
        assert_eq!(m.heard(200, taken), None);
        assert_eq!(m.heard(200, taken + Duration::from_millis(50)), Some([0.1, 0.1]));
        assert_eq!(m.heard(200, taken + Duration::from_millis(105)), Some([0.1, 0.1]));
        assert_eq!(m.heard(200, taken + Duration::from_millis(150)), Some([0.9, 0.9]));
    }

    #[test]
    fn full_scale_is_not_clipping_and_past_it_is() {
        let mut m = meter(2);
        m.measure_f32(0, &[1.0, 1.01].repeat(10));
        let [left, right] = settle(&mut m, 10).expect("a window was heard");
        assert!(left <= 1.0, "a sample at full scale is encoded as it is");
        assert!(right > 1.0, "a sample past it is about to be clamped");
    }

    #[test]
    fn integers_reach_full_scale_and_no_further() {
        let mut m = meter(2);
        m.measure_i32(0, &[i32::MIN, i32::MAX / 2 + 1].repeat(10));
        assert_eq!(settle(&mut m, 10), Some([1.0, 0.5]));
    }

    #[test]
    fn a_runaway_level_stays_a_number() {
        let mut m = meter(1);
        m.measure_f32(0, &[f32::INFINITY; 10]);
        assert_eq!(settle(&mut m, 10), Some([MAX_PEAK, MAX_PEAK]));
    }

    #[test]
    fn a_new_stream_forgets_the_old_one() {
        let mut m = meter(1);
        m.measure_f32(0, &[0.9; 10]);
        m.reset(1000, 1);
        assert_eq!(settle(&mut m, 10), None);
    }

    #[test]
    fn nothing_open_measures_nothing() {
        let mut m = Meter::new();
        m.measure_f32(0, &[0.9; 10]);
        assert_eq!(settle(&mut m, 10), None);
    }
}
