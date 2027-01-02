use crate::config::AppConfig;
use crate::core::display;
use crate::core::features::Feature;
use crate::core::hotkeys::{self, HotkeyAction, HotkeyManager};
use crate::core::hyperkey::HyperKeyEngine;
use crate::core::in_use::InUse;
use crate::core::keep_awake::{KeepAwakeEngine, KeepAwakeMode};
use crate::core::{launcher, plugins, speakers};
use crate::icon;
use crate::ipc::{wide, Messages, DAEMON_WINDOW_CLASS, NOTIFY, RUN_PLUGIN};
use crate::lights;
use crate::notes;
use crate::tools;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::CreateBitmap;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NOSOUND, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DispatchMessageW, FindWindowW, GetMessageW, GetSystemMetrics, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage, HICON,
    ICONINFO, MSG, SM_CXSMICON, WM_APP, WM_CLOSE, WM_COPYDATA, WM_DESTROY, WM_ENDSESSION,
    WM_HOTKEY, WM_LBUTTONUP, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW,
};

const WM_TRAY_ICON: u32 = WM_APP + 42;
const TIMER_TICK: usize = 1;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const PBT_APMRESUMESUSPEND: usize = 0x0007;

/// The Hyper Key shortcut pressed while one is being recorded.
static RECORDED: AtomicU32 = AtomicU32::new(0);

/// Notifications from other threads, with a title and a text.
static TO_SAY: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Ends a shortcut recording whose window went away.
const TIMER_RECORDING: usize = 2;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WTS_SESSION_UNLOCK: usize = 8;

const WM_DIRECT_CHORD: u32 = WM_APP + 43;
/// Something in `TO_SAY` is to be shown.
const WM_SAY: u32 = WM_APP + 45;
/// What uses the microphone, the camera or the screen changed.
pub const WM_LIGHTS: u32 = WM_APP + 44;

/// The process that is always there. The tools in `crate::tools` get to it when something
/// was changed.
pub struct Tray {
    pub hwnd: HWND,
    pub cfg: AppConfig,
    pub hyper: HyperKeyEngine,
    pub awake: KeepAwakeEngine,
    hotkeys: HotkeyManager,
    msgs: Messages,
    icon_active: HICON,
    icon_paused: HICON,
    light_mark: bool,
    in_use: Vec<InUse>,
    icon_added: bool,
    /// The panel opened last, and whether it is the one with the controls.
    panel: Option<(std::process::Child, bool)>,
    panel_closed_at: Option<(Instant, bool)>,
    taskbar_created: u32,
    tip: String,
}

