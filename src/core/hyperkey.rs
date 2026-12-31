use crate::config::{normalize_exe_name, with_held, AppConfig};
use crate::ipc::wide;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    SetThreadPriority, PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VK_CAPITAL, VK_CONTROL, VK_ESCAPE,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
    VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, FindWindowW, GetClassNameW, GetForegroundWindow, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, SetTimer,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_EXTENDED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_TIMER,
};

const WM_APP_REINSTALL: u32 = 0x8001;
/// Windows silently drops a hook that answered too late, such as while the PC was very
/// busy, and never says so. So it is put in place again this often.
const REFRESH_MS: u32 = 15_000;
const NO_KEY: u16 = 0xE8;
const SELF_MARKER: usize = 0x4B45_5953; // "KEYS"

#[derive(Debug, Clone)]
pub struct HyperSettings {
    pub enabled: bool,
    pub tap_timeout_ms: u32,
    pub pause_in_fullscreen: bool,
    pub mod_ctrl: bool,
    pub mod_alt: bool,
    pub mod_shift: bool,
    pub mod_win: bool,
    pub tap_action: String,
    pub excluded_apps: HashSet<String>,
}

impl HyperSettings {
    pub fn from_config(cfg: &AppConfig) -> Self {
        let excluded_apps = cfg
            .hyper_key_excluded_apps
            .iter()
            .map(|s| normalize_exe_name(s))
            .filter(|s| !s.is_empty())
            .collect();
        Self {
            enabled: cfg.hyper_key_enabled,
            tap_timeout_ms: cfg.hyper_key_tap_timeout_ms.clamp(80, 800),
            pause_in_fullscreen: cfg.hyper_key_pause_in_fullscreen,
            mod_ctrl: cfg.hyper_key_mod_ctrl,
            mod_alt: cfg.hyper_key_mod_alt,
            mod_shift: cfg.hyper_key_mod_shift,
            mod_win: cfg.hyper_key_mod_win,
            tap_action: cfg.hyper_key_tap_action.clone(),
            excluded_apps,
        }
    }

    pub fn modifier_flags(&self) -> u32 {
        let mut m = 0u32;
        if self.mod_alt {
            m |= 0x0001;
        }
        if self.mod_ctrl {
            m |= 0x0002;
        }
        if self.mod_shift {
            m |= 0x0004;
        }
        if self.mod_win {
            m |= 0x0008;
        }
        m
    }
}

pub type DirectChordCallback = Arc<dyn Fn(u32, u32) -> bool + Send + Sync + 'static>;

struct HookState {
    settings: RwLock<Arc<HyperSettings>>,
    direct_cb: RwLock<Option<DirectChordCallback>>,
    own_pid: u32,
    caps_held: Mutex<CapsState>,
}

#[derive(Default)]
struct CapsState {
    hook_id: usize,
    caps_held: bool,
    hyper_down: bool,
    caps_used_as_hyper: bool,
    caps_down_at: Option<Instant>,
    active_hyper_vks: Vec<u16>,
    /// The other modifiers held with Caps Lock. Apps don't see them.
    held: HashSet<u32>,
    swallowed_keys: HashSet<u32>,
}

static GLOBAL_STATE: std::sync::OnceLock<Arc<HookState>> = std::sync::OnceLock::new();

pub struct HyperKeyEngine {
    state: Arc<HookState>,
    thread: Option<JoinHandle<()>>,
    thread_id: Arc<AtomicU32>,
    running: Arc<AtomicBool>,
}

