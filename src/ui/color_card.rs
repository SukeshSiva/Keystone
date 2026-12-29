//! The Color part of the Monitors page: which profile is in use, and the way into the
//! calibration window.

use super::color;
use super::theme;
use crate::color::monitors;
use crate::color::store::Store;
use crate::config::AppConfig;
use crate::core::display::MonitorInfo;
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
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &AppConfig,
        list: &[MonitorInfo],
    ) -> Option<String> {
        let mut message = None;
        if self.switching.as_ref().is_some_and(|t| t.is_finished()) {
            message = self.finish();
        }
        let saved = Store::saved_at();
        if saved != self.seen {
            self.seen = saved;
            self.store = Store::load();
            for m in monitors::connected(|_, own| own.to_owned()) {
                self.store.follow(&m.id, monitors::current_profile(&m));
            }
        }
        let calibrating = super::is_open(super::COLOR_TITLE);
        let busy = self.switching.is_some();
        if calibrating || busy {
            let wait = if busy { 100 } else { 1000 };
            ui.ctx().request_repaint_after(Duration::from_millis(wait));
        }

        let mut pick: Option<(String, Option<String>)> = None;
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
            let text = "Calibrate two monitors to match, and pick a profile for each.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            ui.add_space(4.0);

            for m in list.iter().filter(|m| m.is_active) {
                let id = m.stable_id.as_str();
                let used = self.store.in_use(id);
                let detail = match calibrating {
                    true => "Open in the calibration window",
                    false => "",
                };
                theme::setting_row(ui, &m.friendly_name, detail, |ui| {
                    ui.add_enabled_ui(!busy && !calibrating, |ui| {
                        let text = used.map_or("No profile", |p| &p.name);
                        ui.push_id(id, |ui| {
                            theme::dropdown(ui, "profile", text, (200.0, 260.0), |ui| {
                                if ui.selectable_label(used.is_none(), "No profile").clicked() {
                                    pick = Some((id.to_owned(), None));
                                }
                                for p in self.store.of(id) {
                                    let on = used.is_some_and(|u| u.id == p.id);
                                    if ui.selectable_label(on, &p.name).clicked() {
                                        pick = Some((id.to_owned(), Some(p.id.clone())));
                                    }
                                }
                            });
                        });
                    });
                });
            }
        });

        if let Some((monitor, id)) = pick {
            let cfg = cfg.clone();
            self.switching = Some(std::thread::spawn(move || {
                color::switch(&monitor, id.as_deref(), &cfg)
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
