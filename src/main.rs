#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod color;
mod config;
mod core;
mod glass;
mod icon;
mod ipc;
mod lights;
mod markdown;
mod note_edit;
mod note_files;
mod note_format;
mod note_menu;
mod notes;
mod tools;
mod tray;
mod ui;

use crate::cli::CliArgs;
use crate::config::AppConfig;
use crate::ipc::Messages;

fn main() {
    unsafe {
        let _ = windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }

    core::crash::watch();
    let args = CliArgs::parse();
    // With admin rights, so it does this and nothing else.
    if let Some(change) = &args.startup_change {
        std::process::exit(core::startup::run_change(change));
    }
    if args.startup_check {
        // Turned off as a whole, so it changes nothing.
        let off = |c: AppConfig| !c.has(core::features::Feature::Startup);
        if AppConfig::read().ok().flatten().is_some_and(off) {
            std::process::exit(0);
        }
        std::process::exit(core::keep_off::run_check());
    }
    if let Some(id) = &args.video_job {
        std::process::exit(core::video::run_job(id));
    }
    if args.video_setup {
        std::process::exit(core::video_tools::run_setup());
    }
    if args.screens_off {
        std::process::exit(core::screens_off::run());
    }
    if let Some(seconds) = args.clean_keyboard {
        if let Err(e) = ui::run_clean(seconds) {
            AppConfig::log(&format!("Keyboard cleaning error: {e}"));
        }
        return;
    }
    let (mut cfg, _is_first_run) = AppConfig::load();
    let msgs = Messages::register();

    if args.is_cli_command() {
        let code = cli::run_cli(&args, &mut cfg, &msgs);
        std::process::exit(code);
    }

    // Separate on-demand Settings UI process (drops 100% of GPU/font RAM when closed!)
    if args.ui {
        if let Err(e) = ui::run_ui(cfg, msgs) {
            AppConfig::log(&format!("UI error: {e}"));
        }
        return;
    }

    if args.color {
        if let Err(e) = ui::run_color(cfg) {
            AppConfig::log(&format!("Color window error: {e}"));
        }
        return;
    }

    if args.panel || args.controls || args.video.is_some() {
        let controls = !args.panel;
        if let Err(e) = ui::run_panel(msgs, controls, args.video, args.edit_menu) {
            AppConfig::log(&format!("Panel error: {e}"));
        }
        return;
    }

    // Headless tray daemon mode (single-instance)
    let Some(_mutex) = ipc::acquire_single_instance() else {
        if !args.tray {
            ipc::notify_daemon(msgs.show_ui, 0, 0);
        }
        return;
    };

    tray::run_daemon(cfg, msgs, !args.tray);
}