impl HyperKeyEngine {
    pub fn new(cfg: &AppConfig) -> Self {
        let settings = Arc::new(HyperSettings::from_config(cfg));
        let own_pid = unsafe { GetCurrentProcessId() };
        let state = GLOBAL_STATE
            .get_or_init(|| {
                Arc::new(HookState {
                    settings: RwLock::new(settings.clone()),
                    direct_cb: RwLock::new(None),
                    own_pid,
                    caps_held: Mutex::new(CapsState::default()),
                })
            })
            .clone();

        if let Ok(mut w) = state.settings.write() {
            *w = settings;
        }

        Self {
            state,
            thread: None,
            thread_id: Arc::new(AtomicU32::new(0)),
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_direct_chord_handler(&self, cb: DirectChordCallback) {
        if let Ok(mut w) = self.state.direct_cb.write() {
            *w = Some(cb);
        }
    }

    pub fn sync_config(&mut self, cfg: &AppConfig) {
        let new_settings = HyperSettings::from_config(cfg);
        let enable = new_settings.enabled;
        if let Ok(mut w) = self.state.settings.write() {
            *w = Arc::new(new_settings);
        }
        if enable {
            self.start();
        } else {
            self.stop();
        }
    }

    pub fn start(&mut self) {
        if self.running.load(Ordering::SeqCst) && self.thread.is_some() {
            return;
        }
        self.stop();
        self.running.store(true, Ordering::SeqCst);

        let state = self.state.clone();
        let tid_out = self.thread_id.clone();
        let running = self.running.clone();
        let (tx, rx) = mpsc::channel();

        let handle = thread::Builder::new()
            .name("Keystone.HyperKeyHook".to_string())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                tid_out.store(tid, Ordering::SeqCst);
                let _ = SetThreadPriority(
                    windows_sys::Win32::System::Threading::GetCurrentThread(),
                    THREAD_PRIORITY_ABOVE_NORMAL,
                );

                // Ensure message queue exists
                let mut msg: MSG = std::mem::zeroed();
                PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);

                let hook = install_hook();
                if let Ok(mut cs) = state.caps_held.lock() {
                    cs.hook_id = hook as usize;
                }
                let _ = tx.send(());
                SetTimer(std::ptr::null_mut(), 0, REFRESH_MS, None);

                while running.load(Ordering::SeqCst) {
                    let ret = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                    if ret <= 0 {
                        break;
                    }
                    if msg.message == WM_APP_REINSTALL {
                        reset_key_state(&state);
                        uninstall_hook(&state);
                        let h = install_hook();
                        if let Ok(mut cs) = state.caps_held.lock() {
                            cs.hook_id = h as usize;
                        }
                        continue;
                    }
                    if msg.message == WM_TIMER {
                        refresh_hook(&state);
                        continue;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                reset_key_state(&state);
                uninstall_hook(&state);
                running.store(false, Ordering::SeqCst);
                tid_out.store(0, Ordering::SeqCst);
            })
            .ok();

        let _ = rx.recv_timeout(std::time::Duration::from_millis(2000));
        self.thread = handle;
    }

    pub fn reinstall(&mut self) {
        let enabled = self
            .state
            .settings
            .read()
            .map(|r| r.enabled)
            .unwrap_or(false);
        if !enabled {
            self.stop();
            return;
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if self.running.load(Ordering::SeqCst) && tid != 0 {
            unsafe {
                if PostThreadMessageW(tid, WM_APP_REINSTALL, 0, 0) != 0 {
                    return;
                }
            }
        }
        self.start();
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        reset_key_state(&self.state);
        uninstall_hook(&self.state);
    }
}

impl Drop for HyperKeyEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

unsafe fn set_hook() -> HHOOK {
    let hmod = GetModuleHandleW(std::ptr::null());
    SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_callback), hmod, 0)
}

/// The new hook comes before the old one goes, and what is held stays held, so this can
/// happen in the middle of a shortcut.
unsafe fn refresh_hook(state: &HookState) {
    // The hook set last goes first, and while the keyboard is cleaned that has to be the other.
    let cleaning = wide(super::key_block::TITLE);
    if !FindWindowW(std::ptr::null(), cleaning.as_ptr()).is_null() {
        return;
    }
    let new = set_hook();
    if !new.is_null() {
        swap_hook(state, new as usize);
    }
}

