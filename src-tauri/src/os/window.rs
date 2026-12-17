//! Window modes: the full window, the mini player, and hidden in the tray.
//!
//! Every transition between those three lives here, so no two callers can
//! disagree about what is on screen. The webview asks for a mode through a
//! command; it never shows, hides, sizes or positions a window itself. That is
//! the same division as everywhere else in this project — the webview renders,
//! Rust owns the truth — and here it also keeps the capability set small: the
//! only window permissions the webview holds are dragging and close.
//!
//! Main-thread affinity, and it cuts both ways. Win32 window *manipulation*
//! belongs on the thread that owns the window, so the commands that only show,
//! hide, size or position something are deliberately synchronous, which is what
//! puts them on the main thread (see `commands::pick_folder` for the same
//! argument made about a COM dialog); the one caller that is not — the state
//! pump — goes through `run_on_main_thread`. Window *creation* is the opposite:
//! building a webview blocks until the event loop has built it, so asking for
//! one from the thread that runs that loop deadlocks WebView2, and the whole
//! app with it (wry#583). Everything that may have to build the mini window
//! therefore reaches [`choose_mini`] from a worker — an `async` command, or the
//! thread [`choose_mini_detached`] spawns for a tray click.

use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::settings::{self, MiniModeId, Settings};

/// Label of the window declared in `tauri.conf.json`.
pub const MAIN: &str = "main";

/// Label of the mini player, built at runtime by [`enter_mini`].
pub const MINI: &str = "mini";

/// Set once a real quit is under way.
///
/// `app.exit` raises `RunEvent::ExitRequested`, which is the same event the
/// close-to-tray guard refuses — so without this the guard refuses the
/// deliberate quit as well, and Quit does nothing at all. The flag is what tells
/// the two apart: a close asking to end the app, and the app ending itself.
///
/// A process-wide static rather than managed state, because it is read from the
/// run-event closure, which holds an `&AppHandle` but must answer even while the
/// app is being torn down and its state dropped.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// Whether [`quit`] has been called. Read by the run-event handler in `lib.rs`.
pub fn quit_requested() -> bool {
    QUITTING.load(Ordering::Relaxed)
}

/// Serializes mini-player transitions.
///
/// Two can now be in flight at once — the title bar's command and the tray's
/// thread both run off the main thread — and without this both would look for
/// the window, neither would find it, and both would ask for one. The second
/// build fails with the label already taken, and the size the user picked last
/// is the one that loses. Held for the length of a transition, which is a few
/// window calls; the second then finds the window the first built and resizes
/// it, which is what it would have done anyway.
static TRANSITION: Mutex<()> = Mutex::new(());

/// Which of the two windows the user is in, as managed state.
///
/// Not inferred from visibility, because the one moment it is asked —
/// [`show_main`], coming back from the tray — is the moment when *neither*
/// window is visible and the question cannot be answered that way. Inferring it
/// from "the mini window exists and the main one is hidden" gets the first case
/// right and the second wrong: someone who used the mini player, went back to
/// the full window, and then closed to the tray would be handed the mini player
/// again, because the mini window is kept rather than destroyed.
#[derive(Default)]
pub struct MiniActive(AtomicBool);

impl MiniActive {
    fn set(app: &AppHandle, active: bool) {
        if let Some(state) = app.try_state::<MiniActive>() {
            state.0.store(active, Ordering::Relaxed);
        }
    }

    fn get(app: &AppHandle) -> bool {
        app.try_state::<MiniActive>().is_some_and(|s| s.0.load(Ordering::Relaxed))
    }
}

/// Logical size of each mini-player mode, in CSS pixels.
///
/// The one place these numbers exist. They are logical rather than physical so
/// the mini player is the same apparent size on a 150%-scaled display as on a
/// 100% one — a 220px square asked for in physical pixels would be a 147px
/// square to the eye, which is smaller than its own transport keys.
pub const fn mini_size(mode: MiniModeId) -> (f64, f64) {
    match mode {
        MiniModeId::SquareSm => (220.0, 220.0),
        MiniModeId::SquareMd => (320.0, 320.0),
        MiniModeId::Footer => (420.0, 96.0),
        MiniModeId::FooterSm => (280.0, 72.0),
    }
}

