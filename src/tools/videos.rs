//! Saves videos from a link.

use super::{Group, Page, Shell, Tool};
use crate::core::features::Feature;
use crate::ui::theme::glyph;
use crate::ui::video;
use eframe::egui;

pub static TOOL: Tool = Tool {
    id: Feature::Videos,
    key: "videos",
    name: "Video downloads",
    detail: "Save videos from a link, into your Downloads folder",
    icon: glyph::DOWNLOAD,
    group: Group::Media,
    words: "youtube instagram facebook mp4 mp3 audio music",
    background: false,
    page: || Box::new(Videos(video::Videos::open(""))),
    shortcuts: |_, _| {},
    tray: None,
};

struct Videos(video::Videos);

impl Page for Videos {
    fn header(&mut self, ui: &mut egui::Ui, _: &mut Shell) {
        self.0.page_buttons(ui);
    }

    fn draw(&mut self, ui: &mut egui::Ui, _: &mut Shell) {
        self.0.page(ui);
    }

    fn scrolls(&self) -> bool {
        false // Its lists do that by themselves.
    }
}
