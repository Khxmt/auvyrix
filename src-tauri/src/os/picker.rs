//! The shell's own folder picker.
//!
//! The Folders view started out needing a path typed into a text field, which
//! is a reasonable way to reach a folder you can already spell and a hopeless
//! way to find one. This is `IFileOpenDialog` with `FOS_PICKFOLDERS` — the
//! dialog Explorer itself uses, so it brings the places sidebar, the recent
//! list, network locations and the address bar with it rather than
//! reimplementing any of them.
//!
//! Thread affinity, same as `effects`: `IFileOpenDialog` is a COM object and
//! `Show` runs a nested modal message loop, so this belongs on the main thread.
//! The Tauri command wrapping it is therefore **synchronous** — Tauri runs sync
//! handlers on the main thread and async ones on the runtime's pool, and a
//! dialog shown off the main thread is a hang waiting to happen.
//!
//! Picking a folder grants nothing. The result is a string handed back to the
//! page; it becomes readable only if the page then asks `library_add_folder`,
//! which is the one command that widens the asset-protocol scope.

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
    use windows::Win32::Foundation::{HWND, S_FALSE, S_OK};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    // Tauri's window already put this thread in an apartment, so this usually
    // answers `S_FALSE` — "already initialised". That still counts as a
    // reference and has to be balanced, which is what `owned` tracks.
    // `RPC_E_CHANGED_MODE` means the thread is in the *other* apartment model;
    // the dialog works there too, and uninitialising would be wrong.
    // SAFETY: COM calls on the thread that owns the window, balanced below.
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let owned = init == S_OK || init == S_FALSE;

    let result = (|| -> Result<Option<String>, String> {
        // SAFETY: every call below is on the apartment initialised above, and
        // every pointer handed to Windows outlives the call it is passed to.
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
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

            let item = dialog
                .GetResult()
                .map_err(|e| format!("the folder picker returned nothing: {e}"))?;
            let wide = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|e| format!("the chosen item has no path: {e}"))?;
            let path = wide.to_string().map_err(|e| format!("the chosen path is not text: {e}"))?;
            CoTaskMemFree(Some(wide.0 as *const _));

            Ok(Some(path))
        }
    })();

    if owned {
        // SAFETY: balances the successful `CoInitializeEx` above, on the same
        // thread, after the last COM object has been dropped.
        unsafe { CoUninitialize() };
    }

    result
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

/// Whether a folder picker exists on this build, so the UI can hide a button
/// that would only ever report a failure.
pub const fn available() -> bool {
    cfg!(windows)
}
