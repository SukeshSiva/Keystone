//! Sliders for the brightness of the monitors.

use super::{Group, Page, Shell, Tool};
use crate::color::{levels, monitors};
use crate::core::features::Feature;
use crate::ui::brightness::Brightness;
use crate::ui::speakers::Speakers;
use crate::ui::theme::{self, glyph};
use eframe::egui;

pub static TOOL: Tool = Tool {
    id: Feature::Brightness,
    key: "brightness",
    name: "Brightness",
    detail: "Sliders for the brightness of your monitors",
    icon: glyph::AWAKE,
    group: Group::Screens,
    words: "monitor dim bright light slider",
    background: false,
    page: || Box::<Sliders>::default(),
    shortcuts: |_, _| {},
    tray: None,
};

#[derive(Default)]
struct Sliders {
    /// It leaves the monitors alone until a slider moves.
    sliders: Option<Brightness>,
    speakers: Speakers,
}

impl Page for Sliders {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        let (cfg, ctx) = (&shell.cfg, ui.ctx().clone());
        let b = self.sliders.get_or_insert_with(|| {
            let list = monitors::connected(|id, own| cfg.get_display_label(id, own));
            Brightness::new(&ctx, list, &levels::load())
        });
        let sound = self.speakers.button(&shell.cfg);
        let moon = shell.cfg.has(Feature::ScreensOff);
        let card = theme::card_frame().show(ui, |ui| b.show(ui, moon, sound));
        let clicked = card.inner;
        if clicked.screens_off {
            shell.start_window("--screens-off");
        }
        if clicked.sound {
            shell.cfg.speakers_together = !shell.cfg.speakers_together;
            shell.save("Saved");
        }
    }

    /// Remembers the levels, and forgets the monitors.
    fn leave(&mut self, _: &mut Shell) {
        if let Some(mut b) = self.sliders.take() {
            let news = b.finish();
            if !news.is_empty() {
                levels::remember(news);
            }
        }
    }
}
