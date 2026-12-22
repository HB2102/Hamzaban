//! "Start with Windows": a value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//! (per user, no admin rights needed).

use windows::core::HSTRING;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};

use crate::APP_NAME;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\"", exe.display()))
}

fn current_value() -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            &HSTRING::from(APP_NAME),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Whether the app starts with Windows from its current location.
pub fn is_enabled() -> bool {
    match (current_value(), command()) {
        (Some(v), Ok(cmd)) => v.eq_ignore_ascii_case(&cmd),
        _ => false,
    }
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None)
            .ok()
            .map_err(|e| e.to_string())?;
        let name = HSTRING::from(APP_NAME);
        let result = if enable {
            let cmd = command()?;
            let data: Vec<u8> = cmd.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
            windows::Win32::System::Registry::RegSetValueExW(key, &name, None, REG_SZ, Some(&data)).ok()
        } else {
            match RegDeleteValueW(key, &name).ok() {
                Err(e) if e.code() == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
                other => other,
            }
        };
        let _ = RegCloseKey(key);
        result.map_err(|e| e.to_string())
    }
}
