use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Threading::{AttachThreadInput, CreateMutexW, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_MOUSE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId, PostMessageW,
    RegisterWindowMessageW, SendMessageTimeoutW, SetForegroundWindow, HWND_BROADCAST,
    SMTO_ABORTIFHUNG, WM_COPYDATA,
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
    /// The full app is waiting for a shortcut (wparam 1) or is done (0).
    pub recording: u32,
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
                recording: RegisterWindowMessageW(wide("KeystoneRs_Recording_v1").as_ptr()),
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

/// Brings a window to the front even when the key press that asked for it was
/// swallowed by the Hyper Key hook, which Windows doesn't count as our input.
pub fn force_foreground(hwnd: HWND) {
    unsafe {
        // An empty mouse event: whoever sent the last input may take the front.
        let nudge = INPUT {
            r#type: INPUT_MOUSE,
            ..std::mem::zeroed()
        };
        SendInput(1, &nudge, std::mem::size_of::<INPUT>() as i32);
        SetForegroundWindow(hwnd);
        let front = GetForegroundWindow();
        if front == hwnd || front.is_null() {
            return;
        }
        let me = GetCurrentThreadId();
        let other = GetWindowThreadProcessId(front, std::ptr::null_mut());
        if other != 0 && other != me && AttachThreadInput(me, other, 1) != 0 {
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
            AttachThreadInput(me, other, 0);
        }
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

/// Asks the tray process something and waits briefly for its answer.
pub fn ask_daemon(msg: u32, wparam: usize, lparam: isize) -> Option<usize> {
    let mut answer = 0usize;
    let hwnd = find_daemon_window();
    let ok = !hwnd.is_null()
        && unsafe {
            SendMessageTimeoutW(
                hwnd,
                msg,
                wparam,
                lparam,
                SMTO_ABORTIFHUNG,
                1000,
                &mut answer,
            )
        } != 0;
    ok.then_some(answer)
}

/// Hands the tray process the new text of a note. Returns whether it was saved.
pub fn send_note_text(id: u32, text: &str) -> bool {
    let data = COPYDATASTRUCT {
        dwData: id as usize,
        cbData: text.len() as u32,
        lpData: text.as_ptr() as *mut _,
    };
    ask_daemon(WM_COPYDATA, 0, &data as *const _ as isize) == Some(1)
}

/// What else can be sent this way. No note has a number this high.
pub const NOTIFY: usize = 0x4B53_0000_0001;
pub const RUN_PLUGIN: usize = 0x4B53_0000_0002;

/// Has the tray process show a notification, or run an action of a plugin. The two parts are
/// the title and the text, or the plugin and the action.
pub fn send_pair(what: usize, first: &str, second: &str) -> bool {
    let text = format!("{}\n{second}", first.replace('\n', " "));
    let data = COPYDATASTRUCT {
        dwData: what,
        cbData: text.len() as u32,
        lpData: text.as_ptr() as *mut _,
    };
    ask_daemon(WM_COPYDATA, 0, &data as *const _ as isize) == Some(1)
}

const UNICODE_TEXT: u32 = 13;

/// Whether there is text to paste.
pub fn has_text() -> bool {
    unsafe { IsClipboardFormatAvailable(UNICODE_TEXT) != 0 }
}

/// The text on the clipboard, if it isn't longer than a page or so.
pub fn read_text() -> Option<String> {
    unsafe {
        if !has_text() || OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let memory = GetClipboardData(UNICODE_TEXT);
        let from = GlobalLock(memory) as *const u16;
        let mut text = None;
        if !from.is_null() {
            let most = (GlobalSize(memory) / 2).min(4000);
            let all = std::slice::from_raw_parts(from, most);
            let end = all.iter().position(|&c| c == 0);
            text = end.map(|n| String::from_utf16_lossy(&all[..n]));
            GlobalUnlock(memory);
        }
        CloseClipboard();
        text
    }
}

/// Puts text on the clipboard. Returns whether that worked.
pub fn copy_text(owner: HWND, text: &str) -> bool {
    let text = wide(text);
    unsafe {
        // Another program may be using it right now.
        let open = (0..5).any(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            OpenClipboard(owner) != 0
        });
        if !open {
            return false;
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2);
        let to = GlobalLock(memory) as *mut u16;
        let mut done = false;
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
            GlobalUnlock(memory);
            // From then on it belongs to Windows.
            done = !SetClipboardData(UNICODE_TEXT, memory as _).is_null();
        }
        if !done && !memory.is_null() {
            windows_sys::Win32::Foundation::GlobalFree(memory);
        }
        CloseClipboard();
        done
    }
}
