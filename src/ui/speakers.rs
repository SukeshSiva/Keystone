//! Combining sound outputs: which play, how loud and how late.

use super::slider::{self, Slider};
use super::theme;
use crate::config::AppConfig;
use crate::core::features::Feature;
use crate::core::speakers::{self, Output, LEAST_SHARE, MOST_DELAY, MOST_SHARE};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Speakers {
    all: Vec<Output>,
    looked: Option<Instant>,
    /// A slider moved, and is saved once it is let go.
    moved: bool,
}

impl Speakers {
    /// What is connected, looked up now and then.
    pub fn refresh(&mut self) {
        let old = |at: Instant| at.elapsed() > Duration::from_secs(2);
        if self.looked.is_none_or(old) {
            self.all = speakers::outputs();
            self.looked = Some(Instant::now());
        }
    }

    /// Whether there is anything to play together.
    pub fn useful(&self, cfg: &AppConfig) -> bool {
        cfg.speakers_together || self.all.len() > 1
    }

    /// What it does right now, in a few words.
    pub fn status(&self, cfg: &AppConfig) -> String {
        if !cfg.speakers_together {
            return "Off".into();
        }
        if let Some((main, rest)) = speakers::group(cfg, &self.all) {
            let names: Vec<&str> = std::iter::once(main)
                .chain(rest)
                .map(|o| o.name.as_str())
                .collect();
            return names.join(" + ");
        }
        match self.all.iter().find(|o| o.main) {
            Some(o) if !cfg.speaker(o).on => format!("Waiting, sound goes to {}", o.name),
            _ => "Tick another output in the settings".into(),
        }
    }

    /// For a button that switches it, if there is anything to switch.
    pub fn button(&mut self, cfg: &AppConfig) -> Option<(bool, String)> {
        if !cfg.has(Feature::Sound) {
            return None;
        }
        self.refresh();
        self.useful(cfg)
            .then(|| (cfg.speakers_together, self.status(cfg)))
    }

    /// Returns whether there is something to save.
    pub fn card(&mut self, ui: &mut egui::Ui, cfg: &mut AppConfig) -> bool {
        self.refresh();
        let mut save = false;
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            save = theme::toggle_row(
                ui,
                "Combine sound",
                &match cfg.speakers_together {
                    true => self.status(cfg),
                    false => "Off, so only the output chosen in Windows plays. The speaker button next to the moon switches it too".into(),
                },
                &mut cfg.speakers_together,
            );
            ui.label(RichText::new("Play together").color(theme::TEXT_SECONDARY));
            for o in &self.all {
                theme::item_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let (clicked, moved) = output(ui, cfg, &self.all, o);
                    save |= clicked;
                    self.moved |= moved;
                });
            }
            let hint = "Headphones and speakers show up here once they are connected. If you hear \
                        an echo, move the delay until it is gone. If that makes it worse, or \
                        with Bluetooth, make the slowest one the output in Windows.";
            ui.label(RichText::new(hint).size(12.0).color(theme::TEXT_MUTED));
        });
        if self.moved && !ui.input(|i| i.pointer.any_down()) {
            self.moved = false;
            save = true;
        }
        save
    }
}

/// One output. Returns whether it was switched, and whether a slider moved.
fn output(ui: &mut egui::Ui, cfg: &mut AppConfig, all: &[Output], o: &Output) -> (bool, bool) {
    let set = cfg.speaker(o);
    let mut on = set.on;
    let detail = match (o.main, on) {
        (true, true) => "Chosen in Windows. The others follow its volume",
        (true, false) => "Chosen in Windows. Tick it, or the others stay quiet",
        _ => "",
    };
    let mut clicked = false;
    ui.horizontal(|ui| {
        clicked = theme::checkbox(ui, &mut on).changed();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let name = egui::Label::new(&o.name).sense(egui::Sense::click());
            if ui.add(name).clicked() {
                on = !on;
                clicked = true;
            }
            if !detail.is_empty() {
                ui.label(RichText::new(detail).size(12.0).color(theme::TEXT_MUTED));
            }
        });
    });
    if clicked {
        let new = !cfg.speakers.iter().any(|s| s.name == o.name);
        cfg.change_speaker(o, |s| {
            s.on = on;
            // Headphones must not suddenly be as loud as a monitor.
            if new && !o.monitor {
                s.volume = speakers::own_share(all, o);
            }
        });
    }
    if !on || o.main {
        return (clicked, false);
    }
    let mut volume = set.volume as f64;
    let mut delay = set.delay_ms as f64;
    let volumes = (LEAST_SHARE as f64, MOST_SHARE as f64, 100.0);
    let mut moved = row(ui, o, "Volume %", &mut volume, volumes);
    moved |= row(ui, o, "Delay ms", &mut delay, (0.0, MOST_DELAY as f64, 0.0));
    if moved {
        cfg.change_speaker(o, |s| {
            s.volume = volume.round() as u32;
            s.delay_ms = delay.round() as u32;
        });
    }
    (clicked, moved)
}

