use crate::config::AppConfig;
use crate::core::display;
use crate::core::hotkeys::{HotkeyAction, HotkeyManager};
use crate::core::hyperkey::HyperKeyEngine;
use crate::core::keep_awake::{KeepAwakeEngine, KeepAwakeMode};
use crate::core::launcher;
use crate::icon;
use crate::ipc::{wide, Messages, DAEMON_WINDOW_CLASS};
use crate::notes;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::CreateBitmap;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DispatchMessageW, FindWindowW, GetMessageW, GetSystemMetrics, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage, HICON, ICONINFO, MSG,
    SM_CXSMICON, WM_APP, WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_HOTKEY, WM_LBUTTONUP,
    WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW,
};

const WM_TRAY_ICON: u32 = WM_APP + 42;
const TIMER_AWAKE_EXPIRY: usize = 1;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const PBT_APMRESUMESUSPEND: usize = 0x0007;

const WM_DIRECT_CHORD: u32 = WM_APP + 43;

struct DaemonState {
    hwnd: HWND,
    cfg: AppConfig,
    hyper: HyperKeyEngine,
    awake: KeepAwakeEngine,
    hotkeys: HotkeyManager,
    msgs: Messages,
    icon_active: HICON,
    icon_paused: HICON,
    light_mark: bool,
    icon_added: bool,
    /// The panel opened last, and whether it is the one with the controls.
    panel: Option<(std::process::Child, bool)>,
    panel_closed_at: Option<(Instant, bool)>,
    taskbar_created: u32,
}

thread_local! {
    static DAEMON: RefCell<Option<DaemonState>> = const { RefCell::new(None) };
}

pub fn run_daemon(cfg: AppConfig, msgs: Messages, open_ui_on_start: bool) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls_name = wide(DAEMON_WINDOW_CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(daemon_wnd_proc),
            hInstance: hinst,
            lpszClassName: cls_name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            wide("Keystone Daemon").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            AppConfig::log("Failed to create daemon window");
            return;
        }

        let light_mark = !taskbar_is_light();
        let (icon_active, icon_paused) = create_icons(light_mark);
        // Explorer broadcasts this when it (re)starts, which drops all tray icons.
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());

        let mut hyper = HyperKeyEngine::new(&cfg);
        let awake = KeepAwakeEngine::new(cfg.keep_awake_always_on, cfg.keep_awake_keep_screen_on);
        let mut hotkeys = HotkeyManager::default();
        hotkeys.register_all(hwnd, &cfg);

        // Register direct chord table with hook thread for zero-latency swallowing
        let direct_table: std::collections::HashSet<u32> = build_direct_set(&cfg);
        let direct_hwnd = hwnd as usize;
        hyper.set_direct_chord_handler(Arc::new(move |mods, vk| {
            let packed = ((mods & 0x0F) << 16) | (vk & 0xFFFF);
            if direct_table.contains(&packed) {
                PostMessageW(direct_hwnd as HWND, WM_DIRECT_CHORD, packed as usize, 0);
                true
            } else {
                false
            }
        }));
        hyper.sync_config(&cfg);

        SetTimer(hwnd, TIMER_AWAKE_EXPIRY, 1000, None);

        DAEMON.with(|slot| {
            *slot.borrow_mut() = Some(DaemonState {
                hwnd,
                cfg,
                hyper,
                awake,
                hotkeys,
                msgs,
                icon_active,
                icon_paused,
                light_mark,
                icon_added: false,
                panel: None,
                panel_closed_at: None,
                taskbar_created,
            });
        });
        with_state(|st| ensure_tray_icon(st));
        notes::init();

        AppConfig::log("Keystone daemon started (headless tray mode)");
        if open_ui_on_start {
            spawn_ui_process();
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        notes::sync_all();
        DAEMON.with(|slot| {
            if let Some(mut st) = slot.borrow_mut().take() {
                st.hotkeys.unregister_all(st.hwnd);
                st.hyper.stop();
                remove_tray_icon(st.hwnd);
                if !st.icon_active.is_null() {
                    DestroyIcon(st.icon_active);
                }
                if !st.icon_paused.is_null() {
                    DestroyIcon(st.icon_paused);
                }
            }
        });
    }
}

