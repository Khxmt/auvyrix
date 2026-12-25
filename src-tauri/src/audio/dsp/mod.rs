//! The DSP chain: everything that happens to the samples between the decoder
//! and the device, and the settings that decide whether any of it happens at
//! all.
//!
//! ```text
//!  decoder ─▶ channel map ─▶ resample ─▶ replaygain ─▶ [ tempo ─▶ preamp+EQ ─▶ tone
//!                                          ─▶ balance+width ─▶ limiter ] ─▶ volume ─▶ device
//! ```
//!
//! ReplayGain is applied by the engine immediately before this chain rather
//! than inside it — see `replaygain` for why (a crossfade's two sides each
//! carry their own track's gain into the mix). Its bypass is joined to this
//! chain's in the bit-perfect claim all the same.
//!
//! The order is not arbitrary:
//!
//! * **Tempo first**, because it is the only stage that changes how many
//!   frames there are. Everything after it works on the signal that will
//!   actually be heard, so a filter's ringing and a limiter's release are
//!   measured in output time rather than being stretched along with the
//!   music.
//! * **Preamp before the EQ**, so a curve full of boost is fed a signal that
//!   has already been pulled down, rather than the filters being driven hard
//!   and then the result turned down afterwards.
//! * **Width before the limiter**, because widening adds peak, and the
//!   limiter exists to catch exactly that.
//! * **Limiter last**, so nothing after it can put back what it took off.
//! * **Volume after all of it**, in the engine: the level is the listener's,
//!   not part of the processing, and it must apply to whatever the chain
//!   produced.
//!
//! ## Bypass is a claim, not a convenience
//!
//! [`DspChain::is_bypass`] is one half of the bit-perfect test in
//! `engine::bit_perfect_blockers`. It reports true only when every stage is
//! neutral *and settled*: a filter still ramping back towards flat is still
//! touching the samples, and the badge must not light a block early. A stage
//! that is switched on but happens not to be doing anything at this instant
//! — a limiter below its threshold — is **not** a bypass either. It is in the
//! path, and the next loud frame will prove it.
//!
//! ## Threading
//!
//! Every stage here runs on the engine thread, inside the decode loop, which
//! may allocate and does: `prepare` sizes the filter state when a stream
//! opens, and the tempo stage keeps a buffer of its own. None of it runs on
//! the output callback, which only copies bytes out of the ring.

pub mod biquad;
pub mod crossfade;
pub mod eq;
pub mod limiter;
pub mod replaygain;
pub mod stereo;
pub mod tempo;
pub mod tone;

use serde::{Deserialize, Serialize};

use eq::BANDS;

