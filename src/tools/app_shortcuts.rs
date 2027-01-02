//! Opens apps, folders and links with a shortcut.

use super::{Group, Page, Shell, Shortcuts, Tool};
use crate::config::{AppConfig, AppShortcut};
use crate::core::features::Feature;
use crate::core::hotkeys::HotkeyAction;
use crate::core::launcher;
use crate::ui::theme::{self, glyph};
use eframe::egui::{self, RichText};

pub static TOOL: Tool = Tool {
    id: Feature::Apps,
    key: "apps",
    name: "App shortcuts",
    detail: "Open apps, folders and links with a shortcut",
    icon: glyph::APPS,
    group: Group::Keyboard,
    words: "launch launcher hotkey program website",
    background: false,
    page: || Box::<Apps>::default(),
    shortcuts,
    tray: None,
};

fn shortcuts(cfg: &AppConfig, add: &mut Shortcuts) {
    for a in &cfg.app_shortcuts {
        let action = HotkeyAction::LaunchApp(a.id.clone());
        add(action, a.hotkey_modifiers, a.hotkey_vk, &a.name);
    }
}

#[derive(Default)]
struct Apps {
    editing: Option<AppShortcut>,
}

impl Page for Apps {
    fn header(&mut self, ui: &mut egui::Ui, _: &mut Shell) {
        if theme::primary_button(ui, "New shortcut").clicked() {
            self.editing = Some(AppShortcut::default());
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            if shell.cfg.app_shortcuts.is_empty() {
                ui.label(
                    RichText::new(
                        "No shortcuts yet. Add an app, folder or website to open it with a key.",
                    )
                    .color(theme::TEXT_MUTED),
                );
            } else {
                let mut run_item: Option<AppShortcut> = None;
                let mut edit_item: Option<AppShortcut> = None;
                let mut delete_id: Option<String> = None;

                for a in &shell.cfg.app_shortcuts {
                    theme::item_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(theme::bold(&a.name, 13.5));
                                    if a.hotkey_vk != 0 {
                                        theme::pill(
                                            ui,
                                            &shell
                                                .cfg
                                                .format_hotkey(a.hotkey_modifiers, a.hotkey_vk),
                                            theme::CYAN,
                                            theme::ACCENT_SOFT,
                                        );
                                    }
                                    if !a.focus_if_running {
                                        theme::pill(
                                            ui,
                                            "New window",
                                            theme::TEXT_SECONDARY,
                                            theme::CARD_HOVER,
                                        );
                                    }
                                });
                                // Room for the buttons; hover shows the whole path.
                                ui.set_max_width((ui.available_width() - 240.0).max(120.0));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&a.target)
                                            .size(12.0)
                                            .color(theme::TEXT_MUTED),
                                    )
                                    .truncate(),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::danger_button(ui, "Delete").clicked() {
                                        delete_id = Some(a.id.clone());
                                    }
                                    if ui.button("Edit").clicked() {
                                        edit_item = Some(a.clone());
                                    }
                                    if theme::primary_button(ui, "Launch").clicked() {
                                        run_item = Some(a.clone());
                                    }
                                },
                            );
                        });
                    });
                }

                if let Some(a) = run_item {
                    match launcher::execute_shortcut(&a) {
                        Ok(m) => shell.status = m,
                        Err(e) => shell.status = e,
                    }
                }
                if let Some(a) = edit_item {
                    self.editing = Some(a);
                }
                if let Some(id) = delete_id {
                    if let Some(i) = shell.cfg.app_shortcuts.iter().position(|a| a.id == id) {
                        let a = shell.cfg.app_shortcuts[i].clone();
                        shell.cfg.delete_app(&id);
                        shell.deleted(format!("Deleted {}", a.name), move |c| {
                            c.app_shortcuts.insert(i.min(c.app_shortcuts.len()), a);
                        });
                    }
                }
            }
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context, shell: &mut Shell) {
        match (&mut self.editing, shell.picked.take()) {
            (Some(app), Some(row)) => {
                if app.name.trim().is_empty() {
                    let exe = &row.exe_name;
                    app.name = exe.rsplit_once('.').map_or(&**exe, |e| e.0).to_owned();
                }
                app.target = row.full_path;
            }
            (None, _) => shell.close_picker(),
            _ => {}
        }
        if let Some(mut app) = self.editing.take() {
            let mut keep_open = true;
            let mut save = false;
            let mut cancel_app = false;
            let mut pick = false;
            egui::Window::new("App shortcut")
                .open(&mut keep_open)
                .collapsible(false)
                .resizable(false)
                .default_width(480.0)
                .show(ctx, |ui| {
                    ui.label("Name");
                    theme::text_field(ui, &mut app.name, "", 440.0);
                    ui.label("App, folder or website");
                    ui.horizontal(|ui| {
                        let hint = "C:\\... or github.com";
                        theme::text_field(ui, &mut app.target, hint, 240.0);
                        if ui.button("Open apps").clicked() {
                            pick = true;
                        }
                        if ui.button("Browse").clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_file() {
                                app.target = path.to_string_lossy().to_string();
                                if app.name.trim().is_empty() {
                                    app.name = path
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                }
                            }
                        }
                    });
                    ui.label("Arguments (optional)");
                    theme::text_field(ui, &mut app.arguments, "", 440.0);
                    ui.checkbox(
                        &mut app.focus_if_running,
                        "Switch to it if it's already open",
                    );
                    ui.horizontal(|ui| {
                        ui.label("Shortcut");
                        let own = HotkeyAction::LaunchApp(app.id.clone());
                        let (mods, vk) = (&mut app.hotkey_modifiers, &mut app.hotkey_vk);
                        shell.shortcut_button(ui, &own, mods, vk);
                        if app.hotkey_vk != 0 && ui.button("Remove").clicked() {
                            app.hotkey_modifiers = 0;
                            app.hotkey_vk = 0;
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, "Save").clicked() {
                            save = true;
                        }
                        if ui.button("Cancel").clicked() {
                            save = false;
                            cancel_app = true;
                        }
                    });
                });
            if pick {
                shell.pick_app();
            }
            if save && app.target.trim().is_empty() {
                shell.status = "Choose what to open first".into();
                save = false;
            }
            if save {
                if app.name.trim().is_empty() {
                    app.name = app.target.clone();
                }
                shell.cfg.upsert_app(app);
                shell.save("Shortcut saved");
            } else if keep_open && !cancel_app {
                self.editing = Some(app);
            }
        }
    }
}