fn build_direct_set(cfg: &AppConfig) -> std::collections::HashSet<u32> {
    use crate::core::hotkeys::make_chord_key;
    let mut set = std::collections::HashSet::new();
    if cfg.cycle_hotkey_vk != 0 {
        set.insert(make_chord_key(
            cfg.cycle_hotkey_modifiers,
            cfg.cycle_hotkey_vk,
        ));
    }
    if cfg.hotkey_vk != 0 {
        set.insert(make_chord_key(cfg.hotkey_modifiers, cfg.hotkey_vk));
    }
    for p in &cfg.presets {
        if p.hotkey_vk != 0 {
            set.insert(make_chord_key(p.hotkey_modifiers, p.hotkey_vk));
        }
    }
    for a in &cfg.app_shortcuts {
        if a.hotkey_vk != 0 {
            set.insert(make_chord_key(a.hotkey_modifiers, a.hotkey_vk));
        }
    }
    set
}

fn spawn_ui_process() {
    if let Ok(exe) = std::env::current_exe() {
        if let Ok(child) = std::process::Command::new(exe).arg("--ui").spawn() {
            unsafe { AllowSetForegroundWindow(child.id()) };
        }
    }
}

/// Opens the sticky notes or the controls next to the tray, or leaves that panel
/// closed if this click is what closed it.
fn toggle_panel(st: &mut DaemonState, controls: bool) {
    let just_closed = st
        .panel_closed_at
        .take()
        .is_some_and(|(at, which)| which == controls && at.elapsed() < Duration::from_millis(400));
    let running = st
        .panel
        .as_mut()
        .is_some_and(|(c, which)| *which == controls && matches!(c.try_wait(), Ok(None)));
    if just_closed {
        return;
    }
    if running {
        // Normally it already closed by losing the focus; make sure of it.
        let title = wide(crate::ui::panel::title(controls));
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if !hwnd.is_null() {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(if controls { "--controls" } else { "--panel" });
    if st.awake.is_active() {
        cmd.env("KEYSTONE_AWAKE", st.awake.status_text());
    }
    match cmd.spawn() {
        Ok(child) => {
            unsafe { AllowSetForegroundWindow(child.id()) };
            st.panel = Some((child, controls));
        }
        Err(e) => AppConfig::log(&format!("Opening the panel failed: {e}")),
    }
}

/// Runs `f` with the daemon state. Windows can call back into `daemon_wnd_proc`
/// while the state is in use (shell calls pump messages); such nested
/// calls get `None` instead of a panic.
fn with_state<R>(f: impl FnOnce(&mut DaemonState) -> R) -> Option<R> {
    DAEMON.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(f))
}

unsafe extern "system" fn daemon_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // These open windows, so they must not hold the state.
    if let Some(m) = with_state(|st| st.msgs) {
        if msg == m.note_new {
            notes::create();
            return 0;
        }
        if msg == m.note_open {
            notes::open(wparam as u32);
            return 0;
        }
        if msg == m.note_cmd {
            notes::command(wparam as u32, lparam);
            return 0;
        }
    }
    if msg == WM_ENDSESSION {
        notes::sync_all();
    }
    if msg == WM_TRAY_ICON && lparam as u32 == WM_LBUTTONUP {
        notes::sync_all(); // Picks up files edited elsewhere before the panel reads them.
    }

    let handled = with_state(|st| {
        if msg == WM_TRAY_ICON {
            match lparam as u32 {
                WM_LBUTTONUP => toggle_panel(st, false),
                WM_RBUTTONUP => toggle_panel(st, true),
                _ => {}
            }
            return true;
        }
        if msg == st.msgs.panel_closed {
            st.panel_closed_at = Some((Instant::now(), wparam != 0));
            return true;
        }
        if msg == st.taskbar_created {
            AppConfig::log("Taskbar restarted: adding the tray icon again");
            st.icon_added = false;
            ensure_tray_icon(st);
            return true;
        }
        if msg == WM_SETTINGCHANGE {
            refresh_icon_theme(st);
            return false;
        }

        if msg == WM_HOTKEY {
            if let Some(act) = st.hotkeys.lookup_id(wparam as i32) {
                execute_action(st, act);
            }
            return true;
        }

        if msg == WM_DIRECT_CHORD {
            let packed = wparam as u32;
            let mods = (packed >> 16) & 0x0F;
            let vk = packed & 0xFFFF;
            if let Some(act) = st.hotkeys.lookup_chord(mods, vk) {
                execute_action(st, act);
            }
            return true;
        }

        if msg == WM_TIMER && wparam == TIMER_AWAKE_EXPIRY {
            // The taskbar may not be ready yet right after sign-in.
            if !st.icon_added {
                ensure_tray_icon(st);
            }
            if st.awake.check_expiry() {
                st.cfg.keep_awake_always_on = false;
                let _ = st.cfg.save();
                update_tray_icon(st);
            }
            return true;
        }

        if msg == WM_POWERBROADCAST
            && (wparam == PBT_APMRESUMEAUTOMATIC || wparam == PBT_APMRESUMESUSPEND)
        {
            AppConfig::log("Power resume: reinstalling HyperKey hook & hotkeys");
            st.hyper.reinstall();
            st.hotkeys.register_all(st.hwnd, &st.cfg);
            return true;
        }

        if msg == st.msgs.reload {
            reload_daemon_config(st);
            return true;
        }
        if msg == st.msgs.show_ui {
            spawn_ui_process();
            return true;
        }
        if msg == st.msgs.hyper_toggle {
            let (fresh, _) = AppConfig::load();
            st.cfg.hyper_key_enabled = fresh.hyper_key_enabled;
            st.hyper.sync_config(&st.cfg);
            update_tray_icon(st);
            return true;
        }
        if msg == st.msgs.awake_toggle {
            let (fresh, _) = AppConfig::load();
            st.cfg.keep_awake_always_on = fresh.keep_awake_always_on;
            st.cfg.keep_awake_keep_screen_on = fresh.keep_awake_keep_screen_on;
            st.awake
                .set_keep_screen_on(st.cfg.keep_awake_keep_screen_on);
            if st.cfg.keep_awake_always_on {
                st.awake.set_indefinite();
            } else {
                st.awake.set_off();
            }
            update_tray_icon(st);
            return true;
        }
        if msg == st.msgs.awake_timed {
            let mins = wparam as u64;
            st.cfg.keep_awake_always_on = false;
            let _ = st.cfg.save();
            st.awake.set_timed(Duration::from_secs(mins * 60));
            unsafe {
                update_tray_icon(st);
            }
            return true;
        }
        if msg == st.msgs.quit || msg == WM_CLOSE || msg == WM_DESTROY {
            PostQuitMessage(0);
            return true;
        }

        false
    })
    .unwrap_or(false);

    if handled {
        0
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn reload_daemon_config(st: &mut DaemonState) {
    let (fresh, _) = AppConfig::load();
    st.cfg = fresh;
    st.awake
        .set_keep_screen_on(st.cfg.keep_awake_keep_screen_on);
    if st.cfg.keep_awake_always_on && st.awake.mode() != KeepAwakeMode::Timed {
        st.awake.set_indefinite();
    } else if !st.cfg.keep_awake_always_on && st.awake.mode() == KeepAwakeMode::Indefinite {
        st.awake.set_off();
    }
    st.hotkeys.register_all(st.hwnd, &st.cfg);
    let direct_table = build_direct_set(&st.cfg);
    let direct_hwnd = st.hwnd as usize;
    st.hyper.set_direct_chord_handler(Arc::new(move |mods, vk| {
        let packed = ((mods & 0x0F) << 16) | (vk & 0xFFFF);
        if direct_table.contains(&packed) {
            unsafe {
                PostMessageW(direct_hwnd as HWND, WM_DIRECT_CHORD, packed as usize, 0);
            }
            true
        } else {
            false
        }
    }));
    st.hyper.sync_config(&st.cfg);
    unsafe {
        update_tray_icon(st);
    }
}

fn execute_action(st: &mut DaemonState, act: HotkeyAction) {
    match act {
        HotkeyAction::CyclePreset => {
            let r = display::cycle_preset(&mut st.cfg);
            AppConfig::log(&format!("Cycle preset: {}", r.message));
        }
        HotkeyAction::QuickToggle => {
            let ids = st.cfg.selected_monitor_ids.clone();
            let r = display::toggle_monitors(&mut st.cfg, &ids);
            AppConfig::log(&format!("Quick toggle: {}", r.message));
        }
        HotkeyAction::ApplyPreset(id) => {
            if let Some(p) = st.cfg.find_preset(&id).cloned() {
                let r = display::apply_preset(&mut st.cfg, &p);
                AppConfig::log(&format!("Apply preset: {}", r.message));
            }
        }
        HotkeyAction::LaunchApp(id) => {
            if let Some(a) = st.cfg.find_app(&id).cloned() {
                match launcher::execute_shortcut(&a) {
                    Ok(m) => AppConfig::log(&m),
                    Err(e) => AppConfig::log(&e),
                }
            }
        }
    }
}

fn tip_text(cfg: &AppConfig, awake: &KeepAwakeEngine) -> String {
    let h = if cfg.hyper_key_enabled { "ON" } else { "OFF" };
    if awake.is_active() {
        format!("Keystone · Hyper {h} · {}", awake.status_text())
    } else {
        format!("Keystone · Hyper {h}")
    }
}

unsafe fn ensure_tray_icon(st: &mut DaemonState) {
    let mut nid = icon_data(st);
    nid.uFlags |= NIF_MESSAGE;
    nid.uCallbackMessage = WM_TRAY_ICON;
    st.icon_added = Shell_NotifyIconW(NIM_ADD, &nid) != 0
        // Already there, for example after a call that timed out.
        || Shell_NotifyIconW(NIM_MODIFY, &nid) != 0;
}

unsafe fn icon_data(st: &DaemonState) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = st.hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_TIP;
    nid.hIcon = if st.cfg.hyper_key_enabled {
        st.icon_active
    } else {
        st.icon_paused
    };
    let tip = wide(&tip_text(&st.cfg, &st.awake));
    let n = tip.len().min(nid.szTip.len());
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    nid
}

unsafe fn update_tray_icon(st: &DaemonState) {
    Shell_NotifyIconW(NIM_MODIFY, &icon_data(st));
}

/// Switches between the white and the dark mark when the taskbar theme changes.
unsafe fn refresh_icon_theme(st: &mut DaemonState) {
    let light_mark = !taskbar_is_light();
    if light_mark == st.light_mark {
        return;
    }
    let old = (st.icon_active, st.icon_paused);
    st.light_mark = light_mark;
    (st.icon_active, st.icon_paused) = create_icons(light_mark);
    update_tray_icon(st);
    DestroyIcon(old.0);
    DestroyIcon(old.1);
}

fn taskbar_is_light() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value = 0u32;
    let mut len = 4u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
            wide("SystemUsesLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut value as *mut u32 as *mut _,
            &mut len,
        )
    };
    rc == 0 && value != 0
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn create_icons(light: bool) -> (HICON, HICON) {
    let size = GetSystemMetrics(SM_CXSMICON).max(16) as u32;
    let make = |paused| {
        to_hicon(
            &icon::render(size, icon::Style::Tray { light, paused }),
            size,
        )
    };
    (make(false), make(true))
}

unsafe fn to_hicon(rgba: &[u8], size: u32) -> HICON {
    let bgra: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0], p[3]])
        .collect();
    let mask = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
    let n = size as i32;
    let hbm_color = CreateBitmap(n, n, 1, 32, bgra.as_ptr() as *const _);
    let hbm_mask = CreateBitmap(n, n, 1, 1, mask.as_ptr() as *const _);
    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let hicon = CreateIconIndirect(&info);
    windows_sys::Win32::Graphics::Gdi::DeleteObject(hbm_color as _);
    windows_sys::Win32::Graphics::Gdi::DeleteObject(hbm_mask as _);
    hicon
}
