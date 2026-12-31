//! The small window that counts down while the keyboard is off, to be cleaned.

use super::theme::{self, glyph};
use crate::core::key_block;
use crate::glass;
use eframe::egui::{self, Color32, FontId, Margin, RichText, Stroke, Vec2};
use std::time::Duration;

pub const SIZE: [f32; 2] = [300.0, 330.0];

/// The times to choose from, all in one row. Returns the one that was clicked.
pub fn choices(ui: &mut egui::Ui) -> Option<u32> {
    theme::equal_buttons(ui, &key_block::CHOICES)
}

pub struct CleanWindow {
    /// How long the full ring is, in seconds.
    total: f32,
    works: bool,
    placed: bool,
}

impl CleanWindow {
    pub fn new(seconds: u32) -> Self {
        Self {
            total: seconds as f32,
            works: key_block::start(seconds),
            placed: false,
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            if !self.works {
                ui.add_space(90.0);
                ui.label(theme::bold(
                    "Windows didn't let Keystone turn the keys off.",
                    14.0,
                ));
                if ui.button("Close").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                return;
            }
            let left = key_block::left().as_secs_f32();
            self.ring(ui, left);
            ui.add_space(10.0);
            let (title, text, color) = if !key_block::works() {
                let text = "Another app gets the keys. Click this window.";
                ("Your keyboard is still on", text, theme::AMBER)
            } else if left > 0.0 {
                let text = "Wipe away. The mouse still works.";
                ("Your keyboard is off", text, theme::TEXT_SECONDARY)
            } else {
                let text = "Let go of all keys to finish.";
                ("Almost done", text, theme::TEXT_SECONDARY)
            };
            ui.label(theme::bold(title, 16.0));
            ui.label(RichText::new(text).color(color));
            ui.add_space(8.0);
            if theme::primary_button(ui, "Turn it back on").clicked() {
                key_block::stop();
            }
            if ui.button("30 seconds more").clicked() {
                key_block::add(30);
                self.total = self.total.max(key_block::left().as_secs_f32());
            }
        });
    }

    fn ring(&self, ui: &mut egui::Ui, left: f32) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(132.0), egui::Sense::hover());
        let (center, radius) = (rect.center(), 60.0);
        let p = ui.painter();
        p.circle_stroke(center, radius, Stroke::new(6.0_f32, theme::BORDER));
        let share = (left / self.total).clamp(0.0, 1.0);
        let points: Vec<_> = (0..=(share * 90.0) as usize)
            .map(|i| i as f32 / 90.0 * std::f32::consts::TAU)
            .map(|a| center + radius * Vec2::new(a.sin(), -a.cos()))
            .collect();
        p.add(egui::Shape::line(
            points,
            Stroke::new(6.0_f32, theme::GREEN),
        ));
        let text = |y: f32, s: String, font: FontId, color: Color32| {
            let at = center + Vec2::new(0.0, y);
            p.text(at, egui::Align2::CENTER_CENTER, s, font, color);
        };
        let icon = FontId::new(18.0, theme::icons());
        text(-28.0, glyph::KEYBOARD.into(), icon, theme::TEXT_SECONDARY);
        let time = FontId::new(32.0, theme::semibold());
        text(6.0, clock(left), time, theme::TEXT_PRIMARY);
    }
}

fn clock(left: f32) -> String {
    let left = left.ceil() as u32;
    format!("{}:{:02}", left / 60, left % 60)
}

impl eframe::App for CleanWindow {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !std::mem::replace(&mut self.placed, true) {
            let hwnd = super::find_own_window(key_block::TITLE);
            if !hwnd.is_null() {
                glass::frost(hwnd, theme::TINT, 200);
                // Keys only stay away from a program with admin rights if that isn't in front.
                crate::ipc::force_foreground(hwnd);
            }
        }
        if self.works && key_block::done() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(Margin::same(20)))
            .show(ctx, |ui| self.draw(ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_reads_like_a_clock() {
        let all = [0.0, 0.2, 30.0, 59.4, 125.0].map(clock);
        assert_eq!(all, ["0:00", "0:01", "0:30", "1:00", "2:05"]);
    }
}
