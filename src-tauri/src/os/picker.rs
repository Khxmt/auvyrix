//! The shell's own file and folder pickers.
//!
//! The Folders view started out needing a path typed into a text field, which
//! is a reasonable way to reach a folder you can already spell and a hopeless
//! way to find one. This is `IFileOpenDialog` — the dialog Explorer itself
//! uses, so it brings the places sidebar, the recent list, network locations
//! and the address bar with it rather than reimplementing any of them. The
//! same dialog, without `FOS_PICKFOLDERS`, picks a file (a playlist to
//! import); `IFileSaveDialog` picks where a playlist is written.
//!
//! Thread affinity, same as `effects`: these are COM objects and `Show` runs
//! a nested modal message loop, so this belongs on the main thread. The
//! Tauri commands wrapping them are therefore **synchronous** — Tauri runs
//! sync handlers on the main thread and async ones on the runtime's pool, and
//! a dialog shown off the main thread is a hang waiting to happen.
//!
//! Picking anything grants nothing. The result is a string handed back to
//! the page; it becomes usable only if the page then asks a command to read
//! or write it, and those commands validate what they are given.

/// Balances the `CoInitializeEx` a dialog needs.
///
/// Tauri's window already put this thread in an apartment, so initialising
/// usually answers `S_FALSE` — "already initialised". That still counts as a
/// reference and has to be balanced, which is what `owned` tracks.
/// `RPC_E_CHANGED_MODE` means the thread is in the *other* apartment model;
/// the dialog works there too, and uninitialising would be wrong.
#[cfg(windows)]
struct ComApartment(bool);

#[cfg(windows)]
impl ComApartment {
    fn new() -> Self {
        use windows::Win32::Foundation::{S_FALSE, S_OK};
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: no arguments, no pointers; the balance is in Drop.
        let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(init == S_OK || init == S_FALSE)
    }
}

#[cfg(windows)]
impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            use windows::Win32::System::Com::CoUninitialize;
            // SAFETY: balances the successful initialisation in `new`.
            unsafe { CoUninitialize() };
        }
    }
}

/// Show the folder picker, starting at `initial` when it names a real
/// directory, owned by the window `owner` identifies.
///
/// `owner` is the app window's `HWND` as a plain integer, so the signature says
/// the same thing on every target. Passing it is what makes the dialog modal to
/// Auvyrix rather than a second top-level window that can be lost behind it.
///
/// `Ok(None)` is a cancelled dialog, which is an outcome rather than an error —
/// the view must not show a red banner because the user changed their mind.
#[cfg(windows)]
pub fn pick_folder(initial: Option<&str>, owner: Option<isize>) -> Result<Option<String>, String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM,
        FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    let _apartment = ComApartment::new();

    // SAFETY: every call below is on the apartment initialised above, and
    // every pointer handed to Windows outlives the call it is passed to.
    unsafe {
        let dialog: windows::Win32::UI::Shell::IFileOpenDialog =
            windows::Win32::System::Com::CoCreateInstance(
                &FileOpenDialog,
                None,
                windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| format!("the folder picker could not be created: {e}"))?;

        // `FORCEFILESYSTEM` keeps the answer a real path: without it the
        // dialog will happily return a shell namespace item such as a
        // library or a phone over MTP, which has no path to list.
        dialog
            .SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .map_err(|e| format!("the folder picker refused its options: {e}"))?;

        // A starting folder is a convenience, so a bad one is ignored
        // rather than failing the dialog.
        if let Some(start) = initial.filter(|p| !p.is_empty()) {
            let wide = HSTRING::from(start);
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }

        // Owned by the app's window, so the dialog cannot end up behind it.
        // A null `HWND` is "no owner", which is what Windows expects when
        // there is no window to parent to.
        let hwnd = HWND(owner.unwrap_or(0) as *mut core::ffi::c_void);
        if dialog.Show(Some(hwnd)).is_err() {
            // The only failure worth distinguishing is cancellation, and
            // every other one reaches the user as "no folder chosen"
            // anyway: the dialog itself reported whatever went wrong.
            return Ok(None);
        }

        let item =
            dialog.GetResult().map_err(|e| format!("the folder picker returned nothing: {e}"))?;
        let wide = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| format!("the chosen item has no path: {e}"))?;
        let path = wide.to_string().map_err(|e| format!("the chosen path is not text: {e}"))?;
        windows::Win32::System::Com::CoTaskMemFree(Some(wide.0 as *const _));

        Ok(Some(path))
    }
}