unsafe fn install_hook() -> HHOOK {
    let hook = set_hook();
    if hook.is_null() {
        AppConfig::log("HyperKey SetWindowsHookExW failed");
    } else {
        AppConfig::log("HyperKey WH_KEYBOARD_LL hook installed");
    }
    hook
}

/// Notes the new hook, and takes away the one before.
fn swap_hook(state: &HookState, new: usize) {
    let old = match state.caps_held.lock() {
        Ok(mut cs) => std::mem::replace(&mut cs.hook_id, new),
        Err(_) => return,
    };
    if old != 0 {
        unsafe { UnhookWindowsHookEx(old as HHOOK) };
    }
}

fn uninstall_hook(state: &HookState) {
    swap_hook(state, 0);
}

fn reset_key_state(state: &HookState) {
    let mut held = Vec::new();
    if let Ok(mut cs) = state.caps_held.lock() {
        held = std::mem::take(&mut cs.active_hyper_vks);
        cs.hyper_down = false;
        cs.caps_held = false;
        cs.caps_used_as_hyper = false;
        cs.caps_down_at = None;
        cs.held.clear();
        cs.swallowed_keys.clear();
    }
    send_modifiers_up(&held);
}

/// What to do with a key.
#[derive(Debug, PartialEq)]
enum Verdict {
    Pass,
    Swallow,
    /// Let go of these modifiers, and pass the key on.
    ReleaseAndPass(Vec<u16>),
    ReleaseAndSwallow(Vec<u16>),
    /// The same for modifiers that the user pressed, which no other key followed yet.
    Lift(Vec<u16>),
    /// Let go of the first modifiers, hold the others, and press the key in its place.
    Hyper(Vec<u16>, Vec<u16>),
    Tap(String),
}

/// Other programs' hooks and SendInput can call this again before they return, on the
/// same thread. So the state must not be locked by then: it would wait for itself forever.
unsafe extern "system" fn hook_callback(n_code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    let pass = || CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param);
    let Some(state) = GLOBAL_STATE.get().filter(|_| n_code >= 0) else {
        return pass();
    };
    let is_down = match w_param as u32 {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return pass(),
    };
    let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
    // Ignore our own synthetic SendInput events
    if kb.dwExtraInfo == SELF_MARKER {
        return pass();
    }
    match decide(state, kb.vkCode, is_down) {
        Verdict::Pass => return pass(),
        Verdict::Swallow => {}
        Verdict::ReleaseAndPass(vks) => {
            send_modifiers_up(&vks);
            return pass();
        }
        Verdict::ReleaseAndSwallow(vks) => send_modifiers_up(&vks),
        Verdict::Lift(vks) => {
            // Win alone opens Start, and Alt alone the menu of an app. A key that means
            // nothing prevents both.
            send_key(NO_KEY);
            send_modifiers_up(&vks);
        }
        Verdict::Hyper(up, down) => {
            let extended = (kb.flags & LLKHF_EXTENDED) != 0;
            send_modifiers_up(&up);
            send_hyper_down_with_key(&down, kb.vkCode as u16, kb.scanCode as u16, extended);
        }
        Verdict::Tap(action) => send_tap_action(&action),
    }
    1
}

