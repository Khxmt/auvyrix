//! The Windows now-playing overlay and the media keys routed through it.
//!
//! `SystemMediaTransportControls` (SMTC) is what Windows 10/11 draws in the
//! media flyout, the lock screen and the taskbar's thumbnail controls, and it
//! is also how hardware media keys reach an application: Windows sends
//! `ButtonPressed` to the active session rather than on a per-window basis, so
//! the key works while Auvyrix is hidden in the tray and another window has
//! focus. That is why this module is the whole of "global media keys" — there
//! is no low-level hook and no `RegisterHotKey`, both of which would steal the
//! key from whichever player is actually the active session.
//!
//! Threading follows the tray's rule. `GetForWindow` and every SMTC write run
//! on the UI thread: the object is obtained in `setup`, and updates from the
//! state pump hop across with `run_on_main_thread`. The button handler runs on
//! whichever thread Windows delivers the event on, and only sends to the
//! engine or steps the queue, both of which are channel or mutex operations —
//! never a WinRT call back into the object.
//!
//! What the overlay is told: title, artist, album, playback status, and the
//! track's timeline (position and length). Artwork is not attached — the
//! updater wants a WinRT stream reference built from a `StorageFile`, and the
//! cache is a plain path this module does not open. The overlay therefore
//! shows the app icon tile, which is a gap rather than a claim.

use crate::audio::engine::EngineSnapshot;
use crate::audio::engine::PlayState;
use tauri::AppHandle;

#[cfg(windows)]
use crate::audio::engine::{Engine, EngineCommand};
#[cfg(windows)]
use tauri::Manager;

/// The SMTC object, created on the UI thread at startup and held for the
/// session. Managed state; a failure to create it is reported and survived,
/// like the tray icon.
pub struct MediaControls {
    #[cfg(windows)]
    smtc: windows::Media::SystemMediaTransportControls,
}

/// The part of a snapshot the overlay shows, compared by the state pump to
/// skip unchanged ticks — the same idea as `tray_facts` in `lib.rs`.
#[derive(Debug, PartialEq, Eq)]
pub struct NowPlaying<'a> {
    pub path: Option<&'a str>,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub state: PlayState,
}

/// Pick the overlay's facts out of an engine snapshot.
pub fn now_playing(snapshot: &EngineSnapshot) -> NowPlaying<'_> {
    match snapshot.track.as_ref() {
        Some(track) => NowPlaying {
            path: Some(&track.path),
            title: &track.title,
            artist: &track.artist,
            album: &track.album,
            state: snapshot.state,
        },
        None => NowPlaying { path: None, title: "", artist: "", album: "", state: snapshot.state },
    }
}

/// Seconds as a WinRT `TimeSpan` (100 ns ticks). Nonsense becomes zero rather
/// than a wrapped negative duration.
fn ticks(seconds: f64) -> i64 {
    if !seconds.is_finite() || seconds <= 0.0 {
        return 0;
    }
    (seconds * 10_000_000.0).min(i64::MAX as f64) as i64
}

/// Owned copy of the overlay facts for the hop to the UI thread.
#[cfg(windows)]
struct OwnedFacts {
    has_track: bool,
    title: String,
    artist: String,
    album: String,
    state: PlayState,
    position: f64,
    duration: f64,
}

/// Create the SMTC session for the main window.
///
/// Called once from `setup`, on the UI thread. Errors are strings so the
/// caller can warn and keep running: an app that refuses to start because the
/// shell overlay is unavailable would be worse than one without it.
#[cfg(windows)]
pub fn build(app: &AppHandle) -> Result<MediaControls, String> {
    use windows::core::factory;
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        SystemMediaTransportControls, SystemMediaTransportControlsButtonPressedEventArgs,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;

    let window = app.get_webview_window("main").ok_or("no main window to anchor SMTC to")?;
    let raw = window.hwnd().map_err(|e| format!("main window has no handle: {e}"))?;
    let hwnd = HWND(raw.0);

    let interop: ISystemMediaTransportControlsInterop =
        factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()
            .map_err(|e| format!("SMTC interop factory unavailable: {e}"))?;
    // SAFETY: `hwnd` is the main window's live handle and this runs in `setup`
    // on the UI thread, the apartment `GetForWindow` requires.
    let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd) }
        .map_err(|e| format!("SMTC GetForWindow failed: {e}"))?;

    smtc.SetIsEnabled(true).map_err(|e| format!("SMTC enable failed: {e}"))?;
    for result in [
        smtc.SetIsPlayEnabled(true),
        smtc.SetIsPauseEnabled(true),
        smtc.SetIsStopEnabled(true),
        smtc.SetIsNextEnabled(true),
        smtc.SetIsPreviousEnabled(true),
    ] {
        result.map_err(|e| format!("SMTC transport button setup failed: {e}"))?;
    }

    let handle = app.clone();
    let pressed = TypedEventHandler::<
        SystemMediaTransportControls,
        SystemMediaTransportControlsButtonPressedEventArgs,
    >::new(move |_sender, args| {
        if let Some(args) = args.as_ref() {
            match args.Button() {
                Ok(button) => on_button(&handle, button),
                Err(e) => tracing::warn!(error = %e, "SMTC button event without a button"),
            }
        }
        Ok(())
    });
    smtc.ButtonPressed(&pressed).map_err(|e| format!("SMTC button handler failed: {e}"))?;

    tracing::info!("media overlay active");
    Ok(MediaControls { smtc })
}