/// Show the file picker over the playlist formats, starting at `initial`
/// when it names a real directory. Same contract as [`pick_folder`].
#[cfg(windows)]
pub fn pick_file(initial: Option<&str>, owner: Option<isize>) -> Result<Option<String>, String> {
    use windows::core::w;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    let filters = [
        COMDLG_FILTERSPEC {
            pszName: w!("Playlists (*.m3u; *.m3u8; *.pls)"),
            pszSpec: w!("*.m3u;*.m3u8;*.pls"),
        },
        COMDLG_FILTERSPEC { pszName: w!("All files (*.*)"), pszSpec: w!("*.*") },
    ];
    pick_file_filtered(initial, owner, &filters)
}

/// Show the file picker over the picture formats the tag editor can embed as
/// cover art. Same contract as [`pick_file`]; the chosen file is validated
/// again (size, decodability) by the command that embeds it.
#[cfg(windows)]
pub fn pick_image_file(
    initial: Option<&str>,
    owner: Option<isize>,
) -> Result<Option<String>, String> {
    use windows::core::w;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    let filters = [
        COMDLG_FILTERSPEC {
            pszName: w!("Images (*.jpg; *.jpeg; *.png; *.webp; *.bmp)"),
            pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp;*.bmp"),
        },
        COMDLG_FILTERSPEC { pszName: w!("All files (*.*)"), pszSpec: w!("*.*") },
    ];
    pick_file_filtered(initial, owner, &filters)
}

/// Show the file picker over the lyric formats the lyrics editor can import
/// — LRC (plain and word-timed/karaoke), KRC, SRT and plain text. Same
/// contract as [`pick_file`]; the chosen file is validated again (extension
/// and size) by the command that reads it.
#[cfg(windows)]
pub fn pick_lyrics_file(
    initial: Option<&str>,
    owner: Option<isize>,
) -> Result<Option<String>, String> {
    use windows::core::w;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    let filters = [
        COMDLG_FILTERSPEC {
            pszName: w!("Lyrics (*.lrc; *.krc; *.srt; *.txt)"),
            pszSpec: w!("*.lrc;*.krc;*.srt;*.txt"),
        },
        COMDLG_FILTERSPEC { pszName: w!("All files (*.*)"), pszSpec: w!("*.*") },
    ];
    pick_file_filtered(initial, owner, &filters)
}

/// The shared file picker behind [`pick_file`], [`pick_image_file`] and
/// [`pick_lyrics_file`].
#[cfg(windows)]
fn pick_file_filtered(
    initial: Option<&str>,
    owner: Option<isize>,
    filters: &[windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC],
) -> Result<Option<String>, String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM,
        FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH,
    };

    let _apartment = ComApartment::new();

    // SAFETY: every call below is on the apartment initialised above, and
    // every pointer handed to Windows outlives the call it is passed to.
    // The filter strings are string literals, which outlive the call.
    unsafe {
        let dialog: windows::Win32::UI::Shell::IFileOpenDialog =
            windows::Win32::System::Com::CoCreateInstance(
                &FileOpenDialog,
                None,
                windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| format!("the file picker could not be created: {e}"))?;

        dialog
            .SetOptions(FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .map_err(|e| format!("the file picker refused its options: {e}"))?;

        let _ = dialog.SetFileTypes(filters);

        if let Some(start) = initial.filter(|p| !p.is_empty()) {
            let wide = HSTRING::from(start);
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }

        let hwnd = HWND(owner.unwrap_or(0) as *mut core::ffi::c_void);
        if dialog.Show(Some(hwnd)).is_err() {
            return Ok(None);
        }

        let item =
            dialog.GetResult().map_err(|e| format!("the file picker returned nothing: {e}"))?;
        let wide = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| format!("the chosen item has no path: {e}"))?;
        let path = wide.to_string().map_err(|e| format!("the chosen path is not text: {e}"))?;
        windows::Win32::System::Com::CoTaskMemFree(Some(wide.0 as *const _));

        Ok(Some(path))
    }
}

