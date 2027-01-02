//! The Hyper Key: Caps Lock as an extra modifier key.

use super::{Group, Page, Shell, Tool};
use crate::config::normalize_exe_name;
use crate::core::features::Feature;
use crate::ui::theme::{self, glyph};
use eframe::egui::{self, RichText};

pub static TOOL: Tool = Tool {
    id: Feature::HyperKey,
    key: "hyper_key",
    name: "Hyper Key",
    detail: "Caps Lock as an extra modifier key",
    icon: glyph::KEYBOARD,
    group: Group::Keyboard,
    words: "caps lock escape modifier games exclude fullscreen",
    background: true,
    page: || Box::<HyperKey>::default(),
    shortcuts: |_, _| {},
    tray: Some(|t, _| t.hyper.sync_config(&t.cfg)),
};

const COMMON_GAMES: &[(&str, &str)] = &[
    ("Valorant", "VALORANT-Win64-Shipping.exe"),
    ("Counter-Strike 2", "cs2.exe"),
    ("League of Legends", "League of Legends.exe"),
    ("Apex Legends", "r5apex.exe"),
    ("Overwatch 2", "Overwatch.exe"),
    ("Fortnite", "FortniteClient-Win64-Shipping.exe"),
    ("Rocket League", "RocketLeague.exe"),
    ("Elden Ring", "eldenring.exe"),
];

#[derive(Default)]
struct HyperKey {
    manual_exe: String,
}

impl Page for HyperKey {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let mut changed = theme::toggle_row(
                ui,
                "Caps Lock is the Hyper Key",
                "Turn this off to pause it. The tray menu can do that too",
                &mut shell.cfg.hyper_key_enabled,
            );
            let chord = format!("Sends {}", shell.cfg.format_hyper_chord());
            theme::setting_row(ui, "While held", &chord, |ui| {
                // Laid out from the right.
                for (on, label) in [
                    (&mut shell.cfg.hyper_key_mod_win, "Win"),
                    (&mut shell.cfg.hyper_key_mod_shift, "Shift"),
                    (&mut shell.cfg.hyper_key_mod_alt, "Alt"),
                    (&mut shell.cfg.hyper_key_mod_ctrl, "Ctrl"),
                ] {
                    let (fg, bg) = if *on {
                        (theme::ON_ACCENT, theme::ACCENT)
                    } else {
                        (theme::TEXT_SECONDARY, theme::INPUT_BG)
                    };
                    let key = egui::Button::new(RichText::new(label).color(fg)).fill(bg);
                    if ui.add(key).clicked() {
                        *on = !*on;
                        changed = true;
                    }
                }
            });
            theme::setting_row(
                ui,
                "More shortcuts",
                "Hold Shift, Ctrl, Alt or Win with it for another set each",
                |_| {},
            );
            theme::setting_row(ui, "When tapped", "", |ui| {
                let options = [
                    ("CapsLock", "Caps Lock"),
                    ("Escape", "Escape"),
                    ("None", "Nothing"),
                ];
                if let Some(v) = theme::segmented(ui, &options, &shell.cfg.hyper_key_tap_action) {
                    shell.cfg.hyper_key_tap_action = v.to_string();
                    changed = true;
                }
            });
            theme::setting_row(ui, "Tap length", "Holding it longer isn't a tap", |ui| {
                let slider = egui::Slider::new(&mut shell.cfg.hyper_key_tap_timeout_ms, 80..=800)
                    .suffix(" ms");
                // Saved on release, not on every step of a drag.
                let r = ui.add(slider);
                changed |= r.drag_stopped() || (r.changed() && !r.dragged());
            });
            changed |= theme::toggle_row(
                ui,
                "Pause in fullscreen",
                "Caps Lock works normally in fullscreen apps and games",
                &mut shell.cfg.hyper_key_pause_in_fullscreen,
            );
            if changed {
                shell.save("Saved");
            }
        });

        ui.add_space(12.0);

        // Exclusions card
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section(ui, "Off in these apps");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("Common games", |ui| {
                        for (label, exe) in COMMON_GAMES {
                            if ui.button(format!("{label} ({exe})")).clicked() {
                                exclude(shell, exe);
                                ui.close_menu();
                            }
                        }
                    });
                    if theme::primary_button(ui, "Choose app").clicked() {
                        shell.pick_app();
                    }
                });
            });
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                let resp = theme::text_field(ui, &mut self.manual_exe, "e.g. cs2.exe", 260.0);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Add").clicked() || enter) && !self.manual_exe.trim().is_empty() {
                    let exe = std::mem::take(&mut self.manual_exe);
                    exclude(shell, &exe);
                }
            });

            ui.add_space(8.0);
            let mut remove_idx: Option<usize> = None;
            for (i, exe) in shell.cfg.hyper_key_excluded_apps.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(exe);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Remove").clicked() {
                            remove_idx = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove_idx {
                let exe = shell.cfg.hyper_key_excluded_apps.remove(i);
                shell.deleted(format!("Removed {exe}"), move |c| {
                    let list = &mut c.hyper_key_excluded_apps;
                    list.insert(i.min(list.len()), exe);
                });
            }
        });
    }

    fn dialogs(&mut self, _: &egui::Context, shell: &mut Shell) {
        if let Some(app) = shell.picked.take() {
            exclude(shell, &app.exe_name);
        }
    }
}

fn exclude(shell: &mut Shell, exe: &str) {
    let norm = normalize_exe_name(exe);
    let list = &mut shell.cfg.hyper_key_excluded_apps;
    if list.iter().any(|e| e.eq_ignore_ascii_case(&norm)) {
        shell.status = format!("{norm} is already in the list");
    } else {
        list.push(norm.clone());
        shell.save(format!("Off in {norm}"));
    }
}
