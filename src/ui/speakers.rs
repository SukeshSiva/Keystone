//! Combining sound outputs: which play, how loud and how late.

use super::slider::{self, Slider};
use super::theme;
use crate::config::AppConfig;
use crate::core::features::Feature;
use crate::core::speakers::{self, Output, Ticks, LEAST_SHARE, MOST_DELAY, MOST_SHARE};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Speakers {
    all: Vec<Output>,
    looked: Option<Instant>,
    /// A slider moved, and is saved once it is let go.
    moved: bool,
    /// While the delay is being matched by ear.
    ticks: Option<Ticks>,
    error: Option<String>,
    /// What was made the main one. With combined sound the change can't be heard.
    chosen: Option<String>,
}

/// What was done with an output.
#[derive(Default)]
struct Done {
    save: bool,
    moved: bool,
    main: bool,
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
            _ => "Tick another output in Keystone".into(),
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
                "Play on all ticked outputs",
                &match cfg.speakers_together {
                    true => self.status(cfg),
                    false => "Off, so only the output chosen in Windows plays. The speaker button next to the moon switches it too".into(),
                },
                &mut cfg.speakers_together,
            );
            self.test_row(ui, cfg);
            let testing = self.ticks.is_some();
            let mut main = None;
            for o in &self.all {
                theme::item_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let done = output(ui, cfg, &self.all, o, testing);
                    save |= done.save;
                    self.moved |= done.moved;
                    if done.main {
                        main = Some(o.clone());
                    }
                });
            }
            if let Some(o) = main {
                self.choose(cfg, &o);
                save = true;
            }
            if let Some(name) = &self.chosen {
                let text = format!("Done. Windows plays to {name} now, and its volume counts");
                ui.label(RichText::new(text).size(12.0).color(theme::GREEN));
            }
            if let Some(e) = &self.error {
                ui.label(RichText::new(e).size(12.0).color(theme::RED));
            }
            let hint = "Headphones and speakers show up here once they are connected. The delay \
                        counts from the main one.";
            ui.label(RichText::new(hint).size(12.0).color(theme::TEXT_MUTED));
        });
        if self.moved && !ui.input(|i| i.pointer.any_down()) {
            self.moved = false;
            save = true;
        }
        save
    }

    fn choose(&mut self, cfg: &mut AppConfig, o: &Output) {
        let done = speakers::choose_main(cfg, &self.all, o);
        // The tests press it with made-up outputs, which is nothing for the real log.
        if !cfg!(test) {
            AppConfig::log(&format!("Main output {}: {done:?}", o.name));
        }
        self.chosen = done.is_ok().then(|| o.name.clone());
        self.error = done.err().map(|e| format!("Couldn't change it: {e}"));
        self.looked = None;
    }
}

impl Speakers {
    /// Ticks to match the delay by. They only make sense while the outputs are combined.
    fn test_row(&mut self, ui: &mut egui::Ui, cfg: &AppConfig) {
        let ready = cfg.speakers_together && speakers::group(cfg, &self.all).is_some();
        if !ready {
            self.ticks = None;
        }
        let detail = match (&self.ticks, ready) {
            (Some(_), _) => "Low tick, bright tick. Move the delay until neither is doubled",
            (None, true) => "Plays ticks, to match the delay by ear",
            (None, false) => "Turn that on and tick two outputs first",
        };
        theme::setting_row(ui, "Test the delay", detail, |ui| {
            ui.add_enabled_ui(ready, |ui| {
                if self.ticks.is_some() {
                    if theme::primary_button(ui, "Stop").clicked() {
                        self.ticks = None;
                    }
                } else if ui.button("Play ticks").clicked() {
                    self.ticks = Some(Ticks::start());
                }
            });
        });
        match &self.ticks {
            Some(t) if t.keep() => ui.ctx().request_repaint_after(Duration::from_secs(1)),
            // The window was minimized for a while.
            _ => self.ticks = None,
        }
    }

    /// For when the page is left.
    pub fn leave(&mut self) {
        self.ticks = None;
        self.chosen = None;
    }
}