/// Switch to the mini player at `mode`, hiding the full window.
///
/// **Not to be called on the main thread.** The first call builds the window,
/// and [`build_mini`] blocks until the event loop has built it — from the thread
/// running that loop, which is where Tauri puts a synchronous command and a menu
/// handler, that is a deadlock and a frozen app. [`choose_mini`] is the entry
/// point callers should use; [`choose_mini_detached`] is the one for a
/// main-thread callback.
///
/// The window is built on first use rather than declared in `tauri.conf.json`:
/// a second webview costs memory for as long as it exists, and someone who
/// never opens the mini player should never pay for one. Afterwards it is
/// resized and shown again rather than rebuilt, because rebuilding would pay the
/// webview's startup — and a blank frame — on every switch between sizes.
pub fn enter_mini(app: &AppHandle, mode: MiniModeId) -> Result<(), String> {
    let _transition = TRANSITION.lock();
    let (w, h) = mini_size(mode);

    let window = match app.get_webview_window(MINI) {
        Some(window) => {
            window.set_size(LogicalSize::new(w, h)).map_err(|e| e.to_string())?;
            window
        }
        None => build_mini(app, w, h)?,
    };

    place_mini(app, &window);
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())?;

    // The window is resized, not reloaded, so its document has to be told which
    // layout it is now. A window that has just been built reads the mode from
    // the settings instead — `choose_mini` stores it before calling here, so
    // the first paint is already right and this emit is simply early.
    if let Err(e) = app.emit_to(MINI, crate::MINI_MODE_EVENT, mode) {
        tracing::warn!(error = %e, "could not tell the mini player its size");
    }

    // After the mini player is up, so the screen is never empty of Auvyrix
    // between the two.
    if let Some(main) = app.get_webview_window(MAIN) {
        if let Err(e) = main.hide() {
            tracing::warn!(error = %e, "could not hide the main window");
        }
    }

    MiniActive::set(app, true);
    tracing::debug!(?mode, w, h, "mini player shown");
    Ok(())
}

/// Remember `mode` and switch to the mini player at it.
///
/// The one place "the user picked a size" is carried out, so the title bar's
/// menu and the tray's cannot disagree about whether the choice is persisted —
/// the title bar reaches it through `commands::window_enter_mini`, the tray
/// through [`choose_mini_detached`].
///
/// Same thread rule as [`enter_mini`]: not on the main thread.
pub fn choose_mini(app: &AppHandle, mode: MiniModeId) -> Result<(), String> {
    settings::store_mini_mode(app, mode);
    enter_mini(app, mode)
}

/// [`choose_mini`] from a caller that is itself on the main thread.
///
/// A tray menu handler runs on the thread that owns the message loop — exactly
/// the thread that may not wait for a webview to be built — and unlike a command
/// it cannot be made `async`. So it hands the switch to a thread of its own and
/// returns. A failure has nowhere to be reported to but the log; a click on a
/// tray menu has no return value.
pub fn choose_mini_detached(app: &AppHandle, mode: MiniModeId) {
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("auvyrix-mini-open".into()).spawn(move || {
        if let Err(e) = choose_mini(&app, mode) {
            tracing::warn!(error = %e, "could not open the mini player");
        }
    });

    if let Err(e) = spawned {
        tracing::warn!(error = %e, "could not spawn a thread to open the mini player");
    }
}

/// Back to the full window, hiding the mini player.
pub fn exit_mini(app: &AppHandle) -> Result<(), String> {
    let main = app.get_webview_window(MAIN).ok_or("no main window")?;

    // Shown before the mini player is hidden, for the same reason as above.
    main.show().map_err(|e| e.to_string())?;
    // A window hidden while minimized comes back minimized.
    let _ = main.unminimize();
    main.set_focus().map_err(|e| e.to_string())?;

    if let Some(mini) = app.get_webview_window(MINI) {
        remember_mini_position(app, &mini);
        if let Err(e) = mini.hide() {
            tracing::warn!(error = %e, "could not hide the mini player");
        }
    }
    MiniActive::set(app, false);
    Ok(())
}

