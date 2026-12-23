//! Secrets, in Windows Credential Manager.
//!
//! `settings.json` is plain text and gets attached to bug reports. What is kept
//! here is encrypted for the user's Windows account and is not in any file of
//! ours. It is no defence against another program running as the same user.

/// The listener's own Jamendo client ID.
pub const JAMENDO: &str = "Auvyrix/jamendo";

/// Longest secret read or written, in bytes. Far below what Windows allows, and
/// above anything kept here.
const MAX_BYTES: usize = 512;

const FAILED: &str = "Windows Credential Manager could not be used";

/// The secret kept under `target`, or `None` when there is none.
#[cfg(windows)]
pub fn read(target: &str) -> Result<Option<String>, String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
    };

    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: the name is NUL-terminated and outlives the call, and `found` is a
    // live pointer the function sets when it succeeds.
    let result = unsafe { CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut found) };
    if let Err(e) = result {
        if e.code() == ERROR_NOT_FOUND.to_hresult() {
            return Ok(None);
        }
        return Err(failed("read", &e));
    }
    // SAFETY: on success `found` points to a credential that is ours until it is
    // freed, and its blob is `CredentialBlobSize` bytes. An empty one may have a
    // null pointer, which is not read. The bytes are copied before the free.
    let bytes = unsafe {
        let credential = &*found;
        let size = credential.CredentialBlobSize as usize;
        let sound = !credential.CredentialBlob.is_null() && (1..=MAX_BYTES).contains(&size);
        let bytes =
            sound.then(|| std::slice::from_raw_parts(credential.CredentialBlob, size).to_vec());
        CredFree(found.cast());
        bytes
    };
    Ok(bytes.and_then(|bytes| String::from_utf8(bytes).ok()))
}

/// Keep `secret` under `target`, in place of what was there. `None` removes it.
#[cfg(windows)]
pub fn write(target: &str, secret: Option<&str>) -> Result<(), String> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    let Some(secret) = secret else {
        // SAFETY: the name is NUL-terminated and outlives the call.
        return match unsafe { CredDeleteW(&HSTRING::from(target), CRED_TYPE_GENERIC, None) } {
            Err(e) if e.code() != ERROR_NOT_FOUND.to_hresult() => Err(failed("delete", &e)),
            _ => Ok(()),
        };
    };
    if secret.len() > MAX_BYTES {
        return Err("That is too long to be kept".into());
    }
    let mut name: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut blob = secret.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: `name` is NUL-terminated, `blob` is as long as it is said to be,
    // both outlive the call, and every other pointer is null, which is allowed.
    unsafe { CredWriteW(&credential, 0) }.map_err(|e| failed("write", &e))
}

#[cfg(windows)]
fn failed(what: &str, e: &windows::core::Error) -> String {
    tracing::warn!(error = %e, what, "credential manager");
    FAILED.into()
}

#[cfg(not(windows))]
pub fn read(_target: &str) -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn write(_target: &str, _secret: Option<&str>) -> Result<(), String> {
    Err(FAILED.into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_kept_replaced_and_removed() {
        // Not the real name: this is the real Credential Manager.
        let target = format!("Auvyrix/test-{}", std::process::id());
        assert_eq!(read(&target), Ok(None));
        write(&target, Some("first")).expect("keeping");
        write(&target, Some("second")).expect("replacing");
        let kept = read(&target);
        write(&target, None).expect("removing");
        assert_eq!(kept, Ok(Some("second".into())));
        assert_eq!(read(&target), Ok(None));
        write(&target, None).expect("removing what is not there");
        assert!(write(&target, Some(&"x".repeat(MAX_BYTES + 1))).is_err());
    }
}