/// One output, with its settings if it plays along.
fn output(
    ui: &mut egui::Ui,
    cfg: &mut AppConfig,
    all: &[Output],
    o: &Output,
    testing: bool,
) -> Done {
    let set = cfg.speaker(o);
    let mut on = set.on;
    let detail = match (o.main, on) {
        (true, true) => "Windows plays here. The others follow its volume",
        (true, false) => "Windows plays here. Tick it, or the others stay quiet",
        _ => "",
    };
    let (mut clicked, mut main) = (false, false);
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
        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(right, |ui| match o.main {
            true => theme::pill(ui, "Main", theme::GREEN, theme::GREEN_SOFT),
            false => {
                let tip = "Makes it the sound output in Windows";
                main = ui.button("Use as main").on_hover_text(tip).clicked();
            }
        });
    });
    let mut done = Done {
        save: clicked,
        moved: false,
        main,
    };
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
    if !on {
        return done;
    }
    let mut volume = set.volume as f64;
    let volumes = (LEAST_SHARE as f64, MOST_SHARE as f64, 100.0);
    if !o.main && row(ui, o, "Volume %", &mut volume, volumes) {
        cfg.change_speaker(o, |s| s.volume = volume.round() as u32);
        done.moved = true;
    }
    // The others are compared with the main one.
    if o.main {
        return done;
    }
    let most = MOST_DELAY as f64;
    let mut delay = speakers::delay(cfg, all, o) as f64;
    let mut moved = row(ui, o, "Delay ms", &mut delay, (-most, most, 0.0));
    if testing {
        let steps = [
            (-5.0, "-5 ms"),
            (-1.0, "-1 ms"),
            (1.0, "+1 ms"),
            (5.0, "+5 ms"),
        ];
        if let Some(by) = theme::equal_buttons(ui, &steps) {
            delay = (delay + by).clamp(-most, most);
            moved = true;
        }
    }
    if moved {
        speakers::set_delay(cfg, all, o, delay.round() as i32);
        done.moved = true;
    }
    if speakers::delay(cfg, all, o) < 0 && speakers::group(cfg, all).is_some() {
        let text = "Plays at 0 ms for now. Only the main one can play first, so press \
                    Use as main to go below 0";
        ui.label(RichText::new(text).size(12.0).color(theme::AMBER));
    }
    done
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
        signed: min < 0.0,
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
            ..Speakers::default()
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
        let title = texts.iter().find(|t| t.0 == "Play on all ticked outputs");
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
        assert_eq!(s.status(&cfg), "Tick another output in Keystone");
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

        // The name isn't one Windows knows, so it says that it couldn't.
        for ticks in [None, Some(Ticks::silent())] {
            s.ticks = ticks;
            s.error = None;
            frame(&mut s, &mut cfg, vec![]);
            let (_, texts) = frame(&mut s, &mut cfg, vec![]);
            let at = texts.iter().find(|t| t.0 == "Use as main").unwrap().1;
            let old = s.all.clone();
            for event in click(at.center()) {
                frame(&mut s, &mut cfg, vec![event]);
            }
            s.all = old;
            s.looked = Some(Instant::now() + Duration::from_secs(600));
            assert!(s.error.is_some(), "the button did nothing");
        }
        s.ticks = None;
        s.error = None;
        frame(&mut s, &mut cfg, vec![]);

        // While it ticks, the delay can be changed in small steps.
        assert!(!texts.iter().any(|t| t.0 == "+5 ms"));
        s.ticks = Some(Ticks::silent());
        for (button, delay) in [("+5 ms", 5), ("+1 ms", 6), ("-5 ms", 1), ("-5 ms", -4)] {
            frame(&mut s, &mut cfg, vec![]);
            let (_, texts) = frame(&mut s, &mut cfg, vec![]);
            assert!(texts.iter().all(|t| t.1.right() <= 560.0), "{texts:?}");
            let at = texts.iter().find(|t| t.0 == button).unwrap().1.center();
            let mut saved = false;
            for event in click(at) {
                saved |= frame(&mut s, &mut cfg, vec![event]).0;
            }
            assert!(saved);
            assert_eq!(cfg.speaker(&s.all[1]).delay_ms, delay);
            // Only the button changes the main output.
            assert!(s.error.is_none() && s.chosen.is_none());
        }
        let (_, texts) = frame(&mut s, &mut cfg, vec![]);
        assert!(texts
            .iter()
            .any(|t| t.0.starts_with("Plays at 0 ms for now")));
        // Switched off, there is nothing to compare.
        cfg.speakers_together = false;
        frame(&mut s, &mut cfg, vec![]);
        assert!(s.ticks.is_none());
    }
}
