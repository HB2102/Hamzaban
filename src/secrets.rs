//! Encrypted API-key store: `%APPDATA%\<App>\secrets.bin`.
//!
//! The file is a JSON map `{provider_id: key}` encrypted with DPAPI (`CryptProtectData`) for the
//! current Windows user, so it can't be read by other users or on another machine.

use std::collections::BTreeMap;
use std::path::PathBuf;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::paths;

/// Extra entropy so other apps using DPAPI for this user can't trivially decrypt our blob.
const ENTROPY: &[u8] = concat!(env!("APP_DISPLAY_NAME"), "-api-keys-v1").as_bytes();

#[derive(Default)]
pub struct Secrets {
    keys: BTreeMap<String, String>,
}

fn file() -> PathBuf {
    paths::data_dir().join("secrets.bin")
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
                crate::log_error!("could not read secrets.bin: {e}");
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
        std::fs::write(file(), blob).map_err(|e| e.to_string())
    }
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

/// Copies a DPAPI output blob into a Vec and frees it.
unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
    let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
    v
}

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
    fn dpapi_round_trip() {
        let secret = br#"{"deepl":"abc:fx"}"#;
        let encrypted = protect(secret).unwrap();
        assert!(!encrypted.windows(6).any(|w| w == b"abc:fx"), "key must not be stored in plain text");
        assert_eq!(unprotect(&encrypted).unwrap(), secret);
        assert!(unprotect(b"garbage").is_err());
    }
}
