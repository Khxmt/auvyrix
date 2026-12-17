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
//! Previous and Next are *relayed to the main window* rather than sent to the
//! engine. What follows the current track is the frontend's stand-in playlist
//! (`src/lib/stores/playlist.svelte.ts`) and not an engine-side queue, so the
//! webview is the only thing that knows. Phase 6's `queue.rs` is what moves
//! that answer into Rust; until then the relay is the honest shape.

use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::audio::engine::{Engine, EngineCommand, EngineSnapshot, PlayState};
use crate::os::window;
use crate::settings::MiniModeId;

/// Menu item ids. Strings because that is what `muda` reports back; collected
/// here so the builder and the handler cannot drift apart.
const ID_NOW_PLAYING: &str = "tray:now-playing";
const ID_PLAY_PAUSE: &str = "tray:play-pause";
const ID_PREVIOUS: &str = "tray:previous";
const ID_NEXT: &str = "tray:next";
const ID_SHOW: &str = "tray:show";
const ID_QUIT: &str = "tray:quit";
const ID_MINI_PREFIX: &str = "tray:mini:";

/// What the tray shows when nothing has been loaded yet.
const NOTHING_PLAYING: &str = "Nothing playing";

/// The handles [`update`] needs to keep the menu current, kept as managed
/// state. The [`TrayIcon`] is held because dropping it removes the icon from
/// the notification area.
pub struct TrayHandles {
    now_playing: MenuItem<Wry>,
    play_pause: MenuItem<Wry>,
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
    let now_playing = MenuItem::with_id(app, ID_NOW_PLAYING, NOTHING_PLAYING, false, None::<&str>)?;
    let play_pause = MenuItem::with_id(app, ID_PLAY_PAUSE, "Play", true, None::<&str>)?;
    let previous = MenuItem::with_id(app, ID_PREVIOUS, "Previous", true, None::<&str>)?;
    let next = MenuItem::with_id(app, ID_NEXT, "Next", true, None::<&str>)?;
    let show = MenuItem::with_id(app, ID_SHOW, "Show Auvyrix", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, ID_QUIT, "Quit", true, None::<&str>)?;

    let mini = mini_submenu(app)?;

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
    Ok(TrayHandles { now_playing, play_pause, icon })
}

/// The four mini-player sizes, as a submenu.
///
/// The labels carry their pixel sizes because the whole point of the choice is
/// how much screen it takes, and "Small square" alone does not say.
fn mini_submenu(app: &AppHandle) -> tauri::Result<Submenu<Wry>> {
    let items: Vec<MenuItem<Wry>> = MINI_MODES
        .iter()
        .map(|&(mode, label)| MenuItem::with_id(app, mini_id(mode), label, true, None::<&str>))
        .collect::<tauri::Result<_>>()?;

    let refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> =
        items.iter().map(|item| item as &dyn tauri::menu::IsMenuItem<Wry>).collect();

    Submenu::with_items(app, "Mini player", true, &refs)
}

/// The mini modes in menu order, with their labels.
const MINI_MODES: [(MiniModeId, &str); 4] = [
    (MiniModeId::SquareSm, "Small square  ·  220 x 220"),
    (MiniModeId::SquareMd, "Medium square  ·  320 x 320"),
    (MiniModeId::Footer, "Footer strip  ·  420 x 96"),
    (MiniModeId::FooterSm, "Small footer  ·  280 x 72"),
];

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
        let Some(&(mode, _)) = MINI_MODES.iter().find(|(mode, _)| mode_slug(*mode) == slug) else {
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
        // Relayed, not sent: what plays next is the webview's to decide. See the
        // module note.
        ID_PREVIOUS => crate::relay_player_control(app, crate::PlayerControl::Previous),
        ID_NEXT => crate::relay_player_control(app, crate::PlayerControl::Next),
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
    let title = match snapshot.track.as_ref() {
        Some(track) if track.artist.is_empty() => track.title.clone(),
        Some(track) => format!("{} — {}", track.artist, track.title),
        None => NOTHING_PLAYING.to_string(),
    };
    let playing = snapshot.state == PlayState::Playing;

    let handle = app.clone();
    let result = app.run_on_main_thread(move || {
        let Some(tray) = handle.try_state::<TrayHandles>() else { return };

        if let Err(e) = tray.now_playing.set_text(&title) {
            tracing::warn!(error = %e, "could not retitle the tray menu");
        }
        if let Err(e) = tray.play_pause.set_text(if playing { "Pause" } else { "Play" }) {
            tracing::warn!(error = %e, "could not retitle the tray play item");
        }
        // The tooltip is the one place the track is visible without opening the
        // menu, so it carries the same text rather than a static product name.
        let tooltip = if title == NOTHING_PLAYING { "Auvyrix".to_string() } else { title };
        if let Err(e) = tray.icon.set_tooltip(Some(tooltip)) {
            tracing::warn!(error = %e, "could not set the tray tooltip");
        }
    });

    if let Err(e) = result {
        tracing::warn!(error = %e, "could not reach the main thread to update the tray");
    }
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
            assert!(
                MINI_MODES.iter().any(|(listed, _)| *listed == mode),
                "{mode:?} has no tray menu item"
            );
            let json = serde_json::to_string(&mode).expect("serialising a mode");
            assert_eq!(json, format!("\"{}\"", mode_slug(mode)));
        }
    }

    /// The id a menu item carries round-trips back to the mode it names.
    #[test]
    fn a_mini_menu_id_round_trips_to_its_mode() {
        for (mode, _) in MINI_MODES {
            let id = mini_id(mode);
            let slug = id.strip_prefix(ID_MINI_PREFIX).expect("id carries the prefix");
            let found = MINI_MODES.iter().find(|(m, _)| mode_slug(*m) == slug);
            assert_eq!(found.map(|(m, _)| *m), Some(mode));
        }
    }
}
