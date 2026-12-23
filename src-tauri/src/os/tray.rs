//! The notification-area icon and its menu.
//!
//! The tray is what makes closing the window something other than quitting: with
//! the window hidden it is the only way back, so it is built at startup and
//! lives for the whole session. A tray that fails to build is reported and
//! survived, not fatal — but [`available`] then answers `false`, and the
//! settings screen offers "keep playing in the tray" only while it is `true`.
//! The alternative is a close button that hides the app somewhere the user
//! cannot reach it.
//!
//! `muda` menu items must be mutated on the thread that owns the message loop,
//! so [`update`] hops there with `run_on_main_thread`; it is called from the
//! state pump, which is its own OS thread.
//!
//! Previous and Next step the Rust queue directly — the queue has lived in
//! Rust since phase 6, so the tray needs no window alive to know what
//! follows the current track.

use parking_lot::Mutex;
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::audio::engine::{Engine, EngineCommand, EngineSnapshot, PlayState};
use crate::os::window;
use crate::settings::{LanguageId, MiniModeId, Settings};

/// Menu item ids. Strings because that is what `muda` reports back; collected
/// here so the builder and the handler cannot drift apart.
const ID_NOW_PLAYING: &str = "tray:now-playing";
const ID_PLAY_PAUSE: &str = "tray:play-pause";
const ID_PREVIOUS: &str = "tray:previous";
const ID_NEXT: &str = "tray:next";
const ID_SHOW: &str = "tray:show";
const ID_QUIT: &str = "tray:quit";
const ID_MINI_PREFIX: &str = "tray:mini:";

/// Everything the menu says, in one language.
///
/// Here rather than in the webview's `src/lib/i18n`: the menu is built before
/// there is a webview, and is all there is while the windows are hidden.
struct Labels {
    /// What the tray shows when nothing has been loaded yet.
    nothing_playing: &'static str,
    play: &'static str,
    pause: &'static str,
    previous: &'static str,
    next: &'static str,
    show: &'static str,
    quit: &'static str,
    mini: &'static str,
    /// The sizes, in the order of [`MINI_MODES`].
    ///
    /// They carry their pixels because the whole point of the choice is how
    /// much screen it takes, and "Small square" alone does not say.
    mini_sizes: [&'static str; MINI_MODES.len()],
}

static ENGLISH: Labels = Labels {
    nothing_playing: "Nothing playing",
    play: "Play",
    pause: "Pause",
    previous: "Previous",
    next: "Next",
    show: "Show Auvyrix",
    quit: "Quit",
    mini: "Mini player",
    mini_sizes: [
        "Small square  ·  220 x 220",
        "Medium square  ·  320 x 320",
        "Footer strip  ·  420 x 96",
        "Small footer  ·  280 x 72",
    ],
};

static TAGALOG: Labels = Labels {
    nothing_playing: "Walang tumutugtog",
    play: "I-play",
    pause: "I-pause",
    previous: "Nakaraan",
    next: "Susunod",
    show: "Ipakita ang Auvyrix",
    quit: "Isara ang Auvyrix",
    mini: "Mini player",
    mini_sizes: [
        "Maliit na parisukat  ·  220 x 220",
        "Katamtamang parisukat  ·  320 x 320",
        "Pahabang strip  ·  420 x 96",
        "Maliit na strip  ·  280 x 72",
    ],
};

fn labels(language: LanguageId) -> &'static Labels {
    match language {
        LanguageId::EnUs => &ENGLISH,
        LanguageId::Fil => &TAGALOG,
    }
}

/// The labels for the language in the settings.
fn current_labels(app: &AppHandle) -> &'static Labels {
    let language = app.try_state::<Mutex<Settings>>().map(|s| s.lock().general.language);
    labels(language.unwrap_or_default())
}

/// The handles [`update`] and [`relabel`] need to keep the menu current, kept as
/// managed state. The [`TrayIcon`] is held because dropping it removes the icon from
/// the notification area.
pub struct TrayHandles {
    now_playing: MenuItem<Wry>,
    play_pause: MenuItem<Wry>,
    previous: MenuItem<Wry>,
    next: MenuItem<Wry>,
    show: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    mini: Submenu<Wry>,
    mini_sizes: Vec<MenuItem<Wry>>,
    icon: TrayIcon<Wry>,
}

/// Whether this build can put an icon in the notification area at all.
///
/// Capability, not status — the same distinction `folder_picker_available`
/// makes. Whether the icon was *actually* created is answered by whether
/// [`TrayHandles`] is in managed state.
pub const fn supported() -> bool {
    cfg!(windows)
}

