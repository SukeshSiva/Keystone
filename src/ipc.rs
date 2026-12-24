use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, RegisterWindowMessageW, HWND_BROADCAST,
};

pub const DAEMON_WINDOW_CLASS: &str = "KeystoneRs_DaemonWindow_v1";
pub const MUTEX_NAME: &str = "Local\\KeystoneRs_SingleInstance_v1";

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[derive(Clone, Copy)]
pub struct Messages {
    pub reload: u32,
    pub show_ui: u32,
    pub hyper_toggle: u32,
    pub awake_toggle: u32,
    pub awake_timed: u32,
    pub quit: u32,
    pub note_new: u32,
    pub note_open: u32,
    /// wparam is the note, lparam one of the `notes::CMD_` values.
    pub note_cmd: u32,
    pub panel_closed: u32,
}

impl Messages {
    pub fn register() -> Self {
        unsafe {
            Self {
                reload: RegisterWindowMessageW(wide("KeystoneRs_Reload_v1").as_ptr()),
                show_ui: RegisterWindowMessageW(wide("KeystoneRs_ShowUi_v1").as_ptr()),
                hyper_toggle: RegisterWindowMessageW(wide("KeystoneRs_HyperToggle_v1").as_ptr()),
                awake_toggle: RegisterWindowMessageW(wide("KeystoneRs_AwakeToggle_v1").as_ptr()),
                awake_timed: RegisterWindowMessageW(wide("KeystoneRs_AwakeTimed_v1").as_ptr()),
                note_new: RegisterWindowMessageW(wide("KeystoneRs_NoteNew_v1").as_ptr()),
                note_open: RegisterWindowMessageW(wide("KeystoneRs_NoteOpen_v1").as_ptr()),
                note_cmd: RegisterWindowMessageW(wide("KeystoneRs_NoteCmd_v1").as_ptr()),
                panel_closed: RegisterWindowMessageW(wide("KeystoneRs_PanelClosed_v1").as_ptr()),
                quit: RegisterWindowMessageW(wide("KeystoneRs_Quit_v1").as_ptr()),
            }
        }
    }
}

/// Acquires single-instance mutex. Returns `Some(handle)` if this process is the first instance.
pub fn acquire_single_instance() -> Option<HANDLE> {
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 1, wide(MUTEX_NAME).as_ptr());
        if h.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            windows_sys::Win32::Foundation::CloseHandle(h);
            return None;
        }
        Some(h)
    }
}

pub fn find_daemon_window() -> HWND {
    unsafe { FindWindowW(wide(DAEMON_WINDOW_CLASS).as_ptr(), std::ptr::null()) }
}

pub fn notify_daemon(msg: u32, wparam: usize, lparam: isize) {
    if msg == 0 {
        return;
    }
    unsafe {
        let hwnd = find_daemon_window();
        let target = if !hwnd.is_null() {
            hwnd
        } else {
            HWND_BROADCAST
        };
        PostMessageW(target, msg, wparam, lparam);
    }
}
