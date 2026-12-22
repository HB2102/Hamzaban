//! The API-key store: a JSON map `{provider_id: key}`.
//!
//! - Windows: `%APPDATA%\<App>\secrets.bin`, encrypted with DPAPI (`CryptProtectData`) for the
//!   current Windows user, so it can't be read by other users or on another machine.
//! - Linux: `~/.config/<app>/secrets.json`, readable only by its owner (mode 0600). It is not
//!   encrypted: anything running as your user can read it, as with `~/.ssh` or `~/.netrc`.

use std::collections::BTreeMap;
use std::path::PathBuf;

#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR};
#[cfg(windows)]
use windows::Win32::Foundation::{LocalFree, HLOCAL};
#[cfg(windows)]
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::paths;

/// Extra entropy so other apps using DPAPI for this user can't trivially decrypt our blob.
#[cfg(windows)]
const ENTROPY: &[u8] = concat!(env!("APP_DISPLAY_NAME"), "-api-keys-v1").as_bytes();

#[derive(Default)]
pub struct Secrets {
    keys: BTreeMap<String, String>,
}

pub fn file() -> PathBuf {
    paths::data_dir().join(if cfg!(windows) { "secrets.bin" } else { "secrets.json" })
}

impl Secrets {
    /// Loads the store. A missing or unreadable file gives an empty store (the error is logged).
    pub fn load() -> Secrets {
        let Ok(blob) = std::fs::read(file()) else {
            return Secrets::default();
        };
        match unprotect(&blob).and_then(|json| serde_json::from_slice(&json).map_err(|e| e.to_string())) {
            Ok(keys) => Secrets { keys },
            Err(e) => {
                crate::log_error!("could not read the API key store: {e}");
                Secrets::default()
            }
        }
    }

    pub fn get(&self, provider_id: &str) -> Option<&str> {
        self.keys.get(provider_id).map(String::as_str).filter(|k| !k.is_empty())
    }

    pub fn set(&mut self, provider_id: &str, key: &str) {
        self.keys.insert(provider_id.to_owned(), key.trim().to_owned());
    }

    pub fn save(&self) -> Result<(), String> {
        let json = serde_json::to_vec(&self.keys).map_err(|e| e.to_string())?;
        let blob = protect(&json)?;
        std::fs::create_dir_all(paths::data_dir()).map_err(|e| e.to_string())?;
        write_private(&file(), &blob).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, data)
}

/// Writes a file that only its owner can read, also if it already existed with wider permissions.
#[cfg(not(windows))]
fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(data)
}

#[cfg(not(windows))]
fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    Ok(data.to_vec())
}

#[cfg(not(windows))]
fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    Ok(data.to_vec())
}

#[cfg(windows)]
fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

#[cfg(windows)]
/// Copies a DPAPI output blob into a Vec and frees it.
unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
    let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
    v
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    let input = blob(data);
    let entropy = blob(ENTROPY);
    let mut out = CRYPT_INTEGER_BLOB::default();
    let description = HSTRING::from(concat!(env!("APP_DISPLAY_NAME"), " API keys"));
    unsafe {
        CryptProtectData(&input, PCWSTR(description.as_ptr()), Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            .map_err(|e| format!("CryptProtectData failed: {e}"))?;
        Ok(take(out))
    }
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    let input = blob(data);
    let entropy = blob(ENTROPY);
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            .map_err(|e| format!("CryptUnprotectData failed: {e}"))?;
        Ok(take(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn dpapi_round_trip() {
        let secret = br#"{"deepl":"abc:fx"}"#;
        let encrypted = protect(secret).unwrap();
        assert!(!encrypted.windows(6).any(|w| w == b"abc:fx"), "key must not be stored in plain text");
        assert_eq!(unprotect(&encrypted).unwrap(), secret);
        assert!(unprotect(b"garbage").is_err());
    }
}
