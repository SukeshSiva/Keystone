//! The brightness row of the notes panel: one slider for all monitors, and one for
//! each when unfolded. Monitors answer slowly, so each has a thread that talks to it.
//! It asks once when the panel opens, and after that only sends what the user picks.

use super::slider;
use super::theme::{self, glyph};
use crate::color::monitors::{self, Control, Monitor};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The room for a monitor's name.
const NAME: f32 = 92.0;
const UNFOLD: f32 = 24.0;
/// The least time between two changes, so that a drag doesn't flood the monitor.
const PACE: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Waiting,
    Silent,
    Has(Control),
}

struct State {
    answer: Answer,
    /// The newest value to set, in the monitor's own units.
    wish: Option<u32>,
    failed: bool,
    quit: bool,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct Row {
    name: String,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Its highest value, once it has answered.
    max: Option<u32>,
    /// In percent.
    level: f64,
}

impl Row {
    fn new(ctx: &egui::Context, m: Monitor) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                answer: Answer::Waiting,
                wish: None,
                failed: false,
                quit: false,
            }),
            changed: Condvar::new(),
        });
        let name = m.name.clone();
        let (theirs, ctx) = (shared.clone(), ctx.clone());
        let thread = std::thread::Builder::new()
            .spawn(move || talk(&m, &theirs, &ctx))
            .ok();
        if thread.is_none() {
            shared.lock().answer = Answer::Silent;
        }
        Self {
            name,
            shared,
            thread,
            max: None,
            level: 0.0,
        }
    }

    fn send(&self) {
        let Some(max) = self.max else {
            return;
        };
        self.shared.lock().wish = Some((self.level / 100.0 * max as f64).round() as u32);
        self.shared.changed.notify_one();
    }
}

fn talk(m: &Monitor, shared: &Shared, ctx: &egui::Context) {
    let answer = monitors::read_backlight(m).map_or(Answer::Silent, Answer::Has);
    shared.lock().answer = answer;
    ctx.request_repaint();
    let Answer::Has(mut has) = answer else {
        return;
    };
    loop {
        let mut state = shared.lock();
        while state.wish.is_none() && !state.quit {
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        // The last wish still counts when the panel closes.
        let Some(value) = state.wish.take() else {
            return;
        };
        drop(state);
        if value == has.now {
            continue;
        }
        let ok = monitors::write_backlight(m, value);
        if ok {
            has.now = value;
        }
        let was = std::mem::replace(&mut shared.lock().failed, !ok);
        if was == ok {
            ctx.request_repaint();
        }
        std::thread::sleep(PACE);
    }
}

pub struct Brightness {
    rows: Vec<Row>,
    unfolded: bool,
    /// Where the slider for all monitors is.
    all: f64,
    /// The levels that it started from. They keep their proportions.
    start: Vec<f64>,
}

impl Brightness {
    pub fn new(ctx: &egui::Context, list: Vec<Monitor>) -> Self {
        Self {
            rows: list.into_iter().map(|m| Row::new(ctx, m)).collect(),
            unfolded: false,
            all: 0.0,
            start: Vec::new(),
        }
    }

    fn levels(&self) -> Vec<f64> {
        let known = self.rows.iter().filter(|r| r.max.is_some());
        known.map(|r| r.level).collect()
    }

    fn settle(&mut self) {
        self.start = self.levels();
        self.all = average(&self.start);
    }

    fn listen(&mut self) {
        let mut news = false;
        for r in self.rows.iter_mut().filter(|r| r.max.is_none()) {
            if let Answer::Has(c) = r.shared.lock().answer {
                r.max = Some(c.max);
                r.level = (c.now as f64 / c.max as f64 * 100.0).min(100.0);
                news = true;
            }
        }
        if news {
            self.settle();
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.listen();
        ui.label(theme::bold("Brightness", 13.5));
        let known = self.levels().len();
        if known == 0 {
            let waiting = |r: &Row| r.shared.lock().answer == Answer::Waiting;
            let text = match self.rows.iter().any(waiting) {
                true => "Asking your monitors...",
                false => "Your monitors don't let Keystone change this.",
            };
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            return;
        }

        // The single monitors come above, so that the button stays under the pointer.
        if self.unfolded {
            let mut changed = false;
            for (i, r) in self.rows.iter_mut().enumerate() {
                let answer = r.shared.lock().answer;
                let name = r.name.clone();
                line(ui, &name, |ui| match answer {
                    Answer::Has(_) => {
                        if level(ui, ("brightness", i), &name, &mut r.level) {
                            r.send();
                            changed = true;
                        }
                    }
                    Answer::Waiting => note(ui, "Asking..."),
                    Answer::Silent => note(ui, "Can't be changed from here"),
                });
            }
            if changed {
                self.settle();
            }
        }

        let name = match (self.rows.len(), known) {
            (1, _) => self.rows[0].name.clone(),
            (2, 2) => "Both monitors".into(),
            (n, k) if n == k => "All monitors".into(),
            _ => "Monitors".into(),
        };
        let several = self.rows.len() > 1;
        let mut all = self.all;
        let mut flip = false;
        let moved = line(ui, &name, |ui| {
            let moved = level(ui, ("brightness", usize::MAX), &name, &mut all);
            if several {
                let (g, tip) = match self.unfolded {
                    true => (glyph::OPEN, "Hide the single monitors"),
                    false => (glyph::UP, "One monitor at a time"),
                };
                flip = theme::sized_icon_button(ui, g, tip, UNFOLD).clicked();
            }
            moved
        });
        if flip {
            self.unfolded = !self.unfolded;
        }
        if moved {
            self.all = all;
            let new = together(&self.start, all);
            let rows = self.rows.iter_mut().filter(|r| r.max.is_some());
            for (r, level) in rows.zip(new) {
                r.level = level;
                r.send();
            }
        }
        for r in &self.rows {
            if r.shared.lock().failed {
                let text = format!("{} didn't take the change.", r.name);
                ui.label(RichText::new(text).size(12.0).color(theme::RED));
            }
        }
    }

    /// Lets the last changes reach the monitors, but doesn't wait for a stuck one.
    pub fn finish(&mut self) {
        for r in &self.rows {
            r.shared.lock().quit = true;
            r.shared.changed.notify_one();
        }
        let until = Instant::now() + Duration::from_millis(1500);
        let busy = |r: &Row| r.thread.as_ref().is_some_and(|t| !t.is_finished());
        while self.rows.iter().any(busy) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
}

fn line<T>(ui: &mut egui::Ui, name: &str, rest: impl FnOnce(&mut egui::Ui) -> T) -> T {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let size = Vec2::new(NAME, UNFOLD);
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, left, |ui| {
            ui.set_min_width(NAME);
            let text = RichText::new(name).size(12.5);
            ui.add(egui::Label::new(text.color(theme::TEXT_SECONDARY)).truncate());
        });
        rest(ui)
    })
    .inner
}

