//! Keep Awake: stops the PC from going to sleep.

use super::{Group, Page, Shell, Tool};
use crate::config::unix_now;
use crate::core::features::Feature;
use crate::core::keep_awake::KeepAwakeMode;
use crate::core::screen_timer;
use crate::ui::awake_monitors;
use crate::ui::theme::{self, glyph};
use eframe::egui;
use std::time::Duration;

pub static TOOL: Tool = Tool {
    id: Feature::KeepAwake,
    key: "keep_awake",
    name: "Keep Awake",
    detail: "Stop the PC from going to sleep",
    icon: glyph::COFFEE,
    group: Group::System,
    words: "caffeine sleep timer monitors",
    background: false,
    page: || Box::<KeepAwake>::default(),
    shortcuts: |_, _| {},
    tray: Some(|t, _| t.awake.sync(&t.cfg)),
};

#[derive(Default)]
struct KeepAwake;

impl Page for KeepAwake {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        // The time left is shown.
        ui.ctx().request_repaint_after(Duration::from_secs(5));
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let mode = KeepAwakeMode::from_config(&shell.cfg);
            ui.horizontal(|ui| {
                theme::section(ui, "Keep Awake");
                if mode != KeepAwakeMode::Off {
                    theme::pill(ui, &mode.status_text(), theme::GREEN, theme::GREEN_SOFT);
                }
            });
            let mut changed = theme::toggle_row(
                ui,
                "Never sleep",
                "Stays on after a restart",
                &mut shell.cfg.keep_awake_always_on,
            );
            if changed {
                shell.cfg.keep_awake_until = 0;
            }
            theme::setting_row(ui, "Stay awake for a while", "", |ui| {
                for (mins, label) in [
                    (240u64, "4 hours"),
                    (120, "2 hours"),
                    (60, "1 hour"),
                    (30, "30 min"),
                ] {
                    if ui.button(label).clicked() {
                        shell.cfg.keep_awake_always_on = false;
                        shell.cfg.keep_awake_until = unix_now() + mins * 60;
                        changed = true;
                    }
                }
                if matches!(mode, KeepAwakeMode::Until(_)) && ui.button("Stop").clicked() {
                    shell.cfg.keep_awake_until = 0;
                    changed = true;
                }
            });
            let stay_on = shell.cfg.keep_awake_keep_screen_on;
            let detail = match stay_on {
                true => "Stay on while Keep Awake is on",
                false => "Sleep while the PC stays awake",
            };
            let mut change = None;
            theme::setting_row(ui, "Monitors", detail, |ui| {
                change = awake_monitors::show(ui, stay_on, screen_timer::get());
            });
            let timer_set = change.is_none_or(|c| c.set_timer());
            if let Some(c) = change.filter(|_| timer_set) {
                c.apply(&mut shell.cfg);
                changed = true;
            }
            if changed {
                shell.save("Saved");
            }
            if !timer_set {
                shell.status = "Windows didn't take the new time".to_string();
            }
        });
    }
}
