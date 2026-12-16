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
use serde::de::{Deserializer, IgnoredAny};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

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
    pub motion: MotionId,
    #[serde(default, deserialize_with = "lenient")]
    pub gradient: GradientId,
    #[serde(default, deserialize_with = "lenient")]
    pub transparency: TransparencyId,
    #[serde(default, deserialize_with = "lenient")]
    pub art_backdrop: ArtBackdropId,
    /// Accent override as `#rrggbb`, lowercase, or `None` for the theme's own
    /// accent. Validated by [`UiSettings::sanitized`].
    #[serde(default)]
    pub accent: Option<String>,
}

impl UiSettings {
    /// Bring the accent into the one shape the webview may write as an inline
    /// custom property: `#` followed by exactly six ASCII hex digits.
    ///
    /// Anything else becomes `None`. This is the same field-level recovery the
    /// enums get from `lenient`, and it matters more here: the enums reach the
    /// DOM as a `data-` attribute that simply matches no rule, while the accent
    /// reaches it as a *value*, where a hand-edited string would land in a
    /// `color-mix()` and silently void every rule that uses it.
    pub fn sanitized(mut self) -> Self {
        self.accent = self.accent.and_then(|raw| {
            let trimmed = raw.trim();
            let valid = trimmed.len() == 7
                && trimmed.starts_with('#')
                && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit());
            valid.then(|| trimmed.to_ascii_lowercase())
        });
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
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { device_id: None, exclusive: false, buffer_ms: default_buffer_ms() }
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

/// Root of the settings file.
///
/// Not `Copy`: `LibrarySettings` owns a path. Handlers clone a snapshot and
/// release the lock before writing, so the file I/O never happens under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Schema version; see [`CURRENT_VERSION`].
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default)]
    pub library: LibrarySettings,
    #[serde(default)]
    pub audio: AudioSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            ui: UiSettings::default(),
            library: LibrarySettings::default(),
            audio: AudioSettings::default(),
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

    settings.audio = settings.audio.sanitized();
    settings.ui = settings.ui.sanitized();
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
            ui: UiSettings {
                skin: SkinId::Deck,
                theme: ThemeId::Light,
                density: DensityId::Compact,
                motion: MotionId::Reduced,
                gradient: GradientId::Vivid,
                transparency: TransparencyId::Subtle,
                art_backdrop: ArtBackdropId::Plain,
                accent: Some("#ff8800".to_string()),
            },
            library: LibrarySettings {
                last_folder: Some("C:/Music".to_string()),
                folders: vec!["C:/Music".to_string()],
            },
            audio: AudioSettings::default(),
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
    fn a_bad_accent_in_the_file_is_dropped_on_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = r#"{"version":1,"ui":{"skin":"deck","accent":"red"}}"#;
        let path = write(dir.path(), body);

        let loaded = load_from(&path);
        assert_eq!(loaded.ui.accent, None);
        assert_eq!(loaded.ui.skin, SkinId::Deck, "clamping must not drop the sibling fields");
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