fn row(
    ui: &mut egui::Ui,
    o: &Output,
    label: &str,
    value: &mut f64,
    (min, max, home): (f64, f64, f64),
) -> bool {
    let look = Slider {
        label: &format!("{label} of {}", o.name),
        min,
        max,
        neutral: 0.0,
        home: Some(home),
        home_name: "",
        decimals: 0,
        track: &[Color32::from_gray(48), Color32::from_gray(210)],
        signed: false,
        direct: true,
    };
    ui.horizontal(|ui| {
        let text = RichText::new(label).size(12.0).color(theme::TEXT_SECONDARY);
        let size = Vec2::new(64.0, slider::HEIGHT);
        ui.allocate_ui_with_layout(
            size,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(size.x);
                ui.label(text);
            },
        );
        let id = egui::Id::new(("speaker", &o.id, label));
        slider::show(ui, id, value, &look)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Event, PointerButton, Pos2, Rect};

    fn click(at: Pos2) -> [Event; 3] {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        [Event::PointerMoved(at), button(true), button(false)]
    }

    #[test]
    fn the_card_switches_on_and_everything_fits() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let output = |name: &str, main| Output {
            id: name.into(),
            name: name.into(),
            monitor: true,
            main,
            level: 1.0,
        };
        let mut s = Speakers {
            all: vec![output("MSI MP275", true), output("BenQ EW270Q", false)],
            // Never looks at the real ones.
            looked: Some(Instant::now() + Duration::from_secs(600)),
            moved: false,
        };
        let mut cfg = AppConfig::default();
        assert_eq!(s.status(&cfg), "Off");
        let mut time = 0.0;
        let mut frame = |s: &mut Speakers, cfg: &mut AppConfig, events: Vec<Event>| {
            time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(560.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut save = false;
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| save |= s.card(ui, cfg));
            });
            let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                }
                _ => None,
            });
            (save, texts.collect::<Vec<_>>())
        };
        let (_, texts) = frame(&mut s, &mut cfg, vec![]);
        let title = texts.iter().find(|t| t.0 == "Combine sound");
        // The switch is at the right end of the card: 8 and 18 points of margin, 40 wide.
        let at = pos2(560.0 - 46.0, title.unwrap().1.center().y + 8.0);
        let mut saved = false;
        for event in click(at) {
            saved |= frame(&mut s, &mut cfg, vec![event]).0;
        }
        assert!(saved && cfg.speakers_together);
        assert_eq!(s.status(&cfg), "MSI MP275 + BenQ EW270Q");

        // A click on the name takes the tick away.
        let (_, texts) = frame(&mut s, &mut cfg, vec![]);
        let at = texts
            .iter()
            .find(|t| t.0 == "BenQ EW270Q")
            .unwrap()
            .1
            .center();
        for event in click(at) {
            frame(&mut s, &mut cfg, vec![event]);
        }
        assert!(!cfg.speaker(&s.all[1]).on);
        assert_eq!(s.status(&cfg), "Tick another output in the settings");
        cfg.change_speaker(&s.all[1], |s| s.on = true);

        let (_, texts) = (0..4)
            .map(|_| frame(&mut s, &mut cfg, vec![]))
            .last()
            .unwrap();
        let mut last = 0.0;
        for label in ["MSI MP275", "BenQ EW270Q", "Volume %", "Delay ms"] {
            let found = texts.iter().find(|t| t.0 == label);
            let rect = found.unwrap_or_else(|| panic!("no {label} in {texts:?}")).1;
            assert!(rect.top() > last, "{label} is too high up");
            last = rect.top();
        }
        assert!(texts.iter().all(|t| t.1.right() <= 560.0), "{texts:?}");
    }
}
