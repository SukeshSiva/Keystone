//! Display presets: which monitors are on and how they are arranged.

use super::{Group, Page, Shell, Shortcuts, Tool};
use crate::config::{AppConfig, DisplayPreset};
use crate::core::display::{self, MonitorInfo};
use crate::core::features::Feature;
use crate::core::hotkeys::HotkeyAction;
use crate::ui::theme::{self, glyph};
use eframe::egui::{self, RichText};

pub static TOOL: Tool = Tool {
    id: Feature::Presets,
    key: "presets",
    name: "Display presets",
    detail: "Save monitor layouts and switch between them",
    icon: glyph::DISPLAY,
    group: Group::Screens,
    words: "monitor layout arrange toggle rename resolution second screen",
    background: false,
    page: || Box::<Presets>::default(),
    shortcuts,
    tray: None,
};

fn shortcuts(cfg: &AppConfig, add: &mut Shortcuts) {
    add(
        HotkeyAction::CyclePreset,
        cfg.cycle_hotkey_modifiers,
        cfg.cycle_hotkey_vk,
        "Next preset",
    );
    add(
        HotkeyAction::QuickToggle,
        cfg.hotkey_modifiers,
        cfg.hotkey_vk,
        "Toggle selected monitors",
    );
    for p in &cfg.presets {
        let action = HotkeyAction::ApplyPreset(p.id.clone());
        add(action, p.hotkey_modifiers, p.hotkey_vk, &p.name);
    }
}

#[derive(Default)]
struct Presets {
    monitors: Vec<MonitorInfo>,
    looked: bool,
    editing: Option<DisplayPreset>,
    /// The monitor, its own name, and the new one.
    renaming: Option<(String, String, String)>,
}

impl Page for Presets {
    fn header(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        if theme::primary_button(ui, "Save current layout").clicked() {
            self.editing = Some(display::capture_preset_from_current(&mut shell.cfg, ""));
        }
        if ui.button("Refresh").clicked() {
            self.monitors = display::get_monitors(&mut shell.cfg, true);
            shell.status = format!("Detected {} display(s)", self.monitors.len());
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        if !std::mem::replace(&mut self.looked, true) {
            self.monitors = display::get_monitors(&mut shell.cfg, false);
        }
        self.presets_card(ui, shell);
        ui.add_space(12.0);
        self.monitors_card(ui, shell);
        ui.add_space(12.0);
        self.preset_shortcuts(ui, shell);
    }

    fn dialogs(&mut self, ctx: &egui::Context, shell: &mut Shell) {
        if let Some((id, hardware, mut name)) = self.renaming.take() {
            let mut open = true;
            let (mut save, mut cancel) = (false, false);
            egui::Window::new("Rename monitor")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    let r = theme::text_field(ui, &mut name, &hardware, 280.0);
                    save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.label(
                        RichText::new("Leave it empty to use the monitor's own name.")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        save |= theme::primary_button(ui, "Save").clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                });
            if save {
                let name = name.trim();
                let label = if name == hardware { "" } else { name };
                shell.cfg.set_custom_label(&id, &hardware, label);
                shell.save("Saved");
                self.monitors = display::get_monitors(&mut shell.cfg, false);
            } else if open && !cancel {
                self.renaming = Some((id, hardware, name));
            }
        }

        if let Some(mut preset) = self.editing.take() {
            let mut keep_open = true;
            let mut save = false;
            let mut cancel_preset = false;
            egui::Window::new("Display preset")
                .open(&mut keep_open)
                .collapsible(false)
                .resizable(false)
                .default_width(440.0)
                .show(ctx, |ui| {
                    ui.label("Name");
                    theme::text_field(ui, &mut preset.name, "", 380.0);
                    ui.add_space(6.0);
                    ui.label("Monitors to turn on");
                    for m in &self.monitors {
                        let mut on = preset
                            .find_monitor_state(&m.stable_id)
                            .map(|s| s.enabled)
                            .unwrap_or(m.is_active);
                        if ui.checkbox(&mut on, &m.friendly_name).changed() {
                            preset.set_monitor_state(&m.stable_id, on);
                        }
                    }
                    ui.add_space(6.0);
                    ui.checkbox(
                        &mut preset.include_in_cycle,
                        "Include when switching to the next preset",
                    );
                    ui.checkbox(
                        &mut preset.disable_unlisted,
                        "Turn off monitors that aren't listed here",
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Shortcut");
                        let own = HotkeyAction::ApplyPreset(preset.id.clone());
                        let (mods, vk) = (&mut preset.hotkey_modifiers, &mut preset.hotkey_vk);
                        shell.shortcut_button(ui, &own, mods, vk);
                        if preset.hotkey_vk != 0 && ui.button("Remove").clicked() {
                            preset.hotkey_modifiers = 0;
                            preset.hotkey_vk = 0;
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, "Save").clicked() {
                            save = true;
                        }
                        if ui.button("Cancel").clicked() {
                            save = false;
                            cancel_preset = true;
                        }
                    });
                });
            if save {
                if preset.name.trim().is_empty() {
                    preset.name = "Preset".into();
                }
                shell.cfg.upsert_preset(preset);
                shell.save("Saved preset");
            } else if keep_open && !cancel_preset {
                self.editing = Some(preset);
            }
        }
    }
}

