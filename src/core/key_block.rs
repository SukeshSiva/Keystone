//! Keeps every key away from the PC for a while, to clean the keyboard. This runs in a process
//! of its own, and Windows takes the hook away when that ends, however it ends.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP,
};
use windows_sys::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_REMOVE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
    WM_TIMER,
};

/// The title of the window that is open meanwhile. The Hyper Key looks for it too.
pub const TITLE: &str = "Keystone keyboard cleaning";
/// In seconds.
pub const CHOICES: [(u32, &str); 4] = [
    (30, "30 sec"),
    (60, "1 min"),
    (120, "2 min"),
    (300, "5 min"),
];
pub const MOST: u32 = 600;
/// The hook set last is asked first, so ours is set again this often.
const REFRESH_MS: u32 = 500;
/// A key that is still held at the end would type, so it gets this long to come up.
const LET_GO: Duration = Duration::from_secs(10);

/// A key that means nothing, to see whether keys are caught.
const PROBE: u16 = 0xE8;
/// So long without a caught probe is not just a busy PC.
const MISSING_MS: u64 = 1600;

/// When a probe was caught last.
static CAUGHT: AtomicU64 = AtomicU64::new(0);
/// When the keys work again, in milliseconds after `start`.
static END: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();
static HELD: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

fn now() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Blocks all keys for this long. Returns whether Windows let us.
pub fn start(seconds: u32) -> bool {
    CAUGHT.store(now(), Ordering::SeqCst);
    END.store(now() + seconds as u64 * 1000, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let mut hook = set_hook();
        let _ = tx.send(!hook.is_null());
        SetTimer(std::ptr::null_mut(), 0, REFRESH_MS, None);
        let mut msg: MSG = std::mem::zeroed();
        while !hook.is_null() && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_TIMER {
                if done() {
                    break;
                }
                let new = set_hook();
                if !new.is_null() {
                    UnhookWindowsHookEx(hook);
                    hook = new;
                }
                probe();
            }
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(hook);
    });
    rx.recv() == Ok(true)
}

pub fn left() -> Duration {
    Duration::from_millis(END.load(Ordering::SeqCst).saturating_sub(now()))
}

pub fn add(seconds: u32) {
    let end = END.load(Ordering::SeqCst).max(now()) + seconds as u64 * 1000;
    END.store(end.min(now() + MOST as u64 * 1000), Ordering::SeqCst);
}

pub fn stop() {
    END.fetch_min(now(), Ordering::SeqCst);
}

/// The time is over, and no key is held anymore.
pub fn done() -> bool {
    let held = HELD
        .lock()
        .is_ok_and(|h| h.as_ref().is_some_and(|h| !h.is_empty()));
    !blocks(now(), END.load(Ordering::SeqCst), held)
}

fn blocks(now: u64, end: u64, held: bool) -> bool {
    now < end || (held && now < end + LET_GO.as_millis() as u64)
}

/// Whether keys really are caught. They are not while a program with admin rights is in front.
pub fn works() -> bool {
    now() < CAUGHT.load(Ordering::SeqCst) + MISSING_MS
}

unsafe fn probe() {
    let mut keys: [INPUT; 2] = std::mem::zeroed();
    for (key, flags) in keys.iter_mut().zip([0, KEYEVENTF_KEYUP]) {
        key.r#type = INPUT_KEYBOARD;
        key.Anonymous.ki.wVk = PROBE;
        key.Anonymous.ki.dwFlags = flags;
    }
    SendInput(2, keys.as_ptr(), std::mem::size_of::<INPUT>() as i32);
}

/// The window asks for raw input, and Windows doesn't call the hook of a program that does.
unsafe fn no_raw_input() {
    let keyboard = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 6,
        dwFlags: RIDEV_REMOVE,
        hwndTarget: std::ptr::null_mut(),
    };
    RegisterRawInputDevices(&keyboard, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
}

unsafe fn set_hook() -> HHOOK {
    no_raw_input();
    let module = GetModuleHandleW(std::ptr::null());
    SetWindowsHookExW(WH_KEYBOARD_LL, Some(swallow), module, 0)
}

/// Needs nothing from the window, so the keys come back in time even if that hangs.
unsafe extern "system" fn swallow(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code < 0 || done() {
        return CallNextHookEx(std::ptr::null_mut(), code, w, l);
    }
    let key = (*(l as *const KBDLLHOOKSTRUCT)).vkCode;
    if key == PROBE as u32 {
        CAUGHT.store(now(), Ordering::SeqCst);
        return 1;
    }
    if let Ok(mut held) = HELD.lock() {
        let held = held.get_or_insert_with(HashSet::new);
        match w as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => held.insert(key),
            _ => held.remove(&key),
        };
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    #[test]
    fn the_keys_always_come_back() {
        assert!(blocks(999, 1000, false));
        assert!(!blocks(1000, 1000, false));
        // A held key waits until it is up, but not forever.
        assert!(blocks(1000, 1000, true));
        assert!(!blocks(11_000, 1000, true));
    }

    fn press(vk: u16, up: bool) {
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_KEYBOARD;
        input.Anonymous.ki.wVk = vk;
        input.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
        unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(40));
    }

    /// Presses real keys, that mean nothing to other apps.
    #[test]
    #[ignore]
    fn zz_real_keys_are_blocked_and_come_back() {
        let arrives = |vk: u16| {
            press(vk, false);
            let down = unsafe { GetAsyncKeyState(vk as i32) } < 0;
            press(vk, true);
            down
        };
        let keys = [VK_F24, VK_F23, VK_LSHIFT, VK_LCONTROL];
        assert_eq!(keys.map(arrives), [true; 4], "before");
        assert!(start(30));
        assert_eq!(keys.map(arrives), [false; 4], "while cleaning");
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(keys.map(arrives), [false; 4], "after setting it again");
        // Held while the time ends: it stays away until it is up.
        press(VK_F24, false);
        stop();
        assert!(!done());
        press(VK_F24, false);
        assert!(unsafe { GetAsyncKeyState(VK_F24 as i32) } >= 0, "it typed");
        press(VK_F24, true);
        assert!(done());
        assert_eq!(keys.map(arrives), [true; 4], "after");
    }
}
