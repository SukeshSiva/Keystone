//! Plays on several sound outputs at once. What does it is in `crate::core::speakers`.

use super::{Group, Page, Shell, Tool};
use crate::core::features::Feature;
use crate::core::speakers;
use crate::ui::speakers::Speakers;
use crate::ui::theme::glyph;
use eframe::egui;
use std::time::Duration;

pub static TOOL: Tool = Tool {
    id: Feature::Sound,
    key: "sound",
    name: "Combine sound",
    detail: "Play on several sound outputs at once",
    icon: glyph::SPEAKER,
    group: Group::Media,
    words: "audio speakers headphones volume delay echo ticks output main",
    background: true,
    page: || Box::<Sound>::default(),
    shortcuts: |_, _| {},
    tray: Some(|t, _| speakers::sync(&t.cfg)),
};

#[derive(Default)]
struct Sound {
    speakers: Speakers,
}

impl Page for Sound {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        if self.speakers.card(ui, &mut shell.cfg) {
            shell.save("Saved");
        }
        // What is plugged in shows up by itself.
        ui.ctx().request_repaint_after(Duration::from_secs(2));
    }

    fn leave(&mut self, _: &mut Shell) {
        self.speakers.leave();
    }
}
