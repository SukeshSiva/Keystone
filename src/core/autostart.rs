use crate::ipc::wide;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
    RRF_RT_REG_BINARY,
};

const RUN_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED_KEY: &str =
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const VALUE_NAME: &str = "KeystoneRs";

pub fn is_enabled() -> bool {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let mut buf = [0u16; 512];
        let mut len = (buf.len() * 2) as u32;
        let rc = RegQueryValueExW(
            hkey,
            wide(VALUE_NAME).as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut u8,
            &mut len,
        );
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS || len <= 2 {
            return false;
        }
        // Task Manager's switch: an odd first byte means turned off there.
        let mut approved = [0u8; 12];
        let mut len = approved.len() as u32;
        let rc = RegGetValueW(
            HKEY_CURRENT_USER,
            wide(APPROVED_KEY).as_ptr(),
            wide(VALUE_NAME).as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            approved.as_mut_ptr() as *mut _,
            &mut len,
        );
        rc != ERROR_SUCCESS || approved[0] & 1 == 0
    }
}

pub fn set_enabled(enable: bool) -> bool {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            0,
            KEY_WRITE,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let rc = if enable {
            let exe = match std::env::current_exe() {
                Ok(p) => p.to_string_lossy().to_string(),
                Err(_) => {
                    RegCloseKey(hkey);
                    return false;
                }
            };
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                wide(APPROVED_KEY).as_ptr(),
                wide(VALUE_NAME).as_ptr(),
            );
            let cmd = wide(&format!("\"{exe}\" --tray"));
            RegSetValueExW(
                hkey,
                wide(VALUE_NAME).as_ptr(),
                0,
                REG_SZ,
                cmd.as_ptr() as *const u8,
                (cmd.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(hkey, wide(VALUE_NAME).as_ptr())
        };
        RegCloseKey(hkey);
        rc == ERROR_SUCCESS || (!enable && rc == 2)
    }
}
