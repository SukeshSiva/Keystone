//! Makes the monitors look alike. The calibration is in `crate::color`.

use super::{Group, Page, Shell, Tool};
use crate::core::display::{self, MonitorInfo};
use crate::core::features::Feature;
use crate::ui::color_card::ColorCard;
use crate::ui::theme::glyph;
use eframe::egui;

pub static TOOL: Tool = Tool {
    id: Feature::Colors,
    key: "colors",
    name: "Color matching",
    detail: "Make your monitors look alike",
    icon: glyph::COLOR,
    group: Group::Screens,
    words: "colour calibrate profile icc match monitors",
    background: false,
    page: || Box::<Colors>::default(),
    shortcuts: |_, _| {},
    tray: None,
};

#[derive(Default)]
struct Colors {
    card: ColorCard,
    monitors: Option<Vec<MonitorInfo>>,
}

impl Page for Colors {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        let look = || display::get_monitors(&mut shell.cfg, false);
        let monitors = self.monitors.get_or_insert_with(look);
        if let Some(m) = self.card.draw(ui, &shell.cfg, monitors) {
            shell.say(m);
        }
    }

    fn leave(&mut self, shell: &mut Shell) {
        let mut card = std::mem::take(&mut self.card);
        shell.before_exit.push(Box::new(move || {
            card.finish();
        }));
    }
}