fn decide(state: &HookState, vk: u32, is_down: bool) -> Verdict {
    let is_caps = vk == VK_CAPITAL as u32;
    let Ok(mut cs) = state.caps_held.lock() else {
        return Verdict::Pass;
    };
    // Ordinary typing: nothing to do, and this runs for every key press.
    if !is_caps && !cs.caps_held && cs.swallowed_keys.is_empty() {
        return Verdict::Pass;
    }
    let settings = match state.settings.read() {
        Ok(g) if g.enabled => g.clone(),
        _ => return Verdict::Pass,
    };

    // Swallow key-ups/repeats for direct chords already handled in-process
    if !is_down && cs.swallowed_keys.remove(&vk) {
        return Verdict::Swallow;
    }
    if is_down && cs.swallowed_keys.contains(&vk) {
        return Verdict::Swallow;
    }

    if is_caps && is_down {
        if cs.caps_held {
            return Verdict::Swallow; // auto-repeat
        }
        if unsafe { should_bypass_foreground(&settings, state.own_pid) } {
            return Verdict::Pass;
        }
        cs.caps_held = true;
        cs.caps_used_as_hyper = false;
        cs.hyper_down = false;
        cs.caps_down_at = Some(Instant::now());
        // Modifiers that came first are already down for the apps. The first 8 are real keys.
        let held: Vec<u16> = MODIFIERS[..8]
            .iter()
            .map(|m| m.0)
            .filter(|vk| unsafe { GetAsyncKeyState(*vk as i32) } < 0)
            .collect();
        cs.held = held.iter().map(|vk| *vk as u32).collect();
        return match held.is_empty() {
            true => Verdict::Swallow,
            false => Verdict::Lift(held),
        };
    }
    if is_caps {
        if !cs.caps_held {
            return Verdict::Pass;
        }
        cs.caps_held = false;
        cs.held.clear();
        let used = std::mem::take(&mut cs.caps_used_as_hyper);
        if std::mem::take(&mut cs.hyper_down) {
            return Verdict::ReleaseAndSwallow(std::mem::take(&mut cs.active_hyper_vks));
        }
        let quick = cs
            .caps_down_at
            .is_some_and(|t| t.elapsed().as_millis() <= settings.tap_timeout_ms as u128);
        return match !used && quick {
            true => Verdict::Tap(settings.tap_action.clone()),
            false => Verdict::Swallow,
        };
    }
    if !cs.caps_held {
        return Verdict::Pass;
    }
    if !is_down {
        return match cs.held.remove(&vk) {
            true => Verdict::Swallow,
            false => Verdict::Pass,
        };
    }

    // Recover if held for >10s with no chord (e.g., missed key-up across UAC)
    let stale = |t: Instant| t.elapsed().as_secs() > 10;
    if !cs.hyper_down && cs.caps_down_at.is_some_and(stale) {
        cs.caps_held = false;
        cs.caps_used_as_hyper = false;
        cs.caps_down_at = None;
        cs.held.clear();
        return Verdict::Pass;
    }
    if unsafe { should_bypass_foreground(&settings, state.own_pid) } {
        cs.caps_held = false;
        cs.caps_used_as_hyper = false;
        cs.held.clear();
        cs.swallowed_keys.clear();
        return match std::mem::take(&mut cs.hyper_down) {
            true => Verdict::ReleaseAndPass(std::mem::take(&mut cs.active_hyper_vks)),
            false => Verdict::Pass,
        };
    }
    if modifier_flag(vk).is_some() {
        cs.held.insert(vk);
        cs.caps_used_as_hyper = true;
        return Verdict::Swallow;
    }
    let held = cs.held.iter().filter_map(|vk| modifier_flag(*vk));
    let mods = with_held(settings.modifier_flags(), held.fold(0, |all, m| all | m));
    if mods != 0 {
        let direct = state.direct_cb.read().ok().and_then(|g| g.clone());
        if direct.is_some_and(|cb| cb(mods, vk)) {
            cs.caps_used_as_hyper = true;
            cs.swallowed_keys.insert(vk);
            return Verdict::Swallow;
        }
    }
    let vks = build_hyper_vks(mods);
    if cs.hyper_down && cs.active_hyper_vks == vks {
        return Verdict::Pass;
    }
    // The others can come and go while Caps Lock stays down.
    let old = std::mem::replace(&mut cs.active_hyper_vks, vks.clone());
    cs.caps_used_as_hyper = true;
    cs.hyper_down = true;
    let only = |a: &[u16], b: &[u16]| a.iter().copied().filter(|v| !b.contains(v)).collect();
    Verdict::Hyper(only(&old, &vks), only(&vks, &old))
}

