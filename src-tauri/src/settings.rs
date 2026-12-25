//! Persisted user settings.
//!
//! The Rust side owns the settings file; the webview asks for a copy and asks
//! for changes to be written. That keeps configuration under the same rule as
//! playback state — the frontend renders truth, it does not hold it.
//!
//! Two invariants shape this module:
//!
//! - **A bad settings file must never prevent startup.** Every failure path in
//!   [`load_from`] logs and returns [`Settings::default`]. The alternative is an
//!   app that will not launch because of a preferences file, with no way for the
//!   user to fix it short of finding `%APPDATA%` themselves.
//! - **A write is all or nothing.** [`save_to`] writes a temporary file and
//!   renames it over the target, so a crash mid-write leaves either the old file
//!   or the new one. Writing in place leaves truncated JSON, which reads back as
//!   corrupt and silently resets every preference on the next launch.
//!
//! The file lives at `%APPDATA%\dev.auvyrix.player\settings.json`. See
//! `docs/settings.md` for the schema and the migration rule.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde::de::{Deserializer, IgnoredAny};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::audio::dsp::DspConfig;
use crate::stream::{PreferId, SaveFormatId};

/// The DSP section, as stored.
///
/// The type itself lives in `audio::dsp`, where the meaning of each field is:
/// a settings module that redeclared it would be a second place for the
/// ranges to drift from. This alias is only the name the schema uses, in
/// keeping with the other sections.
pub type DspSettings = DspConfig;

/// Schema version written into the file. Bumped only for an *incompatible*
/// change; a new field or a new enum variant is handled by `serde(default)` and
/// the lenient field decoder, and does not need a bump.
pub const CURRENT_VERSION: u32 = 1;

const FILE_NAME: &str = "settings.json";
const TEMP_NAME: &str = "settings.json.tmp";

/// Interface skin: form and motion. Never colour — see `docs/ui-skins.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkinId {
    /// Soft radii, flat surfaces, modest motion. The default.
    #[default]
    Aurora,
    /// Art-forward and tactile: large artwork, chunky transport, spring feedback.
    Deck,
    /// Dense and quiet: square corners, hairline elevation, near-instant motion.
    Mono,
}

/// Colour theme. `System` is a preference, not a value: the frontend resolves it
/// to dark or light before it reaches the DOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeId {
    #[default]
    Dark,
    Light,
    System,
}

/// Scale of rows, controls and gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DensityId {
    #[default]
    Comfortable,
    Compact,
}

/// How the Settings page lays out its categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutId {
    #[default]
    Grid,
    List,
}

/// Motion preference. `Reduced` forces the reduced-motion token collapse on
/// regardless of the OS setting; it can never turn the OS setting *off*.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MotionId {
    #[default]
    Full,
    Reduced,
}

/// How much the interface leans on gradients. Geometry, not colour: every level
/// composes from `--accent`, so a custom accent and a gradient level are
/// independent choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GradientId {
    /// The gradient the app ships with. The default.
    #[default]
    Soft,
    /// Flat fills; `--accent-gradient` collapses to the accent itself.
    Off,
    /// A steeper ramp, carried through to surfaces.
    Vivid,
}

/// Window transparency. A *request*: Mica needs Windows 11 and Acrylic needs
/// 1809, so what the compositor actually granted is reported back separately
/// — see [`crate::os::effects`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransparencyId {
    #[default]
    Off,
    /// Mica where available, Acrylic otherwise.
    Subtle,
    /// Acrylic, falling back to a plain blur.
    Strong,
}

/// How album art backs the full-screen player.
///
/// `Plain` is spelled `default` in the file and labelled "Default" in the UI:
/// it names the plain presentation, the cover sitting on the app surface. It is
/// deliberately *not* the serde default — the player ships with the blurred
/// bleed, and a settings file that predates this field must not lose it.
///
/// The variant is `Plain` rather than `Default` because a variant named
/// `Default` beside `#[derive(Default)]` reads as a mistake every time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtBackdropId {
    /// The cover, blurred and scaled, bleeding into the player background.
    #[default]
    Blend,
    /// No backdrop: the cover on the app surface.
    #[serde(rename = "default")]
    Plain,
}

/// What the player's artwork is drawn as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerArtId {
    /// The flat cover.
    #[default]
    Cover,
    /// A CD case standing ajar, with the cover on its lid and a disc behind it
    /// that turns while the track plays.
    Cd,
}

/// How the seek bar is drawn.
///
/// `Plain` is spelled `default` in the file and labelled "Default" on the
/// screen, the same arrangement [`ArtBackdropId`] uses and for the same
/// reason; here it *is* the serde default as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SeekStyleId {
    /// A rail with a round handle, shown on hover.
    #[default]
    #[serde(rename = "default")]
    Plain,
    /// The same rail with a thin vertical marker for a handle.
    Line,
    /// An ECG trace across the played part of the rail, scrolling while the
    /// track plays.
    Pulse,
    /// A travelling wave across the played part, flat while paused, with a
    /// marker standing in a gap between it and the rail.
    Wave,
    /// A thick bar with no handle, which grows under the pointer.
    Capsule,
    /// A row of ticks, lit as far as the position.
    Segments,
}

/// Where the player's queue pane sits when it is open.
///
/// Two placements for one pane, because the pane is a column of text and the
/// two shapes of window want it differently: `Under` gives it the full width
/// of the deck and all five of its columns, `Side` stands it on end against
/// the nav rail, where it reads as a dock rather than as a band through the
/// middle of the player. Which columns survive a narrow pane is the pane's own
/// business — it measures itself, not the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QueuePlacementId {
    /// A wide band between the artwork and the title, the full width of the
    /// deck.
    #[default]
    Under,
    /// A portrait column down the left edge of the player, flush against the
    /// nav rail, with the deck and its controls giving way beside it.
    Side,
}

/// The appearance axes, as stored. Each field decodes leniently: a value this
/// build does not recognise becomes the default rather than failing the parse
/// and discarding the fields the user *did* set.
///
/// `accent` is the one continuous value here, and the only one that overrides a
/// *theme* token. A skin may never change colour (`docs/ui-skins.md`); the user
/// may, and this is where that choice lives.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UiSettings {
    #[serde(default, deserialize_with = "lenient")]
    pub skin: SkinId,
    #[serde(default, deserialize_with = "lenient")]
    pub theme: ThemeId,
    #[serde(default, deserialize_with = "lenient")]
    pub density: DensityId,
    #[serde(default, deserialize_with = "lenient")]
    pub settings_view: LayoutId,
    #[serde(default, deserialize_with = "lenient")]
    pub motion: MotionId,
    #[serde(default, deserialize_with = "lenient")]
    pub gradient: GradientId,
    #[serde(default, deserialize_with = "lenient")]
    pub transparency: TransparencyId,
    #[serde(default, deserialize_with = "lenient")]
    pub art_backdrop: ArtBackdropId,
    /// What stands in front of that backdrop. A field of its own because the
    /// two are independent: a case reads as well over a blurred cover as over
    /// a plain surface.
    #[serde(default, deserialize_with = "lenient")]
    pub player_art: PlayerArtId,
    /// Whether the playing cover bleeds edge-to-edge into the background of the
    /// player *and* of the now-playing bar, instead of only backing the player
    /// with a blurred wash of itself.
    ///
    /// Off by default: it tints two surfaces at once from whatever is playing,
    /// which is a strong look to hand someone without asking. Only has an
    /// effect under [`ArtBackdropId::Blend`] — `Plain` means "no cover in the
    /// background", and this says how the cover gets there, not whether it
    /// does.
    #[serde(default)]
    pub art_cover_bg: bool,
    /// Whether the player hides its artwork carousel, leaving the cover in the
    /// background to be the artwork on the screen.
    ///
    /// Named for hiding rather than showing so that absent means the shipped
    /// behaviour, the way every other field here does: `Default` gives `false`
    /// and `false` is the carousel. Only has an effect with
    /// [`art_cover_bg`](Self::art_cover_bg) on — with no cover in the
    /// background, hiding the carousel would leave the screen with no artwork
    /// at all.
    #[serde(default)]
    pub art_hide_carousel: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub seek_style: SeekStyleId,
    /// Whether the now-playing bar's cover is drawn as a disc that turns while
    /// the track plays. Off by default; the square cover is what ships.
    #[serde(default)]
    pub footer_art_disc: bool,
    /// Whether the full-screen player offers its queue pane — the collapsible
    /// list of what is queued, as text in columns.
    ///
    /// Off by default: the player is a player, and it ships showing one track
    /// at a time. With this off the pane's key is not in the header either,
    /// which is the point of the setting — it decides whether the deck has a
    /// list in it at all, not whether the list happens to be open. Whether an
    /// offered pane is expanded is the player's own business for the length of
    /// a session, and is not stored.
    #[serde(default)]
    pub player_queue_pane: bool,
    /// Where that pane sits: a band under the artwork, or a portrait column
    /// against the nav rail.
    ///
    /// Only means anything with [`player_queue_pane`](Self::player_queue_pane)
    /// on — that field is whether the deck has a list in it, this one is where
    /// the list goes — and `Under`, the band, is what the pane shipped as.
    #[serde(default, deserialize_with = "lenient")]
    pub queue_pane_placement: QueuePlacementId,
    /// Whether each icon in the nav rail and on the Settings screens takes a
    /// colour of its own rather than following the text around it.
    ///
    /// Off by default: the shipped rail is monochrome, and handing someone a
    /// dozen hues they did not ask for is the same class of decision as the
    /// edge-to-edge cover. The colours themselves are the webview's business —
    /// this is only whether they are drawn.
    #[serde(default)]
    pub icon_colors: bool,
    /// Whether the brand mark holds still instead of breathing through its
    /// colours.
    ///
    /// Named for the off state rather than the on state, the same way
    /// [`art_hide_carousel`](Self::art_hide_carousel) is: the derived
    /// `Default` gives `false`, and `false` has to mean the shipped
    /// behaviour — which here is the lit mark. Whether it is also *allowed* to
    /// move is the webview's business, not this field's: reduced motion, from
    /// the OS or from [`motion`](Self::motion), stops it regardless of what is
    /// stored here.
    #[serde(default)]
    pub pulse_breath_off: bool,
    /// Whether the full-screen player leaves out the left and right level
    /// meter that stands under its Equaliser and Sound keys. Named for the off
    /// state, as [`pulse_breath_off`](Self::pulse_breath_off) is, because the
    /// meter is what ships.
    ///
    /// Only whether it is drawn: the engine measures either way, by reading
    /// samples it already has, so this has no bearing on the audio.
    #[serde(default)]
    pub side_meter_off: bool,
    /// Accent override as `#rrggbb`, lowercase, or `None` for the theme's own
    /// accent. Validated by [`UiSettings::sanitized`].
    #[serde(default)]
    pub accent: Option<String>,
    /// Colour of the equaliser indicator lamp, as `#rrggbb`, or `None` for the
    /// shipped colour.
    ///
    /// The lamps are appearance, not processing: they report what the DSP
    /// chain has switched on, and which hue they report it in changes nothing
    /// about the audio. That is why they live here beside the accent rather
    /// than in [`DspSettings`] — a write of a lamp colour must not go down the
    /// path that rebuilds filter coefficients, and `dsp` is the shape the
    /// engine is handed.
    #[serde(default)]
    pub led_eq: Option<String>,
    /// Colour of the tone indicator lamp. See [`led_eq`](Self::led_eq).
    #[serde(default)]
    pub led_tone: Option<String>,
    /// Colour of the limiter indicator lamp. See [`led_eq`](Self::led_eq).
    #[serde(default)]
    pub led_limiter: Option<String>,
    /// Colour of the crossfade indicator lamp. See [`led_eq`](Self::led_eq).
    #[serde(default)]
    pub led_crossfade: Option<String>,
    /// Colour of the lamp under the player's Sound key, which reports the
    /// whole of that modal rather than one stage. See
    /// [`led_eq`](Self::led_eq).
    #[serde(default)]
    pub led_sound: Option<String>,
}