/// Bring Auvyrix back from the tray — the tray's left click, its "Show" item,
/// and a second launch of the shortcut all land here.
///
/// Restores whichever window the user was last in: someone who closed the app
/// while in the mini player gets the mini player back, not a full window they
/// did not ask for.
pub fn show_main(app: &AppHandle) {
    let mini = app.get_webview_window(MINI);
    let main = app.get_webview_window(MAIN);

    // Which window, from the recorded mode rather than from what is visible:
    // coming back from the tray, nothing is.
    let target = match (MiniActive::get(app), &mini) {
        (true, Some(window)) => Some(window.clone()),
        _ => main.clone().or_else(|| mini.clone()),
    };

    let Some(window) = target else {
        tracing::warn!("nothing to show: no windows exist");
        return;
    };

    let _ = window.show();
    let _ = window.unminimize();
    if let Err(e) = window.set_focus() {
        tracing::warn!(error = %e, "could not focus the window");
    }
}

/// Hide every window and leave the app running in the tray.
///
/// Playback is untouched: the engine is its own thread and owns its stream, and
/// nothing in `audio/` has ever held a window handle.
pub fn hide_to_tray(app: &AppHandle) {
    if let Some(mini) = app.get_webview_window(MINI) {
        if mini.is_visible().unwrap_or(false) {
            remember_mini_position(app, &mini);
        }
        let _ = mini.hide();
    }
    if let Some(main) = app.get_webview_window(MAIN) {
        let _ = main.hide();
    }
    tracing::debug!("hidden to tray; playback continues");
}

/// The one real-exit path.
///
/// Goes through `app.exit` rather than closing windows, so `RunEvent::Exit` in
/// `lib.rs` still runs and the library's write-ahead log is still checkpointed.
/// Closing the windows instead would be caught by the close-to-tray handler and
/// merely hide them.
pub fn quit(app: &AppHandle) {
    if let Some(mini) = app.get_webview_window(MINI) {
        if mini.is_visible().unwrap_or(false) {
            remember_mini_position(app, &mini);
        }
    }
    // Before `exit`, not after: the event it raises is handled synchronously on
    // this thread, and the handler reads this flag.
    QUITTING.store(true, Ordering::Relaxed);
    tracing::info!("quitting");
    app.exit(0);
}

/// Build the mini window.
///
/// `visible(false)` and a `show()` from the caller, so the window is positioned
/// before it is ever painted — built visible, it appears wherever the window
/// manager first put it and then jumps.
///
/// No `effects::apply` here. The mini player's surface is the cover art, so it
/// has nothing to show through a Mica backing, and the status that call records
/// in managed state describes the main window.
///
/// `shadow(false)` is not cosmetic. On Windows an undecorated window with the
/// shadow left on is given a 1px white border and, on Windows 11, corners
/// rounded at the system's own radius — see the `shadow` field in Tauri's
/// window config. The mini player rounds its surface itself, at `--r-lg`, which
/// is the larger radius, so what was left over between the two was a white
/// wedge in each of the four corners, in all four sizes. With the shadow off
/// the window is exactly its client area and the corners outside the CSS radius
/// are genuinely transparent. Nothing is lost by it here: the drop shadow is
/// the only other thing the flag buys, and this window is `resizable(false)`,
/// so the undecorated-resize handler that reads the same flag has no work to
/// do either.
fn build_mini(app: &AppHandle, w: f64, h: f64) -> Result<WebviewWindow, String> {
    WebviewWindowBuilder::new(app, MINI, WebviewUrl::App("mini.html".into()))
        .title("Auvyrix")
        .inner_size(w, h)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        // Off the taskbar: the mini player is already above everything, and a
        // second Auvyrix button beside the hidden main window's absent one
        // reads as two copies of the app.
        .skip_taskbar(true)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())
}