impl Presets {
    fn presets_card(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section(ui, "Presets");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Next preset").clicked() {
                        let r = display::cycle_preset(&mut shell.cfg);
                        shell.status = r.message;
                        self.monitors = display::get_monitors(&mut shell.cfg, false);
                    }
                    if ui.button("New preset").clicked() {
                        let mut p = DisplayPreset::default();
                        for m in &self.monitors {
                            p.set_monitor_state(&m.stable_id, m.is_active);
                        }
                        self.editing = Some(p);
                    }
                });
            });
            ui.add_space(8.0);

            if shell.cfg.presets.is_empty() {
                ui.label(
                    RichText::new(
                        "No presets yet. Save your current layout to make the first one.",
                    )
                    .color(theme::TEXT_MUTED),
                );
            } else {
                let mut apply_id: Option<String> = None;
                let mut edit_preset: Option<DisplayPreset> = None;
                let mut delete_id: Option<String> = None;

                for p in &shell.cfg.presets {
                    theme::item_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(theme::bold(&p.name, 13.5));
                                    theme::pill(
                                        ui,
                                        &p.counts_summary(),
                                        theme::CYAN,
                                        theme::ACCENT_SOFT,
                                    );
                                    if p.hotkey_vk != 0 {
                                        theme::pill(
                                            ui,
                                            &shell
                                                .cfg
                                                .format_hotkey(p.hotkey_modifiers, p.hotkey_vk),
                                            theme::TEXT_SECONDARY,
                                            theme::CARD_HOVER,
                                        );
                                    }
                                });
                                ui.label(
                                    RichText::new(display::build_preset_summary(&shell.cfg, p))
                                        .size(11.5)
                                        .color(theme::TEXT_MUTED),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::danger_button(ui, "Delete").clicked() {
                                        delete_id = Some(p.id.clone());
                                    }
                                    if ui.button("Edit").clicked() {
                                        edit_preset = Some(p.clone());
                                    }
                                    if theme::primary_button(ui, "Apply").clicked() {
                                        apply_id = Some(p.id.clone());
                                    }
                                },
                            );
                        });
                    });
                }

                if let Some(id) = apply_id {
                    if let Some(p) = shell.cfg.find_preset(&id).cloned() {
                        let r = display::apply_preset(&mut shell.cfg, &p);
                        shell.status = r.message;
                        self.monitors = display::get_monitors(&mut shell.cfg, false);
                    }
                }
                if let Some(p) = edit_preset {
                    self.editing = Some(p);
                }
                if let Some(id) = delete_id {
                    if let Some(i) = shell.cfg.presets.iter().position(|p| p.id == id) {
                        let p = shell.cfg.presets[i].clone();
                        let startup = shell.cfg.startup_preset_id == id;
                        shell.cfg.delete_preset(&id);
                        shell.deleted(format!("Deleted {}", p.name), move |c| {
                            if startup {
                                c.startup_preset_id = p.id.clone();
                            }
                            c.presets.insert(i.min(c.presets.len()), p);
                        });
                    }
                }
            }
        });
    }

    fn monitors_card(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section(ui, "Your monitors");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Toggle selected").clicked() {
                        let ids = shell.cfg.selected_monitor_ids.clone();
                        let r = display::toggle_monitors(&mut shell.cfg, &ids);
                        shell.status = r.message;
                        self.monitors = display::get_monitors(&mut shell.cfg, false);
                    }
                });
            });
            ui.add_space(8.0);

            let mut changed_sel = false;
            let mut forget_id: Option<String> = None;
            if !self.monitors.is_empty() {
                let text = "Tick the monitors that \"Toggle selected\" turns on or off.";
                ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            }

            for m in &self.monitors {
                let mut checked = shell.cfg.is_selected(&m.stable_id);
                theme::item_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if theme::checkbox(ui, &mut checked).changed() {
                            shell.cfg.set_selected(&m.stable_id, checked);
                            changed_sel = true;
                        }
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(theme::bold(&m.friendly_name, 13.5));
                                if !m.is_connected {
                                    theme::pill(ui, "Offline", theme::TEXT_MUTED, theme::CARD_BG);
                                } else if m.is_active {
                                    theme::pill(
                                        ui,
                                        if m.is_primary { "Primary" } else { "On" },
                                        theme::GREEN,
                                        theme::GREEN_SOFT,
                                    );
                                } else {
                                    theme::pill(ui, "Off", theme::AMBER, theme::AMBER_SOFT);
                                }
                            });
                            ui.label(
                                RichText::new(m.details())
                                    .size(11.5)
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !m.is_connected && ui.button("Forget").clicked() {
                                forget_id = Some(m.stable_id.clone());
                            }
                            if ui.button("Rename").clicked() {
                                self.renaming = Some((
                                    m.stable_id.clone(),
                                    m.hardware_name.clone(),
                                    m.friendly_name.clone(),
                                ));
                            }
                        });
                    });
                });
            }

            if changed_sel {
                shell.save("Updated quick-toggle monitor selection");
            }
            if let Some(id) = forget_id {
                shell.cfg.forget_monitor(&id);
                shell.save("Forgot offline monitor");
                self.monitors = display::get_monitors(&mut shell.cfg, false);
            }
        });
    }

    fn preset_shortcuts(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "Shortcuts and startup");
            shell.shortcut_row(
                ui,
                HotkeyAction::CyclePreset,
                "Next preset",
                "Switches between your presets",
                |c| (&mut c.cycle_hotkey_modifiers, &mut c.cycle_hotkey_vk),
            );
            shell.shortcut_row(
                ui,
                HotkeyAction::QuickToggle,
                "Toggle selected monitors",
                "Turns the ticked monitors on or off",
                |c| (&mut c.hotkey_modifiers, &mut c.hotkey_vk),
            );
            let before = shell.cfg.startup_preset_id.clone();
            theme::setting_row(ui, "When Keystone starts", "", |ui| {
                let current = shell.cfg.find_preset(&before);
                let text = current
                    .map_or("Leave displays alone", |p| &p.name)
                    .to_owned();
                let chosen = &mut shell.cfg.startup_preset_id;
                egui::ComboBox::from_id_salt("startup preset")
                    .selected_text(text)
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(chosen, String::new(), "Leave displays alone");
                        for p in &shell.cfg.presets {
                            ui.selectable_value(chosen, p.id.clone(), format!("Apply {}", p.name));
                        }
                    });
            });
            if shell.cfg.startup_preset_id != before {
                shell.save("Saved");
            }
        });
    }
}