/// Bring a stored colour into the one shape the webview may write as an inline
/// custom property: `#` followed by exactly six ASCII hex digits.
///
/// Anything else becomes `None`. This is the same field-level recovery the
/// enums get from `lenient`, and it matters more here: the enums reach the DOM
/// as a `data-` attribute that simply matches no rule, while a colour reaches
/// it as a *value*, where a hand-edited string would land in a `color-mix()`
/// and silently void every rule that uses it.
fn sanitized_hex(raw: Option<String>) -> Option<String> {
    raw.and_then(|raw| {
        let trimmed = raw.trim();
        let valid = trimmed.len() == 7
            && trimmed.starts_with('#')
            && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit());
        valid.then(|| trimmed.to_ascii_lowercase())
    })
}

impl UiSettings {
    /// Bring every colour here into the shape described by [`sanitized_hex`].
    pub fn sanitized(mut self) -> Self {
        self.accent = sanitized_hex(self.accent);
        self.led_eq = sanitized_hex(self.led_eq);
        self.led_tone = sanitized_hex(self.led_tone);
        self.led_limiter = sanitized_hex(self.led_limiter);
        self.led_crossfade = sanitized_hex(self.led_crossfade);
        self.led_sound = sanitized_hex(self.led_sound);
        self
    }
}

/// Audio output settings: which endpoint, exclusive or shared, and the
/// exclusive device period.
///
/// `device_id` is a WASAPI endpoint ID, or `None` for the system default.
/// It is not validated on load: devices come and go, and a stale id falls
/// back to the default at open time rather than bricking startup (the same
/// rule as `last_folder`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSettings {
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub exclusive: bool,
    /// Exclusive-mode device period in milliseconds, clamped to the range
    /// the settings UI offers (`sanitize`).
    #[serde(default = "default_buffer_ms")]
    pub buffer_ms: u32,
    /// Bit-perfect mode: exclusive output, nothing in the DSP chain, and the
    /// level set on the device. Overrides `exclusive` and the `dsp` section
    /// without changing either, so both come back when it is switched off.
    #[serde(default)]
    pub bit_perfect: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            device_id: None,
            exclusive: false,
            buffer_ms: default_buffer_ms(),
            bit_perfect: false,
        }
    }
}

fn default_buffer_ms() -> u32 {
    20
}

impl AudioSettings {
    /// Bring values from a file (or the webview) into the offered range.
    /// An out-of-range period clamps rather than failing the whole file —
    /// same field-level recovery as the appearance enums.
    pub fn sanitized(mut self) -> Self {
        self.buffer_ms = self.buffer_ms.clamp(5, 1000);
        self
    }
}

/// Which mini-player size the mini window opens at.
///
/// The variants are spelled out rather than derived from the pixel sizes,
/// because the sizes are a presentation detail that may be tuned and the stored
/// value must not change when they are. The sizes themselves live in
/// `os::window::MiniMode::size`, which is the one place they exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MiniModeId {
    /// 320x320 — cover, title, transport and a seek bar. The default: the
    /// smallest size that still carries everything the now-playing bar does.
    #[default]
    SquareMd,
    /// 220x220 — the cover, with the title and transport over its lower third.
    SquareSm,
    /// 420x96 — a horizontal strip: cover, title, transport, seek.
    Footer,
    /// 280x72 — the cover and the three transport keys, nothing else.
    FooterSm,
}

/// What the window's close button does.
///
/// `Tray` is the default and the shipped behaviour: closing hides the window
/// and the music keeps playing, which is what a close button on a music player
/// is usually expected to do. `Quit` restores the plain meaning for anyone who
/// would rather not have a process they cannot see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseActionId {
    /// Hide every window; the tray icon is the way back.
    #[default]
    Tray,
    /// Exit the application.
    Quit,
}

/// Window and mini-player settings.
///
/// Its own section rather than more `ui` fields, for two reasons: `close_action`
/// is behaviour rather than appearance, and `set_ui_settings` carries an OS side
/// effect — it re-applies Mica or Acrylic to the calling window — that a write
/// of these values has no business triggering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WindowSettings {
    #[serde(default, deserialize_with = "lenient")]
    pub close_action: CloseActionId,
    #[serde(default, deserialize_with = "lenient")]
    pub mini_mode: MiniModeId,
    /// Top-left of the mini window in physical screen coordinates, or `None`
    /// until it has been placed once.
    ///
    /// Written by Rust when the mini window is hidden, never by the webview:
    /// the webview has no business knowing where the window is, and a position
    /// round-tripped through it would be a frame behind.
    #[serde(default)]
    pub mini_x: Option<i32>,
    #[serde(default)]
    pub mini_y: Option<i32>,
}

impl WindowSettings {
    /// Drop a stored position that is no longer on any attached monitor.
    ///
    /// `monitors` are the work areas currently available, as
    /// `(x, y, width, height)`. Unplugging the second screen a mini player was
    /// parked on would otherwise restore it to coordinates nothing draws,
    /// leaving a window that is running, on top, and invisible. An empty list
    /// means the monitors could not be enumerated, which is not evidence the
    /// position is bad, so the position is kept.
    pub fn sanitized_for(mut self, monitors: &[(i32, i32, u32, u32)]) -> Self {
        let (Some(x), Some(y)) = (self.mini_x, self.mini_y) else { return self };
        if monitors.is_empty() {
            return self;
        }
        // The *title* strip has to be reachable, so the test is whether the
        // top-left corner lands inside a monitor, not whether the window
        // overlaps one at all: a window hanging off the bottom of the screen by
        // all but one pixel is not recoverable by dragging.
        let visible = monitors.iter().any(|&(mx, my, mw, mh)| {
            x >= mx
                && y >= my
                && x < mx.saturating_add(mw as i32)
                && y < my.saturating_add(mh as i32)
        });
        if !visible {
            tracing::info!(x, y, "stored mini-player position is off-screen; forgetting it");
            self.mini_x = None;
            self.mini_y = None;
        }
        self
    }
}

