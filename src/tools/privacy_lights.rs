//! Dots under the tray icon while an app uses the microphone, the camera or the screen.

use super::{Group, Page, Shell, Tool};
use crate::core::features::Feature;
use crate::lights;
use crate::tray::WM_LIGHTS;
use crate::ui::panel;
use crate::ui::theme::{self, glyph};
use eframe::egui::{self, RichText};
use std::time::Duration;

pub static TOOL: Tool = Tool {
    id: Feature::PrivacyLights,
    key: "privacy_lights",
    name: "Privacy lights",
    detail: "See when an app uses the microphone, camera or screen",
    icon: glyph::LOCK,
    group: Group::System,
    words: "mic camera recording in use spy webcam",
    background: true,
    page: || Box::<Lights>::default(),
    shortcuts: |_, _| {},
    tray: Some(|t, on| lights::set_on(on, t.hwnd, WM_LIGHTS)),
};

#[derive(Default)]
struct Lights;

impl Page for Lights {
    fn draw(&mut self, ui: &mut egui::Ui, _: &mut Shell) {
        // Only looks here while this page is shown.
        lights::set_on(true, std::ptr::null_mut(), 0);
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section(ui, "In use right now");
            panel::in_use(ui, &lights::found());
            ui.add_space(4.0);
            let text = "Point at the tray icon to see which app it is.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
        });
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    fn leave(&mut self, _: &mut Shell) {
        lights::set_on(false, std::ptr::null_mut(), 0);
    }
}