thread_local! {
    static DAEMON: RefCell<Option<Tray>> = const { RefCell::new(None) };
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
        let (icon_active, icon_paused) = create_icons(light_mark, &[None; 3]);
        // Explorer broadcasts this when it (re)starts, which drops all tray icons.
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());

        let hyper = HyperKeyEngine::new(&cfg);
        let awake = KeepAwakeEngine::new(&cfg);
        let hotkeys = HotkeyManager::default();
        // Tells when the PC is unlocked.
        WTSRegisterSessionNotification(hwnd, 0);

        DAEMON.with(|slot| {
            *slot.borrow_mut() = Some(Tray {
                hwnd,
                cfg,
                hyper,
                awake,
                hotkeys,
                msgs,
                icon_active,
                icon_paused,
                light_mark,
                in_use: Vec::new(),
                icon_added: false,
                panel: None,
                panel_closed_at: None,
                taskbar_created,
                tip: String::new(),
            });
        });
        with_state(|st| {
            set_shortcuts(st, true);
            ensure_tray_icon(st);
            if !open_ui_on_start {
                apply_startup_preset(st);
            }
        });
        notes::init(with_state(|st| st.cfg.has(Feature::Notes)) != Some(false));
        with_state(sync_tools);

        AppConfig::log("Keystone daemon started (headless tray mode)");
        if open_ui_on_start {
            spawn_ui_process();
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        plugins::stop();
        speakers::stop();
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

/// Turns all shortcuts on, or off while a new one is being recorded.
fn set_shortcuts(st: &mut Tray, on: bool) {
    let mut direct = std::collections::HashSet::new();
    if on {
        st.hotkeys.register_all(st.hwnd, &st.cfg);
        let chords = hotkeys::bindings(&st.cfg);
        direct.extend(chords.iter().map(|b| hotkeys::make_chord_key(b.mods, b.vk)));
    } else {
        st.hotkeys.unregister_all(st.hwnd);
    }
    // Hyper chords are answered from the hook itself, so no app sees them first.
    let hwnd = st.hwnd as usize;
    st.hyper.set_direct_chord_handler(Arc::new(move |mods, vk| {
        let chord = hotkeys::make_chord_key(mods, vk);
        direct.contains(&chord)
            && unsafe { PostMessageW(hwnd as HWND, WM_DIRECT_CHORD, chord as usize, 0) } != 0
    }));
}

/// Takes over what other Keystone processes saved.
fn refresh_config(st: &mut Tray) {
    match AppConfig::read() {
        Ok(Some(cfg)) => st.cfg = cfg,
        Ok(None) => {}
        Err(e) => AppConfig::log(&format!("Reading the settings failed: {e}")),
    }
}

fn apply_startup_preset(st: &mut Tray) {
    if st.cfg.startup_preset_id.is_empty() || !st.cfg.has(Feature::Presets) {
        return;
    }
    if let Some(p) = st.cfg.find_preset(&st.cfg.startup_preset_id).cloned() {
        let r = display::apply_preset(&mut st.cfg, &p);
        report(st, r);
    }
}

fn report(st: &Tray, r: display::DisplayResult) {
    AppConfig::log(&r.message);
    if !r.ok {
        notify(st, "Displays", &r.message);
    }
}

/// Shows a Windows notification.
fn notify(st: &Tray, title: &str, text: &str) {
    if !st.cfg.show_notifications {
        return;
    }
    unsafe {
        let mut nid = icon_data(st);
        nid.uFlags |= NIF_INFO;
        nid.dwInfoFlags = NIIF_NOSOUND;
        copy_text(&mut nid.szInfoTitle, title);
        copy_text(&mut nid.szInfo, text);
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn copy_text(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    for (slot, c) in to[..room].iter_mut().zip(text.encode_utf16()) {
        *slot = c;
    }
}

/// The timer only runs while there is something to wait for.
fn update_timer(st: &Tray) {
    let needed = !st.icon_added || matches!(st.awake.mode(), KeepAwakeMode::Until(_));
    unsafe {
        if needed {
            SetTimer(st.hwnd, TIMER_TICK, 1000, None);
        } else {
            KillTimer(st.hwnd, TIMER_TICK);
        }
    }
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
fn toggle_panel(st: &mut Tray, controls: bool) {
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
    let arg = if controls { "--controls" } else { "--panel" };
    match std::process::Command::new(exe).arg(arg).spawn() {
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
fn with_state<R>(f: impl FnOnce(&mut Tray) -> R) -> Option<R> {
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
    if msg == WM_COPYDATA && lparam != 0 {
        let data = &*(lparam as *const COPYDATASTRUCT);
        if data.lpData.is_null() || data.cbData == 0 {
            return notes::set_text(data.dwData as u32, String::new()) as LRESULT;
        }
        let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
        let text = std::str::from_utf8(bytes);
        if data.dwData == NOTIFY || data.dwData == RUN_PLUGIN {
            let Some((a, b)) = text.ok().and_then(|t| t.split_once('\n')) else {
                return 0;
            };
            if data.dwData == NOTIFY {
                say(hwnd as usize, a, b);
            } else {
                with_state(|st| run_plugin(st, a.to_owned(), b.to_owned()));
            }
            return 1;
        }
        return match text {
            Ok(text) => notes::set_text(data.dwData as u32, text.to_owned()) as LRESULT,
            Err(_) => 0,
        };
    }
    if with_state(|st| msg == st.msgs.recording && wparam == 2) == Some(true) {
        return RECORDED.swap(0, Ordering::SeqCst) as LRESULT;
    }
    if with_state(|st| msg == st.msgs.panel_closed) == Some(true) {
        notes::sync_all(); // Saves what was typed in the panel to its file.
    }
    if msg == WM_ENDSESSION {
        if wparam != 0 {
            speakers::stop(); // Puts the volumes back.
        }
        notes::sync_all();
    }
    if msg == WM_TRAY_ICON && lparam as u32 == WM_LBUTTONUP {
        notes::sync_all(); // Picks up files edited elsewhere before the panel reads them.
    }

    // Notes open windows too, so they run after the state is free again.
    let action = with_state(|st| match msg {
        WM_HOTKEY => st.hotkeys.lookup_id(wparam as i32),
        WM_DIRECT_CHORD => st
            .hotkeys
            .lookup_chord(wparam as u32 >> 16, wparam as u32 & 0xFFFF),
        _ => None,
    });
    match action.flatten() {
        Some(HotkeyAction::NewNote) => {
            notes::create();
            return 0;
        }
        Some(HotkeyAction::ToggleNotes) => {
            notes::toggle_all();
            return 0;
        }
        Some(act) => {
            with_state(|st| execute_action(st, act));
            return 0;
        }
        None => {}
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
        if msg == WM_LIGHTS {
            let before = std::mem::replace(&mut st.in_use, lights::found());
            if lights::colors(&before) != lights::colors(&st.in_use) {
                redraw_icon(st);
            }
            update_tray_icon(st);
            return true;
        }
        if msg == WM_SAY {
            let list = TO_SAY.lock().map(|mut l| std::mem::take(&mut *l));
            for (title, text) in list.unwrap_or_default() {
                notify(st, &title, &text);
            }
            return true;
        }
        if msg == WM_SETTINGCHANGE {
            refresh_icon_theme(st);
            return false;
        }

        if msg == WM_TIMER && wparam == TIMER_TICK {
            // The taskbar may not be ready yet right after sign-in.
            if !st.icon_added {
                ensure_tray_icon(st);
            }
            if st.awake.expired() {
                if let Ok(cfg) = AppConfig::update(|c| c.keep_awake_until = 0) {
                    st.cfg = cfg;
                } else {
                    st.cfg.keep_awake_until = 0;
                }
                st.awake.sync(&st.cfg);
                notify(
                    st,
                    "Keep Awake is off",
                    "The timer ended, so your PC can sleep again.",
                );
            }
            update_tray_icon(st);
            update_timer(st);
            return true;
        }

        if msg == WM_POWERBROADCAST
            && (wparam == PBT_APMRESUMEAUTOMATIC || wparam == PBT_APMRESUMESUSPEND)
        {
            AppConfig::log("Power resume: reinstalling HyperKey hook & hotkeys");
            st.hyper.reinstall();
            set_shortcuts(st, true);
            return true;
        }
        // Windows can drop the keyboard hook while the PC is locked.
        if msg == WM_WTSSESSION_CHANGE && wparam == WTS_SESSION_UNLOCK {
            st.hyper.reinstall();
            return true;
        }
        if msg == st.msgs.recording && wparam < 2 {
            set_shortcuts(st, wparam == 0);
            RECORDED.store(0, Ordering::SeqCst);
            if wparam == 1 {
                st.hyper.set_direct_chord_handler(Arc::new(|mods, vk| {
                    RECORDED.store(hotkeys::make_chord_key(mods, vk), Ordering::SeqCst);
                    true
                }));
                SetTimer(st.hwnd, TIMER_RECORDING, 30_000, None);
            } else {
                KillTimer(st.hwnd, TIMER_RECORDING);
            }
            return true;
        }
        if msg == WM_TIMER && wparam == TIMER_RECORDING {
            KillTimer(st.hwnd, TIMER_RECORDING);
            set_shortcuts(st, true);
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
            refresh_config(st);
            st.hyper.sync_config(&st.cfg);
            update_tray_icon(st);
            return true;
        }
        if msg == st.msgs.awake_toggle {
            refresh_config(st);
            st.awake.sync(&st.cfg);
            update_tray_icon(st);
            update_timer(st);
            return true;
        }
        if msg == st.msgs.quit {
            crate::ui::close_windows();
        }
        if msg == st.msgs.quit || msg == WM_CLOSE || msg == WM_DESTROY {
            PostQuitMessage(0);
            return true;
        }

        false
    })
    .unwrap_or(false);

    // Opens or closes windows, so the state has to be free.
    if let Some((true, on)) = with_state(|st| (msg == st.msgs.reload, st.cfg.has(Feature::Notes))) {
        notes::set_on(on);
    }

    if handled {
        0
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn reload_daemon_config(st: &mut Tray) {
    refresh_config(st);
    set_shortcuts(st, true);
    sync_tools(st);
    unsafe { update_tray_icon(st) };
    update_timer(st);
}

/// Starts, changes or ends what each tool does here, and the plugins.
fn sync_tools(st: &mut Tray) {
    for t in tools::ALL {
        if let Some(sync) = t.tray {
            let on = st.cfg.has(t.id);
            sync(st, on);
        }
    }
    plugins::sync(&st.cfg);
}

fn execute_action(st: &mut Tray, act: HotkeyAction) {
    refresh_config(st);
    match act {
        HotkeyAction::NewNote | HotkeyAction::ToggleNotes => {}
        HotkeyAction::CyclePreset => {
            let r = display::cycle_preset(&mut st.cfg);
            report(st, r);
        }
        HotkeyAction::QuickToggle => {
            let ids = st.cfg.selected_monitor_ids.clone();
            let r = display::toggle_monitors(&mut st.cfg, &ids);
            report(st, r);
        }
        HotkeyAction::ApplyPreset(id) => {
            if let Some(p) = st.cfg.find_preset(&id).cloned() {
                let r = display::apply_preset(&mut st.cfg, &p);
                report(st, r);
            }
        }
        HotkeyAction::Plugin(id, action) => run_plugin(st, id, action),
        HotkeyAction::LaunchApp(id) => {
            if let Some(a) = st.cfg.find_app(&id).cloned() {
                match launcher::execute_shortcut(&a) {
                    Ok(m) => AppConfig::log(&m),
                    Err(e) => {
                        AppConfig::log(&e);
                        notify(st, &a.name, &e);
                    }
                }
            }
        }
    }
}

/// On a thread, as it can take a while. What it says is shown as a notification.
fn run_plugin(st: &Tray, id: String, action: String) {
    if !st.cfg.has_plugin(&id) {
        return;
    }
    let hwnd = st.hwnd as usize;
    std::thread::spawn(move || {
        let Some(p) = plugins::find(&id) else { return };
        let text = p.act(&action).unwrap_or_else(|e| {
            AppConfig::log(&format!("Plugin {id}, {action}: {e}"));
            e
        });
        if !text.is_empty() {
            say(hwnd, p.name(), &text);
        }
    });
}

/// Shows a notification from any thread.
fn say(hwnd: usize, title: &str, text: &str) {
    if let Ok(mut list) = TO_SAY.lock() {
        list.push((title.to_owned(), text.to_owned()));
    }
    unsafe { PostMessageW(hwnd as HWND, WM_SAY, 0, 0) };
}

fn tip_text(st: &Tray) -> String {
    let hyper = match st.cfg.hyper_key_enabled {
        true => "on",
        false => "off",
    };
    let mut more = Vec::new();
    if st.cfg.has(Feature::HyperKey) {
        more.push(format!("\nHyper Key: {hyper}"));
    }
    if st.awake.mode() != KeepAwakeMode::Off {
        let left = st.awake.mode().status_text().to_lowercase();
        more.push(format!("\nKeep Awake: {left}"));
    }
    if st.cfg.speakers_together && st.cfg.has(Feature::Sound) {
        more.push("\nCombine sound: on".into());
    }
    let mut tip = format!("Keystone{}", lights::lines(&st.in_use));
    for line in more {
        // Windows shows no more than this.
        if (tip.clone() + &line).encode_utf16().count() <= 127 {
            tip += &line;
        }
    }
    tip
}

unsafe fn ensure_tray_icon(st: &mut Tray) {
    let mut nid = icon_data(st);
    nid.uFlags |= NIF_MESSAGE;
    nid.uCallbackMessage = WM_TRAY_ICON;
    st.icon_added = Shell_NotifyIconW(NIM_ADD, &nid) != 0
        // Already there, for example after a call that timed out.
        || Shell_NotifyIconW(NIM_MODIFY, &nid) != 0;
    update_timer(st);
}

unsafe fn icon_data(st: &Tray) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = st.hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_TIP;
    nid.hIcon = if st.cfg.hyper_key_enabled || !st.cfg.has(Feature::HyperKey) {
        st.icon_active
    } else {
        st.icon_paused
    };
    copy_text(&mut nid.szTip, &tip_text(st));
    nid
}

unsafe fn update_tray_icon(st: &mut Tray) {
    let tip = tip_text(st);
    if tip != st.tip {
        st.tip = tip;
        Shell_NotifyIconW(NIM_MODIFY, &icon_data(st));
    }
}

/// Switches between the white and the dark mark when the taskbar theme changes.
unsafe fn refresh_icon_theme(st: &mut Tray) {
    let light_mark = !taskbar_is_light();
    if light_mark == st.light_mark {
        return;
    }
    st.light_mark = light_mark;
    redraw_icon(st);
}

unsafe fn redraw_icon(st: &mut Tray) {
    let old = (st.icon_active, st.icon_paused);
    let colors = lights::colors(&st.in_use);
    (st.icon_active, st.icon_paused) = create_icons(st.light_mark, &colors);
    Shell_NotifyIconW(NIM_MODIFY, &icon_data(st));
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

/// The icon while the Hyper Key is on, and while it is off.
unsafe fn create_icons(light: bool, lights: &icon::Lights) -> (HICON, HICON) {
    let size = GetSystemMetrics(SM_CXSMICON).max(16) as u32;
    let make = |paused| {
        let image = match lights.iter().all(Option::is_none) {
            true => icon::render(size, icon::Style::Tray { light, paused }),
            false => icon::render_lights(size, light, paused, lights),
        };
        to_hicon(&image, size)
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