/// Library settings.
///
/// Phase 1 remembers one folder, which is what the Folders view reopens on
/// launch; `folders` are the roots the scanner indexes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LibrarySettings {
    /// Last folder opened, or `None` on a fresh install. Not validated here:
    /// a folder can be renamed or unplugged between runs, so the view treats
    /// a failed open as an empty list rather than an error.
    #[serde(default)]
    pub last_folder: Option<String>,

    /// Roots the library scans, watches, and serves artwork from.
    ///
    /// Also the asset-protocol allowlist: the webview may read files under
    /// these paths and nowhere else, so adding one is a grant of access and
    /// the list is deliberately explicit rather than inferred from playback.
    /// Unvalidated for the same reason as `last_folder` — an unplugged drive
    /// stays in the list and comes back when it is plugged in again.
    #[serde(default)]
    pub folders: Vec<String>,
}

/// Most roots one library may hold. A listener has a handful; a thousand is a
/// loop writing to the settings file.
const MAX_FOLDERS: usize = 64;

impl LibrarySettings {
    /// Drop blanks, trim, and remove duplicates, keeping the first spelling of
    /// each. Case-insensitive, because Windows paths are.
    pub fn sanitized(mut self) -> Self {
        let mut seen: Vec<String> = Vec::new();
        self.folders.retain(|folder| {
            let trimmed = folder.trim();
            if trimmed.is_empty() || seen.len() >= MAX_FOLDERS {
                return false;
            }
            let key = trimmed.to_lowercase();
            if seen.contains(&key) {
                return false;
            }
            seen.push(key);
            true
        });
        for folder in &mut self.folders {
            *folder = folder.trim().to_string();
        }
        self
    }
}

/// How large the player's lyrics viewer sets its text. Presentation only;
/// the medium size is what the viewer ships with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LyricsFontSizeId {
    Small,
    #[default]
    Medium,
    Large,
}

/// Lyrics settings: whether the viewer opens with the player, what the scan
/// consults, and how the viewer follows playback.
///
/// Its own section rather than more `ui` fields, for the same reason
/// [`WindowSettings`] is: most of this is behaviour (which sources a scan may
/// read), not appearance, and writing it must not re-apply the window effect
/// the way `set_ui_settings` does. The viewer reads this copy plus the scan
/// options derived from it in `library::lyrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsSettings {
    /// Whether the lyrics viewer starts open when the full-screen player
    /// does. Off by default: the artwork carousel is what the player ships
    /// with, and the lyrics button is one press away.
    #[serde(default)]
    pub show_by_default: bool,
    /// Highlight the synced line at the playback position and keep it in
    /// view. On by default — following the words is the point of a synced
    /// viewer — and meaningless for plain text, which has no position.
    #[serde(default = "default_true")]
    pub highlight: bool,
    /// Scan the audio file's own tags for lyrics (USLT, `©lyr`, `LYRICS`).
    #[serde(default = "default_true")]
    pub scan_embedded: bool,
    /// Scan a `<stem>.lrc` sidecar beside the audio file.
    #[serde(default = "default_true")]
    pub scan_sidecar: bool,
    /// Embedded lyrics win over a sidecar when both exist. On by default,
    /// matching what the file itself declares; off lets a curated `.lrc`
    /// beside the file override the tag.
    #[serde(default = "default_true")]
    pub prefer_embedded: bool,
    /// When a track has no local lyrics, search LRCLIB online for them.
    /// Sends the track's title, artist, album and duration to lrclib.net —
    /// that is the disclosure the settings screen makes next to this switch.
    /// On by default because finding the words is the point of the viewer;
    /// off makes the viewer local-only.
    #[serde(default = "default_true")]
    pub auto_search: bool,
    /// Write lyrics fetched online into the audio file's tags (falling back
    /// to a `.lrc` sidecar beside it when the container takes no lyrics
    /// tag). While that file is the one playing, the write is deferred
    /// until it unloads — rewriting a tag header under a streaming decoder
    /// would shift the audio bytes it is reading — so the fetched lyrics
    /// show immediately and land in the file at the next track change or
    /// stop. See `library::lyrics::PendingEmbeds`.
    #[serde(default = "default_true")]
    pub embed_fetched: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub font_size: LyricsFontSizeId,
}

impl Default for LyricsSettings {
    fn default() -> Self {
        Self {
            show_by_default: false,
            highlight: true,
            scan_embedded: true,
            scan_sidecar: true,
            prefer_embedded: true,
            auto_search: true,
            embed_fetched: true,
            font_size: LyricsFontSizeId::default(),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Smallest and largest size offered for the stream cache, in megabytes. The
/// floor still holds a long track at CD quality, which has to fit while it is
/// being played.
const STREAM_CACHE_MB: (u32, u32) = (256, 65_536);

fn default_cache_limit_mb() -> u32 {
    2048
}

/// Streaming: which pages the sidebar shows, and how a stream is played.
///
/// Discover (phase 7a) exists and is shown by default. Radio, Podcasts and
/// Servers are placeholder screens, hidden by default because the sidebar
/// offers only what the app can do; showing one puts its placeholder in the
/// rail and nothing more.
///
/// Its own section for the same reason `window` and `lyrics` are: behaviour
/// of the shell, not appearance, written through its own setter with no
/// window effect to re-apply. Adding it did not bump `version`, and neither
/// did adding to it: a file without a field loads with that field's default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamingSettings {
    /// Show Discover in the sidebar.
    #[serde(default = "default_true")]
    pub show_discover: bool,
    /// Show Radio in the sidebar.
    #[serde(default)]
    pub show_radio: bool,
    /// Show Podcasts in the sidebar.
    #[serde(default)]
    pub show_podcasts: bool,
    /// Show Servers (Subsonic/DLNA) in the sidebar.
    #[serde(default)]
    pub show_servers: bool,
    /// Which file is played when a source has several of one track.
    #[serde(default)]
    pub prefer: PreferId,
    /// Most the stream cache may hold on disk, in megabytes.
    #[serde(default = "default_cache_limit_mb")]
    pub cache_limit_mb: u32,
    /// Where saved tracks go. Empty means `Auvyrix` in the user's Music folder,
    /// so that the file does not name a folder nobody chose.
    #[serde(default)]
    pub download_folder: String,
    /// What a saved track is converted to, if it is.
    #[serde(default)]
    pub save_format: SaveFormatId,
}

impl Default for StreamingSettings {
    fn default() -> Self {
        Self {
            show_discover: true,
            show_radio: false,
            show_podcasts: false,
            show_servers: false,
            prefer: PreferId::Original,
            cache_limit_mb: default_cache_limit_mb(),
            download_folder: String::new(),
            save_format: SaveFormatId::Original,
        }
    }
}

impl StreamingSettings {
    /// Clamp what a hand-edited file or the webview may have got wrong.
    pub fn sanitized(mut self) -> Self {
        self.cache_limit_mb = self.cache_limit_mb.clamp(STREAM_CACHE_MB.0, STREAM_CACHE_MB.1);
        // Relative to what, it could not say.
        if !Path::new(&self.download_folder).is_absolute() {
            self.download_folder.clear();
        }
        self
    }

    pub fn cache_limit_bytes(&self) -> u64 {
        u64::from(self.cache_limit_mb) * 1024 * 1024
    }
}

/// What the visualiser does when a preset has had its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VisualizerCycleId {
    /// Stay on the chosen preset.
    Off,
    /// Walk the list.
    Order,
    /// Any other preset.
    #[default]
    Random,
}

/// How many pixels the visualiser draws, as a share of those it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VisualizerQualityId {
    Low,
    #[default]
    Medium,
    High,
}

/// The MilkDrop visualiser: which backgrounds it takes, and how it draws.
///
/// Its own section for the reason `lyrics` is, and off on both surfaces by
/// default: it is constant full-window motion and constant work for the GPU,
/// neither of which is something to hand someone without asking.
///
/// Whole numbers throughout, percentages included, so the section compares
/// and round-trips exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualizerSettings {
    /// Whether it is the background of the full-screen player.
    #[serde(default)]
    pub player: bool,
    /// Whether it is the background of the mini player.
    #[serde(default)]
    pub mini: bool,
    /// Id of the preset last chosen, or `None` for the first in the pack. The
    /// pack is the webview's, so an id it no longer has is its to replace.
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub cycle: VisualizerCycleId,
    /// Seconds a preset is shown for, when cycling.
    #[serde(default = "default_cycle_seconds")]
    pub cycle_seconds: u32,
    /// Seconds one preset takes to turn into the next.
    #[serde(default = "default_blend_seconds")]
    pub blend_seconds: u32,
    /// Whether a new track also brings a new preset, when cycling.
    #[serde(default = "default_true")]
    pub change_on_track: bool,
    /// How strongly the picture answers the music, in percent.
    #[serde(default = "default_sensitivity_pct")]
    pub sensitivity_pct: u32,
    /// How far the picture is darkened under the controls, in percent.
    #[serde(default = "default_dim_pct")]
    pub dim_pct: u32,
    #[serde(default, deserialize_with = "lenient")]
    pub quality: VisualizerQualityId,
    /// Most frames drawn per second: 30 or 60.
    #[serde(default = "default_visualizer_fps")]
    pub fps: u32,
    /// Whether the player leaves its artwork out while the visualiser is
    /// behind it.
    #[serde(default)]
    pub hide_art: bool,
}