const MODIFIERS: [(u16, u32); 11] = [
    (VK_LSHIFT, 0x0004),
    (VK_RSHIFT, 0x0004),
    (VK_LCONTROL, 0x0002),
    (VK_RCONTROL, 0x0002),
    (VK_LMENU, 0x0001),
    (VK_RMENU, 0x0001),
    (VK_LWIN, 0x0008),
    (VK_RWIN, 0x0008),
    (VK_SHIFT, 0x0004),
    (VK_CONTROL, 0x0002),
    (VK_MENU, 0x0001),
];

fn modifier_flag(vk: u32) -> Option<u32> {
    let found = MODIFIERS.iter().find(|m| m.0 as u32 == vk);
    found.map(|m| m.1)
}

fn is_extended(vk: u16) -> bool {
    matches!(vk, VK_LWIN | VK_RWIN | VK_RCONTROL | VK_RMENU)
}

fn build_hyper_vks(mods: u32) -> Vec<u16> {
    let mut v = Vec::with_capacity(4);
    if mods & 0x0002 != 0 {
        v.push(VK_LCONTROL);
    }
    if mods & 0x0001 != 0 {
        v.push(VK_LMENU);
    }
    if mods & 0x0004 != 0 {
        v.push(VK_LSHIFT);
    }
    if mods & 0x0008 != 0 {
        v.push(VK_LWIN);
    }
    v
}

unsafe fn should_bypass_foreground(s: &HyperSettings, own_pid: u32) -> bool {
    if s.excluded_apps.is_empty() && !s.pause_in_fullscreen {
        return false;
    }
    let hwnd = GetForegroundWindow();
    if hwnd.is_null() {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 || pid == own_pid {
        return false;
    }
    if !s.excluded_apps.is_empty() {
        if let Some(exe) = get_process_exe_name(pid) {
            if s.excluded_apps.contains(&exe.to_lowercase()) {
                return true;
            }
        }
    }
    if s.pause_in_fullscreen && is_window_fullscreen(hwnd) {
        return true;
    }
    false
}

unsafe fn get_process_exe_name(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h.is_null() {
        return None;
    }
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(h);
    if ok == 0 || len == 0 {
        return None;
    }
    let full = OsString::from_wide(&buf[..len as usize])
        .to_string_lossy()
        .to_string();
    Path::new(&full)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
}

unsafe fn is_window_fullscreen(hwnd: HWND) -> bool {
    let mut cls = [0u16; 64];
    let len = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
    if len > 0 {
        let name = String::from_utf16_lossy(&cls[..len as usize]);
        if matches!(
            name.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
    }
    let mut wr: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut wr) == 0 {
        return false;
    }
    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if hmon.is_null() {
        return false;
    }
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(hmon, &mut mi) == 0 {
        return false;
    }
    wr.left <= mi.rcMonitor.left
        && wr.top <= mi.rcMonitor.top
        && wr.right >= mi.rcMonitor.right
        && wr.bottom >= mi.rcMonitor.bottom
}

fn make_key_input(vk: u16, scan: u16, key_up: bool, extended: bool) -> INPUT {
    let sc = if scan != 0 {
        scan
    } else {
        unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16 }
    };
    let mut flags = 0u32;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: sc,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SELF_MARKER,
            },
        },
    }
}

