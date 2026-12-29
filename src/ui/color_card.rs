//! The Color part of the Monitors page: which profile is in use, and the way into the
//! calibration window.

use super::color;
use super::theme;
use crate::color::store::Store;
use crate::config::AppConfig;
use eframe::egui::{self, RichText};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

#[derive(Default)]
pub struct ColorCard {
    store: Store,
    seen: Option<SystemTime>,
    /// Another profile being put to use, which takes a moment.
    switching: Option<JoinHandle<String>>,
}

impl ColorCard {
    /// Returns something to say to the user.
    pub fn draw(&mut self, ui: &mut egui::Ui, cfg: &AppConfig) -> Option<String> {
        let mut message = None;
        if self.switching.as_ref().is_some_and(|t| t.is_finished()) {
            message = self.finish();
        }
        let saved = Store::saved_at();
        if saved != self.seen {
            self.seen = saved;
            self.store = Store::load();
        }
        let calibrating = super::is_open(super::COLOR_TITLE);
        let busy = self.switching.is_some();
        if calibrating || busy {
            let wait = if busy { 100 } else { 1000 };
            ui.ctx().request_repaint_after(Duration::from_millis(wait));
        }

        let mut pick: Option<Option<String>> = None;
        let mut open = false;
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::section(ui, "Color");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        open = theme::primary_button(ui, "Calibrate colors").clicked();
                    });
                });
            });
            let text = "Make your monitors match in a small window of its own.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            ui.add_space(4.0);

            let used = |id: &str| self.store.active.values().any(|a| a == id);
            let now: Vec<_> = self.store.profiles.iter().filter(|p| used(&p.id)).collect();
            let detail = match (calibrating, now.as_slice()) {
                (true, _) => "Open in the calibration window".to_owned(),
                (_, []) => "Your monitors as they are by themselves".to_owned(),
                (_, list) => {
                    let names: Vec<_> = list.iter().map(|p| p.monitor_names()).collect();
                    format!("For {}", names.join(", "))
                }
            };
            theme::setting_row(ui, "Color profile", &detail, |ui| {
                ui.add_enabled_ui(!busy && !calibrating, |ui| {
                    let names: Vec<_> = now.iter().map(|p| p.name.as_str()).collect();
                    let text = match names.is_empty() {
                        true => "No profile".to_owned(),
                        false => names.join(", "),
                    };
                    theme::dropdown(ui, "color profile", text, (200.0, 260.0), |ui| {
                        if ui.selectable_label(now.is_empty(), "No profile").clicked() {
                            pick = Some(None);
                        }
                        for p in &self.store.profiles {
                            let r = ui.selectable_label(used(&p.id), &p.name);
                            if r.on_hover_text(p.monitor_names()).clicked() {
                                pick = Some(Some(p.id.clone()));
                            }
                        }
                    });
                });
            });
        });

        if let Some(id) = pick {
            let cfg = cfg.clone();
            self.switching = Some(std::thread::spawn(move || {
                color::switch(id.as_deref(), &cfg)
            }));
            message = Some("Changing colors...".into());
        }
        if open {
            message = Some(match super::open_window("--color") {
                Ok(()) => {
                    // Out of the way: the colors are what there is to look at.
                    let minimize = egui::ViewportCommand::Minimized(true);
                    ui.ctx().send_viewport_cmd(minimize);
                    String::new()
                }
                Err(e) => format!("Couldn't open the calibration window: {e}"),
            });
        }
        message
    }

    /// Waits for a change that is still going on.
    pub fn finish(&mut self) -> Option<String> {
        self.switching.take()?.join().ok()
    }
}