fn default_cycle_seconds() -> u32 {
    30
}

fn default_blend_seconds() -> u32 {
    3
}

fn default_sensitivity_pct() -> u32 {
    100
}

fn default_dim_pct() -> u32 {
    35
}

fn default_visualizer_fps() -> u32 {
    60
}

impl Default for VisualizerSettings {
    fn default() -> Self {
        Self {
            player: false,
            mini: false,
            preset: None,
            cycle: VisualizerCycleId::default(),
            cycle_seconds: default_cycle_seconds(),
            blend_seconds: default_blend_seconds(),
            change_on_track: true,
            sensitivity_pct: default_sensitivity_pct(),
            dim_pct: default_dim_pct(),
            quality: VisualizerQualityId::default(),
            fps: default_visualizer_fps(),
            hide_art: false,
        }
    }
}

impl VisualizerSettings {
    /// Bring every number into the range the settings screen offers, and drop
    /// a preset id that could not be one: they are short slugs.
    pub fn sanitized(mut self) -> Self {
        self.preset = self.preset.filter(|id| {
            (1..=64).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
        self.cycle_seconds = self.cycle_seconds.clamp(10, 300);
        self.blend_seconds = self.blend_seconds.min(10);
        self.sensitivity_pct = self.sensitivity_pct.clamp(25, 300);
        self.dim_pct = self.dim_pct.min(80);
        self.fps = if self.fps <= 30 { 30 } else { 60 };
        self
    }
}

/// What is behind the library pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundModeId {
    /// The plain surface.
    Off,
    /// Two colours, drawn by the webview. The default: it needs no connection.
    #[default]
    Gradient,
    /// A photo from Wikimedia Commons. The only mode that sends anything.
    Wallpaper,
}

/// Which two colours the gradient has. The colours are the webview's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundGradientId {
    /// Whatever the accent is.
    #[default]
    Accent,
    Ocean,
    Sunset,
    Forest,
    Violet,
    /// [`BackgroundSettings::color_a`] and [`BackgroundSettings::color_b`].
    Custom,
}

/// When the wallpaper changes by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperChangeId {
    Launch,
    Hour,
    #[default]
    Day,
    /// Only when asked.
    Manual,
}

/// The background of the library pages.
///
/// Its own section rather than part of `ui`, whose setter applies a window
/// effect: these are dragged on a slider, and a drag must not ask Windows for a
/// backdrop. Whole numbers, for the reason [`VisualizerSettings`] has them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundSettings {
    #[serde(default, deserialize_with = "lenient")]
    pub mode: BackgroundModeId,
    #[serde(default, deserialize_with = "lenient")]
    pub gradient: BackgroundGradientId,
    /// The custom gradient's colours as `#rrggbb`, or `None` for the accent's.
    #[serde(default)]
    pub color_a: Option<String>,
    #[serde(default)]
    pub color_b: Option<String>,
    /// How much of its colours the gradient puts on the surface, in percent.
    #[serde(default = "default_strength_pct")]
    pub strength_pct: u32,
    #[serde(default, deserialize_with = "lenient")]
    pub change: WallpaperChangeId,
    /// How far the wallpaper is faded into the surface, in percent. Never
    /// little: track lists are read on top of it.
    #[serde(default = "default_fade_pct")]
    pub fade_pct: u32,
    /// Blur of the wallpaper, in pixels.
    #[serde(default = "default_blur_px")]
    pub blur_px: u32,
}

fn default_strength_pct() -> u32 {
    30
}

fn default_fade_pct() -> u32 {
    75
}

fn default_blur_px() -> u32 {
    4
}

impl Default for BackgroundSettings {
    fn default() -> Self {
        Self {
            mode: BackgroundModeId::default(),
            gradient: BackgroundGradientId::default(),
            color_a: None,
            color_b: None,
            strength_pct: default_strength_pct(),
            change: WallpaperChangeId::default(),
            fade_pct: default_fade_pct(),
            blur_px: default_blur_px(),
        }
    }
}

impl BackgroundSettings {
    /// Bring the numbers into the ranges the settings screen offers and the
    /// colours into the shape described by [`sanitized_hex`].
    pub fn sanitized(mut self) -> Self {
        self.color_a = sanitized_hex(self.color_a);
        self.color_b = sanitized_hex(self.color_b);
        self.strength_pct = self.strength_pct.clamp(10, 60);
        self.fade_pct = self.fade_pct.clamp(50, 95);
        self.blur_px = self.blur_px.min(40);
        self
    }
}

/// The banner over the Artists and Genres lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeroSettings {
    #[serde(default = "default_true")]
    pub show: bool,
    /// Whether the featured name may be sent to Wikimedia to find a photo. On
    /// from the start, and the page that has the switch says what is sent.
    #[serde(default = "default_true")]
    pub online: bool,
}

impl Default for HeroSettings {
    fn default() -> Self {
        Self { show: true, online: true }
    }
}

impl HeroSettings {
    /// A banner nobody sees needs no photo.
    pub fn may_ask(self) -> bool {
        self.show && self.online
    }
}

/// Language of the interface. The names are the tags the webview hands to
/// `Intl`, which is why Tagalog is `fil`: that is what the locale data calls it.
///
/// Rust needs to know because the tray menu is not the webview's to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LanguageId {
    #[default]
    #[serde(rename = "en-US")]
    EnUs,
    #[serde(rename = "fil")]
    Fil,
}

/// Longest nickname kept, in characters. It is one word in a greeting.
const MAX_NICKNAME: usize = 32;

/// Longest time zone name kept. The longest real one is about half of this.
const MAX_TIME_ZONE: usize = 64;

/// Who is listening and where: the language, the clock's region, the name in
/// the greeting, and whether the first-run screens have been shown.
///
/// The two `_done` fields are false when absent, so a file from before this
/// section existed shows the setup page once, to someone who already has
/// settings. Nothing else in the file is touched by that.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GeneralSettings {
    #[serde(default, deserialize_with = "lenient")]
    pub language: LanguageId,
    /// ISO 3166 country code, or `None` to follow the system.
    #[serde(default, deserialize_with = "lenient")]
    pub region: Option<String>,
    /// IANA time zone name, or `None` to follow the system. Only its shape is
    /// checked here. Whether the zone exists is the webview's to find out: it
    /// has the zone data, and falls back to the system's for one it lacks.
    #[serde(default, deserialize_with = "lenient")]
    pub time_zone: Option<String>,
    /// What the greeting calls the listener, or empty for no name.
    #[serde(default, deserialize_with = "lenient")]
    pub nickname: String,
    /// The setup page was finished or skipped.
    #[serde(default)]
    pub setup_done: bool,
    /// The navigation hints were finished or skipped.
    #[serde(default)]
    pub hints_done: bool,
}

impl GeneralSettings {
    /// Drop a region or zone that could not be one, and cut the nickname to a
    /// single short line.
    pub fn sanitized(mut self) -> Self {
        self.region =
            self.region.filter(|r| r.len() == 2 && r.bytes().all(|b| b.is_ascii_uppercase()));
        self.time_zone = self.time_zone.filter(|zone| {
            (1..=MAX_TIME_ZONE).contains(&zone.len())
                && zone.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b))
        });
        let line: String = self.nickname.chars().filter(|c| !c.is_control()).collect();
        let cut: String = line.trim().chars().take(MAX_NICKNAME).collect();
        self.nickname = cut.trim_end().to_string();
        self
    }
}

/// Playback modes, as the queue holds them (phase 6).
///
/// Persisted here rather than in the queue because they are preferences, not
/// list state: the queue itself is session state, but whether the next list
/// loops and whether it shuffles is a choice the user made once and expects
/// to still hold next launch. The queue is seeded from this section at
/// startup and writes back through its own setter, so the two cannot drift
/// apart in the other direction either. Adding it does not bump `version`;
/// a file written before it existed loads with repeat off and shuffle off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlaybackSettings {
    #[serde(default, deserialize_with = "lenient")]
    pub repeat: crate::queue::RepeatMode,
    /// Whether lists play in a shuffled order.
    #[serde(default)]
    pub shuffle: bool,
}

