//! What the monitors do while Keep Awake is on: stay on, or sleep after a while.

use super::theme;
use crate::config::AppConfig;
use crate::core::screen_timer;
use eframe::egui;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    StayOn,
    /// And how many minutes it takes, if that changes.
    Sleep(Option<u32>),
}

impl Change {
    /// Returns whether Windows took the time.
    pub fn set_timer(self) -> bool {
        match self {
            Self::Sleep(Some(minutes)) => screen_timer::set(minutes),
            _ => true,
        }
    }

    pub fn apply(self, cfg: &mut AppConfig) {
        cfg.keep_awake_keep_screen_on = self == Self::StayOn;
    }
}

/// For a layout that runs from the right.
pub fn show(ui: &mut egui::Ui, stay_on: bool, minutes: Option<u32>) -> Option<Change> {
    let time = timer(ui, stay_on, minutes, "After ", 136.0);
    choice(ui, stay_on, minutes).or(time)
}

/// The same for a narrow window: a row for each, so that nothing is cut off.
pub fn rows(ui: &mut egui::Ui, stay_on: bool, minutes: Option<u32>) -> Option<Change> {
    let mut change = None;
    row(ui, "Monitors", |ui| change = choice(ui, stay_on, minutes));
    if !stay_on && minutes.is_some() {
        row(ui, "Sleep after", |ui| {
            change = timer(ui, stay_on, minutes, "", 112.0).or(change);
        });
    }
    change
}

fn row(ui: &mut egui::Ui, name: &str, control: impl FnOnce(&mut egui::Ui)) {
    let size = egui::Vec2::new(ui.available_width(), 32.0);
    let left = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, left, |ui| {
        ui.label(theme::bold(name, 13.0));
        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(right, control);
    });
}

fn timer(
    ui: &mut egui::Ui,
    stay_on: bool,
    minutes: Option<u32>,
    before: &str,
    width: f32,
) -> Option<Change> {
    let mut change = None;
    if let (false, Some(now)) = (stay_on, minutes) {
        let text = format!("{before}{}", screen_timer::label(now));
        let list = |ui: &mut egui::Ui| {
            for m in screen_timer::CHOICES {
                if ui
                    .selectable_label(m == now, screen_timer::label(m))
                    .clicked()
                    && m != now
                {
                    change = Some(Change::Sleep(Some(m)));
                }
            }
        };
        theme::dropdown(ui, "monitor sleep", text, (width, 260.0), list)
            .on_hover_text("The screen timer of Windows. Videos keep the screen on.");
    }
    change
}

fn choice(ui: &mut egui::Ui, stay_on: bool, minutes: Option<u32>) -> Option<Change> {
    let mut change = None;
    let options = [("on", "Stay on"), ("sleep", "Sleep")];
    let current = if stay_on { "on" } else { "sleep" };
    match theme::segmented(ui, &options, current) {
        Some("on") => change = Some(Change::StayOn),
        Some(_) => {
            // With "never" in Windows they would stay on after all.
            let never = minutes == Some(0);
            change = Some(Change::Sleep(never.then_some(screen_timer::USUAL)));
        }
        None => {}
    }
    change
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, Vec2};

    /// Clicks these texts one after another, and tells what the last click changed.
    fn click(stay_on: bool, minutes: u32, labels: &[&str]) -> Option<Change> {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut time = 0.0;
        let mut frame = |events: Vec<Event>| {
            time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(328.0, 540.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut change = None;
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    theme::setting_row(ui, "Monitors", "", |ui| {
                        change = show(ui, stay_on, Some(minutes));
                    });
                });
            });
            let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            });
            (change, texts.collect::<Vec<_>>())
        };
        let mut last = None;
        for label in labels {
            (0..8).for_each(|_| drop(frame(vec![])));
            let texts = frame(vec![]).1;
            let found = texts.iter().find(|t| t.0 == *label);
            let pos = found.unwrap_or_else(|| panic!("no {label} in {texts:?}")).1;
            assert!(
                pos.x > 0.0 && pos.x < 328.0,
                "{label} is outside at {pos:?}"
            );
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                let (button, modifiers) = (PointerButton::Primary, Default::default());
                last = frame(vec![Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                }])
                .0;
            }
        }
        last
    }

    #[test]
    fn the_monitors_can_sleep_or_stay_on() {
        assert_eq!(click(true, 5, &["Sleep"]), Some(Change::Sleep(None)));
        assert_eq!(click(false, 5, &["Stay on"]), Some(Change::StayOn));
        assert_eq!(click(true, 5, &["Stay on"]), None);
    }

    #[test]
    fn sleep_does_something_when_windows_says_never() {
        let usual = Some(Change::Sleep(Some(screen_timer::USUAL)));
        assert_eq!(click(true, 0, &["Sleep"]), usual);
    }

    #[test]
    fn the_time_is_picked_from_the_list() {
        let picked = click(false, 5, &["After 5 min", "15 min"]);
        assert_eq!(picked, Some(Change::Sleep(Some(15))));
    }
}
