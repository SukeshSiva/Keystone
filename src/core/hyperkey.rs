use crate::config::{normalize_exe_name, AppConfig};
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
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetClassNameW, GetForegroundWindow, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, MSG,
    PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const WM_APP_REINSTALL: u32 = 0x8001;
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

unsafe fn install_hook() -> HHOOK {
    let hmod = GetModuleHandleW(std::ptr::null());
    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_callback), hmod, 0);
    if hook.is_null() {
        AppConfig::log("HyperKey SetWindowsHookExW failed");
    } else {
        AppConfig::log("HyperKey WH_KEYBOARD_LL hook installed");
    }
    hook
}

fn uninstall_hook(state: &HookState) {
    if let Ok(mut cs) = state.caps_held.lock() {
        if cs.hook_id != 0 {
            unsafe {
                UnhookWindowsHookEx(cs.hook_id as HHOOK);
            }
            cs.hook_id = 0;
        }
    }
}

fn reset_key_state(state: &HookState) {
    if let Ok(mut cs) = state.caps_held.lock() {
        if cs.hyper_down && !cs.active_hyper_vks.is_empty() {
            let vks = std::mem::take(&mut cs.active_hyper_vks);
            send_modifiers_up(&vks);
        }
        cs.hyper_down = false;
        cs.caps_held = false;
        cs.caps_used_as_hyper = false;
        cs.caps_down_at = None;
        cs.swallowed_keys.clear();
    }
}

unsafe extern "system" fn hook_callback(n_code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    let state = match GLOBAL_STATE.get() {
        Some(s) => s,
        None => return CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param),
    };

    if n_code < 0 {
        return CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param);
    }

    let msg = w_param as u32;
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if !is_down && !is_up {
        return CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param);
    }

    let kb = &*(l_param as *const KBDLLHOOKSTRUCT);

    // Ignore our own synthetic SendInput events
    if kb.dwExtraInfo == SELF_MARKER {
        return CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param);
    }

    let mut cs = match state.caps_held.lock() {
        Ok(g) => g,
        Err(_) => return CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param),
    };
    let hook_id = cs.hook_id as HHOOK;

    // Ordinary typing: nothing to do, and this runs for every key press.
    if kb.vkCode != VK_CAPITAL as u32 && !cs.caps_held && cs.swallowed_keys.is_empty() {
        return CallNextHookEx(hook_id, n_code, w_param, l_param);
    }
    let settings = match state.settings.read() {
        Ok(g) if g.enabled => g.clone(),
        _ => return CallNextHookEx(hook_id, n_code, w_param, l_param),
    };

    // Swallow key-ups/repeats for direct chords already handled in-process
    if is_up && cs.swallowed_keys.remove(&kb.vkCode) {
        return 1;
    }
    if is_down && cs.swallowed_keys.contains(&kb.vkCode) {
        return 1;
    }

    if kb.vkCode == VK_CAPITAL as u32 {
        if is_down {
            if cs.caps_held {
                return 1; // auto-repeat
            }
            drop(cs);
            if should_bypass_foreground(&settings, state.own_pid) {
                return CallNextHookEx(hook_id, n_code, w_param, l_param);
            }
            if let Ok(mut cs2) = state.caps_held.lock() {
                cs2.caps_held = true;
                cs2.caps_used_as_hyper = false;
                cs2.hyper_down = false;
                cs2.caps_down_at = Some(Instant::now());
            }
            return 1;
        } else {
            if !cs.caps_held {
                return CallNextHookEx(hook_id, n_code, w_param, l_param);
            }
            cs.caps_held = false;
            if cs.hyper_down {
                let vks = std::mem::take(&mut cs.active_hyper_vks);
                cs.hyper_down = false;
                cs.caps_used_as_hyper = false;
                drop(cs);
                send_modifiers_up(&vks);
            } else if !cs.caps_used_as_hyper {
                let elapsed_ms = cs
                    .caps_down_at
                    .map(|t| t.elapsed().as_millis() as u32)
                    .unwrap_or(u32::MAX);
                cs.caps_used_as_hyper = false;
                drop(cs);
                if elapsed_ms <= settings.tap_timeout_ms {
                    send_tap_action(&settings.tap_action);
                }
            } else {
                cs.caps_used_as_hyper = false;
            }
            return 1;
        }
    } else if cs.caps_held && is_down {
        // Recover if held for >10s with no chord (e.g., missed key-up across UAC)
        if !cs.hyper_down {
            if let Some(t) = cs.caps_down_at {
                if t.elapsed().as_secs() > 10 {
                    cs.caps_held = false;
                    cs.caps_used_as_hyper = false;
                    cs.caps_down_at = None;
                    return CallNextHookEx(hook_id, n_code, w_param, l_param);
                }
            }
        }

        if should_bypass_foreground(&settings, state.own_pid) {
            if cs.hyper_down && !cs.active_hyper_vks.is_empty() {
                let vks = std::mem::take(&mut cs.active_hyper_vks);
                cs.hyper_down = false;
                send_modifiers_up(&vks);
            }
            cs.caps_held = false;
            cs.caps_used_as_hyper = false;
            cs.swallowed_keys.clear();
            return CallNextHookEx(hook_id, n_code, w_param, l_param);
        }

        if is_modifier_vk(kb.vkCode) {
            return CallNextHookEx(hook_id, n_code, w_param, l_param);
        }

        let mods = settings.modifier_flags();
        if mods != 0 {
            let handled = state
                .direct_cb
                .read()
                .ok()
                .and_then(|g| g.clone())
                .map(|cb| cb(mods, kb.vkCode))
                .unwrap_or(false);
            if handled {
                cs.caps_used_as_hyper = true;
                cs.swallowed_keys.insert(kb.vkCode);
                return 1;
            }
        }

        if !cs.hyper_down {
            let vks = build_hyper_vks(&settings);
            cs.active_hyper_vks = vks.clone();
            cs.caps_used_as_hyper = true;
            cs.hyper_down = true;
            let key_ext = (kb.flags & LLKHF_EXTENDED) != 0;
            let vk = kb.vkCode as u16;
            let scan = kb.scanCode as u16;
            drop(cs);
            send_hyper_down_with_key(&vks, vk, scan, key_ext);
            return 1;
        }
    }

    CallNextHookEx(hook_id, n_code, w_param, l_param)
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as u16,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
    )
}

fn build_hyper_vks(s: &HyperSettings) -> Vec<u16> {
    let mut v = Vec::with_capacity(4);
    if s.mod_ctrl {
        v.push(VK_LCONTROL);
    }
    if s.mod_alt {
        v.push(VK_LMENU);
    }
    if s.mod_shift {
        v.push(VK_LSHIFT);
    }
    if s.mod_win {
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
        inputs.push(make_key_input(vk, 0, false, vk == VK_LWIN));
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
        inputs.push(make_key_input(vk, 0, true, vk == VK_LWIN));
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