/// Every DSP setting, as the settings file stores them and the webview sends
/// them.
///
/// Defined here rather than in `settings` because this is where the meaning
/// of each field lives; `settings::Settings` holds it as its `dsp` section
/// and the `set_dsp_settings` command passes it straight through. The
/// engine's copy is the authority for what the chain is doing — the UI shows
/// its own copy, and the two agree because the UI's is what was sent.
///
/// `#[serde(default)]` on the struct so a file written by an older build
/// loads with the rest of its settings intact and this section at its
/// defaults, the same field-level recovery the other sections get.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DspConfig {
    /// The master switch. Off, every stage is neutral and the integer
    /// pass-through is available again, whatever the individual settings
    /// below say — which is what makes it an A/B switch rather than ten.
    pub enabled: bool,
    /// Whether the ten-band EQ and its preamp are in the path.
    pub eq_enabled: bool,
    /// Preamp in decibels, ±[`eq::MAX_GAIN_DB`].
    pub preamp_db: f32,
    /// Band gains in decibels, low to high, ±[`eq::MAX_GAIN_DB`].
    pub bands_db: [f32; BANDS],
    /// Graphic or parametric: whether the sections sit on the ISO centres at
    /// [`eq::BAND_Q`] or on each band's stored frequency/Q below. The stored
    /// values are kept (and round-trip) in graphic mode too, so switching
    /// modes never destroys a placement.
    pub eq_mode: eq::EqMode,
    /// Per-band centre frequencies in hertz, low to high. Only heard in
    /// parametric mode; clamped to [`eq::MIN_FREQ_HZ`]..=[`eq::MAX_FREQ_HZ`].
    pub bands_freq_hz: [f32; BANDS],
    /// Per-band Q factors. Only heard in parametric mode; clamped to
    /// [`eq::MIN_Q`]..=[`eq::MAX_Q`].
    pub bands_q: [f32; BANDS],
    /// Whether the bass and treble shelves are in the path.
    pub tone_enabled: bool,
    /// Low-shelf gain in decibels, ±[`tone::MAX_GAIN_DB`].
    pub bass_db: f32,
    /// High-shelf gain in decibels, ±[`tone::MAX_GAIN_DB`].
    pub treble_db: f32,
    /// Whether the output limiter is in the path.
    pub limiter: bool,
    /// -1 is hard left, 0 centre, 1 hard right.
    pub balance: f32,
    /// Stereo width, 0 (untouched) to 1.
    pub stereo_expand: f32,
    /// Playback speed with the pitch held, 0.5x to 2x.
    pub tempo: f32,
    /// Crossfade length in milliseconds; 0 is off.
    pub crossfade_ms: u32,
    /// Which of the file's declared ReplayGain gains to apply. See
    /// [`replaygain::ReplayGainMode`]; `Off` is the shipped default.
    pub replay_gain_mode: replaygain::ReplayGainMode,
    /// The listener's own offset on top of the declared gain, in decibels,
    /// ±[`replaygain::MAX_PREAMP_DB`]. Only ever applied together with a
    /// declared gain — an untagged file gets no gain at all, preamp included.
    pub replay_gain_preamp_db: f32,
    /// Cap the applied gain so the declared peak cannot be driven past full
    /// scale. On by default: a correction that clips is worse than the
    /// loudness problem it was fixing.
    pub replay_gain_prevent_clipping: bool,
}

impl Default for DspConfig {
    /// Everything neutral, with the master switch **on**.
    ///
    /// On rather than off because the master is an A/B of settings the user
    /// has made, and shipping it off would mean every control is dead until
    /// a switch nobody knows about is found. Neutral settings are a bypass by
    /// themselves, so the shipped state still reaches the device untouched
    /// and the bit-perfect badge still lights.
    fn default() -> Self {
        Self {
            enabled: true,
            eq_enabled: false,
            preamp_db: 0.0,
            bands_db: [0.0; BANDS],
            eq_mode: eq::EqMode::Graphic,
            bands_freq_hz: eq::BAND_FREQS,
            bands_q: [eq::BAND_Q; BANDS],
            tone_enabled: false,
            bass_db: 0.0,
            treble_db: 0.0,
            limiter: false,
            balance: 0.0,
            stereo_expand: 0.0,
            tempo: 1.0,
            crossfade_ms: 0,
            replay_gain_mode: replaygain::ReplayGainMode::Off,
            replay_gain_preamp_db: 0.0,
            replay_gain_prevent_clipping: true,
        }
    }
}