/// Root of the settings file.
///
/// Not `Copy`: `LibrarySettings` owns a path. Handlers clone a snapshot and
/// release the lock before writing, so the file I/O never happens under it.
///
/// Not `Eq` either, since the DSP section holds gains and a tempo ratio as
/// floats. `PartialEq` is all this is ever used for — comparing a snapshot
/// with what was stored — and a total equality it cannot honestly provide is
/// not worth quantising the settings for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Schema version; see [`CURRENT_VERSION`].
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub general: GeneralSettings,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default)]
    pub library: LibrarySettings,
    #[serde(default)]
    pub audio: AudioSettings,
    #[serde(default)]
    pub window: WindowSettings,
    #[serde(default)]
    pub lyrics: LyricsSettings,
    #[serde(default)]
    pub streaming: StreamingSettings,
    #[serde(default)]
    pub visualizer: VisualizerSettings,
    #[serde(default)]
    pub background: BackgroundSettings,
    #[serde(default)]
    pub heroes: HeroSettings,
    #[serde(default)]
    pub dsp: DspSettings,
    #[serde(default)]
    pub playback: PlaybackSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            general: GeneralSettings::default(),
            ui: UiSettings::default(),
            library: LibrarySettings::default(),
            audio: AudioSettings::default(),
            window: WindowSettings::default(),
            lyrics: LyricsSettings::default(),
            streaming: StreamingSettings::default(),
            visualizer: VisualizerSettings::default(),
            background: BackgroundSettings::default(),
            heroes: HeroSettings::default(),
            dsp: DspSettings::default(),
            playback: PlaybackSettings::default(),
        }
    }
}

fn default_version() -> u32 {
    CURRENT_VERSION
}

/// Decode a field, falling back to its default when the stored value is not one
/// this build knows.
///
/// `#[serde(untagged)]` buffers the field's content before trying each variant,
/// so the unknown case is absorbed by `IgnoredAny` without leaving the parser
/// mid-token. A plain `T::deserialize(..).unwrap_or_default()` would consume an
/// unpredictable amount of input on failure.
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Lenient<T> {
        Known(T),
        Unknown(IgnoredAny),
    }

    Ok(match Lenient::<T>::deserialize(deserializer)? {
        Lenient::Known(value) => value,
        Lenient::Unknown(_) => T::default(),
    })
}

/// Path of the settings file for this app. Creates nothing.
pub fn path(app: &AppHandle) -> Result<PathBuf> {
    let dir = app.path().app_config_dir().context("no app config directory for this platform")?;
    Ok(dir.join(FILE_NAME))
}

/// Read the settings file, or return defaults if it cannot be read or understood.
///
/// Never returns an error: a preferences file must not be able to stop the app
/// from starting. Every fallback is logged so the reason is visible with
/// `AUVYRIX_LOG=debug`.
pub fn load_from(path: &Path) -> Settings {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!("no settings file yet, using defaults");
            return Settings::default();
        }
        Err(e) => {
            tracing::warn!(error = %e, "settings file unreadable, using defaults");
            return Settings::default();
        }
    };

    let mut settings: Settings = match serde_json::from_str(&raw) {
        Ok(settings) => settings,
        Err(e) => {
            tracing::warn!(error = %e, "settings file is not valid JSON, using defaults");
            return Settings::default();
        }
    };

    // A file from a newer build may mean something different by the same field.
    // Guessing at a schema from the future is worse than starting fresh.
    if settings.version > CURRENT_VERSION {
        tracing::warn!(
            found = settings.version,
            supported = CURRENT_VERSION,
            "settings file is from a newer version, using defaults"
        );
        return Settings::default();
    }

    settings.general = settings.general.sanitized();
    settings.audio = settings.audio.sanitized();
    settings.ui = settings.ui.sanitized();
    settings.visualizer = settings.visualizer.sanitized();
    settings.background = settings.background.sanitized();
    settings.streaming = settings.streaming.sanitized();
    // A hand-edited gain of 400 dB, or a NaN, reaches a filter coefficient
    // and the output is silence that no amount of restarting fixes.
    settings.dsp = settings.dsp.sanitized();
    settings
}

/// Write the settings file atomically: temp file, then rename over the target.
pub fn save_to(path: &Path, settings: &Settings) -> Result<()> {
    let dir = path.parent().context("settings path has no parent directory")?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;

    let temp = dir.join(TEMP_NAME);
    let json = serde_json::to_string_pretty(settings).context("serialising settings")?;
    fs::write(&temp, json).with_context(|| format!("writing {}", temp.display()))?;
    fs::rename(&temp, path).with_context(|| format!("replacing {}", path.display()))?;

    Ok(())
}

/// [`load_from`] against this app's settings path.
pub fn load(app: &AppHandle) -> Settings {
    match path(app) {
        Ok(path) => load_from(&path),
        Err(e) => {
            tracing::warn!(error = %e, "cannot resolve the settings path, using defaults");
            Settings::default()
        }
    }
}

/// [`save_to`] against this app's settings path.
pub fn save(app: &AppHandle, settings: &Settings) -> Result<()> {
    save_to(&path(app)?, settings)
}

