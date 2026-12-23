//! Audio files handed to Auvyrix by Windows.
//!
//! Two routes deliver a path: launching the exe with a file — Explorer's
//! "Open with", a double-click once the installer has registered the
//! association — arrives in `std::env::args_os`, and a file passed to an
//! already-running instance arrives in the single-instance plugin's callback
//! for the second process. Both go through [`open_from_args`], so the two
//! routes behave identically.
//!
//! Only extensions the decoder can actually open are accepted —
//! `library::is_audio`, the same list the scanner uses. Everything else in
//! argv (the exe path, Windows switches, stray words) is dropped rather than
//! handed to the engine to fail on.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// Show `folder` in Explorer.
///
/// Only a folder: the shell would run a program handed to it the same way.
pub(crate) fn open_folder(folder: &Path) -> Result<(), String> {
    if !folder.is_dir() {
        return Err("The folder does not exist yet".into());
    }
    shell_open(folder.as_os_str(), "Windows could not open the folder")
}

/// Open `url` in the default browser.
///
/// HTTPS only, and only ever an address this app built: the shell opens
/// programs as readily as pages.
pub(crate) fn open_in_browser(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("not a web address".into());
    }
    shell_open(url.as_ref(), "Windows could not open the browser")
}

/// Have the shell open something that a caller has already judged safe.
fn shell_open(target: &std::ffi::OsStr, failed: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;

        use windows::core::{w, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let wide: Vec<u16> = target.encode_wide().chain([0]).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call, the verb is a
        // static string, and every other pointer is null, which the call allows.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // Above 32 is success, by the call's own definition.
        if result.0 as isize <= 32 {
            return Err(failed.into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        Err(failed.into())
    }
}

/// The audio files among `args`, resolved against `cwd`, deduplicated and kept
/// in the order they arrived.
pub(crate) fn audio_paths<I, S>(args: I, cwd: &Path) -> Vec<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut out: Vec<PathBuf> = Vec::new();
    for arg in args {
        let arg = arg.as_ref();
        if arg.is_empty() {
            continue;
        }
        let path = Path::new(arg);
        if !crate::library::is_audio(path) {
            continue;
        }
        let resolved = if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) };
        if resolved.is_file() && !out.contains(&resolved) {
            out.push(resolved);
        }
    }
    out
}

/// Play whatever audio files are in `args`. Returns `true` when at least one
/// file was handed over — the single-instance callback uses it only to log,
/// the window is shown either way.
pub(crate) fn open_from_args<I, S>(app: &AppHandle, args: I, cwd: &Path) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let paths = audio_paths(args, cwd);
    if paths.is_empty() {
        return false;
    }
    tracing::info!(count = paths.len(), "opening audio files handed to the app");
    match crate::commands::play_paths(app, &paths) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(error = %e, "could not play the files handed to the app");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_existing_decodable_audio_files_survive() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let flac = root.join("song.flac");
        let mp3 = root.join("sub").join("other.MP3");
        let notes = root.join("notes.txt");
        let missing = root.join("gone.wav");
        let folder = root.join("folder.flac");
        std::fs::create_dir_all(mp3.parent().expect("sub dir")).expect("create sub dir");
        std::fs::create_dir_all(&folder).expect("create decoy folder");
        std::fs::write(&flac, b"x").expect("write flac");
        std::fs::write(&mp3, b"x").expect("write mp3");
        std::fs::write(&notes, b"x").expect("write notes");

        let args = vec![
            root.join("auvyrix.exe").to_string_lossy().into_owned(),
            "--flag".to_string(),
            flac.to_string_lossy().into_owned(),
            "sub/other.MP3".to_string(),
            notes.to_string_lossy().into_owned(),
            missing.to_string_lossy().into_owned(),
            folder.to_string_lossy().into_owned(),
            flac.to_string_lossy().into_owned(),
            String::new(),
        ];

        let found = audio_paths(args, root);
        assert_eq!(found, vec![flac, mp3]);
    }

    #[test]
    fn a_command_line_with_no_audio_is_empty() {
        let dir = tempfile::tempdir().expect("temp dir");
        let found = audio_paths(["auvyrix.exe", "--minimized", "readme.md"], dir.path());
        assert!(found.is_empty());
    }
}
