//! The waveform a visualiser draws: the last few milliseconds that were heard.
//!
//! The same problem as [`meter`](super::meter), with samples instead of peaks.
//! The engine encodes up to a ring of audio ahead of the listener, so samples
//! handed to the picture as they were decoded would draw a beat well before it
//! sounded. They are kept here by output frame instead, and read back ending at
//! the play point the meter has worked out.
//!
//! Lives on the engine thread and only ever reads the samples, so it cannot
//! take a stream off the bit-perfect path. It holds no memory and does no work
//! until something asks for a picture — see `Engine::waveform`.

/// Samples per channel in one waveform. What Butterchurn's own analysis works
/// on; it does the FFT itself.
pub const WAVEFORM_SAMPLES: usize = 1024;

/// One waveform: the whole left channel, then the whole right, as unsigned
/// bytes with silence at 128 — the form WebAudio calls byte time-domain data.
pub type Waveform = [u8; WAVEFORM_SAMPLES * 2];

/// Rate the history is reduced towards. The visualiser takes its bass, middle
/// and treble bands at fixed positions on the assumption of about this rate, so
/// a 192 kHz stream has to be brought down or its bands would all be bass.
const TARGET_RATE: u32 = 44_100;

/// How far back the history reaches. It has to cover everything between the
/// newest sample measured and the one being heard: the ring, which is half a
/// second at the *source's* rate and so over four seconds of a 44.1 kHz device
/// fed from 384 kHz, and up to a second of exclusive device period.
const HISTORY_SECONDS: usize = 6;

const SILENCE: u8 = 128;

#[derive(Debug, Default)]
pub struct Scope {
    running: bool,
    channels: usize,
    rate: u32,
    /// Output frames averaged into each point of the history.
    step: u64,
    /// A circle of points, each at its own number modulo the length. Empty
    /// while not running.
    history: Vec<[u8; 2]>,
    /// Number of the first point not yet written.
    end: u64,
    /// Output frame the next block is expected to start on.
    next: u64,
    /// The point being averaged.
    sum: [f32; 2],
}