/// Record the mini-player size the user just chose.
///
/// Here rather than in a command because the tray menu chooses a size too, and
/// a tray click has no webview round trip to carry the new value back through.
/// Both paths write the same field, so the title bar's menu shows the size the
/// tray last opened and the tray opens the size the title bar last chose.
///
/// Follows the same locking discipline as every settings-writing handler: take
/// a clone under the lock, release it, then touch the filesystem.
pub fn store_mini_mode(app: &AppHandle, mode: MiniModeId) {
    let snapshot = {
        let state = app.state::<Mutex<Settings>>();
        let mut settings = state.lock();
        if settings.window.mini_mode == mode {
            return;
        }
        settings.window.mini_mode = mode;
        settings.clone()
    };

    if let Err(e) = save(app, &snapshot) {
        tracing::warn!(error = %e, "could not persist the mini-player size");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join(FILE_NAME);
        fs::write(&path, body).expect("writing the fixture");
        path
    }

    #[test]
    fn defaults_round_trip_through_serde() {
        let original = Settings::default();
        let json = serde_json::to_string(&original).expect("serialising");
        let parsed: Settings = serde_json::from_str(&json).expect("deserialising");
        assert_eq!(parsed, original);
    }

    #[test]
    fn save_then_load_returns_the_same_settings() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        let written = Settings {
            version: CURRENT_VERSION,
            general: GeneralSettings {
                language: LanguageId::Fil,
                region: Some("PH".to_string()),
                time_zone: Some("Asia/Manila".to_string()),
                nickname: "Kim".to_string(),
                setup_done: true,
                hints_done: true,
            },
            ui: UiSettings {
                skin: SkinId::Deck,
                theme: ThemeId::Light,
                density: DensityId::Compact,
                settings_view: LayoutId::List,
                motion: MotionId::Reduced,
                gradient: GradientId::Vivid,
                transparency: TransparencyId::Subtle,
                art_backdrop: ArtBackdropId::Plain,
                player_art: PlayerArtId::Cd,
                art_cover_bg: true,
                art_hide_carousel: true,
                seek_style: SeekStyleId::Pulse,
                footer_art_disc: true,
                player_queue_pane: true,
                queue_pane_placement: QueuePlacementId::Side,
                icon_colors: true,
                pulse_breath_off: true,
                side_meter_off: true,
                accent: Some("#ff8800".to_string()),
                led_eq: Some("#4ade80".to_string()),
                led_tone: Some("#60a5fa".to_string()),
                led_limiter: Some("#fb923c".to_string()),
                led_crossfade: Some("#a78bfa".to_string()),
                led_sound: Some("#2dd4bf".to_string()),
            },
            library: LibrarySettings {
                last_folder: Some("C:/Music".to_string()),
                folders: vec!["C:/Music".to_string()],
            },
            audio: AudioSettings::default(),
            window: WindowSettings {
                close_action: CloseActionId::Quit,
                mini_mode: MiniModeId::FooterSm,
                mini_x: Some(-1920),
                mini_y: Some(64),
            },
            lyrics: LyricsSettings {
                show_by_default: true,
                highlight: false,
                scan_embedded: true,
                scan_sidecar: false,
                prefer_embedded: false,
                auto_search: false,
                embed_fetched: false,
                font_size: LyricsFontSizeId::Large,
            },
            streaming: StreamingSettings {
                show_discover: false,
                show_radio: true,
                show_podcasts: false,
                show_servers: true,
                prefer: PreferId::Smaller,
                cache_limit_mb: 512,
                download_folder: r"D:\Saved".to_string(),
                save_format: SaveFormatId::Alac,
            },
            visualizer: VisualizerSettings {
                player: true,
                mini: true,
                preset: Some("a-preset-2".to_string()),
                cycle: VisualizerCycleId::Order,
                cycle_seconds: 45,
                blend_seconds: 0,
                change_on_track: false,
                sensitivity_pct: 150,
                dim_pct: 0,
                quality: VisualizerQualityId::High,
                fps: 30,
                hide_art: true,
            },
            background: BackgroundSettings {
                mode: BackgroundModeId::Wallpaper,
                gradient: BackgroundGradientId::Custom,
                color_a: Some("#112233".to_string()),
                color_b: Some("#445566".to_string()),
                strength_pct: 45,
                change: WallpaperChangeId::Hour,
                fade_pct: 80,
                blur_px: 0,
            },
            heroes: HeroSettings { show: true, online: false },
            // Every kind of field the section has: a switch, a gain, the
            // band array, a bipolar knob, a ratio and a duration.
            dsp: DspSettings {
                enabled: true,
                eq_enabled: true,
                preamp_db: -2.5,
                bands_db: [4.0, 3.5, 3.0, 0.0, -1.5, 0.0, 2.0, 4.5, 6.0, 7.0],
                eq_mode: crate::audio::dsp::eq::EqMode::Parametric,
                bands_freq_hz: [
                    31.0, 62.0, 125.0, 250.0, 500.0, 900.0, 2000.0, 4000.0, 8000.0, 16000.0,
                ],
                bands_q: [1.41, 1.41, 1.41, 1.41, 1.41, 2.5, 1.41, 1.41, 1.41, 1.41],
                tone_enabled: true,
                bass_db: 3.0,
                treble_db: -1.5,
                limiter: true,
                balance: -0.25,
                stereo_expand: 0.4,
                tempo: 1.25,
                crossfade_ms: 3000,
                replay_gain_mode: crate::audio::dsp::replaygain::ReplayGainMode::Track,
                replay_gain_preamp_db: 1.5,
                replay_gain_prevent_clipping: false,
            },
            playback: PlaybackSettings { repeat: crate::queue::RepeatMode::All, shuffle: true },
        };

        save_to(&path, &written).expect("saving");
        assert_eq!(load_from(&path), written);
    }

    #[test]
    fn save_leaves_no_temp_file_behind() {
        let dir = tempfile::tempdir().expect("temp dir");
        save_to(&dir.path().join(FILE_NAME), &Settings::default()).expect("saving");
        assert!(!dir.path().join(TEMP_NAME).exists(), "temp file was not renamed away");
    }

    #[test]
    fn save_creates_a_missing_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("does").join("not").join("exist");
        save_to(&nested.join(FILE_NAME), &Settings::default()).expect("saving");
        assert!(nested.join(FILE_NAME).exists());
    }

    #[test]
    fn a_missing_file_yields_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(load_from(&dir.path().join("absent.json")), Settings::default());
    }

    #[test]
    fn corrupt_json_yields_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "{");
        assert_eq!(load_from(&path), Settings::default());
    }

    #[test]
    fn missing_fields_fall_back_field_by_field() {
        // A file from an older build that predates `motion` must keep the skin
        // and theme the user chose, not reset everything.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), r#"{"version":1,"ui":{"skin":"deck","theme":"light"}}"#);

        let loaded = load_from(&path);
        assert_eq!(loaded.ui.skin, SkinId::Deck);
        assert_eq!(loaded.ui.theme, ThemeId::Light);
        assert_eq!(loaded.ui.density, DensityId::default());
        assert_eq!(loaded.ui.settings_view, LayoutId::Grid);
        assert_eq!(loaded.ui.motion, MotionId::default());
    }

    #[test]
    fn an_unknown_variant_falls_back_without_losing_its_neighbours() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = r#"{"version":1,"ui":{"skin":"nope","theme":"light","density":"compact"}}"#;
        let path = write(dir.path(), body);

        let loaded = load_from(&path);
        assert_eq!(loaded.ui.skin, SkinId::default(), "unknown skin should fall back");
        assert_eq!(loaded.ui.theme, ThemeId::Light, "a sibling field should survive");
        assert_eq!(loaded.ui.density, DensityId::Compact);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        // Forward compatibility: a newer build's extra field must not break an
        // older build's parse.
        let dir = tempfile::tempdir().expect("temp dir");
        let body = r#"{"version":1,"ui":{"skin":"mono"},"audio":{"device":"x"}}"#;
        let path = write(dir.path(), body);
        assert_eq!(load_from(&path).ui.skin, SkinId::Mono);
    }

    #[test]
    fn the_player_art_names_are_the_ones_the_frontend_sends() {
        // `PlayerArtId` in src/lib/ipc.ts spells these out by hand.
        for (art, name) in [(PlayerArtId::Cover, "cover"), (PlayerArtId::Cd, "cd")] {
            let json = serde_json::to_string(&art).expect("serialising");
            assert_eq!(json, format!("\"{name}\""));
            assert_eq!(serde_json::from_str::<PlayerArtId>(&json).expect("parsing"), art);
        }
    }

    #[test]
    fn an_unknown_player_art_falls_back_without_losing_its_neighbours() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = r#"{"version":1,"ui":{"skin":"mono","player_art":"cassette"}}"#;
        let loaded = load_from(&write(dir.path(), body));
        assert_eq!(loaded.ui.player_art, PlayerArtId::Cover);
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling field should survive");
    }

    #[test]
    fn every_seek_style_has_the_name_the_frontend_sends() {
        // `SeekStyleId` in src/lib/ipc.ts spells these out by hand.
        for (style, name) in [
            (SeekStyleId::Plain, "default"),
            (SeekStyleId::Line, "line"),
            (SeekStyleId::Pulse, "pulse"),
            (SeekStyleId::Wave, "wave"),
            (SeekStyleId::Capsule, "capsule"),
            (SeekStyleId::Segments, "segments"),
        ] {
            let json = serde_json::to_string(&style).expect("serialising");
            assert_eq!(json, format!("\"{name}\""));
            assert_eq!(serde_json::from_str::<SeekStyleId>(&json).expect("parsing"), style);
        }
    }

    #[test]
    fn the_new_appearance_axes_default_when_absent() {
        // A settings file written before gradients, transparency and the art
        // backdrop existed must keep the skin and theme it does have.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), r#"{"version":1,"ui":{"skin":"deck","theme":"light"}}"#);

        let loaded = load_from(&path);
        assert_eq!(loaded.ui.skin, SkinId::Deck);
        assert_eq!(loaded.ui.theme, ThemeId::Light);
        assert_eq!(loaded.ui.gradient, GradientId::Soft, "soft is the shipped gradient");
        assert_eq!(loaded.ui.transparency, TransparencyId::Off, "transparency is opt-in");
        assert_eq!(
            loaded.ui.art_backdrop,
            ArtBackdropId::Blend,
            "the player ships with the blurred bleed"
        );
        assert_eq!(loaded.ui.player_art, PlayerArtId::Cover, "flat covers are what ships");
        assert!(!loaded.ui.art_cover_bg, "the edge-to-edge cover is opt-in");
        assert!(!loaded.ui.art_hide_carousel, "the carousel is what the player ships with");
        assert_eq!(loaded.ui.seek_style, SeekStyleId::Plain, "the plain seek bar is the default");
        assert!(!loaded.ui.footer_art_disc, "the square cover is what the bar ships with");
        assert!(!loaded.ui.player_queue_pane, "the deck ships without a queue list in it");
        assert_eq!(
            loaded.ui.queue_pane_placement,
            QueuePlacementId::Under,
            "the band under the artwork is where the pane shipped"
        );
        assert!(!loaded.ui.icon_colors, "the rail ships monochrome");
        assert!(!loaded.ui.pulse_breath_off, "the mark ships lit and breathing");
        assert!(!loaded.ui.side_meter_off, "the player ships with its meter");
        assert_eq!(loaded.ui.accent, None);
    }

    #[test]
    fn an_unknown_gradient_falls_back_without_losing_its_neighbours() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = r#"{"version":1,"ui":{"skin":"mono","gradient":"rainbow"}}"#;
        let path = write(dir.path(), body);

        let loaded = load_from(&path);
        assert_eq!(loaded.ui.gradient, GradientId::default());
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling field should survive");
    }

    #[test]
    fn the_art_backdrop_spells_plain_as_default() {
        // The UI labels the plain presentation "Default"; the file agrees, so a
        // hand-edited settings file reads the way the screen does.
        let json = serde_json::to_string(&ArtBackdropId::Plain).expect("serialising");
        assert_eq!(json, r#""default""#);
        assert_eq!(
            serde_json::from_str::<ArtBackdropId>(r#""blend""#).expect("deserialising"),
            ArtBackdropId::Blend
        );
    }

    #[test]
    fn an_accent_is_accepted_only_as_six_hex_digits() {
        let accept = |raw: &str| {
            UiSettings { accent: Some(raw.to_string()), ..UiSettings::default() }.sanitized().accent
        };

        // Lowercased, so one spelling reaches the DOM.
        assert_eq!(accept("#FF0000").as_deref(), Some("#ff0000"));
        assert_eq!(accept("#2dd4bf").as_deref(), Some("#2dd4bf"));
        assert_eq!(accept("  #2dd4bf  ").as_deref(), Some("#2dd4bf"), "trimmed");

        // Everything else is dropped rather than passed through to a
        // `color-mix()` that would void every rule using the accent.
        for bad in ["red", "#ff", "#GGGGGG", "#2dd4bf0", "2dd4bf", "", "#12345g"] {
            assert_eq!(accept(bad), None, "{bad:?} should not be accepted");
        }
    }

    #[test]
    fn the_indicator_lamp_colours_are_held_to_the_same_shape_as_the_accent() {
        let ui = UiSettings {
            led_eq: Some("#4ADE80".to_string()),
            led_tone: Some("green".to_string()),
            led_limiter: Some("  #fb923c  ".to_string()),
            led_crossfade: Some("#a78bfa".to_string()),
            led_sound: Some("#2DD4BF; color: red".to_string()),
            ..UiSettings::default()
        }
        .sanitized();

        assert_eq!(ui.led_eq.as_deref(), Some("#4ade80"), "lowercased");
        assert_eq!(ui.led_tone, None, "a name is not a value a custom property may carry");
        assert_eq!(ui.led_limiter.as_deref(), Some("#fb923c"), "trimmed");
        assert_eq!(ui.led_crossfade.as_deref(), Some("#a78bfa"));
        assert_eq!(ui.led_sound, None, "nothing may ride in behind a valid colour");
    }

    #[test]
    fn a_file_without_the_lamp_colours_loads_with_the_shipped_ones() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), r#"{"version":1,"ui":{"skin":"deck"}}"#);

        let loaded = load_from(&path);
        // None is "the shipped colour", which the webview supplies: a build
        // older than the lamps wrote no such field, and must not come back
        // with black ones.
        assert_eq!(loaded.ui.led_eq, None);
        assert_eq!(loaded.ui.led_tone, None);
        assert_eq!(loaded.ui.led_limiter, None);
        assert_eq!(loaded.ui.led_crossfade, None);
        assert_eq!(loaded.ui.led_sound, None);
    }

    #[test]
    fn a_bad_accent_in_the_file_is_dropped_on_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = r#"{"version":1,"ui":{"skin":"deck","accent":"red"}}"#;
        let path = write(dir.path(), body);

        let loaded = load_from(&path);
        assert_eq!(loaded.ui.accent, None);
        assert_eq!(loaded.ui.skin, SkinId::Deck, "clamping must not drop the sibling fields");
    }

    #[test]
    fn the_lyrics_section_defaults_to_the_shipped_behaviour() {
        // A file written before `lyrics` existed must mean what the app ships
        // with: viewer closed, highlighting on, both sources scanned with
        // the embedded tag winning, medium text. The booleans that are on
        // cannot come from a derived `Default` (which would give `false`),
        // so this is the test that pins the hand-written one.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), r#"{"version":1,"ui":{"skin":"deck"}}"#);

        let loaded = load_from(&path);
        assert_eq!(loaded.lyrics, LyricsSettings::default());
        assert!(!loaded.lyrics.show_by_default, "the carousel is what ships");
        assert!(loaded.lyrics.highlight, "following synced lines is the point");
        assert!(loaded.lyrics.scan_embedded && loaded.lyrics.scan_sidecar);
        assert!(loaded.lyrics.prefer_embedded);
        assert!(loaded.lyrics.auto_search, "finding the words is the point of the viewer");
        assert!(loaded.lyrics.embed_fetched);
        assert_eq!(loaded.lyrics.font_size, LyricsFontSizeId::Medium);
        assert_eq!(loaded.ui.skin, SkinId::Deck, "a sibling section must survive");
    }

    #[test]
    fn an_unknown_lyrics_font_size_falls_back_without_losing_its_neighbours() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            r#"{"version":1,"ui":{"skin":"mono"},"lyrics":{"font_size":"enormous","show_by_default":true}}"#,
        );

        let loaded = load_from(&path);
        assert_eq!(loaded.lyrics.font_size, LyricsFontSizeId::Medium);
        assert!(loaded.lyrics.show_by_default, "a valid sibling must survive");
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling section must survive");
    }

    #[test]
    fn a_newer_schema_version_yields_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = format!(r#"{{"version":{},"ui":{{"skin":"deck"}}}}"#, CURRENT_VERSION + 1);
        let path = write(dir.path(), &body);
        assert_eq!(load_from(&path), Settings::default());
    }
}