impl DspConfig {
    /// Bring every value into range, dropping nothing.
    ///
    /// Called on the way in from the settings file and on the way in from the
    /// webview: a hand-edited file and a buggy slider are the same problem,
    /// and a NaN reaching a filter coefficient is a silent output that no
    /// amount of restarting fixes.
    pub fn sanitized(mut self) -> Self {
        let clamp = |v: f32, limit: f32| if v.is_finite() { v.clamp(-limit, limit) } else { 0.0 };

        self.preamp_db = clamp(self.preamp_db, eq::MAX_GAIN_DB);
        for band in &mut self.bands_db {
            *band = clamp(*band, eq::MAX_GAIN_DB);
        }
        self.bass_db = clamp(self.bass_db, tone::MAX_GAIN_DB);
        self.treble_db = clamp(self.treble_db, tone::MAX_GAIN_DB);
        self.balance = clamp(self.balance, 1.0);
        self.stereo_expand =
            if self.stereo_expand.is_finite() { self.stereo_expand.clamp(0.0, 1.0) } else { 0.0 };
        self.tempo = if self.tempo.is_finite() {
            self.tempo.clamp(tempo::MIN_RATIO, tempo::MAX_RATIO)
        } else {
            1.0
        };
        if self.crossfade_ms != 0 {
            self.crossfade_ms = self.crossfade_ms.clamp(crossfade::MIN_MS, crossfade::MAX_MS);
        }
        self.replay_gain_preamp_db = clamp(self.replay_gain_preamp_db, replaygain::MAX_PREAMP_DB);
        // Parametric placement: a non-finite value falls back to that band's
        // graphic centre/Q rather than to a bound — a hand-edited file with
        // one bad entry should lose one band's placement, not pin it to
        // 20 Hz or Q 0.2, which are both audible surprises.
        for i in 0..BANDS {
            self.bands_freq_hz[i] = if self.bands_freq_hz[i].is_finite() {
                self.bands_freq_hz[i].clamp(eq::MIN_FREQ_HZ, eq::MAX_FREQ_HZ)
            } else {
                eq::BAND_FREQS[i]
            };
            self.bands_q[i] = if self.bands_q[i].is_finite() {
                self.bands_q[i].clamp(eq::MIN_Q, eq::MAX_Q)
            } else {
                eq::BAND_Q
            };
        }
        self
    }

    /// The centres and Qs the sections actually use under this config: the
    /// stored placement in parametric mode, the canonical graphic ones
    /// otherwise.
    fn effective_freqs_qs(&self) -> ([f32; BANDS], [f32; BANDS]) {
        match self.eq_mode {
            eq::EqMode::Graphic => (eq::BAND_FREQS, [eq::BAND_Q; BANDS]),
            eq::EqMode::Parametric => (self.bands_freq_hz, self.bands_q),
        }
    }

    /// Length of a crossfade in device frames, or 0 when it is off.
    pub fn crossfade_frames(&self, rate: u32) -> u64 {
        if self.crossfade_ms == 0 || rate == 0 {
            return 0;
        }
        u64::from(self.crossfade_ms) * u64::from(rate) / 1000
    }

    /// The ReplayGain these settings apply to a file carrying `tags`, in
    /// decibels, or `None` for no gain at all.
    ///
    /// The engine applies ReplayGain outside [`DspChain`], so the gate in
    /// [`DspChain::apply`] never reaches it and the master switch has to be
    /// honoured here instead. Every caller asks this rather than
    /// [`replaygain::effective_gain_db`], which knows nothing of the switch.
    pub fn replay_gain_db(&self, tags: &replaygain::ReplayGainTags) -> Option<f32> {
        if !self.enabled {
            return None;
        }
        replaygain::effective_gain_db(
            self.replay_gain_mode,
            self.replay_gain_preamp_db,
            self.replay_gain_prevent_clipping,
            tags,
        )
    }

    /// Whether these settings leave the signal alone, judged on the values
    /// alone.
    ///
    /// The chain's own [`DspChain::is_bypass`] is the one the engine asks,
    /// because it also knows whether a filter has finished ramping. This one
    /// is for the places that have settings but no chain — tests, and the
    /// handler deciding whether a change is worth telling the engine about.
    pub fn is_neutral(&self) -> bool {
        if !self.enabled {
            return true;
        }
        let eq_flat =
            !self.eq_enabled || (self.preamp_db == 0.0 && self.bands_db.iter().all(|g| *g == 0.0));
        let tone_flat = !self.tone_enabled || (self.bass_db == 0.0 && self.treble_db == 0.0);
        // ReplayGain: judged on the values alone, an engaged mode is not
        // neutral even before any file is loaded, because whether it changes
        // samples depends on the next track's tags — which settings cannot
        // know. Erring towards "engaged" here is the honest direction: it is
        // the claim the badge rests on.
        let replay_gain_flat = self.replay_gain_mode == replaygain::ReplayGainMode::Off;
        eq_flat
            && tone_flat
            && !self.limiter
            && self.balance == 0.0
            && self.stereo_expand == 0.0
            && self.tempo == 1.0
            && replay_gain_flat
    }
}