/// No SMTC outside Windows; the caller warns and continues.
#[cfg(not(windows))]
pub fn build(_app: &AppHandle) -> Result<MediaControls, String> {
    Err("the media overlay is only implemented on Windows".into())
}

/// Act on a media key / overlay button.
#[cfg(windows)]
fn on_button(app: &AppHandle, button: windows::Media::SystemMediaTransportControlsButton) {
    use windows::Media::SystemMediaTransportControlsButton as Button;

    if button == Button::Play {
        send(app, EngineCommand::Play);
    } else if button == Button::Pause {
        send(app, EngineCommand::Pause);
    } else if button == Button::Stop {
        send(app, EngineCommand::Stop);
    } else if button == Button::Next {
        crate::commands::queue_step(app, 1);
    } else if button == Button::Previous {
        crate::commands::queue_step(app, -1);
    }
}

/// Send one engine command from an OS callback, logging rather than failing:
/// a media key has nowhere to report an error to.
#[cfg(windows)]
fn send(app: &AppHandle, command: EngineCommand) {
    let Some(engine) = app.try_state::<Engine>() else { return };
    if let Err(e) = engine.send(command) {
        tracing::warn!(error = %e, "media key command did not reach the engine");
    }
}

/// Push the track, status and timeline to the overlay. Called from the state
/// pump when the shown track or the transport state changes.
pub fn update(app: &AppHandle, snapshot: &EngineSnapshot) {
    #[cfg(windows)]
    {
        if app.try_state::<MediaControls>().is_none() {
            return;
        }
        let facts = match snapshot.track.as_ref() {
            Some(track) => OwnedFacts {
                has_track: true,
                title: track.title.clone(),
                artist: track.artist.clone(),
                album: track.album.clone(),
                state: snapshot.state,
                position: snapshot.position,
                duration: snapshot.duration,
            },
            None => OwnedFacts {
                has_track: false,
                title: String::new(),
                artist: String::new(),
                album: String::new(),
                state: snapshot.state,
                position: snapshot.position,
                duration: snapshot.duration,
            },
        };

        let handle = app.clone();
        let result = app.run_on_main_thread(move || {
            let Some(media) = handle.try_state::<MediaControls>() else { return };
            if let Err(e) = media.publish(&facts) {
                tracing::warn!(error = %e, "could not update the media overlay");
            }
        });
        if let Err(e) = result {
            tracing::warn!(error = %e, "could not reach the main thread to update the media overlay");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (app, snapshot);
    }
}

/// Re-sync the overlay's scrubber with the engine's position. Called about
/// once a second while playing: Windows extrapolates from the last timeline it
/// was given, so a seek would otherwise stay wrong until the next track.
pub fn update_timeline(app: &AppHandle, snapshot: &EngineSnapshot) {
    #[cfg(windows)]
    {
        if snapshot.duration <= 0.0 || app.try_state::<MediaControls>().is_none() {
            return;
        }
        let position = snapshot.position;
        let duration = snapshot.duration;
        let handle = app.clone();
        let result = app.run_on_main_thread(move || {
            let Some(media) = handle.try_state::<MediaControls>() else { return };
            if let Err(e) = media.set_timeline(position, duration) {
                tracing::warn!(error = %e, "could not update the media overlay timeline");
            }
        });
        if let Err(e) = result {
            tracing::warn!(error = %e, "could not reach the main thread to update the media overlay");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (app, snapshot);
    }
}

#[cfg(windows)]
impl MediaControls {
    fn publish(&self, facts: &OwnedFacts) -> windows::core::Result<()> {
        use windows::core::HSTRING;
        use windows::Media::{MediaPlaybackType, SystemMediaTransportControlsTimelineProperties};

        let status = playback_status(facts.state);
        self.smtc.SetPlaybackStatus(status)?;

        let updater = self.smtc.DisplayUpdater()?;
        if facts.has_track {
            updater.SetType(MediaPlaybackType::Music)?;
            let music = updater.MusicProperties()?;
            music.SetTitle(&HSTRING::from(facts.title.as_str()))?;
            music.SetArtist(&HSTRING::from(facts.artist.as_str()))?;
            music.SetAlbumTitle(&HSTRING::from(facts.album.as_str()))?;
        } else {
            updater.ClearAll()?;
        }
        updater.Update()?;

        if facts.duration > 0.0 {
            let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
            write_timeline(&self.smtc, &timeline, facts.position, facts.duration)?;
        }
        Ok(())
    }

    fn set_timeline(&self, position: f64, duration: f64) -> windows::core::Result<()> {
        use windows::Media::SystemMediaTransportControlsTimelineProperties;

        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
        write_timeline(&self.smtc, &timeline, position, duration)
    }
}

#[cfg(windows)]
fn write_timeline(
    smtc: &windows::Media::SystemMediaTransportControls,
    timeline: &windows::Media::SystemMediaTransportControlsTimelineProperties,
    position: f64,
    duration: f64,
) -> windows::core::Result<()> {
    use windows::Foundation::TimeSpan;

    let end = TimeSpan { Duration: ticks(duration) };
    timeline.SetStartTime(TimeSpan { Duration: 0 })?;
    timeline.SetMinSeekTime(TimeSpan { Duration: 0 })?;
    timeline.SetEndTime(end)?;
    timeline.SetMaxSeekTime(end)?;
    timeline.SetPosition(TimeSpan { Duration: ticks(position.clamp(0.0, duration)) })?;
    smtc.UpdateTimelineProperties(timeline)
}

#[cfg(windows)]
fn playback_status(state: PlayState) -> windows::Media::MediaPlaybackStatus {
    use windows::Media::MediaPlaybackStatus as Status;

    match state {
        PlayState::Playing => Status::Playing,
        PlayState::Paused => Status::Paused,
        PlayState::Stopped => Status::Stopped,
        // Not playing yet, or a stream waiting for the network. Neither
        // playing nor stopped is true, and there is a word for that.
        PlayState::Buffering => Status::Changing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::engine::TrackSnapshot;

    fn track(title: &str) -> TrackSnapshot {
        TrackSnapshot {
            path: format!("C:\\Music\\{title}.flac"),
            title: title.to_string(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration: 200.0,
            sample_rate: 44_100,
            bit_depth: 16,
            codec: "flac".into(),
            bitrate_kbps: 1002,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
        }
    }

    fn snapshot(state: PlayState, track: Option<TrackSnapshot>) -> EngineSnapshot {
        EngineSnapshot {
            state,
            position: 12.5,
            duration: 200.0,
            volume: 0.75,
            bit_perfect: false,
            bit_perfect_blockers: Vec::new(),
            device_rate: 44_100,
            device_bits: 16,
            exclusive: false,
            device_name: Some("Headphones".into()),
            replay_gain_db: None,
            peak: [0.0; 2],
            stream: None,
            track,
            advances: 0,
            stopped_by_request: false,
        }
    }

    #[test]
    fn the_overlay_facts_follow_the_track_and_the_transport_state() {
        let playing = snapshot(PlayState::Playing, Some(track("One")));
        let facts = now_playing(&playing);
        assert_eq!(facts.path, Some("C:\\Music\\One.flac"));
        assert_eq!(facts.title, "One");
        assert_eq!(facts.artist, "Artist");
        assert_eq!(facts.album, "Album");
        assert_eq!(facts.state, PlayState::Playing);

        // A pause changes the facts; a position move does not — the pump
        // re-syncs the timeline on its own slower cadence instead.
        let paused = snapshot(PlayState::Paused, Some(track("One")));
        assert_ne!(now_playing(&playing), now_playing(&paused));

        let mut moved = snapshot(PlayState::Playing, Some(track("One")));
        moved.position = 55.0;
        assert_eq!(now_playing(&playing), now_playing(&moved));

        // A different track with the same tags still differs by path.
        let other = snapshot(PlayState::Playing, Some(track("One")));
        let mut other_path = other.clone();
        if let Some(t) = other_path.track.as_mut() {
            t.path = "C:\\Music\\Elsewhere\\One.flac".into();
        }
        assert_ne!(now_playing(&other), now_playing(&other_path));

        let stopped = snapshot(PlayState::Stopped, None);
        let none = now_playing(&stopped);
        assert_eq!(none.path, None);
        assert_eq!(none.title, "");
        assert_eq!(none.state, PlayState::Stopped);
    }

    #[test]
    fn timeline_ticks_are_100ns_units_and_never_wrap() {
        assert_eq!(ticks(0.0), 0);
        assert_eq!(ticks(1.0), 10_000_000);
        assert_eq!(ticks(200.5), 2_005_000_000);
        assert_eq!(ticks(-5.0), 0);
        assert_eq!(ticks(f64::NAN), 0);
        assert_eq!(ticks(f64::INFINITY), 0);
        assert_eq!(ticks(1e300), i64::MAX);
    }
}
