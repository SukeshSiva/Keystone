//! Turns off the screens while the PC keeps running.

use super::{Group, Page, Shell, Tool};
use crate::core::features::Feature;
use crate::ui::theme::{self, glyph};
use eframe::egui;

pub static TOOL: Tool = Tool {
    id: Feature::ScreensOff,
    key: "screens_off",
    name: "Turn off the screens",
    detail: "Dark screens while the PC keeps running",
    icon: glyph::MOON,
    group: Group::Screens,
    words: "moon dark night sleep monitor",
    background: false,
    page: || Box::<ScreensOff>::default(),
    shortcuts: |_, _| {},
    tray: None,
};

#[derive(Default)]
struct ScreensOff;

impl Page for ScreensOff {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            let detail = "Until you move the mouse or press a key. The PC keeps running";
            theme::setting_row(ui, "Turn off the screens", detail, |ui| {
                if theme::primary_button(ui, "Turn off").clicked() {
                    shell.start_window("--screens-off");
                }
            });
        });
    }
}