#[cfg(test)]
mod library_settings_tests {
    use super::*;

    #[test]
    fn a_file_without_a_library_section_still_loads() {
        // Forward compatibility in the other direction: a settings file written
        // before `library` existed must keep the appearance the user chose.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, r#"{"version":1,"ui":{"skin":"mono"}}"#).expect("writing");

        let loaded = load_from(&path);
        assert_eq!(loaded.ui.skin, SkinId::Mono);
        assert_eq!(loaded.library.last_folder, None);
    }

    #[test]
    fn a_file_without_an_audio_section_loads_with_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, r#"{"version":1,"ui":{"skin":"mono"}}"#).expect("writing");

        let loaded = load_from(&path);
        assert_eq!(loaded.audio, AudioSettings::default());
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling section must survive");
    }

    #[test]
    fn the_audio_settings_round_trip_and_clamp() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);

        let written = Settings {
            audio: AudioSettings {
                device_id: Some("{0.0.0.00000000}.{abc}".to_string()),
                exclusive: true,
                buffer_ms: 50,
                bit_perfect: true,
            },
            ..Settings::default()
        };
        save_to(&path, &written).expect("saving");
        assert_eq!(load_from(&path).audio, written.audio);

        // An out-of-range period from a hand-edited file clamps on load
        // instead of reaching the device layer.
        fs::write(&path, r#"{"version":1,"audio":{"exclusive":true,"buffer_ms":99999}}"#)
            .expect("writing");
        let clamped = load_from(&path);
        assert_eq!(clamped.audio.buffer_ms, 1000);
        assert!(!clamped.audio.bit_perfect, "off for a file that predates it");
        assert!(clamped.audio.exclusive, "clamping must not drop the sibling fields");
    }

    #[test]
    fn the_last_folder_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);

        let mut written = Settings::default();
        written.library.last_folder = Some("C:/Users/me/Music".to_string());
        save_to(&path, &written).expect("saving");

        assert_eq!(load_from(&path).library.last_folder, written.library.last_folder);
    }
}

#[cfg(test)]
mod window_settings_tests {
    use super::*;

    #[test]
    fn the_window_section_defaults_to_the_shipped_behaviour() {
        // An absent section must mean what the app ships with — closing keeps
        // playing — the same rule every other field here follows.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, r#"{"version":1,"ui":{"skin":"mono"}}"#).expect("writing");

        let loaded = load_from(&path);
        assert_eq!(loaded.window.close_action, CloseActionId::Tray);
        assert_eq!(loaded.window.mini_mode, MiniModeId::SquareMd);
        assert_eq!(loaded.window.mini_x, None);
        assert_eq!(loaded.window.mini_y, None);
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling section must survive");
    }

    #[test]
    fn an_unknown_window_enum_falls_back_without_losing_the_file() {
        // A hand-edited or newer-build value must cost that one field, not the
        // position beside it and not the sections around it.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(
            &path,
            r#"{"version":1,"ui":{"skin":"deck"},
                "window":{"close_action":"explode","mini_mode":"enormous","mini_x":12,"mini_y":34}}"#,
        )
        .expect("writing");

        let loaded = load_from(&path);
        assert_eq!(loaded.window.close_action, CloseActionId::Tray);
        assert_eq!(loaded.window.mini_mode, MiniModeId::SquareMd);
        assert_eq!(loaded.window.mini_x, Some(12), "a valid sibling must survive");
        assert_eq!(loaded.ui.skin, SkinId::Deck, "a sibling section must survive");
    }

    #[test]
    fn an_off_screen_mini_position_is_forgotten() {
        // The monitor the mini player was parked on has been unplugged. Restored
        // to those coordinates the window would be running, on top, and
        // invisible, with no way to drag it back.
        let monitors = [(0, 0, 1920u32, 1080u32)];
        let parked =
            WindowSettings { mini_x: Some(-1900), mini_y: Some(400), ..Default::default() };
        let recovered = parked.sanitized_for(&monitors);
        assert_eq!(recovered.mini_x, None);
        assert_eq!(recovered.mini_y, None);
    }

    #[test]
    fn a_position_on_any_attached_monitor_is_kept() {
        // Including a monitor left of the primary, where the coordinates are
        // negative but perfectly real.
        let monitors = [(0, 0, 1920u32, 1080u32), (-1920, 0, 1920, 1080)];
        let on_second =
            WindowSettings { mini_x: Some(-1000), mini_y: Some(50), ..Default::default() };
        assert_eq!(on_second.sanitized_for(&monitors).mini_x, Some(-1000));

        // And a position is never discarded on no evidence: an empty list means
        // enumeration failed, not that there are no monitors.
        assert_eq!(on_second.sanitized_for(&[]).mini_x, Some(-1000));
    }

    #[test]
    fn the_mini_modes_keep_their_stored_spelling() {
        // The slug is what sits in the settings file and what the tray menu's
        // item ids are built from. Renaming a variant must not silently reset
        // every user's chosen size to the default.
        for (mode, slug) in [
            (MiniModeId::SquareSm, "\"square-sm\""),
            (MiniModeId::SquareMd, "\"square-md\""),
            (MiniModeId::Footer, "\"footer\""),
            (MiniModeId::FooterSm, "\"footer-sm\""),
        ] {
            assert_eq!(serde_json::to_string(&mode).expect("serialising"), slug);
        }
        for (action, slug) in [(CloseActionId::Tray, "\"tray\""), (CloseActionId::Quit, "\"quit\"")]
        {
            assert_eq!(serde_json::to_string(&action).expect("serialising"), slug);
        }
    }
}

#[cfg(test)]
mod visualizer_settings_tests {
    use super::*;