/// Show the save dialog with `name` pre-filled (including its extension,
/// which is how the caller chooses m3u or pls). Same contract as the rest:
/// `Ok(None)` is the user cancelling.
#[cfg(windows)]
pub fn pick_save_file(name: &str, owner: Option<isize>) -> Result<Option<String>, String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog, SIGDN_FILESYSPATH};

    let _apartment = ComApartment::new();

    // SAFETY: every call below is on the apartment initialised above, and
    // every pointer handed to Windows outlives the call it is passed to.
    unsafe {
        let dialog: IFileSaveDialog = windows::Win32::System::Com::CoCreateInstance(
            &FileSaveDialog,
            None,
            windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
        )
        .map_err(|e| format!("the save dialog could not be created: {e}"))?;

        if !name.is_empty() {
            let wide = HSTRING::from(name);
            let _ = dialog.SetFileName(&wide);
        }

        let hwnd = HWND(owner.unwrap_or(0) as *mut core::ffi::c_void);
        if dialog.Show(Some(hwnd)).is_err() {
            return Ok(None);
        }

        let item =
            dialog.GetResult().map_err(|e| format!("the save dialog returned nothing: {e}"))?;
        let wide = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| format!("the chosen item has no path: {e}"))?;
        let path = wide.to_string().map_err(|e| format!("the chosen path is not text: {e}"))?;
        windows::Win32::System::Com::CoTaskMemFree(Some(wide.0 as *const _));

        Ok(Some(path))
    }
}

/// Non-Windows builds have no shell dialog to show.
///
/// The Folders view keeps its text field on every platform, so this is a
/// reported absence rather than a missing feature: the button is hidden when
/// the command says no.
#[cfg(not(windows))]
pub fn pick_folder(
    _initial: Option<&str>,
    _owner: Option<isize>,
) -> Result<Option<String>, String> {
    Err("the folder picker is only implemented on Windows".into())
}

/// Non-Windows builds have no shell dialog to show; see [`pick_folder`].
#[cfg(not(windows))]
pub fn pick_file(_initial: Option<&str>, _owner: Option<isize>) -> Result<Option<String>, String> {
    Err("the file picker is only implemented on Windows".into())
}

/// Non-Windows builds have no shell dialog to show; see [`pick_folder`].
#[cfg(not(windows))]
pub fn pick_save_file(_name: &str, _owner: Option<isize>) -> Result<Option<String>, String> {
    Err("the save dialog is only implemented on Windows".into())
}

/// Non-Windows builds have no shell dialog to show; see [`pick_folder`].
#[cfg(not(windows))]
pub fn pick_image_file(
    _initial: Option<&str>,
    _owner: Option<isize>,
) -> Result<Option<String>, String> {
    Err("the file picker is only implemented on Windows".into())
}

/// Non-Windows builds have no shell dialog to show; see [`pick_folder`].
#[cfg(not(windows))]
pub fn pick_lyrics_file(
    _initial: Option<&str>,
    _owner: Option<isize>,
) -> Result<Option<String>, String> {
    Err("the file picker is only implemented on Windows".into())
}

/// Whether a shell picker exists on this build, so the UI can hide a button
/// that would only ever report a failure.
pub const fn available() -> bool {
    cfg!(windows)
}
