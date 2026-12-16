//! Window backdrop effects: Mica, Acrylic, blur.
//!
//! The settings screen asks for a *level* of transparency. What the compositor
//! grants depends on the Windows build — Mica needs Windows 11 (22000), Acrylic
//! needs 1809 — so every request returns a [`WindowEffectStatus`] naming the
//! effect that was actually applied, and the UI reports that rather than the
//! request.
//!
//! This is the same honesty rule the bit-perfect badge follows: the UI never
//! claims a capability it only asked for. A transparency setting that says
//! "Mica" on a machine with no Mica is a small lie of exactly the kind this
//! project does not tell.

use serde::Serialize;
use tauri::window::{Effect, EffectsBuilder};
use tauri::{Theme, WebviewWindow};

use crate::settings::{ThemeId, TransparencyId};

/// What was asked for, and what Windows gave.
///
/// `applied` is `None` both when transparency is off and when the compositor
/// refused every candidate; the caller distinguishes them by `requested`.
///
/// The latest one is held in managed state so the settings screen can read it
/// on open rather than only after a change — a window effect is applied at
/// startup from the settings file, and the screen would otherwise have nothing
/// to report until the user touched the control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct WindowEffectStatus {
    pub requested: TransparencyId,
    /// `"mica"`, `"acrylic"` or `"blur"`, or `None` when nothing is in effect.
    pub applied: Option<&'static str>,
}

/// Candidates for each level, most wanted first.
///
/// Subtle prefers Mica because it tints the desktop wallpaper rather than
/// sampling what is behind the window, so it stays still while the window
/// moves and costs almost nothing to composite. Acrylic samples live, which is
/// the stronger look and the more expensive one.
fn candidates(level: TransparencyId) -> &'static [(&'static str, Effect)] {
    match level {
        TransparencyId::Off => &[],
        TransparencyId::Subtle => &[("mica", Effect::Mica), ("acrylic", Effect::Acrylic)],
        TransparencyId::Strong => &[("acrylic", Effect::Acrylic), ("blur", Effect::Blur)],
    }
}

/// Apply `level` to `window`, and keep the native window theme in step with the
/// app's.
///
/// The theme is not incidental: Mica tints from the *window* theme, so a light
/// interface over a window Windows still believes is dark renders a dark
/// backdrop behind light surfaces. The two have to move together, which is why
/// one function owns both.
///
/// Never fails. A refused effect is a reported outcome, not an error — the
/// alternative is a settings write that rolls back because the OS is old.
pub fn apply(window: &WebviewWindow, level: TransparencyId, theme: ThemeId) -> WindowEffectStatus {
    // `System` is resolved in the webview, which is the only side that can see
    // `prefers-color-scheme`. `None` here hands the same decision back to
    // Windows, which is what "follow the system" means for the frame.
    let native = match theme {
        ThemeId::Dark => Some(Theme::Dark),
        ThemeId::Light => Some(Theme::Light),
        ThemeId::System => None,
    };
    if let Err(e) = window.set_theme(native) {
        tracing::warn!(error = %e, "could not set the window theme");
    }

    if level == TransparencyId::Off {
        if let Err(e) = window.set_effects(None) {
            tracing::warn!(error = %e, "could not clear the window effects");
        }
        return WindowEffectStatus { requested: level, applied: None };
    }

    for (name, effect) in candidates(level) {
        let config = EffectsBuilder::new().effect(*effect).build();
        match window.set_effects(config) {
            Ok(()) => {
                tracing::debug!(effect = name, "window effect applied");
                return WindowEffectStatus { requested: level, applied: Some(name) };
            }
            Err(e) => tracing::debug!(effect = name, error = %e, "window effect refused"),
        }
    }

    // Every candidate refused: an older Windows, or a compositor with
    // transparency disabled. The window stays opaque and the screen says so.
    tracing::info!(?level, "no window effect available on this system");
    WindowEffectStatus { requested: level, applied: None }
}