/// Every stage, in order, with the buffers they need.
#[derive(Debug)]
pub struct DspChain {
    config: DspConfig,
    tempo: tempo::TimeStretch,
    eq: eq::Equalizer,
    tone: tone::Tone,
    stereo: stereo::Stereo,
    limiter: limiter::Limiter,
    /// The tempo stage's output, swapped with the caller's buffer rather
    /// than copied back into it.
    stretched: Vec<f32>,
    rate: u32,
    channels: usize,
}

impl Default for DspChain {
    fn default() -> Self {
        Self::new()
    }
}

impl DspChain {
    pub fn new() -> Self {
        Self {
            config: DspConfig::default(),
            tempo: tempo::TimeStretch::new(),
            eq: eq::Equalizer::new(),
            tone: tone::Tone::new(),
            stereo: stereo::Stereo::new(),
            limiter: limiter::Limiter::new(),
            stretched: Vec::new(),
            rate: 0,
            channels: 0,
        }
    }

    /// Size every stage for a stream. Allocates; called when one opens.
    pub fn prepare(&mut self, rate: u32, channels: u16) {
        self.rate = rate;
        self.channels = usize::from(channels.max(1));
        self.tempo.prepare(rate, channels);
        self.eq.prepare(rate, channels);
        self.tone.prepare(rate, channels);
        self.limiter.prepare(rate);
        self.apply();
    }

    /// Drop every stage's memory of what came before — after a seek, where
    /// the audio either side of the jump is unrelated.
    pub fn reset(&mut self) {
        self.tempo.reset();
        self.eq.reset();
        self.tone.reset();
        self.limiter.reset();
    }

    /// Replace the settings. Filters ramp onto the new coefficients rather
    /// than stepping to them; see `biquad`.
    pub fn set_config(&mut self, config: DspConfig) {
        self.config = config.sanitized();
        self.apply();
    }

    pub fn config(&self) -> DspConfig {
        self.config
    }

    /// Input frames consumed per output frame — the tempo ratio, and the
    /// factor between device time and the track's own time.
    pub fn time_ratio(&self) -> f32 {
        self.tempo.ratio()
    }

    /// Whether the chain currently passes samples through untouched.
    ///
    /// Settled as well as neutral: see the module note. This is what the
    /// bit-perfect claim rests on, so it errs towards false.
    pub fn is_bypass(&self) -> bool {
        self.tempo.is_bypass()
            && self.eq.is_bypass()
            && self.tone.is_bypass()
            && self.stereo.is_bypass()
            && self.limiter.is_bypass()
    }

    /// Run `buf` through every stage, in place.
    ///
    /// The buffer may come out a different length than it went in — the
    /// tempo stage both buffers and produces — so it is a `Vec` rather than
    /// a slice. Callers must treat the number of frames it returns as the
    /// number that will be heard, and the number it was given as the number
    /// of the track's own frames consumed.
    pub fn process(&mut self, buf: &mut Vec<f32>) {
        if self.channels == 0 {
            return;
        }

        if !self.tempo.is_bypass() {
            self.tempo.process(buf, &mut self.stretched);
            std::mem::swap(buf, &mut self.stretched);
        }

        let channels = self.channels;
        self.eq.process(buf, channels);
        self.tone.process(buf, channels);
        self.stereo.process(buf, channels);
        self.limiter.process(buf, channels);
    }