impl Scope {
    /// Start over for a stream just opened, or for none.
    pub fn reset(&mut self, rate: u32, channels: u16) {
        self.rate = rate;
        self.channels = usize::from(channels);
        self.step = u64::from(((rate + TARGET_RATE / 2) / TARGET_RATE).max(1));
        self.allocate();
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Begin or end keeping history. Ending gives the memory back.
    pub fn set_running(&mut self, running: bool) {
        if self.running != running {
            self.running = running;
            self.allocate();
        }
    }

    fn allocate(&mut self) {
        let wanted = if self.running && self.channels > 0 {
            (self.rate as usize / self.step as usize).max(1) * HISTORY_SECONDS
        } else {
            0
        };
        self.history = vec![[SILENCE; 2]; wanted];
        self.end = 0;
        self.next = 0;
        self.sum = [0.0; 2];
    }

    /// Keep a block of interleaved floats whose first frame is output frame
    /// `start`.
    pub fn record_f32(&mut self, start: u64, samples: &[f32]) {
        self.record(start, samples, |s| s);
    }

    /// The same for the MSB-aligned integers of the pass-through.
    pub fn record_i32(&mut self, start: u64, samples: &[i32]) {
        self.record(start, samples, |s| (f64::from(s) / 2_147_483_648.0) as f32);
    }

    fn record<S: Copy>(&mut self, start: u64, samples: &[S], amplitude: impl Fn(S) -> f32) {
        if self.history.is_empty() {
            return;
        }
        // Joining a stream part-way through: what is in the circle belongs to
        // no frame that will be asked about.
        if start != self.next {
            self.history.fill([SILENCE; 2]);
            self.sum = [0.0; 2];
            self.end = start / self.step;
        }
        let right = usize::from(self.channels > 1);
        let length = self.history.len() as u64;
        let mut frame = start;
        for samples in samples.chunks_exact(self.channels) {
            self.sum[0] += amplitude(samples[0]);
            self.sum[1] += amplitude(samples[right]);
            frame += 1;
            if frame % self.step == 0 {
                let point = self.sum.map(|sum| to_byte(sum / self.step as f32));
                self.history[(self.end % length) as usize] = point;
                self.end += 1;
                self.sum = [0.0; 2];
            }
        }
        self.next = frame;
    }

    /// The waveform ending at output frame `play_point`. Silence wherever the
    /// history does not reach.
    pub fn heard(&self, play_point: u64) -> Waveform {
        let mut out = [SILENCE; WAVEFORM_SAMPLES * 2];
        if self.history.is_empty() {
            return out;
        }
        let length = self.history.len() as u64;
        let oldest = self.end.saturating_sub(length);
        let last = play_point / self.step;
        for i in 0..WAVEFORM_SAMPLES {
            // Counted back from the play point, which near the start of a
            // stream is fewer points in than a waveform is long.
            let Some(point) = last.checked_sub((WAVEFORM_SAMPLES - i) as u64) else { continue };
            if point >= oldest && point < self.end {
                let [left, right] = self.history[(point % length) as usize];
                out[i] = left;
                out[WAVEFORM_SAMPLES + i] = right;
            }
        }
        out
    }
}

/// A sample past full scale is drawn at full scale, and one that is not a
/// number at all as silence.
fn to_byte(sample: f32) -> u8 {
    if sample.is_nan() {
        return SILENCE;
    }
    (sample.clamp(-1.0, 1.0) * 127.0 + f32::from(SILENCE)).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: usize = WAVEFORM_SAMPLES;

    fn scope(rate: u32, channels: u16) -> Scope {
        let mut scope = Scope::default();
        scope.set_running(true);
        scope.reset(rate, channels);
        scope
    }

    #[test]
    fn a_sound_waits_until_it_is_heard() {
        let mut s = scope(44_100, 1);
        s.record_f32(0, &[0.0; N]);
        s.record_f32(N as u64, &[1.0; N]);
        assert_eq!(s.heard(N as u64), [SILENCE; N * 2], "the loud half is still to come");

        let half = s.heard((N + N / 2) as u64);
        assert_eq!(half[N / 2 - 1], SILENCE);
        assert_eq!(half[N / 2], 255);
        assert_eq!(s.heard(2 * N as u64), [255; N * 2]);
    }

    #[test]
    fn the_sides_are_kept_apart_and_mono_is_on_both() {
        let mut stereo = scope(48_000, 2);
        stereo.record_f32(0, &[1.0, -1.0].repeat(N));
        let out = stereo.heard(N as u64);
        assert!(out[..N].iter().all(|&s| s == 255));
        assert!(out[N..].iter().all(|&s| s == 1));

        let mut mono = scope(48_000, 1);
        mono.record_i32(0, &[i32::MIN; N]);
        assert_eq!(mono.heard(N as u64), [1; N * 2]);
    }

    #[test]
    fn channels_past_the_front_pair_are_left_out() {
        let mut s = scope(48_000, 4);
        s.record_f32(0, &[0.0, 0.0, 1.0, 1.0].repeat(N));
        assert_eq!(s.heard(N as u64), [SILENCE; N * 2]);
    }

    #[test]
    fn a_high_rate_is_averaged_down() {
        let mut s = scope(192_000, 1);
        // Four frames to a point: an alternation this fast averages away.
        s.record_f32(0, &[1.0, -1.0].repeat(2 * N));
        assert_eq!(s.heard(4 * N as u64), [SILENCE; N * 2]);
        s.record_f32(4 * N as u64, &[0.5; 4 * N]);
        assert_eq!(s.heard(8 * N as u64), [to_byte(0.5); N * 2]);
    }

    #[test]
    fn blocks_of_any_size_make_the_same_picture() {
        let samples: Vec<f32> = (0..4 * N).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut whole = scope(96_000, 1);
        whole.record_f32(0, &samples);
        let mut parts = scope(96_000, 1);
        let mut at = 0;
        for block in samples.chunks(37) {
            parts.record_f32(at, block);
            at += block.len() as u64;
        }
        assert_eq!(whole.heard(at), parts.heard(at));
    }

    #[test]
    fn starting_part_way_through_a_stream_keeps_to_its_frames() {
        let mut s = scope(44_100, 1);
        s.record_f32(1_000_000, &[1.0; N]);
        assert_eq!(s.heard(1_000_000), [SILENCE; N * 2]);
        assert_eq!(s.heard(1_000_000 + N as u64), [255; N * 2]);
    }

    #[test]
    fn audio_older_than_the_history_is_silence_not_something_else() {
        let mut s = scope(44_100, 1);
        s.record_f32(0, &vec![1.0; 44_100 * (HISTORY_SECONDS + 1)]);
        assert_eq!(s.heard(N as u64), [SILENCE; N * 2]);
        assert_eq!(s.heard(44_100 * 3), [255; N * 2]);
    }

    #[test]
    fn a_new_stream_forgets_the_old_one() {
        let mut s = scope(44_100, 1);
        s.record_f32(0, &[1.0; N]);
        s.reset(44_100, 1);
        assert_eq!(s.heard(N as u64), [SILENCE; N * 2]);
    }

    #[test]
    fn no_memory_is_held_unless_running_with_a_stream_open() {
        let mut s = Scope::default();
        s.reset(44_100, 2);
        s.record_f32(0, &[1.0; 64]);
        assert_eq!(s.history.capacity(), 0, "nobody asked for a picture");
        s.set_running(true);
        assert!(s.history.capacity() > 0);
        s.set_running(false);
        assert_eq!(s.history.capacity(), 0);
        s.set_running(true);
        s.reset(0, 0);
        assert_eq!(s.history.capacity(), 0, "no stream");
    }

    #[test]
    fn samples_that_are_not_drawable_are_made_so() {
        assert_eq!(to_byte(f32::NAN), SILENCE);
        assert_eq!(to_byte(f32::INFINITY), 255);
        assert_eq!(to_byte(-7.0), 1);
        assert_eq!(to_byte(0.0), SILENCE);
    }
}