/// Put the mini window where it was last left, or in the corner on first use.
fn place_mini(app: &AppHandle, window: &WebviewWindow) {
    let stored = {
        let state = app.state::<Mutex<Settings>>();
        let saved = state.lock().window;
        // Checked here rather than in `settings::load`, which is deliberately
        // pure and has no app handle to ask about monitors — and the monitors
        // can change between launch and the moment the window is placed.
        saved.sanitized_for(&monitor_areas(app))
    };

    if let (Some(x), Some(y)) = (stored.mini_x, stored.mini_y) {
        if let Err(e) = window.set_position(PhysicalPosition::new(x, y)) {
            tracing::warn!(error = %e, "could not restore the mini-player position");
        }
        return;
    }

    // First use: the bottom-right of the primary monitor, inset by a margin —
    // the place a small always-on-top window is least in the way. The vertical
    // inset is larger because the taskbar is usually along the bottom edge and
    // `size()` is the whole monitor, not its work area.
    const MARGIN: i32 = 24;
    const BOTTOM_MARGIN: i32 = 96;
    let Ok(Some(monitor)) = app.primary_monitor() else { return };
    let Ok(size) = window.outer_size() else { return };
    let (origin, area) = (*monitor.position(), *monitor.size());
    let x = origin.x + area.width as i32 - size.width as i32 - MARGIN;
    let y = origin.y + area.height as i32 - size.height as i32 - BOTTOM_MARGIN;
    let _ = window.set_position(PhysicalPosition::new(x.max(origin.x), y.max(origin.y)));
}

/// Record where the mini window is, so the next session opens it there.
///
/// Read and written when the window is hidden rather than on every `Moved`
/// event: the settings file is rewritten atomically on each save, and a drag
/// across the screen would otherwise rewrite it a few hundred times.
fn remember_mini_position(app: &AppHandle, window: &WebviewWindow) {
    let Ok(position) = window.outer_position() else { return };

    let snapshot = {
        let state = app.state::<Mutex<Settings>>();
        let mut settings = state.lock();
        if settings.window.mini_x == Some(position.x) && settings.window.mini_y == Some(position.y)
        {
            return;
        }
        settings.window.mini_x = Some(position.x);
        settings.window.mini_y = Some(position.y);
        settings.clone()
    };

    if let Err(e) = settings::save(app, &snapshot) {
        tracing::warn!(error = %e, "could not persist the mini-player position");
    }
}

/// Every attached monitor as `(x, y, width, height)` in physical pixels.
///
/// An empty vector means enumeration failed, which
/// [`settings::WindowSettings::sanitized_for`] treats as "no evidence" rather
/// than "no monitors".
fn monitor_areas(app: &AppHandle) -> Vec<(i32, i32, u32, u32)> {
    match app.available_monitors() {
        Ok(monitors) => monitors
            .iter()
            .map(|m| {
                let (p, s) = (m.position(), m.size());
                (p.x, p.y, s.width, s.height)
            })
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "could not enumerate monitors");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes are a contract with the CSS: `MiniPlayer.svelte` lays each mode
    /// out for exactly these dimensions, so a change here without a change there
    /// is either a layout that overflows or a window with empty space in it.
    #[test]
    fn every_mini_mode_has_its_documented_size() {
        assert_eq!(mini_size(MiniModeId::SquareSm), (220.0, 220.0));
        assert_eq!(mini_size(MiniModeId::SquareMd), (320.0, 320.0));
        assert_eq!(mini_size(MiniModeId::Footer), (420.0, 96.0));
        assert_eq!(mini_size(MiniModeId::FooterSm), (280.0, 72.0));
    }

    /// The squares are square and the footers are strips — the properties each
    /// layout assumes about the window it is drawn into.
    #[test]
    fn mini_sizes_are_shaped_as_their_names_say() {
        for mode in [MiniModeId::SquareSm, MiniModeId::SquareMd] {
            let (w, h) = mini_size(mode);
            assert_eq!(w, h, "{mode:?} is not square");
        }
        for mode in [MiniModeId::Footer, MiniModeId::FooterSm] {
            let (w, h) = mini_size(mode);
            assert!(w > h * 2.0, "{mode:?} is not a strip: {w}x{h}");
        }
    }
}