    /// Push out what the tempo stage is still holding, at the end of a track.
    ///
    /// Appends to `buf` rather than replacing it, so a caller can flush onto
    /// the tail of the last block it decoded. Returns the frames added.
    pub fn flush(&mut self, buf: &mut Vec<f32>) -> usize {
        if self.channels == 0 || self.tempo.is_bypass() {
            return 0;
        }
        self.tempo.flush(&mut self.stretched);
        if self.stretched.is_empty() {
            return 0;
        }

        let channels = self.channels;
        let mut tail = std::mem::take(&mut self.stretched);
        self.eq.process(&mut tail, channels);
        self.tone.process(&mut tail, channels);
        self.stereo.process(&mut tail, channels);
        self.limiter.process(&mut tail, channels);

        let frames = tail.len() / channels;
        buf.extend_from_slice(&tail);
        // Hand the allocation back for the next flush.
        tail.clear();
        self.stretched = tail;
        frames
    }

    /// Push the settings into the stages, gated by the master switch.
    ///
    /// The gate is applied here, once, rather than being tested in
    /// [`Self::process`]: with it off every stage is set neutral, so the
    /// chain is a genuine bypass instead of a chain that is being skipped,
    /// and `is_bypass` can stay a question about the stages themselves.
    fn apply(&mut self) {
        let on = self.config.enabled;
        let (freqs, qs) = self.config.effective_freqs_qs();
        self.eq.set(
            on && self.config.eq_enabled,
            self.config.preamp_db,
            &self.config.bands_db,
            &freqs,
            &qs,
        );
        self.tone.set(on && self.config.tone_enabled, self.config.bass_db, self.config.treble_db);
        self.limiter.set(on && self.config.limiter);
        self.stereo.set(
            if on { self.config.balance } else { 0.0 },
            if on { self.config.stereo_expand } else { 0.0 },
        );
        self.tempo.set_ratio(if on { self.config.tempo } else { 1.0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(frames: usize, channels: usize) -> Vec<f32> {
        (0..frames * channels).map(|i| ((i % 97) as f32 / 48.0) - 1.0).collect()
    }

    /// ReplayGain sits outside the chain, so the chain's own gate cannot
    /// switch it out; before this was asked of the config, turning the master
    /// off left every tagged track still being scaled.
    #[test]
    fn the_master_switch_takes_replaygain_out_and_puts_it_back() {
        let tags = replaygain::ReplayGainTags {
            track_gain_db: Some(-6.0),
            album_gain_db: Some(-3.0),
            ..Default::default()
        };
        for (mode, gain) in
            [(replaygain::ReplayGainMode::Track, -6.0), (replaygain::ReplayGainMode::Album, -3.0)]
        {
            let on = DspConfig { replay_gain_mode: mode, ..Default::default() };
            assert_eq!(on.replay_gain_db(&tags), Some(gain));

            let off = DspConfig { enabled: false, ..on };
            assert_eq!(off.replay_gain_db(&tags), None, "{mode:?} survived the master switch");
            assert!(off.is_neutral(), "and the settings agree that nothing is engaged");
            assert_eq!(off.replay_gain_mode, mode, "the choice is kept for switching back on");
        }
    }

    #[test]
    fn the_shipped_settings_are_a_bypass() {
        let config = DspConfig::default();
        assert!(config.is_neutral());

        let mut chain = DspChain::new();
        chain.prepare(48_000, 2);
        chain.set_config(config);
        assert!(chain.is_bypass());

        let source = ramp(1024, 2);
        let mut buf = source.clone();
        chain.process(&mut buf);
        assert_eq!(buf, source, "a bypass must not perturb a single sample");
    }

    #[test]
    fn the_master_switch_neutralises_every_stage() {
        let config = DspConfig {
            enabled: false,
            eq_enabled: true,
            preamp_db: -6.0,
            bands_db: [9.0; BANDS],
            eq_mode: eq::EqMode::Parametric,
            bands_freq_hz: [220.0; BANDS],
            bands_q: [4.0; BANDS],
            tone_enabled: true,
            bass_db: 9.0,
            treble_db: -9.0,
            limiter: true,
            balance: -0.5,
            stereo_expand: 0.8,
            tempo: 1.5,
            crossfade_ms: 4000,
            replay_gain_mode: replaygain::ReplayGainMode::Album,
            replay_gain_preamp_db: 2.5,
            replay_gain_prevent_clipping: true,
        };
        assert!(config.is_neutral());

        let mut chain = DspChain::new();
        chain.prepare(48_000, 2);
        chain.set_config(config);
        assert!(chain.is_bypass());

        let source = ramp(512, 2);
        let mut buf = source.clone();
        chain.process(&mut buf);
        assert_eq!(buf, source);
    }

    #[test]
    fn any_stage_switched_on_ends_the_bypass() {
        let cases = [
            DspConfig { eq_enabled: true, bands_db: [3.0; BANDS], ..Default::default() },
            DspConfig { eq_enabled: true, preamp_db: -3.0, ..Default::default() },
            DspConfig { tone_enabled: true, bass_db: 4.0, ..Default::default() },
            DspConfig { limiter: true, ..Default::default() },
            DspConfig { balance: 0.2, ..Default::default() },
            DspConfig { stereo_expand: 0.3, ..Default::default() },
            DspConfig { tempo: 1.25, ..Default::default() },
        ];

        // ReplayGain is not in these: it is applied by the engine ahead of
        // the chain (see `replaygain`), so the chain's own bypass stays true
        // under an engaged mode and it is the engine joining the two bypasses
        // that ends the bit-perfect claim. `is_neutral` still reports the
        // settings as engaged, which is the settings-side half of that.
        for mode in [replaygain::ReplayGainMode::Track, replaygain::ReplayGainMode::Album] {
            let config = DspConfig { replay_gain_mode: mode, ..Default::default() };
            assert!(!config.is_neutral(), "{config:?} should not be neutral");
            let mut chain = DspChain::new();
            chain.prepare(48_000, 2);
            chain.set_config(config);
            assert!(chain.is_bypass(), "the chain itself is untouched by ReplayGain");
        }

        for config in cases {
            assert!(!config.is_neutral(), "{config:?} should not be neutral");
            let mut chain = DspChain::new();
            chain.prepare(48_000, 2);
            chain.set_config(config);
            assert!(!chain.is_bypass(), "{config:?} should not be a bypass");
        }
    }

    #[test]
    fn a_crossfade_alone_leaves_the_signal_path_alone() {
        // Crossfade is a transition between two tracks, not a stage: within
        // one track there is nothing for it to do, and it must not cost the
        // bit-perfect claim while nothing is being faded.
        let config = DspConfig { crossfade_ms: 6000, ..Default::default() };
        assert!(config.is_neutral());
        let mut chain = DspChain::new();
        chain.prepare(48_000, 2);
        chain.set_config(config);
        assert!(chain.is_bypass());
    }

    #[test]
    fn a_filter_ramping_back_to_flat_is_not_yet_a_bypass() {
        let mut chain = DspChain::new();
        chain.prepare(48_000, 2);
        chain.set_config(DspConfig {
            eq_enabled: true,
            bands_db: [6.0; BANDS],
            ..Default::default()
        });
        chain.process(&mut ramp(4096, 2));

        // Back to flat: the coefficients have to walk there, and until they
        // arrive the chain is still filtering.
        chain.set_config(DspConfig::default());
        assert!(!chain.is_bypass(), "claimed a bypass while still ramping");

        // A quarter of a second later it has arrived.
        chain.process(&mut ramp(12_000, 2));
        assert!(chain.is_bypass());
    }

    #[test]
    fn out_of_range_settings_are_clamped_rather_than_refused() {
        let config = DspConfig {
            preamp_db: 40.0,
            bands_db: [-99.0; BANDS],
            bass_db: f32::NAN,
            treble_db: f32::INFINITY,
            balance: -7.0,
            stereo_expand: 3.0,
            tempo: 100.0,
            crossfade_ms: 999_999,
            replay_gain_preamp_db: -99.0,
            bands_freq_hz: [
                0.0,
                999_999.0,
                f32::NAN,
                f32::INFINITY,
                100.0,
                100.0,
                100.0,
                100.0,
                100.0,
                100.0,
            ],
            bands_q: [0.0, 999.0, f32::NAN, f32::INFINITY, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            ..Default::default()
        }
        .sanitized();

        assert_eq!(config.preamp_db, eq::MAX_GAIN_DB);
        assert!(config.bands_db.iter().all(|g| *g == -eq::MAX_GAIN_DB));
        assert_eq!(config.bass_db, 0.0, "a NaN must become a number, not reach a coefficient");
        assert_eq!(config.treble_db, 0.0);
        assert_eq!(config.balance, -1.0);
        assert_eq!(config.stereo_expand, 1.0);
        assert_eq!(config.tempo, tempo::MAX_RATIO);
        assert_eq!(config.crossfade_ms, crossfade::MAX_MS);
        assert_eq!(config.replay_gain_preamp_db, -replaygain::MAX_PREAMP_DB);
        // Parametric placement: out-of-range finite values clamp; non-finite
        // ones fall back to that band's graphic centre/Q, not to a bound.
        assert_eq!(config.bands_freq_hz[0], eq::MIN_FREQ_HZ);
        assert_eq!(config.bands_freq_hz[1], eq::MAX_FREQ_HZ);
        assert_eq!(config.bands_freq_hz[2], eq::BAND_FREQS[2]);
        assert_eq!(config.bands_freq_hz[3], eq::BAND_FREQS[3]);
        assert_eq!(config.bands_q[0], eq::MIN_Q);
        assert_eq!(config.bands_q[1], eq::MAX_Q);
        assert_eq!(config.bands_q[2], eq::BAND_Q);
        assert_eq!(config.bands_q[3], eq::BAND_Q);
    }

    #[test]
    fn a_crossfade_of_zero_stays_off_rather_than_clamping_up_to_the_minimum() {
        let config = DspConfig { crossfade_ms: 0, ..Default::default() }.sanitized();
        assert_eq!(config.crossfade_ms, 0);
        assert_eq!(config.crossfade_frames(48_000), 0);
    }

    #[test]
    fn crossfade_frames_follow_the_device_rate() {
        let config = DspConfig { crossfade_ms: 2000, ..Default::default() };
        assert_eq!(config.crossfade_frames(48_000), 96_000);
        assert_eq!(config.crossfade_frames(44_100), 88_200);
    }

    #[test]
    fn the_time_ratio_follows_the_tempo() {
        let mut chain = DspChain::new();
        chain.prepare(48_000, 2);
        chain.set_config(DspConfig { tempo: 1.5, ..Default::default() });
        assert_eq!(chain.time_ratio(), 1.5);

        // And the master switch takes it back to real time with it.
        chain.set_config(DspConfig { enabled: false, tempo: 1.5, ..Default::default() });
        assert_eq!(chain.time_ratio(), 1.0);
    }

    #[test]
    fn tempo_changes_the_number_of_frames_that_come_out() {
        let mut chain = DspChain::new();
        chain.prepare(48_000, 2);
        chain.set_config(DspConfig { tempo: 2.0, ..Default::default() });

        let mut produced = 0;
        for _ in 0..10 {
            let mut buf = ramp(4800, 2);
            chain.process(&mut buf);
            produced += buf.len() / 2;
        }
        let mut tail = Vec::new();
        produced += chain.flush(&mut tail);

        // 48 000 frames in at double speed: about half of them out.
        let expected = 24_000_f32;
        let error = (produced as f32 - expected).abs() / expected;
        assert!(error < 0.1, "{produced} frames out, wanted about {expected}");
    }
}
