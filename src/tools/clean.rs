//! Turns the keyboard off for a while, so that it can be wiped.

use super::{Group, Page, Shell, Tool};
use crate::core::features::Feature;
use crate::ui::theme::{self, glyph};
use crate::ui::{clean, clean_keyboard};
use eframe::egui::{self, RichText};

pub static TOOL: Tool = Tool {
    id: Feature::Clean,
    key: "clean",
    name: "Keyboard cleaning",
    detail: "Turn the keys off for a moment to wipe them",
    icon: glyph::CLEAN,
    group: Group::Keyboard,
    words: "wipe lock keys off",
    background: false,
    page: || Box::<Clean>::default(),
    shortcuts: |_, _| {},
    tray: None,
};

#[derive(Default)]
struct Clean;

impl Page for Clean {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            theme::section(ui, "Turn the keys off for");
            let text = "The mouse still works, and the keys come back by themselves.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            if let Some(seconds) = clean::choices(ui) {
                if let Err(e) = clean_keyboard(seconds) {
                    shell.status = format!("Couldn't start: {e}");
                }
            }
        });
    }
}