/// A slider in percent, which leaves room for the button after it.
fn level(ui: &mut egui::Ui, id: (&str, usize), label: &str, value: &mut f64) -> bool {
    let look = slider::Slider {
        label: &format!("Brightness of {label}"),
        min: 0.0,
        max: 100.0,
        neutral: 0.0,
        home: None,
        home_name: "",
        decimals: 0,
        track: &[Color32::from_gray(48), Color32::from_gray(210)],
        signed: false,
        direct: true,
    };
    let size = Vec2::new(ui.available_width() - UNFOLD - 4.0, slider::HEIGHT);
    let row = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, row, |ui| {
        slider::show(ui, egui::Id::new(id), value, &look)
    })
    .inner
}

fn average(levels: &[f64]) -> f64 {
    levels.iter().sum::<f64>() / levels.len().max(1) as f64
}

/// Moves all levels so that their average is `to`. Monitors that were matched at
/// different levels stay in proportion, and all of them reach both ends.
fn together(start: &[f64], to: f64) -> Vec<f64> {
    let from = average(start);
    let moved = |&l: &f64| match to < from {
        true => l * to / from,
        false if from >= 100.0 => l,
        false => 100.0 - (100.0 - l) * (100.0 - to) / (100.0 - from),
    };
    start.iter().map(moved).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &[f64], b: &[f64]) {
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-9, "{a:?} is not {b:?}");
        }
    }

    #[test]
    fn all_monitors_move_in_proportion() {
        near(&together(&[80.0, 40.0], 60.0), &[80.0, 40.0]);
        near(&together(&[80.0, 40.0], 30.0), &[40.0, 20.0]);
        near(&together(&[80.0, 40.0], 80.0), &[90.0, 70.0]);
    }

    #[test]
    fn all_monitors_reach_both_ends() {
        for start in [[80.0, 40.0], [0.0, 0.0], [100.0, 100.0], [0.0, 100.0]] {
            near(&together(&start, 0.0), &[0.0, 0.0]);
            near(&together(&start, 100.0), &[100.0, 100.0]);
        }
    }

    #[test]
    fn the_average_follows_the_slider() {
        for to in [0.0, 12.0, 55.0, 90.0, 100.0] {
            near(&[average(&together(&[70.0, 35.0, 10.0], to))], &[to]);
        }
    }

    fn answered(name: &str, now: u32, max: u32) -> Row {
        Row {
            name: name.into(),
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    answer: Answer::Has(Control { now, max }),
                    wish: None,
                    failed: false,
                    quit: false,
                }),
                changed: Condvar::new(),
            }),
            thread: None,
            max: None,
            level: 0.0,
        }
    }

    /// Runs a frame per step: where the pointer is, and whether its button is down.
    fn drive(ctx: &egui::Context, b: &mut Brightness, steps: &[(egui::Pos2, Option<bool>)]) {
        for (at, button) in steps {
            let mut events = vec![egui::Event::PointerMoved(*at)];
            events.extend(button.map(|pressed| egui::Event::PointerButton {
                pos: *at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }));
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(328.0, 200.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| b.show(ui));
            });
        }
    }

    /// Drags a slider by its id, and returns what each monitor was told.
    fn drag(ctx: &egui::Context, b: &mut Brightness, which: usize, by: f32) -> Vec<Option<u32>> {
        let from = ctx
            .read_response(egui::Id::new(("brightness", which)))
            .expect("the slider is shown")
            .rect
            .center();
        let to = from + Vec2::new(by, 0.0);
        let steps = [
            (from, None),
            (from, Some(true)),
            (from + Vec2::new(by / 2.0, 0.0), None),
            (to, None),
            (to, Some(false)),
        ];
        drive(ctx, b, &steps);
        let wish = |r: &Row| r.shared.lock().wish.take();
        b.rows.iter().map(wish).collect()
    }

    #[test]
    fn the_sliders_set_the_right_monitors() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut b = Brightness {
            rows: vec![answered("MSI", 50, 100), answered("BenQ", 200, 200)],
            unfolded: false,
            all: 0.0,
            start: Vec::new(),
        };
        let away = egui::pos2(1.0, 190.0);
        drive(&ctx, &mut b, &[(away, None), (away, None)]);
        assert_eq!(b.all, 75.0);
        let wish = |r: &Row| r.shared.lock().wish;
        assert!(b.rows.iter().all(|r| wish(r).is_none()), "only looked");

        let told = drag(&ctx, &mut b, usize::MAX, -30.0);
        let (msi, benq) = (told[0].unwrap(), told[1].unwrap());
        assert!(msi < 50 && benq < 200, "{told:?}");
        assert!((benq as f64 / msi as f64 - 4.0).abs() < 0.2, "{told:?}");

        let right = 328.0 - UNFOLD / 2.0;
        let y = ctx
            .read_response(egui::Id::new(("brightness", usize::MAX)))
            .unwrap()
            .rect
            .center()
            .y;
        let at = egui::pos2(right, y);
        let click = [
            (at, None),
            (at, Some(true)),
            (at, Some(false)),
            (away, None),
        ];
        drive(&ctx, &mut b, &click);
        assert!(b.unfolded);

        let before = b.rows[1].level;
        let told = drag(&ctx, &mut b, 0, 20.0);
        assert!(told[0].unwrap() > msi && told[1].is_none(), "{told:?}");
        assert_eq!(b.rows[1].level, before);
        assert!((b.all - average(&b.levels())).abs() < 1e-9);
    }

    /// Dims each real monitor a little as the panel closes, and puts it back.
    #[test]
    #[ignore]
    fn zz_the_last_change_arrives() {
        let ctx = egui::Context::default();
        for m in monitors::connected(|_, own| own.to_owned()) {
            let Some(c) = monitors::read_backlight(&m) else {
                continue;
            };
            let mut b = Brightness::new(&ctx, vec![m.clone()]);
            while b.levels().is_empty() {
                std::thread::sleep(PACE);
                b.listen();
            }
            b.rows[0].level -= 5.0;
            b.rows[0].send();
            let t = Instant::now();
            b.finish();
            let took = t.elapsed().as_millis();
            std::thread::sleep(Duration::from_millis(200));
            let after = monitors::read_backlight(&m).map(|c| c.now);
            monitors::write_backlight(&m, c.now);
            std::thread::sleep(Duration::from_millis(200));
            let back = monitors::read_backlight(&m).map(|c| c.now);
            println!(
                "CHANGED {} {} to {after:?}, back {back:?}, {took} ms",
                m.name, c.now
            );
            assert_eq!((after, back), (Some(c.now - 5), Some(c.now)));
        }
    }

    /// Asks the real monitors, and sets each to the value it already has.
    #[test]
    #[ignore]
    fn zz_real_monitors() {
        let t = Instant::now();
        let list = monitors::connected(|_, own| own.to_owned());
        println!("LIST {} ms", t.elapsed().as_millis());
        for m in list {
            let t = Instant::now();
            let has = monitors::read_backlight(&m);
            println!("READ {} {has:?} {} ms", m.name, t.elapsed().as_millis());
            let Some(c) = has else { continue };
            let t = Instant::now();
            let ok = monitors::write_backlight(&m, c.now);
            println!("WRITE {} {ok} {} ms", m.name, t.elapsed().as_millis());
        }
    }
}