    fn load(body: &str) -> Settings {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, body).expect("writing");
        load_from(&path)
    }

    #[test]
    fn an_absent_section_leaves_the_visualiser_off() {
        let loaded = load(r#"{"version":1,"ui":{"skin":"mono"}}"#);
        assert_eq!(loaded.visualizer, VisualizerSettings::default());
        assert!(!loaded.visualizer.player && !loaded.visualizer.mini);
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling section must survive");
        // An empty section and an absent one must agree, or the hand-written
        // `Default` has drifted from the field defaults.
        assert_eq!(load(r#"{"version":1,"visualizer":{}}"#).visualizer, loaded.visualizer);
    }

    #[test]
    fn numbers_out_of_range_are_brought_into_it() {
        let v = load(
            r#"{"version":1,"visualizer":{"player":true,"cycle_seconds":0,"blend_seconds":99,
                "sensitivity_pct":9000,"dim_pct":100,"fps":144}}"#,
        )
        .visualizer;
        assert_eq!((v.cycle_seconds, v.blend_seconds), (10, 10));
        assert_eq!((v.sensitivity_pct, v.dim_pct, v.fps), (300, 80, 60));
        assert!(v.player, "clamping must not drop the sibling fields");
    }

    #[test]
    fn unknown_choices_fall_back_without_losing_their_neighbours() {
        let v = load(
            r#"{"version":1,"visualizer":{"mini":true,"cycle":"spin","quality":"ultra",
                "preset":"../../etc"}}"#,
        )
        .visualizer;
        assert_eq!(v.cycle, VisualizerCycleId::Random);
        assert_eq!(v.quality, VisualizerQualityId::Medium);
        assert_eq!(v.preset, None, "not the shape of a preset id");
        assert!(v.mini);
    }
}

#[cfg(test)]
mod hero_settings_tests {
    use super::*;

    #[test]
    fn banners_look_online_unless_told_not_to() {
        let read = |body: &str| serde_json::from_str::<Settings>(body).expect("settings").heroes;
        assert_eq!(read(r#"{"version":1}"#), HeroSettings::default());
        assert!(read(r#"{"version":1,"heroes":{}}"#).may_ask());
        assert!(!read(r#"{"version":1,"heroes":{"online":false}}"#).may_ask());
        assert!(!read(r#"{"version":1,"heroes":{"show":false}}"#).may_ask());
    }
}

#[cfg(test)]
mod background_settings_tests {
    use super::*;

    fn load(body: &str) -> Settings {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, body).expect("writing");
        load_from(&path)
    }

    #[test]
    fn an_absent_section_is_a_gradient_and_asks_nobody_for_a_photo() {
        let loaded = load(r#"{"version":1,"ui":{"skin":"mono"}}"#);
        assert_eq!(loaded.background, BackgroundSettings::default());
        assert_eq!(loaded.background.mode, BackgroundModeId::Gradient);
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling section must survive");
        assert_eq!(load(r#"{"version":1,"background":{}}"#).background, loaded.background);
    }

    #[test]
    fn values_that_make_no_sense_cost_only_themselves() {
        let b = load(
            r##"{"version":1,"background":{"mode":"wallpaper","gradient":"plaid","change":"often",
                "color_a":"url(x)","color_b":"#ABCDEF","strength_pct":0,"fade_pct":0,
                "blur_px":900}}"##,
        )
        .background;
        assert_eq!(b.mode, BackgroundModeId::Wallpaper);
        assert_eq!(b.gradient, BackgroundGradientId::Accent);
        assert_eq!(b.change, WallpaperChangeId::Day);
        assert_eq!((b.color_a, b.color_b.as_deref()), (None, Some("#abcdef")));
        assert_eq!((b.strength_pct, b.fade_pct, b.blur_px), (10, 50, 40));
    }
}

#[cfg(test)]
mod streaming_settings_tests {
    use super::*;

    #[test]
    fn an_absent_streaming_section_shows_only_what_is_built() {
        // A file written before this section existed must load with the
        // placeholders hidden and Discover shown — and a sibling section must
        // survive the decode.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, r#"{"version":1,"ui":{"skin":"mono"}}"#).expect("writing");

        let loaded = load_from(&path);
        assert_eq!(loaded.streaming, StreamingSettings::default());
        assert!(loaded.streaming.show_discover);
        assert!(!loaded.streaming.show_radio);
        assert!(!loaded.streaming.show_podcasts);
        assert!(!loaded.streaming.show_servers);
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling section must survive");
    }

    #[test]
    fn a_stored_streaming_choice_is_kept_per_page() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(
            &path,
            r#"{"version":1,"streaming":{"show_radio":true,"show_podcasts":false,"show_servers":true}}"#,
        )
        .expect("writing");

        let loaded = load_from(&path);
        assert!(loaded.streaming.show_radio);
        assert!(!loaded.streaming.show_podcasts);
        assert!(loaded.streaming.show_servers);
        // Written before these fields were: each takes its own default, and
        // the choices that were there are kept.
        assert!(loaded.streaming.show_discover);
        assert_eq!(loaded.streaming.prefer, PreferId::Original);
        assert_eq!(loaded.streaming.save_format, SaveFormatId::Original);
        assert_eq!(loaded.streaming.cache_limit_mb, 2048);
    }

    #[test]
    fn a_cache_limit_out_of_range_is_clamped_on_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        for (written, kept) in [(0, 256), (4_000_000, 65_536), (1024, 1024)] {
            let json = format!(r#"{{"version":1,"streaming":{{"cache_limit_mb":{written}}}}}"#);
            fs::write(&path, json).expect("writing");
            assert_eq!(load_from(&path).streaming.cache_limit_mb, kept);
        }
    }

    #[test]
    fn playback_modes_default_off_and_round_trip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);

        // A file written before the section existed: modes off, not garbage.
        fs::write(&path, r#"{"version":1}"#).expect("writing");
        let loaded = load_from(&path);
        assert_eq!(loaded.playback.repeat, crate::queue::RepeatMode::Off);
        assert!(!loaded.playback.shuffle);

        // A stored choice is kept, and an unknown repeat spelling falls
        // back to off rather than failing the whole file.
        fs::write(&path, r#"{"version":1,"playback":{"repeat":"all","shuffle":true}}"#)
            .expect("writing");
        let loaded = load_from(&path);
        assert_eq!(loaded.playback.repeat, crate::queue::RepeatMode::All);
        assert!(loaded.playback.shuffle);

        fs::write(&path, r#"{"version":1,"playback":{"repeat":"forever"}}"#).expect("writing");
        assert_eq!(load_from(&path).playback.repeat, crate::queue::RepeatMode::Off);
    }
}

#[cfg(test)]
mod general_settings_tests {
    use super::*;

    fn load(body: &str) -> Settings {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, body).expect("writing");
        load_from(&path)
    }

    #[test]
    fn a_file_from_before_the_section_shows_setup_and_keeps_everything_else() {
        let loaded = load(r#"{"version":1,"ui":{"skin":"mono"}}"#);
        assert_eq!(loaded.general, GeneralSettings::default());
        assert_eq!(loaded.general.language, LanguageId::EnUs);
        assert!(!loaded.general.setup_done && !loaded.general.hints_done);
        assert_eq!(loaded.ui.skin, SkinId::Mono, "a sibling section must survive");
    }

    #[test]
    fn the_languages_keep_the_names_the_frontend_sends() {
        // `LanguageId` in src/lib/ipc.ts spells these out by hand.
        for (language, name) in [(LanguageId::EnUs, "en-US"), (LanguageId::Fil, "fil")] {
            let json = serde_json::to_string(&language).expect("serialising");
            assert_eq!(json, format!("\"{name}\""));
        }
    }

    #[test]
    fn values_that_make_no_sense_cost_only_themselves() {
        let general = load(
            r#"{"version":1,"general":{"language":"tlh","region":"Philippines",
                "time_zone":"../../etc","nickname":7,"setup_done":true}}"#,
        )
        .general;
        assert_eq!(general.language, LanguageId::EnUs);
        assert_eq!(general.region, None);
        assert_eq!(general.time_zone, None);
        assert_eq!(general.nickname, "");
        assert!(general.setup_done, "a valid sibling must survive");
    }

    #[test]
    fn real_zone_names_are_kept() {
        for zone in ["Asia/Manila", "America/Argentina/Buenos_Aires", "Etc/GMT+8", "UTC"] {
            let general =
                GeneralSettings { time_zone: Some(zone.to_string()), ..Default::default() };
            assert_eq!(general.sanitized().time_zone.as_deref(), Some(zone));
        }
    }

    #[test]
    fn a_nickname_is_one_short_line() {
        let clean = |raw: &str| {
            GeneralSettings { nickname: raw.to_string(), ..Default::default() }.sanitized().nickname
        };
        assert_eq!(clean("  Kim \n"), "Kim");
        assert_eq!(clean("Ni\u{0}ña"), "Niña");
        // Counted in characters, so a name is never cut inside a letter.
        assert_eq!(clean(&"ñ".repeat(50)), "ñ".repeat(32));
    }
}
