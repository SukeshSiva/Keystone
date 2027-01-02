//! What starts with Windows. The page itself is in `crate::ui::startup`.

use super::{Group, Page, Shell, Tool};
use crate::core::features::Feature;
use crate::ui::startup::StartupPage;
use crate::ui::theme::glyph;
use eframe::egui;

pub static TOOL: Tool = Tool {
    id: Feature::Startup,
    key: "startup",
    name: "Startup",
    detail: "See and change what starts with Windows",
    icon: glyph::POWER,
    group: Group::System,
    words: "autostart boot services tasks memory cpu",
    background: false,
    page: || {
        let mut list = StartupPage::default();
        list.refresh();
        Box::new(Startup(list))
    },
    shortcuts: |_, _| {},
    tray: None,
};

struct Startup(StartupPage);

impl Page for Startup {
    fn header(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        if let Some(m) = self.0.buttons(ui, &shell.cfg.startup_list_address) {
            shell.status = m;
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        if let Some(m) = self.0.draw(ui) {
            shell.status = m;
        }
    }

    fn leave(&mut self, shell: &mut Shell) {
        if let Some(rest) = self.0.finish() {
            shell.before_exit.push(Box::new(rest));
        }
    }

    /// The list has more to say in a line.
    fn width(&self) -> f32 {
        1300.0
    }
}