fn send_hyper_down_with_key(vks: &[u16], chord_vk: u16, chord_scan: u16, chord_ext: bool) {
    let mut inputs = Vec::with_capacity(vks.len() + 1);
    for &vk in vks {
        inputs.push(make_key_input(vk, 0, false, is_extended(vk)));
    }
    inputs.push(make_key_input(chord_vk, chord_scan, false, chord_ext));
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

fn send_modifiers_up(vks: &[u16]) {
    if vks.is_empty() {
        return;
    }
    let mut inputs = Vec::with_capacity(vks.len());
    for &vk in vks.iter().rev() {
        inputs.push(make_key_input(vk, 0, true, is_extended(vk)));
    }
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

fn send_tap_action(action: &str) {
    let vk = match action.trim().to_ascii_lowercase().as_str() {
        "none" => return,
        "escape" => VK_ESCAPE,
        _ => VK_CAPITAL,
    };
    send_key(vk);
}

fn send_key(vk: u16) {
    let inputs = [
        make_key_input(vk, 0, false, false),
        make_key_input(vk, 0, true, false),
    ];
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_F24;

    fn press(vk: u16, up: bool) {
        let mut input = make_key_input(vk, 0, up, is_extended(vk));
        // Like a real key, so the hook doesn't take it for its own.
        input.Anonymous.ki.dwExtraInfo = 0;
        unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
        thread::sleep(Duration::from_millis(40));
    }

    /// Whether Caps Lock and a key together arrive with the modifiers.
    fn hyper_works() -> bool {
        press(VK_CAPITAL, false);
        press(VK_F24, false);
        let down = |vk: u16| unsafe { GetAsyncKeyState(vk as i32) } < 0;
        let all = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN].map(down);
        press(VK_F24, true);
        press(VK_CAPITAL, true);
        all == [true; 4]
    }

    fn state_with(cfg: AppConfig) -> HookState {
        let mut settings = HyperSettings::from_config(&cfg);
        settings.pause_in_fullscreen = false;
        settings.excluded_apps.clear();
        HookState {
            settings: RwLock::new(Arc::new(settings)),
            direct_cb: RwLock::new(None),
            own_pid: 0,
            caps_held: Mutex::new(CapsState::default()),
        }
    }

    #[test]
    fn shift_makes_another_shortcut() {
        let state = state_with(AppConfig::default());
        let (caps, shift, k) = (VK_CAPITAL as u32, VK_LSHIFT as u32, 0x4B);
        decide(&state, caps, true);
        let all = vec![VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN];
        assert_eq!(decide(&state, k, true), Verdict::Hyper(vec![], all));
        decide(&state, k, false);
        // Shift joins, and leaves again, while Caps Lock stays down.
        assert_eq!(decide(&state, shift, true), Verdict::Swallow);
        let gone = Verdict::Hyper(vec![VK_LSHIFT], vec![]);
        assert_eq!(decide(&state, k, true), gone);
        assert_eq!(decide(&state, k, true), Verdict::Pass);
        assert_eq!(decide(&state, shift, false), Verdict::Swallow);
        let back = Verdict::Hyper(vec![], vec![VK_LSHIFT]);
        assert_eq!(decide(&state, k, true), back);
        let up = decide(&state, caps, false);
        assert!(matches!(up, Verdict::ReleaseAndSwallow(v) if v.len() == 4));
        assert_eq!(decide(&state, shift, true), Verdict::Pass);
    }

    #[test]
    fn keystone_shortcuts_tell_them_apart() {
        let state = state_with(AppConfig::default());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        *state.direct_cb.write().unwrap() = Some(Arc::new(move |mods, _| {
            log.lock().unwrap().push(mods);
            true
        }));
        decide(&state, VK_CAPITAL as u32, true);
        for shifted in [false, true] {
            if shifted {
                decide(&state, VK_RSHIFT as u32, true);
            }
            assert_eq!(decide(&state, 0x4B, true), Verdict::Swallow);
            assert_eq!(decide(&state, 0x4B, false), Verdict::Swallow);
        }
        assert_eq!(*seen.lock().unwrap(), [0b1111, 0b1011]);
        let cfg = AppConfig::default();
        assert_eq!(cfg.format_hotkey(0b1111, 0x4B), "Hyper + K");
        assert_eq!(cfg.format_hotkey(0b1011, 0x4B), "Hyper + Shift + K");
        assert_eq!(cfg.format_hotkey(0b1101, 0x4B), "Hyper + Ctrl + K");
        assert_eq!(cfg.format_hotkey(0b1110, 0x4B), "Hyper + Alt + K");
        assert_eq!(cfg.format_hotkey(0b0111, 0x4B), "Hyper + Win + K");
        assert_eq!(cfg.format_hotkey(0b0011, 0x4B), "Ctrl + Alt + K");
        assert_eq!(with_held(0b0011, 0b0100), 0b0111);
        assert_eq!(with_held(0b0100, 0b0100), 0b0100);
        assert_eq!(with_held(0b1111, 0b1011), 0b1111);
        assert_eq!(with_held(0, 0b0010), 0b0010);
    }

    /// Presses real keys, in every order.
    #[test]
    #[ignore]
    fn zz_layers_with_real_keys() {
        let mut engine = HyperKeyEngine::new(&AppConfig::default());
        engine.start();
        let held = || {
            [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN]
                .map(|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0)
        };
        let mut seen = Vec::new();
        let mut expected = Vec::new();
        let front = unsafe { GetForegroundWindow() };
        let keys = [
            (VK_LCONTROL, 0),
            (VK_RCONTROL, 0),
            (VK_LMENU, 1),
            (VK_RMENU, 1),
            (VK_LSHIFT, 2),
            (VK_RSHIFT, 2),
            (VK_LWIN, 3),
            (VK_RWIN, 3),
        ];
        for (key, place) in keys {
            let order = [VK_CAPITAL, key];
            let back = [key, VK_CAPITAL];
            for (order, up) in [(order, order), (order, back), (back, order), (back, back)] {
                let mut left = [true; 4];
                left[place] = false;
                expected.extend([left, [false; 4]]);
                // Another Keystone may have put its hook first meanwhile.
                let tid = engine.thread_id.load(Ordering::SeqCst);
                unsafe { PostThreadMessageW(tid, WM_TIMER, 0, 0) };
                thread::sleep(Duration::from_millis(10));
                order.iter().for_each(|vk| press(*vk, false));
                press(VK_F24, false);
                seen.push(held());
                press(VK_F24, true);
                up.iter().for_each(|vk| press(*vk, true));
                seen.push(held());
            }
        }
        let plain = hyper_works();
        engine.stop();
        assert_eq!(seen, expected);
        thread::sleep(Duration::from_millis(400));
        let now = unsafe { GetForegroundWindow() };
        assert_eq!(front, now, "Start or a menu opened");
        assert!(plain, "Hyper without Shift");
        assert_eq!(held(), [false; 4]);
    }

    /// Presses real keys. Keystone must not be running.
    #[test]
    #[ignore]
    fn zz_a_dropped_hook_comes_back() {
        let mut engine = HyperKeyEngine::new(&AppConfig::default());
        engine.start();
        assert!(hyper_works());
        // As Windows does it: the hook is gone, and nobody was told.
        let hook = engine.state.caps_held.lock().unwrap().hook_id;
        unsafe { UnhookWindowsHookEx(hook as HHOOK) };
        assert!(!hyper_works());
        thread::sleep(Duration::from_millis(REFRESH_MS as u64 + 1000));
        assert!(hyper_works());
        engine.stop();
        assert!(!hyper_works());
    }

    unsafe extern "system" fn slow_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        thread::sleep(Duration::from_millis(15));
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }

    /// Presses real keys. While another program's hook is slow with one key, the next key
    /// already comes in, on the same thread. That must not lock it up.
    #[test]
    #[ignore]
    fn zz_a_key_during_a_key_does_not_freeze() {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || unsafe {
            // Set first, so it comes after ours.
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(slow_hook),
                GetModuleHandleW(std::ptr::null()),
                0,
            );
            tx.send(()).unwrap();
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
        });
        rx.recv().unwrap();
        let mut engine = HyperKeyEngine::new(&AppConfig::default());
        engine.start();
        let typists: Vec<_> = (0..3)
            .map(|i| {
                thread::spawn(move || {
                    for _ in 0..10 {
                        press(VK_F24 - i, false);
                        press(VK_F24 - i, true);
                    }
                })
            })
            .collect();
        typists.into_iter().for_each(|t| t.join().unwrap());
        assert!(
            engine.state.caps_held.try_lock().is_ok(),
            "the keyboard thread is stuck"
        );
        assert!(hyper_works());
        engine.stop();
    }
}