/// Build the tray icon and its menu.
///
/// Errors are returned rather than logged here so the caller decides what a
/// missing tray means; `lib.rs` warns and continues, because an app that will
/// not start because of a notification-area icon is worse than one without it.
pub fn build(app: &AppHandle) -> tauri::Result<TrayHandles> {
    let text = current_labels(app);
    let item = |id: &str, label: &str| MenuItem::with_id(app, id, label, true, None::<&str>);

    let now_playing =
        MenuItem::with_id(app, ID_NOW_PLAYING, text.nothing_playing, false, None::<&str>)?;
    let play_pause = item(ID_PLAY_PAUSE, text.play)?;
    let previous = item(ID_PREVIOUS, text.previous)?;
    let next = item(ID_NEXT, text.next)?;
    let show = item(ID_SHOW, text.show)?;
    let quit = item(ID_QUIT, text.quit)?;

    let mini_sizes: Vec<MenuItem<Wry>> = MINI_MODES
        .iter()
        .zip(text.mini_sizes)
        .map(|(&mode, label)| item(&mini_id(mode), label))
        .collect::<tauri::Result<_>>()?;
    let refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> =
        mini_sizes.iter().map(|item| item as &dyn tauri::menu::IsMenuItem<Wry>).collect();
    let mini = Submenu::with_items(app, text.mini, true, &refs)?;

    let menu = Menu::with_items(
        app,
        &[
            // A label, not an action: disabled so it cannot be clicked, and
            // first so the track is the first thing read.
            &now_playing,
            &PredefinedMenuItem::separator(app)?,
            &play_pause,
            &previous,
            &next,
            &PredefinedMenuItem::separator(app)?,
            &show,
            &mini,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("auvyrix")
        .tooltip("Auvyrix")
        .menu(&menu)
        // Left click shows the window; the menu is the right-click action, which
        // is what a notification-area icon is expected to do on Windows.
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                window::show_main(tray.app_handle());
            }
        });

    // The bundled app icon, rather than a second image to keep in step with it.
    match app.default_window_icon() {
        Some(image) => builder = builder.icon(image.clone()),
        None => tracing::warn!("no bundled window icon; the tray icon will be blank"),
    }

    let icon = builder.build(app)?;

    tracing::info!("tray icon created");
    Ok(TrayHandles { now_playing, play_pause, previous, next, show, quit, mini, mini_sizes, icon })
}

/// The mini modes in menu order. Their labels are [`Labels::mini_sizes`].
const MINI_MODES: [MiniModeId; 4] =
    [MiniModeId::SquareSm, MiniModeId::SquareMd, MiniModeId::Footer, MiniModeId::FooterSm];

/// Menu id for a mini mode. Built from the same string serde writes into the
/// settings file, so the two spellings cannot diverge.
fn mini_id(mode: MiniModeId) -> String {
    format!("{ID_MINI_PREFIX}{}", mode_slug(mode))
}

/// The serde spelling of a mode, as a `&'static str`.
///
/// Written out rather than taken from `serde_json::to_string`, which would
/// allocate and could fail; the enum is small enough that spelling it is
/// cheaper than depending on the serializer for a menu id.
const fn mode_slug(mode: MiniModeId) -> &'static str {
    match mode {
        MiniModeId::SquareSm => "square-sm",
        MiniModeId::SquareMd => "square-md",
        MiniModeId::Footer => "footer",
        MiniModeId::FooterSm => "footer-sm",
    }
}

/// Act on a menu choice.
fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();

    if let Some(slug) = id.strip_prefix(ID_MINI_PREFIX) {
        let Some(&mode) = MINI_MODES.iter().find(|mode| mode_slug(**mode) == slug) else {
            tracing::warn!(id, "unknown mini mode in the tray menu");
            return;
        };
        // Remembered as well as applied — choosing a size from the tray and
        // choosing it from the title bar are the same choice, and the title
        // bar's menu shows which one is in effect — and done on a thread of its
        // own, because this handler runs on the thread owning the message loop
        // and building the mini window there is a deadlock. See `os::window`.
        window::choose_mini_detached(app, mode);
        return;
    }

    match id {
        ID_PLAY_PAUSE => send(app, EngineCommand::TogglePlay),
        // Stepped in Rust, restart rule included — see `commands::queue_step`.
        ID_PREVIOUS => crate::commands::queue_step(app, -1),
        ID_NEXT => crate::commands::queue_step(app, 1),
        ID_SHOW => window::show_main(app),
        ID_QUIT => window::quit(app),
        ID_NOW_PLAYING => {}
        other => tracing::warn!(id = other, "unhandled tray menu item"),
    }
}

