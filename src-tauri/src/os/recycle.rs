//! Deleting a user's audio files, through the shell rather than past it.
//!
//! The duplicate review is the only place Auvyrix removes a file the user did
//! not hand it, and an unlinked FLAC is gone: there is no undo, no second
//! copy, and the thing deleted is often the only one left of a rip nobody
//! kept the disc for. So the default route is `IFileOperation` with
//! `FOF_ALLOWUNDO` — the Recycle Bin, one undoable batch, exactly what
//! Explorer's Delete does — and a permanent unlink is a separate decision the
//! caller has to make explicitly.
//!
//! `FOFX_RECYCLEONDELETE` is set alongside `FOF_ALLOWUNDO` deliberately:
//! `ALLOWUNDO` alone silently falls back to a permanent delete when the file
//! is too large for the bin, on a volume with the bin disabled, or on a
//! network share. With both set, a file that cannot be recycled **fails**
//! instead, and the caller reports that honestly rather than having quietly
//! destroyed it. [`delete_permanently`] is what the user picks when they mean
//! it.
//!
//! Thread affinity, same as `picker`: these are COM objects, so this belongs
//! on the main thread and the Tauri command wrapping it is synchronous.
//!
//! Nothing here decides *what* to delete. It is handed absolute paths that the
//! library already holds rows for, and it reports per path what happened; the
//! index is only updated for files that genuinely left the disk.

/// One path that would not go, and why. The file is still on disk.
#[derive(Debug, Clone)]
pub struct RecycleFailure {
    pub path: String,
    pub error: String,
}

/// Balances the `CoInitializeEx` a file operation needs — the same apartment
/// bookkeeping as `picker::ComApartment`, kept separate so neither module has
/// to care whether the other ran first.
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

/// Send every path in `paths` to the Recycle Bin as one undoable operation.
///
/// Returns the paths that refused to go, each with the shell's reason. An
/// empty return means every file was accepted — but the caller still checks
/// the filesystem before dropping an index row, because the shell reporting
/// success is not the same fact as the file being gone.
///
/// One batch rather than one call per file: it is one entry in the bin's undo
/// list, one trip through the shell, and a cancelled operation leaves a
/// coherent half rather than an arbitrary one.
#[cfg(windows)]
pub fn recycle(paths: &[String]) -> Vec<RecycleFailure> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
        FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
    };

    if paths.is_empty() {
        return Vec::new();
    }

    let _apartment = ComApartment::new();
    let mut failures: Vec<RecycleFailure> = Vec::new();

    // SAFETY: every call below runs on the apartment initialised above, and
    // every pointer handed to Windows outlives the call it is passed to.
    unsafe {
        let op: IFileOperation = match CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
        {
            Ok(op) => op,
            Err(e) => {
                let error = format!("the shell's file operation could not be created: {e}");
                return paths
                    .iter()
                    .map(|path| RecycleFailure { path: path.clone(), error: error.clone() })
                    .collect();
            }
        };

        // No shell UI of our own: the app already confirmed this, and a second
        // modal from inside a modal is how a WebView2 window ends up behind a
        // dialog it cannot dismiss. `RECYCLEONDELETE` is what keeps a file
        // that will not fit in the bin from being destroyed instead.
        if let Err(e) = op.SetOperationFlags(
            FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT,
        ) {
            let error = format!("the shell refused the delete options: {e}");
            return paths
                .iter()
                .map(|path| RecycleFailure { path: path.clone(), error: error.clone() })
                .collect();
        }

        let mut queued = 0usize;
        for path in paths {
            let wide = HSTRING::from(path.as_str());
            let item: IShellItem = match SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) {
                Ok(item) => item,
                Err(e) => {
                    failures.push(RecycleFailure {
                        path: path.clone(),
                        error: format!("the shell could not open this path: {e}"),
                    });
                    continue;
                }
            };
            if let Err(e) = op.DeleteItem(&item, None) {
                failures.push(RecycleFailure {
                    path: path.clone(),
                    error: format!("the shell would not queue this file: {e}"),
                });
                continue;
            }
            queued += 1;
        }

        if queued > 0 {
            if let Err(e) = op.PerformOperations() {
                let error = format!("the delete did not complete: {e}");
                // Which of the queued files survived is read from disk by the
                // caller; all this knows is that the batch did not finish.
                for path in paths {
                    if !failures.iter().any(|f| f.path == *path) {
                        failures.push(RecycleFailure { path: path.clone(), error: error.clone() });
                    }
                }
            }
        }
    }

    failures
}

/// Unlink every path in `paths` outright — no Recycle Bin, no undo.
///
/// Only reached when the user chose permanent deletion for this batch. Kept
/// beside [`recycle`] so both routes report the same shape and the command
/// above them does not branch on the platform.
pub fn delete_permanently(paths: &[String]) -> Vec<RecycleFailure> {
    paths
        .iter()
        .filter_map(|path| match std::fs::remove_file(path) {
            Ok(()) => None,
            Err(e) => Some(RecycleFailure { path: path.clone(), error: e.to_string() }),
        })
        .collect()
}

/// Non-Windows builds have no shell bin to send anything to; the caller falls
/// back to a permanent delete only if the user asked for one.
#[cfg(not(windows))]
pub fn recycle(paths: &[String]) -> Vec<RecycleFailure> {
    paths
        .iter()
        .map(|path| RecycleFailure {
            path: path.clone(),
            error: "the Recycle Bin is only implemented on Windows".into(),
        })
        .collect()
}
