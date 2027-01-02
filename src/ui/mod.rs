pub mod app;
pub mod app_icon;
pub mod awake_monitors;
pub mod brightness;
pub mod clean;
pub mod color;
pub mod color_card;
mod note_text;
mod pages;
pub mod panel;
pub mod shell;
pub mod slider;
pub mod speakers;
pub mod startup;
pub mod theme;
pub mod video;
pub mod widgets;

use crate::config::AppConfig;
use crate::core::{key_block, launcher};
use crate::glass;
use crate::icon;
use crate::ipc::{self, wide, Messages};
use crate::{note_files, notes};
use eframe::egui;
use windows_sys::Win32::Foundation::{
    GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, FindWindowW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow, ShowWindow, ShowWindowAsync,
    SW_RESTORE, SW_SHOWMINNOACTIVE, WM_CLOSE,
};

const UI_TITLE: &str = "Keystone";
const COLOR_TITLE: &str = "Keystone color calibration";
const MIN_SIZE: [f32; 2] = [760.0, 540.0];

/// Asks for the folder to keep sticky notes in. Returns whether one was picked.
fn choose_notes_folder(frame: &eframe::Frame, msgs: &Messages) -> Result<bool, String> {
    let mut dialog = rfd::FileDialog::new()
        .set_title("Where should Keystone save your sticky notes?")
        .set_parent(frame);
    if let Some(current) = note_files::folder() {
        dialog = dialog.set_directory(current);
    }
    let Some(folder) = dialog.pick_folder() else {
        return Ok(false);
    };
    note_files::set_folder(&folder).map_err(|e| format!("Couldn't save: {e}"))?;
    ipc::notify_daemon(msgs.note_cmd, 0, notes::CMD_FOLDER);
    Ok(true)
}

/// `None` if another process already holds the name.
fn single_instance(name: &str) -> Option<HANDLE> {
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 1, wide(name).as_ptr());
        (!h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS).then_some(h)
    }
}

/// The window of this process with this title, if it exists already.
fn find_own_window(title: &str) -> HWND {
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == std::process::id() {
            hwnd
        } else {
            std::ptr::null_mut()
        }
    }
}

fn is_open(title: &str) -> bool {
    unsafe { !FindWindowW(std::ptr::null(), wide(title).as_ptr()).is_null() }
}

/// Brings a window to the front, also when it is minimized.
fn bring_back(title: &str) {
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        if !hwnd.is_null() {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

/// Asks every window of Keystone to close. Each is a process of its own, so quitting the
/// tray alone would leave them open.
pub fn close_windows() {
    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..len]);
        let titles = [
            UI_TITLE,
            COLOR_TITLE,
            panel::title(true),
            panel::title(false),
            key_block::TITLE,
        ];
        if titles.contains(&title.as_str()) {
            let mut id = 0;
            GetWindowThreadProcessId(hwnd, &mut id);
            // Other programs can have a window with this title too.
            let path = launcher::query_process_path(id).unwrap_or_default();
            let name = path.rsplit('\\').next().unwrap_or("").to_lowercase();
            if name.starts_with("keystone-rs") {
                // A hidden window doesn't draw, and only one that draws gets to close.
                if IsWindowVisible(hwnd) == 0 {
                    ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE);
                }
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        1
    }
    unsafe { EnumWindows(Some(each), 0) };
}

/// Starts Keystone once more for one of its other windows.
fn open_window(arg: &str) -> std::io::Result<()> {
    open_with(&[arg])
}

fn open_with(args: &[&str]) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let child = std::process::Command::new(exe).args(args).spawn()?;
    unsafe { AllowSetForegroundWindow(child.id()) };
    Ok(())
}

/// Turns the keyboard off for a while, to clean it.
pub fn clean_keyboard(seconds: u32) -> std::io::Result<()> {
    open_window(&format!("--clean-keyboard={seconds}"))
}

fn window_icon() -> egui::IconData {
    let n = 64;
    egui::IconData {
        rgba: icon::render(n, icon::Style::App),
        width: n,
        height: n,
    }
}

pub fn run_ui(cfg: AppConfig, msgs: Messages) -> eframe::Result<()> {
    let Some(_mutex) = single_instance("Local\\KeystoneRs_Ui_SingleInstance_v1") else {
        bring_back(UI_TITLE); // Already open.
        return Ok(());
    };

    let size = [
        cfg.window_width.clamp(780.0, 1800.0),
        cfg.window_height.clamp(560.0, 1200.0),
    ];
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(UI_TITLE)
            .with_icon(window_icon())
            .with_transparent(true)
            .with_inner_size(size)
            .with_min_inner_size(MIN_SIZE),
        ..Default::default()
    };
    eframe::run_native(
        UI_TITLE,
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            let hwnd = find_own_window(UI_TITLE);
            if !hwnd.is_null() {
                glass::backdrop(hwnd);
            }
            Ok(Box::new(app::KeystoneUi::new(&cc.egui_ctx, cfg, msgs)))
        }),
    )
}

/// The window for calibrating colors. It stays above the test screens and other windows.
pub fn run_color(cfg: AppConfig) -> eframe::Result<()> {
    let Some(_mutex) = single_instance("Local\\KeystoneRs_Color_SingleInstance_v1") else {
        bring_back(COLOR_TITLE); // Already open.
        return Ok(());
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(COLOR_TITLE)
            .with_icon(window_icon())
            .with_inner_size(color::window_size(2))
            .with_min_inner_size(color::min_window_size(1))
            .with_maximize_button(false)
            .with_always_on_top(),
        ..Default::default()
    };
    eframe::run_native(
        COLOR_TITLE,
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            // No glass: it would take on the colors behind it.
            Ok(Box::new(color::ColorWindow::new(&cc.egui_ctx, cfg)))
        }),
    )
}

/// Counts down while the keyboard is off. Nothing of it is left when the window closes.
pub fn run_clean(seconds: u32) -> eframe::Result<()> {
    let Some(_mutex) = single_instance("Local\\KeystoneRs_Clean_SingleInstance_v1") else {
        bring_back(key_block::TITLE);
        return Ok(());
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(key_block::TITLE)
            .with_icon(window_icon())
            .with_transparent(true)
            .with_inner_size(clean::SIZE)
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top(),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        key_block::TITLE,
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            Ok(Box::new(clean::CleanWindow::new(seconds)))
        }),
    )
}

/// With the video downloads open if there is a link for them, which can be empty.
pub fn run_panel(
    msgs: Messages,
    controls: bool,
    video: Option<String>,
    edit: bool,
) -> eframe::Result<()> {
    let Some(_mutex) = single_instance(if controls {
        "Local\\KeystoneRs_Controls_SingleInstance_v1"
    } else {
        "Local\\KeystoneRs_Panel_SingleInstance_v1"
    }) else {
        return Ok(());
    };
    let title = panel::title(controls);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_icon(window_icon())
            .with_transparent(true)
            .with_inner_size(panel::SIZE)
            .with_resizable(false)
            .with_decorations(false)
            .with_taskbar(false)
            .with_always_on_top(),
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            let mut panel = panel::Panel::new(&cc.egui_ctx, msgs, controls);
            if let Some(link) = video {
                panel.open_videos(&link);
            }
            if edit {
                panel.edit();
            }
            Ok(Box::new(panel))
        }),
    )
}