/// Send one command to the engine, logging rather than failing: a tray click has
/// nowhere to report an error to.
fn send(app: &AppHandle, command: EngineCommand) {
    let Some(engine) = app.try_state::<Engine>() else { return };
    if let Err(e) = engine.send(command) {
        tracing::warn!(error = %e, "tray command did not reach the engine");
    }
}

/// Bring the menu and the tooltip in step with what is playing.
///
/// Called from the state pump, which already skips an unchanged snapshot, so
/// this costs nothing while the engine is idle. It hops to the main thread
/// because `muda` mutation belongs on the thread owning the message loop; the
/// strings are built here, on the pump's thread, so the hop carries no work.
pub fn update(app: &AppHandle, snapshot: &EngineSnapshot) {
    let text = current_labels(app);
    let loaded = snapshot.track.is_some();
    let title = match snapshot.track.as_ref() {
        Some(track) if track.artist.is_empty() => track.title.clone(),
        Some(track) => format!("{} — {}", track.artist, track.title),
        None => text.nothing_playing.to_string(),
    };
    let playing = snapshot.state == PlayState::Playing;

    let handle = app.clone();
    let result = app.run_on_main_thread(move || {
        let Some(tray) = handle.try_state::<TrayHandles>() else { return };

        if let Err(e) = tray.now_playing.set_text(&title) {
            tracing::warn!(error = %e, "could not retitle the tray menu");
        }
        if let Err(e) = tray.play_pause.set_text(if playing { text.pause } else { text.play }) {
            tracing::warn!(error = %e, "could not retitle the tray play item");
        }
        // The tooltip is the one place the track is visible without opening the
        // menu, so it carries the same text rather than a static product name.
        let tooltip = if loaded { title } else { "Auvyrix".to_string() };
        if let Err(e) = tray.icon.set_tooltip(Some(tooltip)) {
            tracing::warn!(error = %e, "could not set the tray tooltip");
        }
    });

    if let Err(e) = result {
        tracing::warn!(error = %e, "could not reach the main thread to update the tray");
    }
}

/// Put the whole menu in the language now in the settings.
pub fn relabel(app: &AppHandle, snapshot: &EngineSnapshot) {
    let text = current_labels(app);
    let handle = app.clone();
    let result = app.run_on_main_thread(move || {
        let Some(tray) = handle.try_state::<TrayHandles>() else { return };
        let fixed = [
            (&tray.previous, text.previous),
            (&tray.next, text.next),
            (&tray.show, text.show),
            (&tray.quit, text.quit),
        ];
        let sizes = tray.mini_sizes.iter().zip(text.mini_sizes);
        for (item, label) in fixed.into_iter().chain(sizes) {
            if let Err(e) = item.set_text(label) {
                tracing::warn!(error = %e, label, "could not translate a tray menu item");
            }
        }
        if let Err(e) = tray.mini.set_text(text.mini) {
            tracing::warn!(error = %e, "could not translate the tray submenu");
        }
    });
    if let Err(e) = result {
        tracing::warn!(error = %e, "could not reach the main thread to translate the tray");
    }
    // The two lines that also say what is playing.
    update(app, snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every mode has a menu entry, and every slug matches the one serde writes
    /// into the settings file. A mismatch would be a tray item that silently
    /// does nothing.
    #[test]
    fn every_mini_mode_is_in_the_menu_with_its_serde_spelling() {
        for mode in
            [MiniModeId::SquareSm, MiniModeId::SquareMd, MiniModeId::Footer, MiniModeId::FooterSm]
        {
            assert!(MINI_MODES.contains(&mode), "{mode:?} has no tray menu item");
            let json = serde_json::to_string(&mode).expect("serialising a mode");
            assert_eq!(json, format!("\"{}\"", mode_slug(mode)));
        }
    }

    /// The id a menu item carries round-trips back to the mode it names.
    #[test]
    fn a_mini_menu_id_round_trips_to_its_mode() {
        for mode in MINI_MODES {
            let id = mini_id(mode);
            let slug = id.strip_prefix(ID_MINI_PREFIX).expect("id carries the prefix");
            let found = MINI_MODES.iter().find(|m| mode_slug(**m) == slug);
            assert_eq!(found.copied(), Some(mode));
        }
    }

    /// The sizes are matched to their labels by position, in each language.
    #[test]
    fn every_language_labels_the_mini_sizes_in_menu_order() {
        for language in [LanguageId::EnUs, LanguageId::Fil] {
            let pixels = labels(language).mini_sizes.map(|l| l.rsplit("  ·  ").next().unwrap());
            assert_eq!(pixels, ["220 x 220", "320 x 320", "420 x 96", "280 x 72"]);
        }
    }
}
