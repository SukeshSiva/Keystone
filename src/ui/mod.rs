pub mod app;
pub mod color;
pub mod panel;
pub mod slider;
pub mod theme;

use crate::config::AppConfig;
use crate::glass;
use crate::icon;
use crate::ipc::{self, wide, Messages};
use crate::{note_files, notes};
use eframe::egui;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

const UI_TITLE: &str = "Keystone";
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
        // Already open: bring it to the front.
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), wide(UI_TITLE).as_ptr());
            if !hwnd.is_null() {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
        }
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

pub fn run_panel(msgs: Messages, controls: bool) -> eframe::Result<()> {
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
            Ok(Box::new(panel::Panel::new(&cc.egui_ctx, msgs, controls)))
        }),
    )
}
