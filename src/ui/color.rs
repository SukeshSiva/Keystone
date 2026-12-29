//! The color calibration window: a row of sliders per setting with a column for each
//! monitor, test screens and saved profiles.

use super::slider::{self, Slider};
use super::theme::{self, glyph};
use crate::color::badge::Badge;
use crate::color::engine::{self, Settings, BAND, BANDS, BAND_HUES, V3};
use crate::color::guide::{Guide, Knob, Rating, PURE_STEPS, STEPS};
use crate::color::monitors::{self, Control, Monitor};
use crate::color::panel::{self, Eye, Kind};
use crate::color::patch::{self, Patches};
use crate::color::screens::{self, Screen};
use crate::color::store::{self, is_kept, Profile, Store};
use crate::color::worker::{self, Look, Wish, Worker};
use crate::config::{new_id, unix_now, AppConfig};
use crate::ipc;
use eframe::egui::{self, Color32, Margin, RichText, Vec2};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetCursorPos, SetForegroundWindow, ShowWindow, SW_HIDE, SW_SHOW,
};

type Values = BTreeMap<String, Settings>;

/// What the screens show: the test screen, its colors, the caption and the names.
type Shown = (
    String,
    Vec<(String, engine::M3)>,
    Option<&'static str>,
    u32,
    Vec<Badge>,
);

/// The parts that reach outside the window. Left out in tests.
struct Outputs {
    worker: Worker,
    patches: Patches,
    looks: Vec<(String, Look, BTreeMap<u8, u32>)>,
    shown: Option<Shown>,
}

enum Dialog {
    /// The name being typed, and whether Keystone closes after saving.
    SaveAs {
        monitor: String,
        name: String,
        closing: bool,
    },
    Rename {
        id: String,
        name: String,
    },
    Closing,
}

enum Guided {
    /// Choosing the monitor that is right already.
    Setup,
    Running(Guide),
    /// The pure colors are done.
    Halfway(Guide),
    Done {
        guide: Guide,
        name: String,
    },
}

/// Things that open a Windows dialog, which needs the window's frame.
enum Ask {
    Picture,
    Import,
    Export(String),
}

/// What a row of sliders sets.
#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    Knob(Knob),
    /// One of the monitor's own controls.
    Control(u8),
}

/// The groups of sliders in the advanced mode.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Monitor,
    Tones,
    Tints,
    Colors,
}

const TABS: [(Tab, &str, &str); 4] = [
    (Tab::Monitor, "Hardware", "The monitor's own controls"),
    (Tab::Tones, "Tones", "How dark and light parts look"),
    (
        Tab::Tints,
        "White & gray",
        "Red, green and blue in whites and grays",
    ),
    (Tab::Colors, "Colors", "Color strength and single colors"),
];

#[derive(Clone, Copy)]
pub enum Away {
    Seconds(u64),
    UntilMouseMoves,
}

pub struct ColorPage {
    store: Store,
    monitors: Vec<Monitor>,
    values: Values,
    controls: BTreeMap<String, BTreeMap<u8, Control>>,
    /// Controls the monitor didn't act on, for example because of its picture mode.
    locked: BTreeSet<(String, u8)>,
    /// What the monitors last said about their controls.
    heard: BTreeMap<(String, u8), u32>,
    strength: BTreeMap<String, f64>,
    /// Chosen color of the single-color sliders.
    band: usize,
    compare: bool,
    screens: Vec<Screen>,
    screen: Option<usize>,
    /// How often a test screen was picked, also the same one again.
    picked: u32,
    outputs: Option<Outputs>,
    /// Whether files are written. Not in tests.
    files: bool,

    undo: Vec<Values>,
    redo: Vec<Values>,
    last: Values,
    changing: Option<(Values, Instant)>,

    dialog: Option<Dialog>,
    guided: Option<Guided>,
    /// The monitor's own controls when the guide began.
    guide_controls: BTreeMap<u8, u32>,
    ask: Option<Ask>,
    /// The profile that was just deleted, where it was, and whether it was in use.
    deleted: Option<(Profile, usize, bool)>,
    /// Files that Windows may still be using until the end.
    trash: Vec<String>,
    message: Option<String>,
    /// The message at the bottom, and since when.
    shown: Option<(String, Instant)>,
    tab: Tab,
    /// The monitor whose column the mouse is in. Its screen shows its name.
    pointing: Option<String>,
    /// The same in the frame before.
    pointing_before: Option<String>,
    /// Until when every monitor shows its name.
    naming: Option<Instant>,
    away: Arc<AtomicBool>,
    /// For how many monitors the window was made wide enough.
    fitted: usize,
    close_now: bool,
}

/// Around everything in the window.
const EDGE: i8 = 10;
/// The names of the sliders.
const LABEL: f32 = 88.0;
const GAP: f32 = 10.0;
/// Keeps the scroll bar off the sliders.
const BAR: f32 = 6.0;
/// The names over the columns.
const HEAD: f32 = 42.0;
const HEIGHT: f32 = 428.0;
/// How long the monitors show their names when the window opens.
const NAMING: Duration = Duration::from_secs(4);

/// The size the window opens with. More monitors need more columns.
pub fn window_size(monitors: usize) -> Vec2 {
    let columns = monitors as f32 * (232.0 + GAP);
    Vec2::new(
        (LABEL + BAR + 2.0 * EDGE as f32 + columns).max(MIN_WIDTH),
        HEIGHT,
    )
}

const MIN_WIDTH: f32 = 480.0;

pub fn min_window_size(monitors: usize) -> Vec2 {
    let columns = monitors as f32 * (216.0 + GAP);
    Vec2::new(
        (LABEL + BAR + 2.0 * EDGE as f32 + columns).max(MIN_WIDTH),
        300.0,
    )
}

/// What the basic mode shows, with what each slider does.
const BASIC: [(What, &str, &str); 9] = [
    (
        What::Control(monitors::BACKLIGHT),
        "Brightness",
        "The monitor's own light",
    ),
    (
        What::Knob(Knob::Slider(engine::CONTRAST)),
        "Contrast",
        "Flatter or punchier",
    ),
    (
        What::Knob(Knob::Slider(engine::MIDTONES)),
        "Midtones",
        "Darker or lighter grays",
    ),
    (
        What::Knob(Knob::Slider(engine::SHADOWS)),
        "Shadows",
        "Darker or lighter darks",
    ),
    (
        What::Knob(Knob::Warmth(engine::WHITE_RGB)),
        "White warmth",
        "Bluer or more orange",
    ),
    (
        What::Knob(Knob::Green(engine::WHITE_RGB)),
        "White tint",
        "Pinker or greener",
    ),
    (
        What::Knob(Knob::Warmth(engine::GRAY_RGB)),
        "Gray warmth",
        "Bluer or more orange",
    ),
    (
        What::Knob(Knob::Green(engine::GRAY_RGB)),
        "Gray tint",
        "Pinker or greener",
    ),
    (
        What::Knob(Knob::Slider(engine::SATURATION)),
        "Color strength",
        "Paler or stronger",
    ),
];

impl ColorPage {
    pub fn new(ctx: &egui::Context, cfg: &AppConfig) -> Self {
        let monitors = monitors::connected(|id, own| cfg.get_display_label(id, own));
        let mut store = Store::load();
        for m in &monitors {
            store.follow(&m.id, monitors::current_profile(m));
        }
        let mut page = Self::with(store, monitors);
        let wake = |ctx: &egui::Context| {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        page.files = true;
        if let Err(e) = page.store.write_missing() {
            page.message = Some(e);
        }
        // Profiles of version 3.2 weren't fully handed over to Windows yet.
        let used: Vec<String> = page.store.active.values().cloned().collect();
        for id in used {
            let Some(mut p) = page.store.profile(&id).cloned() else {
                continue;
            };
            if is_kept(&p.file) || page.monitor(&p.monitor_id).is_none() {
                continue;
            }
            let old = p.file.clone();
            match p.install() {
                Ok(()) => {
                    page.trash.push(old);
                    page.store.put(p);
                    page.save_store();
                }
                Err(e) => page.message = Some(e),
            }
        }
        page.outputs = Some(Outputs {
            worker: Worker::start(wake(ctx)),
            patches: Patches::start(wake(ctx)),
            looks: Vec::new(),
            shown: None,
        });
        page.naming = Some(Instant::now() + NAMING);
        page
    }

    /// Without touching any screen or file.
    fn with(store: Store, monitors: Vec<Monitor>) -> Self {
        let mut page = Self {
            store,
            monitors,
            values: Values::new(),
            controls: BTreeMap::new(),
            locked: BTreeSet::new(),
            heard: BTreeMap::new(),
            strength: BTreeMap::new(),
            band: 0,
            compare: false,
            screens: screens::all(),
            screen: None,
            picked: 0,
            outputs: None,
            files: false,
            undo: Vec::new(),
            redo: Vec::new(),
            last: Values::new(),
            changing: None,
            dialog: None,
            guided: None,
            guide_controls: BTreeMap::new(),
            ask: None,
            deleted: None,
            trash: Vec::new(),
            message: None,
            shown: None,
            tab: Tab::Tones,
            pointing: None,
            pointing_before: None,
            naming: None,
            away: Arc::default(),
            fitted: 0,
            close_now: false,
        };
        page.load_values();
        page
    }

    fn load_values(&mut self) {
        for m in &self.monitors {
            let saved = || self.store.in_use(&m.id).map(|p| p.sliders);
            let v = self.store.draft.get(&m.id).copied();
            let v = v.or_else(saved).unwrap_or_default();
            self.values.entry(m.id.clone()).or_insert(v);
        }
        self.last = self.values.clone();
    }

    fn value(&self, id: &str) -> Settings {
        self.values.get(id).copied().unwrap_or_default()
    }

    fn monitor(&self, id: &str) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.id == id)
    }

    fn name_of(&self, id: &str) -> String {
        self.monitor(id).map_or(String::new(), |m| m.name.clone())
    }

    fn control_values(&self, id: &str) -> BTreeMap<u8, u32> {
        let now = |c: &BTreeMap<u8, Control>| c.iter().map(|(k, v)| (*k, v.now)).collect();
        self.controls.get(id).map(now).unwrap_or_default()
    }

    /// The two monitors in the window. With more connected, the user picks them.
    fn chosen(&self) -> Vec<Monitor> {
        let picked = self.store.pair.iter().filter_map(|id| self.monitor(id));
        let mut list: Vec<Monitor> = match self.monitors.len() > 2 {
            true => picked.take(2).cloned().collect(),
            false => Vec::new(),
        };
        for m in &self.monitors {
            if list.len() < 2 && !list.iter().any(|l| l.id == m.id) {
                list.push(m.clone());
            }
        }
        list
    }

    /// Puts a monitor in a column. If it is in the other one, they change places.
    fn choose(&mut self, column: usize, id: &str) {
        let mut pair: Vec<String> = self.chosen().into_iter().map(|m| m.id).collect();
        if let Some(other) = pair.iter().position(|p| p == id) {
            pair.swap(other, column);
        } else if let Some(slot) = pair.get_mut(column) {
            *slot = id.to_owned();
        }
        self.store.pair = pair;
        self.naming = Some(Instant::now() + NAMING);
        self.save_store();
    }

    /// Whether this monitor has changes that aren't saved.
    fn changed(&self, id: &str) -> bool {
        let saved = self.store.in_use(id).map(|p| p.sliders);
        !self.value(id).same(&saved.unwrap_or_default())
    }

    /// Whether its own controls differ from those in the selected profile. They stay that
    /// way without saving, so there is no need to ask about them.
    fn controls_changed(&self, id: &str) -> bool {
        let now = self.control_values(id);
        let differs = |(c, v): (&u8, &u32)| now.get(c).is_some_and(|n| n != v);
        let saved = self.store.in_use(id);
        saved.is_some_and(|p| p.controls.iter().any(differs))
    }

    fn has_controls(&self, id: &str) -> bool {
        self.controls.get(id).is_some_and(|c| !c.is_empty())
    }

    /// What the sliders go back to: the selected profile, or neutral.
    fn home(&self, id: &str) -> Settings {
        let saved = self.store.in_use(id).map(|p| p.sliders);
        saved.unwrap_or_default()
    }

    fn home_name(&self, id: &str) -> String {
        let saved = self.store.in_use(id);
        saved.map_or(String::new(), |p| p.name.clone())
    }

    /// Whether any monitor has, also one that isn't in the window now.
    pub fn is_dirty(&self) -> bool {
        self.monitors.iter().any(|m| self.changed(&m.id))
    }

    /// Whether closing would lose something.
    pub fn asks_to_close(&mut self) -> bool {
        self.leave_untouched_guide();
        self.is_dirty()
    }

    pub fn close_now(&self) -> bool {
        self.close_now
    }

    /// Leaves a guide in which nothing was done yet. What it started with is only a guess.
    fn leave_untouched_guide(&mut self) {
        let Some(Guided::Running(g)) = &self.guided else {
            return;
        };
        let same = self.value(&g.target).same(&g.first)
            && self.control_values(&g.target) == self.guide_controls;
        if g.step > 0 || !same {
            return;
        }
        if let Some(Guided::Running(g)) = self.guided.take() {
            self.undo_guide(&g);
            self.commit();
        }
    }

    pub fn ask_before_closing(&mut self) {
        self.guided = None;
        self.dialog = Some(Dialog::Closing);
    }

    // ---- what the screens should show ----

    fn look(&self, m: &Monitor) -> Look {
        let v = self.value(&m.id);
        let saved = self.store.in_use(&m.id);
        if self.compare {
            return Look::Plain;
        }
        match saved {
            Some(p) if !p.file.is_empty() && v.same(&p.sliders) => {
                Look::Profile(p.file.clone(), p.path())
            }
            None if v.is_neutral() => Look::Previous(self.store.previous.get(&m.id).cloned()),
            _ if v.is_neutral() => Look::Plain,
            _ => Look::Live(v),
        }
    }

    /// Without what isn't saved, for when Keystone closes.
    fn saved_look(&self, m: &Monitor) -> Look {
        match self.store.in_use(&m.id) {
            Some(p) if !p.file.is_empty() => Look::Profile(p.file.clone(), p.path()),
            _ => Look::Previous(self.store.previous.get(&m.id).cloned()),
        }
    }

    fn wishes(&self, look: impl Fn(&Self, &Monitor) -> Look) -> Vec<Wish> {
        let wish = |m: &Monitor| Wish {
            monitor: m.clone(),
            look: look(self, m),
            controls: self.control_values(&m.id),
        };
        self.monitors.iter().map(wish).collect()
    }

    fn push_outputs(&mut self, ctx: &egui::Context) {
        let Some(out) = &self.outputs else {
            return;
        };
        let wishes = self.wishes(Self::look);
        let looks: Vec<_> = wishes
            .iter()
            .map(|w| (w.monitor.id.clone(), w.look.clone(), w.controls.clone()))
            .collect();
        let screen = self.screen.and_then(|i| self.screens.get(i)).cloned();
        let on: Vec<Monitor> = match &self.guided {
            Some(Guided::Running(g)) => self
                .monitors
                .iter()
                .filter(|m| m.id == g.reference || m.id == g.target)
                .cloned()
                .collect(),
            _ => self.chosen(),
        };
        let mix = |m: &Monitor| match self.look(m) {
            // A profile in use already mixes the colors of everything on the screen.
            Look::Live(s) => engine::matrix(&s, m.reported.as_ref()),
            _ => engine::IDENTITY,
        };
        let mixes: Vec<_> = on.iter().map(|m| (m.id.clone(), mix(m))).collect();
        let caption = match (&self.guided, self.away.load(Ordering::Relaxed)) {
            (_, true) => None,
            (Some(_), _) => Some("Esc closes"),
            _ => Some(
                "Click a color to adjust it   ·   Page Up and Page Down switch   ·   Esc closes",
            ),
        };
        let name = screen.as_ref().map_or(String::new(), |s| s.name.clone());
        let badges = self.badges();
        let shown = (name, mixes, caption, self.picked, badges.clone());
        let send_looks = looks != out.looks;
        let send_show = out.shown.as_ref() != Some(&shown);

        let Some(out) = &mut self.outputs else {
            return;
        };
        if send_looks {
            out.looks = looks;
            out.worker.wish(wishes);
        }
        if send_show {
            let areas: Vec<_> = on.iter().map(|m| m.work_area()).collect();
            let lost = areas.iter().any(|a| a.is_none());
            let targets = on
                .iter()
                .zip(&shown.1)
                .zip(areas)
                .filter_map(|((m, (_, mix)), area)| {
                    Some(patch::Target {
                        id: m.id.clone(),
                        name: m.name.clone(),
                        area: area?,
                        mix: *mix,
                    })
                })
                .collect();
            out.patches.show(patch::Show {
                screen,
                targets,
                caption,
                picked: self.picked,
                badges,
            });
            // Windows can be too busy to say where a monitor is. Then try again.
            out.shown = (!lost).then_some(shown);
            if lost {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
    }

    /// The names to show on the screens right now.
    fn badges(&self) -> Vec<Badge> {
        if self.away.load(Ordering::Relaxed) || self.dialog.is_some() {
            return Vec::new();
        }
        let naming = self.naming.is_some_and(|t| t > Instant::now());
        let on = |m: &&Monitor| naming || self.pointing.as_ref() == Some(&m.id);
        self.chosen()
            .iter()
            .filter(on)
            .filter_map(|m| {
                Some(Badge {
                    name: m.name.clone(),
                    side: monitors::side(&m.id, &self.monitors).to_owned(),
                    area: m.work_area()?,
                })
            })
            .collect()
    }

    /// Notes that the mouse is at something of this monitor. While a slider is held,
    /// it stays with that one.
    fn point_at(&mut self, ui: &egui::Ui, m: &Monitor, area: egui::Rect) {
        let held = ui.input(|i| i.pointer.any_down()) && self.pointing_before.is_some();
        let here = match held {
            true => self.pointing_before.as_ref() == Some(&m.id),
            false => ui.rect_contains_pointer(area),
        };
        if here {
            self.pointing = Some(m.id.clone());
        }
    }

    // ---- every frame ----

    pub fn tick(&mut self, ctx: &egui::Context, cfg: &AppConfig) {
        while let Some(e) = self
            .outputs
            .as_ref()
            .and_then(|o| o.worker.events.try_recv().ok())
        {
            self.on_worker(e, cfg);
        }
        while let Some(e) = self
            .outputs
            .as_ref()
            .and_then(|o| o.patches.events.try_recv().ok())
        {
            self.on_patch(e);
        }
        self.keep_history(ctx);
        self.fit_window(ctx);
        self.push_outputs(ctx);
    }

    fn on_worker(&mut self, e: worker::Event, cfg: &AppConfig) {
        match e {
            worker::Event::Controls(id, list) => {
                // Some can come later than others.
                let original = self.store.originals.entry(id.clone()).or_default();
                let before = original.len();
                for (c, v) in &list {
                    original.entry(*c).or_insert(v.now);
                }
                if original.len() != before {
                    self.save_store();
                }
                let known = self.controls.entry(id.clone()).or_default();
                for (code, c) in list {
                    // Another picture mode may allow it now.
                    self.locked.remove(&(id.clone(), code));
                    if !monitors::CONTROLS.contains(&code) {
                        continue;
                    }
                    let heard = self.heard.insert((id.clone(), code), c.now);
                    // The answer can come late. What the user has set since then stays.
                    let mine = known
                        .get(&code)
                        .map(|k| k.now)
                        .filter(|k| Some(*k) != heard);
                    let now = mine.unwrap_or(c.now);
                    known.insert(code, Control { now, ..c });
                }
            }
            worker::Event::Set(id, code, asked, now) => {
                let slot = self.controls.get_mut(&id).and_then(|c| c.get_mut(&code));
                // Unless the slider has moved on since.
                if let Some(slot) = slot.filter(|s| s.now == asked) {
                    self.heard.insert((id.clone(), code), asked);
                    if let Some(n) = now.filter(|n| n.now != asked) {
                        self.heard.insert((id.clone(), code), n.now);
                        slot.now = n.now;
                        self.locked.insert((id, code));
                    }
                }
            }
            worker::Event::Strength(id, k) => {
                self.strength.insert(id, k);
            }
            worker::Event::Found(id, name) => {
                self.store.note_previous(&id, Some(name));
                self.save_store();
            }
            worker::Event::Failed(e) => self.message = Some(e),
            worker::Event::MonitorsChanged => {
                self.monitors = monitors::connected(|id, own| cfg.get_display_label(id, own));
                self.screen = None;
                self.guided = None;
                self.dialog = None;
                self.controls.clear();
                self.locked.clear();
                self.heard.clear();
                self.load_values();
                if let Some(o) = &mut self.outputs {
                    (o.looks, o.shown) = (Vec::new(), None);
                }
            }
        }
    }

    fn on_patch(&mut self, e: patch::Event) {
        match e {
            patch::Event::Close => self.screen = None,
            _ if self.guided.is_some() => {}
            patch::Event::Step(by) => self.step_screen(by),
            patch::Event::Pick(c) => self.pick(c),
        }
    }

    fn pick(&mut self, c: V3) {
        let [h, s, v] = engine::to_hsv(c);
        self.message = Some(if s * v < 0.08 {
            "That spot is gray. Use the white, gray and tone sliders for it.".into()
        } else {
            self.band = engine::nearest_band(h);
            self.store.advanced = true;
            self.tab = Tab::Colors;
            format!("Picked {}", BANDS[self.band].to_lowercase())
        });
    }

    fn step_screen(&mut self, by: i32) {
        let n = self.screens.len() as i32;
        let next = match self.screen {
            Some(i) => i as i32 + by,
            None if by > 0 => 0,
            None => n - 1,
        };
        self.screen = Some(next.rem_euclid(n) as usize);
        self.picked += 1;
    }

    /// Makes room for a column per monitor, whenever their number changes.
    fn fit_window(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            self.screen = None; // Nothing would be left to close them with.
        }
        let n = self.chosen().len();
        if n != self.fitted {
            self.fitted = n;
            use egui::ViewportCommand::{InnerSize, MinInnerSize};
            let height = ctx.screen_rect().height().max(HEIGHT);
            ctx.send_viewport_cmd(MinInnerSize(min_window_size(n)));
            ctx.send_viewport_cmd(InnerSize(Vec2::new(window_size(n).x, height)));
        }
    }

    // ---- undo ----

    /// A run of changes counts as one step, once it has settled.
    fn keep_history(&mut self, ctx: &egui::Context) {
        const REST: Duration = Duration::from_millis(500);
        if self.values == self.last {
            self.changing = None;
            return;
        }
        match &self.changing {
            Some((v, since)) if *v == self.values => {
                if since.elapsed() >= REST && !ctx.input(|i| i.pointer.any_down()) {
                    self.commit();
                } else {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
            _ => {
                self.changing = Some((self.values.clone(), Instant::now()));
                ctx.request_repaint_after(REST);
            }
        }
    }

    fn commit(&mut self) {
        self.changing = None;
        if self.values != self.last {
            self.undo
                .push(std::mem::replace(&mut self.last, self.values.clone()));
            self.redo.clear();
            self.save_store();
        }
    }

    fn travel(&mut self, back: bool) {
        self.commit();
        let (from, to) = match back {
            true => (&mut self.undo, &mut self.redo),
            false => (&mut self.redo, &mut self.undo),
        };
        if let Some(v) = from.pop() {
            to.push(std::mem::replace(&mut self.last, v.clone()));
            self.values = v;
            self.save_store();
        }
    }

    // ---- profiles ----

    fn save_store(&mut self) {
        self.store.draft = self.values.clone();
        if self.files {
            if let Err(e) = self.store.save() {
                self.message = Some(e);
            }
        }
    }

    /// Saves a monitor's sliders under a name and hands them over to Windows. `id` is
    /// the profile to replace, if any.
    fn save_profile(&mut self, monitor: &str, id: Option<&str>, name: &str) -> Result<(), String> {
        self.commit();
        let Some(m) = self.monitor(monitor).cloned() else {
            return Err("That monitor isn't connected any more".into());
        };
        let old = id.and_then(|id| self.store.profile(id)).cloned();
        let mut p = Profile {
            name: name.to_owned(),
            saved: unix_now(),
            sliders: self.value(&m.id),
            controls: self.control_values(&m.id),
            monitor_id: m.id.clone(),
            monitor: m.name.clone(),
            model: m.model,
            ..old.clone().unwrap_or_default()
        };
        if p.id.is_empty() {
            p.id = new_id();
        }
        if self.files {
            self.store.write_source(&mut p)?;
            p.install()?;
        }
        self.trash.extend(old.map(|o| o.file));
        let id = self.store.put(p);
        self.store.active.insert(m.id, id);
        self.compare = false;
        self.save_store();
        self.message = Some(format!(
            "Saved {name} for {}. Windows uses it now, also without Keystone.",
            m.name
        ));
        Ok(())
    }

    /// Saves over the profile that a monitor uses.
    fn save(&mut self, monitor: &str) -> Result<(), String> {
        let Some(p) = self.store.in_use(monitor).cloned() else {
            return Ok(());
        };
        self.save_profile(monitor, Some(&p.id), &p.name)
    }

    /// Reports only what went wrong. What went well has its own message.
    fn report(&mut self, r: Result<(), String>) {
        if let Err(e) = r {
            self.message = Some(e);
        }
    }

    fn use_profile(&mut self, id: &str) {
        self.commit();
        let Some(mut p) = self.store.profile(id).cloned() else {
            return;
        };
        if self.monitor(&p.monitor_id).is_none() {
            self.message = Some(format!("{} isn't connected", p.monitor));
            return;
        }
        if self.files && (!is_kept(&p.file) || !p.path().is_file()) {
            let old = p.file.clone();
            let made = self.store.write_source(&mut p);
            if let Err(e) = made.and_then(|_| p.install()) {
                self.message = Some(e);
                return;
            }
            self.trash.push(old);
        }
        let on = p.monitor_id.clone();
        self.values.insert(on.clone(), p.sliders);
        self.store.active.insert(on.clone(), id.to_owned());
        if let Some(controls) = self.controls.get_mut(&on) {
            for (code, v) in &p.controls {
                let locked = self.locked.contains(&(on.clone(), *code));
                if let Some(c) = controls.get_mut(code).filter(|_| !locked) {
                    c.now = (*v).min(c.max);
                }
            }
        }
        self.message = Some(format!("Using {} on {}", p.name, self.name_of(&on)));
        self.store.put(p);
        self.compare = false;
        self.commit();
        self.save_store();
    }

    fn turn_off(&mut self, monitor: &str) {
        self.commit();
        self.store.active.remove(monitor);
        self.values.insert(monitor.to_owned(), Settings::default());
        self.commit();
        self.save_store();
        let name = self.name_of(monitor);
        self.message = Some(format!("{name} is back to how it was before Keystone"));
    }

    fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let Some(mut p) = self.store.profile(id).cloned() else {
            return Ok(());
        };
        p.name = name.to_owned();
        if self.files {
            self.store.write_source(&mut p)?;
            // The name is in the file too, for Windows' own color settings.
            if !p.file.is_empty() {
                let old = p.file.clone();
                p.install()?;
                self.trash.push(old);
            }
        }
        self.store.put(p);
        self.save_store();
        self.message = Some(format!("Renamed to {name}"));
        Ok(())
    }

    fn delete(&mut self, id: &str) {
        self.commit();
        self.forget_deleted();
        let Some(i) = self.store.profiles.iter().position(|p| p.id == id) else {
            return;
        };
        let used = self.store.active.values().any(|a| a == id);
        if let Some(p) = self.store.remove(id) {
            if used {
                self.values
                    .insert(p.monitor_id.clone(), Settings::default());
            }
            self.commit();
            self.deleted = Some((p, i, used));
        }
        self.save_store();
    }

    fn undelete(&mut self) {
        if let Some((p, i, used)) = self.deleted.take() {
            if used {
                self.values.insert(p.monitor_id.clone(), p.sliders);
                self.store.active.insert(p.monitor_id.clone(), p.id.clone());
            }
            let at = i.min(self.store.profiles.len());
            self.store.profiles.insert(at, p);
            self.commit();
            self.save_store();
        }
    }

    fn forget_deleted(&mut self) {
        if let Some((p, ..)) = self.deleted.take() {
            // Unless a new one has taken its place meanwhile.
            let reused = self.store.profiles.iter().any(|o| o.source == p.source);
            if self.files && !reused {
                store::delete_source(&p.source);
            }
            self.trash.push(p.file);
        }
    }

    /// Puts the screens in the saved state and saves the rest for next time.
    pub fn finish(&mut self) {
        self.commit();
        self.save_store();
        self.forget_deleted();
        let wishes = self.wishes(Self::saved_look);
        if let Some(o) = self.outputs.take() {
            drop(o.patches);
            o.worker.finish(wishes);
            self.trash.iter().for_each(|f| store::take_from_windows(f));
        }
    }

    // ---- Windows dialogs ----

    pub fn run_dialogs(&mut self, frame: &eframe::Frame) {
        let dialog = || rfd::FileDialog::new().set_parent(frame);
        let result = match self.ask.take() {
            None => return,
            Some(Ask::Picture) => dialog()
                .add_filter(
                    "Pictures",
                    &["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff"],
                )
                .pick_file()
                .map(|f| {
                    let s = screens::open(f)?;
                    self.screens.push(s);
                    self.screen = Some(self.screens.len() - 1);
                    Ok(())
                }),
            Some(Ask::Import) => dialog()
                .add_filter("Color profiles", &["icc", "icm", "ini"])
                .pick_files()
                .map(|f| self.import(&f)),
            Some(Ask::Export(id)) => dialog().pick_folder().map(|dir| self.export(&id, &dir)),
        };
        if let Some(Err(e)) = result {
            self.message = Some(e);
        }
    }

    fn import(&mut self, files: &[std::path::PathBuf]) -> Result<(), String> {
        let found = store::import(files, &self.monitors)?;
        let mut names = Vec::new();
        for mut p in found {
            p.id = new_id();
            p.saved = unix_now();
            p.name = self.store.free_name(&p.monitor_id, &p.name);
            names.push(format!("{} for {}", p.name, p.monitor));
            let id = self.store.put(p);
            self.use_profile(&id);
        }
        self.message = Some(format!("Imported {}", names.join(" and ")));
        Ok(())
    }

    fn export(&mut self, id: &str, dir: &std::path::Path) -> Result<(), String> {
        if let Some(p) = self.store.profile(id) {
            let to = store::export(p, dir)?;
            self.message = Some(format!("Exported to {}", to.display()));
        }
        Ok(())
    }

    // ---- an undisturbed look ----

    /// Hides this window for a while. Escape brings it back early.
    fn look_away(&self, ctx: &egui::Context, how: Away) {
        let hwnd = super::find_own_window(super::COLOR_TITLE) as isize;
        if hwnd == 0 || self.away.swap(true, Ordering::Relaxed) {
            return;
        }
        ctx.request_repaint(); // Takes the captions off the test screens.
        let (away, ctx) = (self.away.clone(), ctx.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
            let test = unsafe {
                let class = ipc::wide("KeystoneRs_TestScreen_v1");
                FindWindowW(class.as_ptr(), std::ptr::null())
            };
            if !test.is_null() {
                unsafe { SetForegroundWindow(test) };
            }
            let began = Instant::now();
            let mut rest = None;
            loop {
                std::thread::sleep(Duration::from_millis(30));
                let mut p = POINT { x: 0, y: 0 };
                let read = unsafe { GetCursorPos(&mut p) } != 0;
                if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } < 0 {
                    break;
                }
                match how {
                    Away::Seconds(s) if began.elapsed().as_secs() >= s => break,
                    // The hand is still leaving the mouse right after the click.
                    Away::UntilMouseMoves if read && began.elapsed().as_millis() > 700 => {
                        let from: &mut POINT = rest.get_or_insert(p);
                        if (p.x - from.x).abs().max((p.y - from.y).abs()) > 6 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            away.store(false, Ordering::Relaxed);
            unsafe {
                ShowWindow(hwnd as HWND, SW_SHOW);
                SetForegroundWindow(hwnd as HWND);
            }
            ctx.request_repaint();
        });
    }

    fn away_menu(&mut self, ui: &mut egui::Ui) {
        let menu = ui.menu_button("Hide", |ui| {
            for (text, how) in [
                ("For 5 seconds", Away::Seconds(5)),
                ("Until I move the mouse", Away::UntilMouseMoves),
            ] {
                if ui.button(text).clicked() {
                    ui.close_menu();
                    self.look_away(ui.ctx(), how);
                }
            }
        });
        menu.response
            .on_hover_text("Hides this window so you can see everything. Esc brings it back.");
    }

    // ---- the window ----

    pub fn show(&mut self, ctx: &egui::Context) {
        if let Some(m) = self.message.take() {
            self.shown = Some((m, Instant::now()));
        }
        self.pointing_before = self.pointing.take();
        if let Some(left) = self
            .naming
            .map(|t| t.saturating_duration_since(Instant::now()))
        {
            match left.is_zero() {
                true => self.naming = None,
                false => ctx.request_repaint_after(left),
            }
        }
        let edge = egui::Frame::new().fill(Color32::from_gray(32));
        let side = |top, bottom| {
            edge.inner_margin(Margin {
                left: EDGE,
                right: EDGE,
                top,
                bottom,
            })
        };
        let blocked = self.dialog.is_some();
        egui::TopBottomPanel::bottom("notes")
            .show_separator_line(false)
            .frame(side(4, 8))
            .show(ctx, |ui| {
                if blocked {
                    ui.disable();
                }
                self.draw_notes(ui);
            });
        if self.guided.is_none() && !self.monitors.is_empty() {
            egui::TopBottomPanel::top("tools")
                .show_separator_line(false)
                .frame(side(8, 0))
                .show(ctx, |ui| {
                    if blocked {
                        ui.disable();
                    }
                    self.draw_screen_row(ui);
                    ui.add(egui::Separator::default().spacing(3.0));
                    self.draw_mode_row(ui);
                    ui.add_space(2.0);
                    self.draw_heads(ui);
                    self.draw_profile_row(ui);
                });
        }
        egui::CentralPanel::default()
            .frame(side(if self.guided.is_some() { 8 } else { 0 }, 0))
            .show(ctx, |ui| {
                if blocked {
                    ui.disable();
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.monitors.is_empty() {
                            muted(ui, "No monitor found.");
                        } else if self.guided.is_some() {
                            ui.set_max_width(ui.available_width() - BAR);
                            self.draw_guide(ui);
                        } else {
                            self.draw_sliders(ui);
                        }
                    });
            });
        self.draw_dialogs(ctx);
        if self.pointing != self.pointing_before {
            ctx.request_repaint(); // To show it on the screens.
        }
    }

    /// What happened, and what is worth knowing. At the bottom, so that nothing moves
    /// away under the mouse when it changes.
    fn draw_notes(&mut self, ui: &mut egui::Ui) {
        const STAY: Duration = Duration::from_secs(10);
        ui.spacing_mut().item_spacing.y = 2.0;
        if self
            .shown
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > STAY)
        {
            self.shown = None;
        }
        if let Some((text, _)) = &self.shown {
            ui.label(RichText::new(text).size(12.0));
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        if let Some((p, ..)) = &self.deleted {
            let text = format!("Deleted {}", p.name);
            let mut undo = false;
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 22.0), layout, |ui| {
                undo = ui.button("Undo").clicked();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(text).truncate());
                });
            });
            if undo {
                self.undelete();
            }
        }
        if self.guided.is_some() || self.monitors.is_empty() {
            return;
        }
        for m in self.chosen() {
            if m.hdr {
                let text = format!("HDR is on for {}. Turn it off in Windows first.", m.name);
                ui.label(RichText::new(text).size(12.0).color(theme::AMBER));
            }
            let strength = self.strength.get(&m.id).copied().unwrap_or(1.0);
            if matches!(self.look(&m), Look::Live(_)) && strength < 0.99 {
                let text = format!(
                    "Windows previews {:.0}% of this on {}. Saving gives you all of it.",
                    strength * 100.0,
                    m.name
                );
                muted(ui, &text);
            }
        }
        if self.store.advanced && self.tab == Tab::Colors {
            let affected = |m: &Monitor| engine::side_effect(&self.value(&m.id), self.band);
            if let Some(other) = self.chosen().iter().find_map(affected) {
                let text = format!(
                    "{} also moves {}. Windows can't separate them fully.",
                    BANDS[self.band],
                    BANDS[other].to_lowercase()
                );
                muted(ui, &text);
            }
        }
        if !self.store.advanced && self.chosen().iter().any(|m| self.has_more(m)) {
            muted(ui, "More sliders are in use under Advanced.");
        }
        // A message takes its place, so the rest stays where it is.
        if self.shown.is_none() {
            muted(
                ui,
                "Color strength and single colors show on test screens until you save.",
            );
        }
    }

    /// Whether sliders are moved that the basic mode doesn't show.
    fn has_more(&self, m: &Monitor) -> bool {
        let v = self.value(&m.id);
        (0..engine::COUNT).any(|i| {
            let shown = BASIC.iter().any(|(what, ..)| match what {
                What::Knob(Knob::Slider(s)) => *s == i,
                What::Knob(Knob::Warmth(first)) => (*first..first + 3).contains(&i),
                _ => false,
            });
            !shown && !v.is_default(i)
        })
    }

    /// Which profile each monitor uses, and saving it.
    fn draw_profile_row(&mut self, ui: &mut egui::Ui) {
        let name = |_: &mut Self, ui: &mut egui::Ui| {
            ui.label("Profile")
                .on_hover_text("Each monitor has profiles of its own");
        };
        self.line(ui, 26.0, name, Self::draw_profile_cell);
    }

    fn draw_profile_cell(&mut self, ui: &mut egui::Ui, m: &Monitor) {
        ui.spacing_mut().item_spacing.x = 4.0;
        let changed = self.changed(&m.id) || self.controls_changed(&m.id);
        let used = self.store.in_use(&m.id).cloned();
        let name = used.as_ref().map_or("No profile", |p| &p.name);
        let text = match changed {
            true => RichText::new(format!("{name} *")).color(theme::AMBER),
            false => RichText::new(name),
        };
        // Beside it are Save and the menu.
        const REST: f32 = 114.0;
        let size = ((ui.available_width() - REST).max(60.0), 220.0);
        let (mut pick, mut off) = (None, false);
        let list = ui
            .push_id(&m.id, |ui| {
                theme::dropdown(ui, "profile", text, size, |ui| {
                    off = ui
                        .selectable_label(used.is_none(), "No profile")
                        .on_hover_text("As it was before Keystone")
                        .clicked();
                    for p in self.store.of(&m.id) {
                        let mut job = egui::text::LayoutJob::default();
                        let font = egui::FontId::proportional;
                        let plain = egui::TextFormat::simple(font(13.0), theme::TEXT_PRIMARY);
                        job.append(&p.name, 0.0, plain);
                        let small = egui::TextFormat::simple(font(11.5), theme::TEXT_MUTED);
                        job.append(&format!("\n{}", ago(p.saved)), 0.0, small);
                        let on = used.as_ref().is_some_and(|u| u.id == p.id);
                        if ui.selectable_label(on, job).clicked() {
                            pick = Some(p.id.clone());
                        }
                    }
                })
            })
            .inner;
        list.on_hover_text(match changed {
            true => format!("{name}, with changes that aren't saved"),
            false => name.to_owned(),
        });
        if off {
            self.turn_off(&m.id);
        }
        if let Some(id) = pick {
            self.use_profile(&id);
        }
        ui.add_enabled_ui(
            changed || used.is_none() || self.has_controls(&m.id),
            |ui| {
                let b = match changed {
                    true => theme::primary_button(ui, "Save"),
                    false => ui.button("Save"),
                };
                if b.clicked() {
                    match used {
                        Some(_) => {
                            let saved = self.save(&m.id);
                            self.report(saved);
                        }
                        None => self.dialog = Some(self.save_as_dialog(&m.id, false)),
                    }
                }
            },
        );
        if icon(ui, glyph::ADD, "Save as a new profile").clicked() {
            self.dialog = Some(self.save_as_dialog(&m.id, false));
        }
        ui.menu_button(theme::icon_text(glyph::MORE), |ui| {
            self.profile_menu(ui, m, used.as_ref());
        });
    }

    fn profile_menu(&mut self, ui: &mut egui::Ui, m: &Monitor, used: Option<&Profile>) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut done = false;
        let mut item = |ui: &mut egui::Ui, text: &str| {
            let hit = ui.button(text).clicked();
            done |= hit;
            hit
        };
        if item(ui, "Save as a new profile") {
            self.dialog = Some(self.save_as_dialog(&m.id, false));
        }
        if let Some(p) = used {
            if item(ui, "Rename") {
                self.dialog = Some(Dialog::Rename {
                    id: p.id.clone(),
                    name: p.name.clone(),
                });
            }
            if item(ui, "Delete") {
                self.delete(&p.id);
            }
        }
        ui.separator();
        if item(ui, "Import") {
            self.ask = Some(Ask::Import);
        }
        if let Some(p) = used {
            if item(ui, "Export") {
                self.ask = Some(Ask::Export(p.id.clone()));
            }
            if item(ui, "Show the file") {
                let shown = std::process::Command::new("explorer.exe")
                    .raw_arg(format!(
                        "/select,\"{}\"",
                        p.path().display().to_string().replace('/', "\\")
                    ))
                    .spawn();
                self.report(shown.map(|_| ()).map_err(|e| e.to_string()));
            }
        }
        if item(ui, "Windows color settings") {
            let shown = std::process::Command::new("colorcpl.exe").spawn();
            self.report(shown.map(|_| ()).map_err(|e| e.to_string()));
        }
        if done {
            ui.close_menu();
        }
    }

    fn draw_screen_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let name = |i: usize| self.screens[i].name.clone();
            let mut pick = self.screen;
            const REST: f32 = 322.0;
            let width = (ui.available_width() - REST).clamp(100.0, 260.0);
            let text = pick.map_or("No test screen".into(), name);
            theme::dropdown(ui, "test screen", text, (width, 280.0), |ui| {
                ui.selectable_value(&mut pick, None, "No test screen");
                let mut hit = false;
                let mut group = "";
                for (i, s) in self.screens.iter().enumerate() {
                    if s.group != group {
                        group = s.group;
                        ui.add_space(4.0);
                        muted(ui, group);
                    }
                    hit |= ui.selectable_value(&mut pick, Some(i), &s.name).clicked();
                }
                self.picked += hit as u32;
            });
            self.screen = pick;
            if icon(ui, glyph::PREVIOUS, "Previous test screen").clicked() {
                self.step_screen(-1);
            }
            if icon(ui, glyph::NEXT, "Next test screen").clicked() {
                self.step_screen(1);
            }
            if icon(ui, glyph::PICTURE, "Open a picture of your own").clicked() {
                self.ask = Some(Ask::Picture);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(self.monitors.len() > 1, |ui| {
                    let b = ui.button("Guided match");
                    let b = b.on_hover_text("Answer a few questions, one color at a time");
                    if b.on_disabled_hover_text("Needs two monitors").clicked() {
                        self.commit();
                        self.compare = false;
                        self.guided = Some(Guided::Setup);
                    }
                });
                self.away_menu(ui);
                let tip = "Shows your monitors without any correction, to compare";
                if theme::chip(ui, "Before", self.compare)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.compare = !self.compare;
                }
            });
        });
    }

    fn draw_mode_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.store.advanced {
                let any = self.controls.values().any(|c| !c.is_empty());
                ui.spacing_mut().item_spacing.x = 2.0;
                for (tab, name, tip) in TABS {
                    if tab == Tab::Monitor && !any {
                        continue;
                    }
                    let on = self.tab == tab;
                    let color = match on {
                        true => theme::TEXT_PRIMARY,
                        false => theme::TEXT_SECONDARY,
                    };
                    let b = egui::Button::new(RichText::new(name).color(color)).fill(match on {
                        true => theme::ACCENT_SOFT,
                        false => Color32::TRANSPARENT,
                    });
                    if ui.add(b).on_hover_text(tip).clicked() {
                        self.tab = tab;
                        if tab == Tab::Monitor {
                            self.ask_monitors();
                        }
                    }
                }
                if self.tab == Tab::Monitor && !any {
                    self.tab = Tab::Tones;
                }
            } else {
                ui.label(theme::bold("Basics", 13.0));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if theme::toggle(ui, &mut self.store.advanced, "Advanced").changed() {
                    self.save_store();
                }
                ui.label("Advanced");
                for (g, tip, back) in [
                    (glyph::REDO, "Redo (Ctrl+Y)", false),
                    (glyph::UNDO, "Undo (Ctrl+Z)", true),
                ] {
                    let any = match back {
                        true => !self.undo.is_empty() || self.values != self.last,
                        false => !self.redo.is_empty(),
                    };
                    ui.add_enabled_ui(any, |ui| {
                        if icon(ui, g, tip).clicked() {
                            self.travel(back);
                        }
                    });
                }
            });
        });
        if self.dialog.is_none() {
            let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, k));
            let (back, forward) = (key(egui::Key::Z), key(egui::Key::Y));
            if back || forward {
                self.travel(back);
            }
        }
    }

    /// One line of the table: its name, and a cell for each monitor.
    fn line(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        name: impl FnOnce(&mut Self, &mut egui::Ui),
        mut cell: impl FnMut(&mut Self, &mut egui::Ui, &Monitor),
    ) {
        let list = self.chosen();
        let first = height == HEAD;
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width() - BAR, height),
            egui::Sense::hover(),
        );
        let part = |left: f32, width: f32| {
            let at = rect.min + Vec2::new(left, 0.0);
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_size(at, Vec2::new(width, height)))
                .layout(egui::Layout::left_to_right(egui::Align::Center))
        };
        name(self, &mut ui.new_child(part(0.0, LABEL)));
        let wide = (rect.width() - LABEL) / list.len().max(1) as f32;
        for (i, m) in list.iter().enumerate() {
            let left = LABEL + wide * i as f32 + GAP;
            // Together, the lines make one panel for each monitor.
            let mut panel = rect;
            panel.set_left(rect.left() + left - 6.0);
            panel.set_right(rect.left() + left + wide - GAP);
            panel.max.y += ui.spacing().item_spacing.y + 0.5;
            let round = match first {
                true => egui::CornerRadius {
                    nw: 8,
                    ne: 8,
                    ..Default::default()
                },
                false => egui::CornerRadius::ZERO,
            };
            let fill = match self.pointing_before.as_ref() == Some(&m.id) {
                // Solid, as the lines overlap a little.
                true => Color32::from_rgb(68, 68, 74),
                false => Color32::from_rgb(48, 48, 52),
            };
            ui.painter().rect_filled(panel, round, fill);
            self.point_at(ui, m, panel);
            cell(self, &mut ui.new_child(part(left, wide - GAP)), m);
        }
    }

    /// The monitors' names over their columns. With more than two connected, each is a
    /// list to choose from.
    fn draw_heads(&mut self, ui: &mut egui::Ui) {
        let more = self.monitors.len() > 2;
        let name = |_: &mut Self, ui: &mut egui::Ui| {
            if more {
                ui.label("Monitor")
                    .on_hover_text("Choose the two monitors to calibrate");
            }
        };
        let mut column = 0;
        self.line(ui, HEAD, name, |page, ui, m| {
            let side = monitors::side(&m.id, &page.monitors);
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(layout, |ui| {
                page.reset_button(ui, m);
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(if side.is_empty() { 9.0 } else { 3.0 });
                    if more {
                        page.monitor_list(ui, m, column);
                    } else {
                        ui.add(egui::Label::new(theme::bold(&m.name, 16.0)).truncate());
                    }
                    if !side.is_empty() {
                        muted(ui, side);
                    }
                });
            });
            column += 1;
        });
    }

    fn monitor_list(&mut self, ui: &mut egui::Ui, m: &Monitor, column: usize) {
        let mut pick = None;
        let size = (ui.available_width(), 220.0);
        ui.push_id(column, |ui| {
            theme::dropdown(ui, "monitor", theme::bold(&m.name, 13.0), size, |ui| {
                for other in &self.monitors {
                    if ui.selectable_label(other.id == m.id, &other.name).clicked() {
                        pick = Some(other.id.clone());
                    }
                }
            });
        });
        if let Some(id) = pick {
            self.choose(column, &id);
        }
    }

    fn reset_button(&mut self, ui: &mut egui::Ui, m: &Monitor) {
        let (now, home) = (self.value(&m.id), self.home(&m.id));
        let all = !now.same(&home);
        let zero = !home.is_neutral() && !now.is_neutral();
        let these = self.store.advanced && self.tab_moved(m);
        if !all && !these && !zero {
            return;
        }
        let name = self.home_name(&m.id);
        ui.menu_button(RichText::new("Reset").size(12.0), |ui| {
            let item = |ui: &mut egui::Ui, on: bool, text: String| {
                let hit = ui.add_enabled(on, egui::Button::new(text)).clicked();
                if hit {
                    ui.close_menu();
                }
                hit
            };
            if self.store.advanced {
                let (_, tab, _) = TABS[self.tab as usize];
                if item(ui, these, format!("Only {tab}")) {
                    self.reset_tab(m);
                }
            }
            let text = match name.as_str() {
                "" => "All color sliders".to_owned(),
                name => format!("All back to {name}"),
            };
            if item(ui, all, text) {
                self.values.insert(m.id.clone(), home);
            }
            if !home.is_neutral() && item(ui, zero, "All to zero".to_owned()) {
                self.values.insert(m.id.clone(), Settings::default());
            }
        });
    }

    /// The sliders of the open tab, apart from the monitor's own controls.
    fn tab_sliders(&self) -> std::ops::Range<usize> {
        match self.tab {
            Tab::Monitor => 0..0,
            Tab::Tones => 0..engine::WHITE_RGB,
            Tab::Tints => engine::WHITE_RGB..engine::DARK_RGB + 3,
            Tab::Colors => engine::DARK_RGB + 3..engine::COUNT,
        }
    }

    fn tab_moved(&self, m: &Monitor) -> bool {
        if self.tab == Tab::Monitor {
            let now = self.control_values(&m.id);
            let home = self.home_controls(&m.id);
            return home.is_some_and(|o| now.iter().any(|(c, v)| o.get(c).is_some_and(|o| o != v)));
        }
        let (v, home) = (self.value(&m.id), self.home(&m.id));
        self.tab_sliders().any(|i| (v[i] - home[i]).abs() > 1e-6)
    }

    /// The monitor's own controls in the selected profile, or from before Keystone.
    fn home_controls(&self, id: &str) -> Option<&BTreeMap<u8, u32>> {
        let saved = self.store.in_use(id).map(|p| &p.controls);
        saved
            .filter(|c| !c.is_empty())
            .or_else(|| self.store.originals.get(id))
    }

    fn reset_tab(&mut self, m: &Monitor) {
        if self.tab == Tab::Monitor {
            let original = self.home_controls(&m.id).cloned().unwrap_or_default();
            for (code, c) in self.controls.entry(m.id.clone()).or_default() {
                c.now = original.get(code).copied().unwrap_or(c.now);
            }
            return;
        }
        let home = self.home(&m.id);
        let range = self.tab_sliders();
        let v = self.values.entry(m.id.clone()).or_default();
        range.for_each(|i| v.set(i, home[i]));
    }

    fn draw_sliders(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        if !self.store.advanced {
            for (what, label, hint) in BASIC {
                self.row(ui, what, label, hint);
            }
            return;
        }
        match self.tab {
            Tab::Monitor => self.draw_controls(ui),
            Tab::Tones => self.draw_tones(ui),
            Tab::Tints => self.draw_tints(ui),
            Tab::Colors => self.draw_colors(ui),
        }
    }

    /// One slider for each monitor.
    fn row(&mut self, ui: &mut egui::Ui, what: What, label: &str, hint: &str) {
        let name = |_: &mut Self, ui: &mut egui::Ui| {
            let text = egui::Label::new(label).selectable(false).truncate();
            let tip = match hint {
                "" => slider::HELP.to_owned(),
                _ => format!("{hint}\n{}", slider::HELP),
            };
            ui.add(text).on_hover_text(tip);
        };
        self.line(ui, slider::HEIGHT, name, |page, ui, m| {
            page.slider(ui, m, what, label, false);
        });
    }

    /// Reads the monitors' own controls again.
    fn ask_monitors(&self) {
        if let Some(o) = &self.outputs {
            o.worker.ask_again();
        }
    }

    fn draw_controls(&mut self, ui: &mut egui::Ui) {
        for (code, label, hint) in [
            (monitors::BACKLIGHT, "Brightness", "The monitor's own light"),
            (monitors::CONTRAST, "Contrast", "Usually best left alone"),
            (monitors::RED, "Red", "The monitor's own red"),
            (monitors::GREEN, "Green", "The monitor's own green"),
            (monitors::BLUE, "Blue", "The monitor's own blue"),
        ] {
            let has = |m: &Monitor| {
                self.controls
                    .get(&m.id)
                    .is_some_and(|c| c.contains_key(&code))
            };
            if self.chosen().iter().any(has) {
                self.row(ui, What::Control(code), label, hint);
            }
        }
    }

    fn draw_tones(&mut self, ui: &mut egui::Ui) {
        for (i, label, hint) in [
            (engine::CONTRAST, "Contrast", "All levels"),
            (engine::WHITES, "Whites", "Just below white"),
            (engine::HIGHLIGHTS, "Highlights", "Bright parts"),
            (engine::MIDTONES, "Midtones", "Middle grays"),
            (engine::SHADOWS, "Shadows", "Dark parts"),
            (engine::BLACKS, "Blacks", "Just above black"),
            (engine::BLACK_POINT, "Black point", "Black itself"),
        ] {
            self.row(ui, What::Knob(Knob::Slider(i)), label, hint);
        }
        ui.add_space(2.0);
        let name = |_: &mut Self, ui: &mut egui::Ui| {
            ui.label("Curves");
        };
        self.line(ui, 48.0, name, |page, ui, m| {
            draw_curves(ui, &page.value(&m.id));
        });
    }

    fn draw_tints(&mut self, ui: &mut egui::Ui) {
        for (n, (part, first)) in [
            ("White", engine::WHITE_RGB),
            ("Middle", engine::GRAY_RGB),
            ("Dark", engine::DARK_RGB),
        ]
        .into_iter()
        .enumerate()
        {
            if n > 0 {
                ui.add_space(3.0);
            }
            for (c, color) in ["red", "green", "blue"].iter().enumerate() {
                let what = What::Knob(Knob::Slider(first + c));
                self.row(ui, what, &format!("{part} {color}"), "");
            }
        }
    }

    fn draw_colors(&mut self, ui: &mut egui::Ui) {
        let all = What::Knob(Knob::Slider(engine::SATURATION));
        self.row(ui, all, "All colors", "Paler or stronger");
        if self.chosen().iter().any(|m| m.reported.is_some()) {
            let name = |_: &mut Self, ui: &mut egui::Ui| {
                ui.label("Limit to sRGB").on_hover_text(
                    "Calms a monitor with extra vivid colors down to what most pictures \
                     and websites are made for.",
                );
            };
            self.line(ui, 24.0, name, |page, ui, m| {
                if m.reported.is_none() {
                    return;
                }
                let mut on = page.value(&m.id)[engine::SRGB_LIMIT] > 0.0;
                if theme::toggle(ui, &mut on, "Limit to sRGB").changed() {
                    let v = page.values.entry(m.id.clone()).or_default();
                    v.set(engine::SRGB_LIMIT, f64::from(u8::from(on)));
                }
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let list = self.chosen();
            for (i, name) in BANDS.iter().enumerate() {
                let moved = |m: &Monitor| {
                    let v = self.value(&m.id);
                    (0..3).any(|k| !v.is_default(BAND + i * 3 + k))
                };
                let edited = list.iter().any(moved);
                let color = shade(BAND_HUES[i], 0.85, 0.95);
                if theme::swatch(ui, name, color, self.band == i, edited).clicked() {
                    self.band = i;
                }
            }
            ui.add_space(6.0);
            ui.label(theme::bold(BANDS[self.band], 13.0));
        });
        let at = BAND + self.band * 3;
        for (k, label) in ["Hue", "Strength", "Lightness"].iter().enumerate() {
            let hint = "Click a color on a test screen to pick it here";
            self.row(ui, What::Knob(Knob::Slider(at + k)), label, hint);
        }
    }

    fn slider(&mut self, ui: &mut egui::Ui, m: &Monitor, what: What, label: &str, direct: bool) {
        match what {
            What::Control(code) => self.control(ui, m, code, label, direct),
            What::Knob(Knob::Backlight) => {
                self.control(ui, m, monitors::BACKLIGHT, label, direct);
            }
            What::Knob(knob) => self.knob(ui, m, knob, label, direct),
        }
    }

    fn control(&mut self, ui: &mut egui::Ui, m: &Monitor, code: u8, label: &str, direct: bool) {
        let Some(c) = self.controls.get(&m.id).and_then(|c| c.get(&code)) else {
            let none = self.controls.get(&m.id).is_none_or(|c| c.is_empty());
            let (text, tip) = match none {
                true => (
                    "No answer yet",
                    "The monitor hasn't told Windows about its controls. Keystone keeps \
                     asking for a while. If it stays like this, turn on DDC/CI in the menu on \
                     the monitor.",
                ),
                false => (
                    "Only on the monitor",
                    "This monitor doesn't let Windows change it. Use its own menu.",
                ),
            };
            let text = RichText::new(text).size(12.0).color(theme::TEXT_MUTED);
            ui.label(text).on_hover_text(tip);
            if none && ui.small_button("Ask again").clicked() {
                self.ask_monitors();
            }
            return;
        };
        let (max, mut v) = (c.max as f64, c.now as f64);
        let locked = self.locked.contains(&(m.id.clone(), code));
        let why = "This monitor ignores it, probably because of its picture mode. Pick another \
                   one in the menu on the monitor, such as User or Custom.";
        let to = match code {
            monitors::RED => shade(0.0, 0.8, 0.9),
            monitors::GREEN => shade(120.0, 0.8, 0.8),
            monitors::BLUE => shade(225.0, 0.8, 1.0),
            _ => gray(235),
        };
        let saved = self.store.in_use(&m.id);
        let home = saved.and_then(|p| p.controls.get(&code)).map(|v| *v as f64);
        let home_name = self.home_name(&m.id);
        let id = egui::Id::new(("control", &m.id, code));
        let held = egui::Id::new(("held", id));
        // The value has whole steps, but a slow drag needs the parts in between.
        if let Some(exact) = ui.data(|d| d.get_temp::<f64>(held)) {
            if exact.round() == v {
                v = exact;
            }
        }
        let s = Slider {
            label,
            min: 0.0,
            max,
            neutral: 0.0,
            home,
            home_name: &home_name,
            decimals: 0,
            track: &[gray(25), to],
            // The neutral mark and reset make no sense here.
            signed: false,
            direct,
        };
        let shown = ui.add_enabled_ui(!locked, |ui| slider::show(ui, id, &mut v, &s));
        if locked {
            shown.response.on_disabled_hover_text(why);
        }
        if shown.inner {
            ui.data_mut(|d| d.insert_temp(held, v));
            let c = self.controls.get_mut(&m.id).and_then(|c| c.get_mut(&code));
            if let Some(c) = c {
                c.now = v.round() as u32;
            }
        }
    }

    fn knob(&mut self, ui: &mut egui::Ui, m: &Monitor, knob: Knob, label: &str, direct: bool) {
        let mut v = self.value(&m.id);
        let (min, max, neutral) = match knob {
            Knob::Slider(i) => {
                let p = &engine::PARAMS[i];
                (p.min, p.max, p.default)
            }
            _ => (-30.0, 30.0, 0.0),
        };
        let read = |v: &Settings| {
            match knob {
                Knob::Slider(i) => v[i],
                Knob::Warmth(first) => v.tint(first).0,
                Knob::Green(first) => v.tint(first).1,
                Knob::Backlight => 0.0,
            }
            .clamp(min, max)
        };
        let mut now = read(&v);
        let home = read(&self.home(&m.id));
        let home_name = self.home_name(&m.id);
        let s = Slider {
            label,
            min,
            max,
            neutral,
            home: Some(home),
            home_name: &home_name,
            decimals: 1,
            track: &knob_track(knob),
            signed: true,
            direct,
        };
        let id = egui::Id::new(("knob", &m.id, format!("{knob:?}")));
        if slider::show(ui, id, &mut now, &s) {
            match knob {
                Knob::Slider(i) => v.set(i, now),
                Knob::Warmth(first) => v.set_tint(first, now, v.tint(first).1),
                Knob::Green(first) => v.set_tint(first, v.tint(first).0, now),
                Knob::Backlight => {}
            }
            self.values.insert(m.id.clone(), v);
        }
    }

    /// A slider of the guide, with what its ends mean under it.
    fn guide_slider(
        &mut self,
        ui: &mut egui::Ui,
        m: &Monitor,
        knob: Knob,
        label: &str,
        low: &str,
        high: &str,
    ) {
        const NAME: f32 = 100.0;
        let size = Vec2::new(ui.available_width(), slider::HEIGHT);
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            self.point_at(ui, m, rect);
            let (name, rest) = rect.split_left_right_at_x(rect.left() + NAME);
            let part = |r| egui::UiBuilder::new().max_rect(r).layout(left);
            ui.new_child(part(name)).label(label);
            let mut ui_slider = ui.new_child(part(rest));
            self.slider(&mut ui_slider, m, What::Knob(knob), label, true);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(size.x, 15.0), egui::Sense::hover());
            let font = egui::FontId::proportional(12.0);
            let ends = [
                (rect.left() + NAME + 8.0, egui::Align2::LEFT_TOP, low),
                (
                    rect.right() - slider::AFTER_TRACK - 8.0,
                    egui::Align2::RIGHT_TOP,
                    high,
                ),
            ];
            for (x, align, text) in ends {
                let at = egui::pos2(x, rect.top());
                ui.painter()
                    .text(at, align, text, font.clone(), theme::TEXT_MUTED);
            }
        });
    }

    // ---- the guide ----

    fn draw_guide(&mut self, ui: &mut egui::Ui) {
        let Some(guided) = self.guided.take() else {
            return;
        };
        let mut next = match guided {
            Guided::Setup => self.guide_setup(ui),
            Guided::Running(g) => self.guide_step(ui, g),
            Guided::Halfway(g) => self.guide_halfway(ui, g),
            Guided::Done { guide, name } => self.guide_done(ui, guide, name),
        };
        if let Some(Guided::Running(g)) = &mut next {
            // Photos come with Windows, but can be missing.
            while g.step < STEPS.len() && self.find_screen(STEPS[g.step].screen).is_none() {
                g.step += 1;
            }
        }
        self.guided = next;
    }

    fn find_screen(&self, name: &str) -> Option<usize> {
        self.screens.iter().position(|s| s.name == name)
    }

    fn start_step(&mut self, g: Guide) -> Option<Guided> {
        self.screen = self.find_screen(STEPS[g.step.min(STEPS.len() - 1)].screen);
        Some(Guided::Running(g))
    }

    fn guide_setup(&mut self, ui: &mut egui::Ui) -> Option<Guided> {
        title(
            ui,
            "Guided match",
            "Six quick tests with pure colors, then a few pictures if you like.",
        );
        ui.label(theme::bold("Which monitor looks best to you?", 14.0));
        muted(
            ui,
            "It stays as it is. The other one is matched to it, starting from the colors that \
             both report.",
        );
        let pair = self.chosen();
        let mut picked = None;
        for (i, m) in pair.iter().enumerate() {
            let b = egui::Button::new(theme::bold(&m.name, 13.0)).truncate();
            let width = ui.available_width().min(320.0);
            if ui.add_sized([width, 32.0], b).clicked() {
                picked = Some(i);
            }
        }
        ui.add_space(6.0);
        ui.label(theme::bold("What kind of screens are they?", 14.0));
        muted(
            ui,
            "Optional. It tells the guide which differences no slider can fix. You can find it \
             in the monitor's specs online.",
        );
        for m in &pair {
            self.panel_row(ui, m);
        }
        ui.add_space(4.0);
        if ui.button("Cancel").clicked() {
            return None;
        }
        let two = picked.and_then(|i| Some((pair.get(i)?, pair.get(1 - i)?)));
        let Some((reference, target)) = two else {
            return Some(Guided::Setup);
        };
        let start = self.value(&target.id);
        let first = panel::first_guess(&start, &target.specs, &reference.specs);
        self.guide_controls = self.control_values(&target.id);
        self.values.insert(target.id.clone(), first);
        let (reference, target) = (reference.id.clone(), target.id.clone());
        self.start_step(Guide::new(reference, target, start, first))
    }

    /// What is known about a monitor's screen, with its kind to pick.
    fn panel_row(&mut self, ui: &mut egui::Ui, m: &Monitor) {
        let mut kind = self.store.panels.get(&m.id).copied().unwrap_or_default();
        let before = kind;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("panel", &m.id))
                .width(90.0)
                .selected_text(kind.name())
                .show_ui(ui, |ui| {
                    for k in Kind::ALL {
                        ui.selectable_value(&mut kind, k, k.name());
                    }
                });
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(&m.name).truncate());
                let words = RichText::new(m.specs.words()).size(12.0);
                ui.add(egui::Label::new(words.color(theme::TEXT_MUTED)).truncate());
            });
        });
        if kind != before {
            self.store.panels.insert(m.id.clone(), kind);
            self.save_store();
        }
    }

    /// How the matched monitor looks next to the other one.
    fn eye(&self, g: &Guide) -> Eye {
        let kind = |id: &String| self.store.panels.get(id).copied().unwrap_or_default();
        let (specs, reported) = self
            .monitor(&g.target)
            .map_or_else(Default::default, |m| (m.specs, m.reported));
        Eye::new((&specs, kind(&g.target)), kind(&g.reference), reported)
    }

    fn undo_guide(&mut self, g: &Guide) {
        self.values.insert(g.target.clone(), g.start);
        for (code, c) in self.controls.entry(g.target.clone()).or_default() {
            c.now = self.guide_controls.get(code).copied().unwrap_or(c.now);
        }
    }

    fn guide_step(&mut self, ui: &mut egui::Ui, mut g: Guide) -> Option<Guided> {
        let Some(m) = self.monitor(&g.target).cloned() else {
            return None;
        };
        let step = g.current();
        let (at, of) = match g.step < PURE_STEPS {
            true => (g.step + 1, PURE_STEPS),
            false => (g.step + 1 - PURE_STEPS, STEPS.len() - PURE_STEPS),
        };
        let mut leave = false;
        ui.horizontal(|ui| {
            muted(ui, &format!("{} · {at} of {of}", step.title));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                leave = icon(ui, glyph::CLOSE, "Leave the guide").clicked();
            });
        });
        ui.add(
            egui::ProgressBar::new((at - 1) as f32 / of as f32)
                .desired_height(3.0)
                .fill(theme::GREEN),
        );
        ui.add_space(2.0);
        ui.label(theme::bold(step.question, 15.5));
        let text = format!(
            "If not, change {} here until it looks like {}.",
            m.name,
            self.name_of(&g.reference)
        );
        ui.label(RichText::new(text).color(theme::TEXT_SECONDARY));
        ui.add_space(4.0);
        for &(knob, label, low, high) in step.knobs {
            self.guide_slider(ui, &m, knob, label, low, high);
        }
        ui.add_space(4.0);
        let mut go = None;
        ui.horizontal(|ui| {
            ui.label(theme::bold("How close are they now?", 13.0));
            muted(
                ui,
                "Closer tests count more. Your answer opens the next one.",
            );
        });
        ui.horizontal_wrapped(|ui| {
            for (rating, text) in Rating::ALL {
                if ui.button(text).clicked() {
                    go = Some(rating);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if g.step > 0 && ui.button("Back").clicked() {
                g.back();
                self.screen = self.find_screen(g.current().screen);
            }
            if self.screen.is_none() && ui.button("Show the color again").clicked() {
                self.screen = self.find_screen(g.current().screen);
            }
            self.away_menu(ui);
        });
        if leave {
            self.screen = None;
            self.undo_guide(&g);
            self.message = Some("Guide left. Your colors are as they were before it.".into());
            return None;
        }
        if let Some(rating) = go {
            let now = self.value(&g.target);
            let screen = self
                .find_screen(step.screen)
                .map(|i| self.screens[i].clone());
            let more = match screen {
                Some(s) => g.next(&s, &now, rating),
                None => false,
            };
            if g.step == PURE_STEPS {
                self.screen = None;
                return Some(Guided::Halfway(g));
            }
            // A missing photo is the last step.
            if !more || self.find_screen(g.current().screen).is_none() {
                return self.guide_finish(g);
            }
            return self.start_step(g);
        }
        Some(Guided::Running(g))
    }

    fn guide_halfway(&mut self, ui: &mut egui::Ui, g: Guide) -> Option<Guided> {
        title(ui, "Pure colors done", "That's the most important part.");
        ui.label(
            "Four pictures can catch what single colors don't show. If you change the same \
             slider on several of them, Keystone works out the setting that suits all best, and \
             listens most to the tests that you got closest.",
        );
        ui.add_space(4.0);
        let (mut pictures, mut done) = (false, false);
        ui.horizontal_wrapped(|ui| {
            pictures = theme::primary_button(ui, "Check with pictures").clicked();
            done = ui.button("Finish now").clicked();
        });
        if pictures {
            return self.start_step(g);
        }
        if done {
            return self.guide_finish(g);
        }
        Some(Guided::Halfway(g))
    }

    fn guide_finish(&mut self, g: Guide) -> Option<Guided> {
        self.screen = None;
        let best = g.result(&self.value(&g.target), &self.eye(&g));
        self.values.insert(g.target.clone(), best);
        let name = match self.store.in_use(&g.target) {
            Some(p) => p.name.clone(),
            None => {
                let base = self.name_of(&g.target);
                self.store.free_name(&g.target, &base)
            }
        };
        Some(Guided::Done { guide: g, name })
    }

    fn guide_done(&mut self, ui: &mut egui::Ui, g: Guide, mut name: String) -> Option<Guided> {
        let done = format!("{} is matched", self.name_of(&g.target));
        title(ui, &done, "Save it to use it everywhere in Windows.");
        ui.label("Profile name");
        let width = ui.available_width().min(380.0);
        theme::text_field(ui, &mut name, "", width);
        let taken = self.store.by_name(&g.target, &name);
        let taken = taken.map(|p| p.id.clone());
        if taken.is_some() {
            muted(ui, "This replaces the profile with that name.");
        }
        ui.add_space(4.0);
        let (mut save, mut adjust, mut discard) = (false, false, false);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!name.trim().is_empty(), |ui| {
                save = theme::primary_button(ui, "Save").clicked();
            });
            adjust = ui.button("Adjust it first").clicked();
            discard = ui.button("Undo the match").clicked();
        });
        if save {
            return match self.save_profile(&g.target, taken.as_deref(), name.trim()) {
                Ok(()) => None,
                Err(e) => {
                    self.message = Some(e);
                    Some(Guided::Done { guide: g, name })
                }
            };
        }
        if discard {
            self.undo_guide(&g);
        }
        (!adjust && !discard).then_some(Guided::Done { guide: g, name })
    }

    // ---- small windows ----

    fn save_as_dialog(&self, monitor: &str, closing: bool) -> Dialog {
        let base = match self.store.in_use(monitor) {
            Some(p) => p.name.clone(),
            None => self.name_of(monitor),
        };
        Dialog::SaveAs {
            monitor: monitor.to_owned(),
            name: self.store.free_name(monitor, &base),
            closing,
        }
    }

    /// Saves what has changed, asking for the names of new profiles one by one, and then
    /// closes the window.
    fn save_and_close(&mut self) -> Option<Dialog> {
        for m in self.monitors.clone() {
            if !self.changed(&m.id) {
                continue;
            }
            if self.store.in_use(&m.id).is_none() {
                return Some(self.save_as_dialog(&m.id, true));
            }
            if let Err(e) = self.save(&m.id) {
                self.message = Some(e);
                return None;
            }
        }
        self.close_now = true;
        None
    }

    fn draw_dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let title = match &dialog {
            Dialog::SaveAs { .. } => "Save color profile",
            Dialog::Rename { .. } => "Rename profile",
            Dialog::Closing => "Save your colors?",
        };
        let mut open = true;
        let mut next = None;
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                next = match dialog {
                    Dialog::SaveAs {
                        monitor,
                        name,
                        closing,
                    } => self.save_as(ui, monitor, name, closing),
                    Dialog::Rename { id, name } => self.rename_dialog(ui, id, name),
                    Dialog::Closing => self.closing(ui),
                };
            });
        if open {
            self.dialog = next;
        }
    }

    fn save_as(
        &mut self,
        ui: &mut egui::Ui,
        monitor: String,
        mut name: String,
        closing: bool,
    ) -> Option<Dialog> {
        ui.label("Name");
        let r = theme::text_field(ui, &mut name, "", 300.0);
        let mut save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        muted(ui, &format!("For {}", self.name_of(&monitor)));
        let taken = self.store.by_name(&monitor, &name);
        let taken = taken.map(|p| p.id.clone());
        if taken.is_some() {
            let text = "There is a profile with that name. Saving replaces it.";
            ui.label(RichText::new(text).size(12.0).color(theme::AMBER));
        }
        ui.add_space(6.0);
        let mut cancel = false;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!name.trim().is_empty(), |ui| {
                let text = if taken.is_some() { "Replace" } else { "Save" };
                save |= theme::primary_button(ui, text).clicked();
            });
            cancel = ui.button("Cancel").clicked();
        });
        if save && !name.trim().is_empty() {
            match self.save_profile(&monitor, taken.as_deref(), name.trim()) {
                Ok(()) if closing => return self.save_and_close(),
                Ok(()) => return None,
                Err(e) => self.message = Some(e),
            }
        }
        (!cancel).then_some(Dialog::SaveAs {
            monitor,
            name,
            closing,
        })
    }

    fn rename_dialog(&mut self, ui: &mut egui::Ui, id: String, mut name: String) -> Option<Dialog> {
        let r = theme::text_field(ui, &mut name, "", 300.0);
        let mut save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let on = self.store.profile(&id).map(|p| p.monitor_id.clone());
        let on = on.unwrap_or_default();
        let same = self.store.by_name(&on, &name);
        let taken = same.is_some_and(|p| p.id != id);
        if taken {
            muted(ui, "Another profile has that name.");
        }
        ui.add_space(6.0);
        let mut cancel = false;
        let good = !taken && !name.trim().is_empty();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(good, |ui| {
                save |= theme::primary_button(ui, "Rename").clicked();
            });
            cancel = ui.button("Cancel").clicked();
        });
        if save && good {
            match self.rename(&id, name.trim()) {
                Ok(()) => return None,
                Err(e) => self.message = Some(e),
            }
        }
        (!cancel).then_some(Dialog::Rename { id, name })
    }

    fn closing(&mut self, ui: &mut egui::Ui) -> Option<Dialog> {
        ui.label(
            "Unsaved colors turn off when this window closes. Your sliders will still be \
             here next time.",
        );
        ui.add_space(6.0);
        let mut next = Some(Dialog::Closing);
        ui.horizontal(|ui| {
            if theme::primary_button(ui, "Save").clicked() {
                next = self.save_and_close();
            }
            if ui.button("Close without saving").clicked() {
                self.close_now = true;
                next = None;
            }
            if ui.button("Cancel").clicked() {
                next = None;
            }
        });
        next
    }
}

/// Switches one monitor to a saved profile, or to none, without the calibration window.
/// Takes a moment, so it belongs on a thread of its own.
pub fn switch(monitor: &str, profile: Option<&str>, cfg: &AppConfig) -> String {
    let monitors = monitors::connected(|id, own| cfg.get_display_label(id, own));
    let mut page = ColorPage::with(Store::load(), monitors);
    page.files = true;
    let mut before = HashMap::new();
    match profile {
        Some(id) => {
            // The monitor's own controls to set with it.
            if let Some(p) = page.store.profile(id) {
                let all = p.controls.iter();
                let all = all.map(|(c, v)| (*c, Control { now: *v, max: *v }));
                page.controls.insert(monitor.to_owned(), all.collect());
            }
            page.use_profile(id);
        }
        None => {
            if let Some(m) = page.monitor(monitor) {
                before.insert(m.id.clone(), page.saved_look(m));
            }
            page.turn_off(monitor);
        }
    }
    let message = page.message.take().unwrap_or_default();
    let mut wishes = page.wishes(ColorPage::saved_look);
    wishes.retain(|w| w.monitor.id == monitor);
    let failed = Worker::start_from(before, || {}).finish(wishes);
    page.trash.iter().for_each(|f| store::take_from_windows(f));
    failed.unwrap_or(message)
}

/// The window for calibrating colors.
pub struct ColorWindow {
    page: ColorPage,
    cfg: AppConfig,
}

impl ColorWindow {
    pub fn new(ctx: &egui::Context, cfg: AppConfig) -> Self {
        theme::compact(ctx);
        Self {
            page: ColorPage::new(ctx, &cfg),
            cfg,
        }
    }
}

impl eframe::App for ColorWindow {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.page.run_dialogs(frame);
        self.page.tick(ctx, &self.cfg);
        if self.page.close_now() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if ctx.input(|i| i.viewport().close_requested()) && self.page.asks_to_close() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.page.ask_before_closing();
        }
        self.page.show(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.page.finish();
        super::bring_back(super::UI_TITLE);
    }
}

/// A heading that leaves room for the rest.
fn title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(theme::bold(title, 16.0));
    ui.label(RichText::new(subtitle).color(theme::TEXT_SECONDARY));
    ui.add_space(6.0);
}

fn icon(ui: &mut egui::Ui, g: &str, tip: &str) -> egui::Response {
    theme::sized_icon_button(ui, g, tip, 24.0)
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
}

fn ago(then: u64) -> String {
    let s = unix_now().saturating_sub(then);
    let (n, unit) = match s {
        0..=59 => return "saved just now".into(),
        60..=3599 => (s / 60, "minute"),
        3600..=86399 => (s / 3600, "hour"),
        _ => (s / 86400, "day"),
    };
    format!("saved {n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

fn gray(v: u8) -> Color32 {
    Color32::from_gray(v)
}

fn shade(hue: f64, s: f64, v: f64) -> Color32 {
    let [r, g, b] = engine::from_hsv(hue.rem_euclid(360.0), s, v).map(|c| (c * 255.0) as u8);
    Color32::from_rgb(r, g, b)
}

/// The colors a slider moves through, so its track says what it does.
fn knob_track(knob: Knob) -> Vec<Color32> {
    let rgb = |c: usize| shade([0.0, 120.0, 225.0][c], 0.75, 0.95);
    let less = |c: usize| shade([180.0, 300.0, 50.0][c], 0.5, 0.8);
    match knob {
        Knob::Backlight => vec![gray(25), gray(235)],
        Knob::Warmth(_) => vec![shade(212.0, 0.6, 1.0), gray(225), shade(30.0, 0.65, 1.0)],
        Knob::Green(_) => vec![shade(320.0, 0.45, 1.0), gray(225), shade(130.0, 0.5, 0.9)],
        Knob::Slider(i) => match i {
            engine::CONTRAST => vec![gray(105), gray(125), gray(15), gray(245)],
            engine::WHITES => vec![gray(170), gray(255)],
            engine::HIGHLIGHTS => vec![gray(130), gray(225)],
            engine::MIDTONES => vec![gray(60), gray(190)],
            engine::SHADOWS => vec![gray(30), gray(125)],
            engine::BLACKS => vec![gray(8), gray(75)],
            engine::BLACK_POINT => vec![gray(0), gray(50)],
            engine::SATURATION => vec![gray(140), shade(280.0, 0.35, 0.8), shade(330.0, 0.9, 1.0)],
            _ if i < engine::SATURATION => {
                let c = (i - engine::WHITE_RGB) % 3;
                vec![less(c), gray(170), rgb(c)]
            }
            _ => {
                let (band, what) = ((i - BAND) / 3, (i - BAND) % 3);
                let h = BAND_HUES[band.min(7)];
                match what {
                    0 => (-3..=3)
                        .map(|k| shade(h + k as f64 * 12.0, 0.85, 0.95))
                        .collect(),
                    1 => vec![shade(h, 0.08, 0.7), shade(h, 0.95, 0.95)],
                    _ => vec![shade(h, 0.9, 0.2), shade(h, 0.85, 1.0)],
                }
            }
        },
    }
}

/// The three curves, black at the bottom left.
fn draw_curves(ui: &mut egui::Ui, s: &Settings) {
    let size = ui.available_size();
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, egui::CornerRadius::same(6), theme::INPUT_BG);
    let area = rect.shrink(4.0);
    let at = |x: f64, y: f64| {
        egui::pos2(
            area.left() + area.width() * x as f32,
            area.bottom() - area.height() * y as f32,
        )
    };
    let line = egui::Stroke::new(1.0_f32, theme::BORDER_STRONG);
    p.line_segment([at(0.0, 0.0), at(1.0, 1.0)], line);
    let curve = |c: usize| -> Vec<egui::Pos2> {
        let x = |i| i as f64 / 64.0;
        (0..=64)
            .map(|i| at(x(i), engine::curve(s, c, x(i))))
            .collect()
    };
    let curves = [0, 1, 2].map(curve);
    if curves[0] == curves[1] && curves[1] == curves[2] {
        let stroke = egui::Stroke::new(1.5_f32, theme::TEXT_PRIMARY);
        p.line(curves[0].clone(), stroke);
        return;
    }
    for (c, hue) in curves.into_iter().zip([0.0, 130.0, 215.0]) {
        p.line(c, egui::Stroke::new(1.5_f32, shade(hue, 0.6, 1.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, Rect};

    fn monitor(i: usize, name: &str) -> Monitor {
        Monitor {
            id: format!("id{i}"),
            name: name.into(),
            model: format!("MOD{i}"),
            device: String::new(),
            adapter: (0, 0),
            source: i as u32,
            hdr: i == 2,
            origin: (i as i32 * 2560, 0),
            reported: Some(engine::SRGB),
            specs: Default::default(),
        }
    }

    fn page(monitors: usize) -> ColorPage {
        let names = [
            "MSI MP275",
            "BenQ EW270Q",
            "Samsung Odyssey OLED G9 Ultrawide LS49CG954",
            "LG",
        ];
        let list = (0..monitors).map(|i| monitor(i, names[i])).collect();
        let mut p = ColorPage::with(Store::default(), list);
        for i in 0..monitors {
            let all = monitors::CONTROLS.map(|c| (c, Control { now: 50, max: 100 }));
            p.controls
                .insert(format!("id{i}"), all.into_iter().collect());
        }
        p
    }

    struct Screenless {
        ctx: egui::Context,
        size: Vec2,
        time: f64,
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    impl Screenless {
        fn new(size: [f32; 2]) -> Self {
            let ctx = egui::Context::default();
            theme::apply_theme(&ctx);
            theme::compact(&ctx);
            Self {
                ctx,
                size: size.into(),
                time: 0.0,
                shapes: Vec::new(),
            }
        }

        /// One frame, laid out as in the app.
        fn frame(&mut self, p: &mut ColorPage, events: Vec<Event>, modifiers: Modifiers) {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                modifiers,
                ..Default::default()
            };
            let out = self.ctx.run(input, |ctx| {
                p.show(ctx);
            });
            self.shapes = out.shapes;
        }

        fn settle(&mut self, p: &mut ColorPage) {
            for _ in 0..4 {
                self.frame(p, Vec::new(), Modifiers::NONE);
            }
        }

        fn texts(&self) -> Vec<(String, Rect, Rect, bool)> {
            fn walk(s: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect, bool)>) {
                match s {
                    egui::Shape::Text(t) if !t.galley.text().trim().is_empty() => {
                        let r = t.galley.rect.translate(t.pos.to_vec2());
                        out.push((t.galley.text().to_owned(), r, clip, t.galley.elided));
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for s in &self.shapes {
                walk(&s.shape, s.clip_rect, &mut out);
            }
            out
        }

        fn find(&self, text: &str) -> Pos2 {
            let all = self.texts();
            // The last one is on top.
            let hit = all.iter().rev().find(|t| t.0 == text);
            hit.unwrap_or_else(|| {
                panic!(
                    "no \"{text}\" in {:?}",
                    all.iter().map(|t| &t.0).collect::<Vec<_>>()
                )
            })
            .1
            .center()
        }

        fn click(&mut self, p: &mut ColorPage, at: Pos2) {
            for pressed in [true, false] {
                let e = Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                self.frame(p, vec![Event::PointerMoved(at), e], Modifiers::NONE);
            }
            self.frame(p, Vec::new(), Modifiers::NONE);
        }

        fn press(&mut self, p: &mut ColorPage, text: &str) {
            let at = self.find(text);
            self.click(p, at);
            self.settle(p);
        }

        fn drag(&mut self, p: &mut ColorPage, from: Pos2, by: f32, m: Modifiers) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: m,
            };
            self.frame(p, vec![Event::PointerMoved(from)], m);
            self.frame(p, vec![button(from, true)], m);
            for i in 1..=10 {
                let at = from + Vec2::new(by * i as f32 / 10.0, 0.0);
                self.frame(p, vec![Event::PointerMoved(at)], m);
            }
            let end = from + Vec2::new(by, 0.0);
            self.frame(p, vec![button(end, false)], m);
            self.frame(p, Vec::new(), Modifiers::NONE);
        }

        /// Text that is cut off at a side, shortened without need, or on top of other text.
        fn problems(&self, may_shorten: &[&str]) -> Vec<String> {
            let texts = self.texts();
            let window = Rect::from_min_size(Pos2::ZERO, self.size);
            let mut bad = Vec::new();
            for (i, (text, r, clip, elided)) in texts.iter().enumerate() {
                let clip = clip.intersect(window);
                if r.top() < clip.top() - 1.0 || r.bottom() > clip.bottom() + 1.0 {
                    bad.push(format!("needs scrolling: {text:?} {r:?} in {clip:?}"));
                }
                if r.left() < clip.left() - 1.0 || r.right() > clip.right() + 1.0 {
                    bad.push(format!("cut off: {text:?} {r:?} in {clip:?}"));
                }
                if *elided && !may_shorten.iter().any(|s| text.contains(s)) {
                    bad.push(format!("shortened: {text:?}"));
                }
                for (other, o, ..) in &texts[..i] {
                    let both = r.intersect(*o);
                    if both.width() > 2.0 && both.height() > 4.0 {
                        bad.push(format!("overlap: {text:?} and {other:?}"));
                    }
                }
            }
            bad
        }
    }

    /// Names can be of any length, and so can be shortened.
    const LONG: [&str; 2] = ["Samsung", "LG"];

    fn check(what: &str, size: [f32; 2], p: &mut ColorPage) {
        let mut s = Screenless::new(size);
        s.settle(p);
        let bad = s.problems(&LONG);
        assert!(bad.is_empty(), "{what} at {size:?}:\n{}", bad.join("\n"));
    }

    fn sizes(monitors: usize) -> [[f32; 2]; 3] {
        let (small, usual) = (min_window_size(monitors), window_size(monitors));
        [[small.x, HEIGHT], [usual.x, HEIGHT], [2500.0, HEIGHT]]
    }

    /// Every group of sliders fits without scrolling, whatever was moved.
    #[test]
    fn nothing_is_cut_off_in_the_window() {
        for n in 0..=4 {
            for size in sizes(n.min(2)) {
                for tab in [None, Some(0), Some(1), Some(2), Some(3)] {
                    let mut p = page(n);
                    p.store.advanced = tab.is_some();
                    p.tab = TABS[tab.unwrap_or(1)].0;
                    check("untouched", size, &mut p);
                    if n == 0 {
                        continue;
                    }
                    for v in p.values.values_mut() {
                        for i in 0..engine::COUNT {
                            v.set(i, engine::PARAMS[i].min + 1.0);
                        }
                    }
                    p.screen = Some(12);
                    p.locked.insert(("id0".into(), monitors::RED));
                    p.store.originals.insert("id0".into(), [(16, 40)].into());
                    p.save_profile("id0", None, "Evening with a rather long name")
                        .unwrap();
                    p.values.get_mut("id0").unwrap().set(0, 90.0);
                    let mut s = Screenless::new(size);
                    s.settle(&mut p);
                    let bad = s.problems(&[&LONG[..], &["Evening with"]].concat());
                    assert!(bad.is_empty(), "{tab:?} at {size:?}:\n{}", bad.join("\n"));
                }
            }
        }
    }

    #[test]
    fn the_notes_are_never_cut_off() {
        for n in 1..=4 {
            for [width, _] in sizes(n.min(2)) {
                let mut p = page(n);
                p.values.get_mut("id0").unwrap().set(0, 90.0);
                p.values.get_mut("id0").unwrap().set(engine::WHITES, 40.0);
                p.strength.insert("id0".into(), 0.55);
                p.save_profile("id0", None, "Evening").unwrap();
                p.delete(&p.store.profiles[0].id.clone());
                p.message = Some("Something rather long happened here. ".repeat(4));
                check("notes", [width, HEIGHT + 200.0], &mut p);
            }
        }
    }

    #[test]
    fn nothing_is_cut_off_in_the_guide() {
        for size in sizes(2) {
            let mut p = page(3);
            p.guided = Some(Guided::Setup);
            check("guide setup", size, &mut p);
            let guide = || {
                Guide::new(
                    "id1".into(),
                    "id0".into(),
                    Settings::default(),
                    Settings::default(),
                )
            };
            for (step, s) in STEPS.iter().enumerate() {
                let mut g = guide();
                g.step = step;
                p.guided = Some(Guided::Running(g));
                check(s.title, size, &mut p);
            }
            p.guided = Some(Guided::Halfway(guide()));
            check("halfway", size, &mut p);
            let name = "Evening".to_owned();
            p.guided = Some(Guided::Done {
                guide: guide(),
                name,
            });
            check("done", size, &mut p);
        }
    }

    #[test]
    fn the_dialogs_fit() {
        let mut p = page(4);
        for n in 0..3 {
            p.dialog = Some(match n {
                0 => p.save_as_dialog("id2", false),
                1 => Dialog::Closing,
                _ => Dialog::Rename {
                    id: String::new(),
                    name: "Evening".into(),
                },
            });
            let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
            s.settle(&mut p);
            let inside = |t: &&(String, Rect, Rect, bool)| {
                let w = Rect::from_min_size(Pos2::ZERO, s.size).shrink(4.0);
                !w.contains_rect(t.1) && !t.3
            };
            let title = s.find(["Save color profile", "Save your colors?", "Rename profile"][n]);
            assert!(title.y > 4.0);
            let texts = s.texts();
            let out: Vec<_> = texts
                .iter()
                .filter(|t| t.2.width() < 400.0)
                .filter(inside)
                .collect();
            assert!(out.is_empty(), "{out:?}");
        }
    }

    fn contrast(p: &ColorPage) -> f64 {
        p.value("id0")[engine::CONTRAST]
    }

    #[test]
    fn sliders_are_slow_and_never_jump() {
        let mut p = page(2);
        let mut s = Screenless::new([1000.0, 1600.0]);
        s.settle(&mut p);
        // On the first monitor's track, right of the name.
        let track = Pos2::new(EDGE as f32 + LABEL + GAP + 40.0, s.find("Contrast").y);
        s.click(&mut p, track);
        assert_eq!(contrast(&p), 100.0, "a click moved it");
        s.drag(&mut p, track, 100.0, Modifiers::NONE);
        let slow = contrast(&p) - 100.0;
        assert!((10.0..=18.5).contains(&slow), "{slow}");
        let before = contrast(&p);
        s.drag(&mut p, track, 100.0, Modifiers::SHIFT);
        let fine = contrast(&p) - before;
        assert!(fine > 0.5 && fine < 2.0, "{fine}");
        let before = contrast(&p);
        s.drag(&mut p, track, -60.0, Modifiers::CTRL);
        assert!(before - contrast(&p) > 25.0);
        // Then the arrow keys, as it has the focus.
        let before = contrast(&p);
        let key = Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        s.frame(&mut p, vec![key], Modifiers::NONE);
        s.frame(&mut p, Vec::new(), Modifiers::NONE);
        assert!((contrast(&p) - before - 0.09).abs() < 0.02);
        assert!(p.value("id1").is_neutral(), "the other monitor moved");
    }

    #[test]
    fn each_monitor_saves_profiles_of_its_own() {
        let mut p = page(2);
        for id in ["id0", "id1"] {
            p.values.get_mut(id).unwrap().set(engine::CONTRAST, 90.0);
        }
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        s.settle(&mut p);
        // The Save of the right column, which is drawn last.
        s.press(&mut p, "Save");
        s.find("For BenQ EW270Q");
        s.press(&mut p, "Save");
        assert_eq!(p.store.profiles.len(), 1);
        let first = p.store.profiles[0].clone();
        assert_eq!(first.name, "BenQ EW270Q");
        assert_eq!(first.monitor_id, "id1");
        assert!(!p.changed("id1") && p.changed("id0") && p.is_dirty());

        p.values.get_mut("id1").unwrap().set(engine::CONTRAST, 80.0);
        s.settle(&mut p);
        s.press(&mut p, glyph::MORE);
        s.press(&mut p, "Save as a new profile");
        s.press(&mut p, "Save");
        assert_eq!(
            p.store.of("id1").count(),
            2,
            "the first one was overwritten"
        );
        let kept = |i: usize| p.store.profiles[i].sliders[engine::CONTRAST];
        assert_eq!((kept(0), kept(1)), (90.0, 80.0));
        assert_ne!(p.store.profiles[0].name, p.store.profiles[1].name);

        // Over the one in use.
        p.values.get_mut("id1").unwrap().set(engine::CONTRAST, 70.0);
        s.settle(&mut p);
        s.press(&mut p, "Save");
        assert!(p.dialog.is_none());
        assert_eq!(p.store.of("id1").count(), 2);
        assert_eq!(p.store.profiles[1].sliders[engine::CONTRAST], 70.0);
        assert_eq!(p.store.of("id0").count(), 0, "the other monitor was saved");
    }

    #[test]
    fn closing_saves_every_changed_monitor() {
        let mut p = page(3);
        p.save_profile("id0", None, "Day").unwrap();
        for id in ["id0", "id1", "id2"] {
            p.values.get_mut(id).unwrap().set(engine::CONTRAST, 90.0);
        }
        p.ask_before_closing();
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        s.settle(&mut p);
        s.press(&mut p, "Save");
        s.find("For BenQ EW270Q");
        s.press(&mut p, "Save");
        assert!(!p.close_now, "one is still not saved");
        s.press(&mut p, "Save");
        assert!(p.close_now && !p.is_dirty());
        assert_eq!(p.store.profiles.len(), 3);
    }

    #[test]
    fn two_of_the_monitors_are_calibrated_at_a_time() {
        let ids = |p: &ColorPage| -> Vec<String> { p.chosen().into_iter().map(|m| m.id).collect() };
        let mut p = page(4);
        assert_eq!(ids(&p), ["id0", "id1"]);
        let mut s = Screenless::new([1200.0, HEIGHT]);
        s.settle(&mut p);
        s.press(&mut p, "BenQ EW270Q");
        s.press(&mut p, "LG");
        assert_eq!(ids(&p), ["id0", "id3"]);
        p.choose(0, "id3");
        assert_eq!(ids(&p), ["id3", "id0"], "they change places");
        // One that is no longer connected makes way.
        p.monitors.remove(3);
        assert_eq!(ids(&p), ["id0", "id1"]);
        p.store.pair = vec!["id2".into(), "id0".into()];
        assert_eq!(ids(&p), ["id2", "id0"]);
        // Two are simply both there.
        p.monitors.remove(1);
        assert_eq!(ids(&p), ["id0", "id2"]);
    }

    #[test]
    fn a_profile_is_picked_from_the_list_and_saved_to_windows() {
        let mut p = page(2);
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 90.0);
        p.save_profile("id0", None, "Day").unwrap();
        p.save_profile("id1", None, "Other").unwrap();
        for width in [MIN_WIDTH, window_size(2).x] {
            p.turn_off("id0");
            let mut s = Screenless::new([width, HEIGHT]);
            s.settle(&mut p);
            s.press(&mut p, "No profile");
            let at = s.texts().into_iter().find(|t| t.0.starts_with("Day\n"));
            let at = at.expect("the list didn't open").1.center();
            let others = s.texts().iter().any(|t| t.0.starts_with("Other\n"));
            assert!(!others, "it lists another monitor's profile");
            s.click(&mut p, at);
            s.settle(&mut p);
            assert_eq!(contrast(&p), 90.0);
        }
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        s.settle(&mut p);
        s.press(&mut p, glyph::MORE);
        s.find("Windows color settings");
        let bad = s.problems(&[]);
        assert!(!bad.iter().any(|b| b.contains("scrolling")), "{bad:?}");
        s.press(&mut p, "Save as a new profile");
        s.press(&mut p, "Save");
        let note = p.shown.clone().unwrap().0;
        assert!(note.contains("Windows uses it now"), "{note}");
        s.press(&mut p, "Hide");
        s.find("Until I move the mouse");
    }

    #[test]
    fn profiles_can_be_used_renamed_deleted_and_brought_back() {
        let mut p = page(2);
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 90.0);
        p.save_profile("id0", None, "A").unwrap();
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 80.0);
        p.save_profile("id0", None, "B").unwrap();
        p.values.get_mut("id1").unwrap().set(engine::CONTRAST, 60.0);
        p.save_profile("id1", None, "A").unwrap();
        let ids: Vec<_> = p.store.profiles.iter().map(|p| p.id.clone()).collect();
        p.use_profile(&ids[0]);
        assert_eq!(contrast(&p), 90.0);
        p.rename(&ids[0], "Day").unwrap();
        assert!(p.store.by_name("id0", "Day").is_some());
        assert!(p.store.by_name("id1", "A").is_some());
        p.delete(&ids[0]);
        assert!(p.value("id0").is_neutral() && p.store.in_use("id0").is_none());
        p.undelete();
        assert_eq!((contrast(&p), p.store.profiles.len()), (90.0, 3));
        assert_eq!(p.store.profiles[0].id, ids[0]);
        p.turn_off("id0");
        assert!(p.value("id0").is_neutral() && !p.is_dirty());
        assert_eq!(p.value("id1")[engine::CONTRAST], 60.0, "the other one");
        assert!(p.store.in_use("id1").is_some());
    }

    #[test]
    fn a_column_says_which_monitor_it_is() {
        let mut p = page(2);
        p.store.advanced = true;
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        s.settle(&mut p);
        let (left, right) = (s.find("Left screen"), s.find("Right screen"));
        assert!(s.find("MSI MP275").x < s.find("BenQ EW270Q").x && left.x < right.x);
        let at = |x: f32| Pos2::new(x, s.find("Contrast").y);
        let (over_left, over_right) = (at(left.x), at(right.x));
        for (to, id) in [(over_left, "id0"), (over_right, "id1")] {
            s.frame(&mut p, vec![Event::PointerMoved(to)], Modifiers::NONE);
            s.settle(&mut p);
            assert_eq!(p.pointing.as_deref(), Some(id));
        }
        s.frame(&mut p, vec![Event::PointerGone], Modifiers::NONE);
        s.settle(&mut p);
        assert_eq!(p.pointing, None);
        // A long drag that leaves the column stays with its monitor.
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        s.frame(
            &mut p,
            vec![Event::PointerMoved(over_left)],
            Modifiers::NONE,
        );
        s.frame(&mut p, vec![press(over_left, true)], Modifiers::NONE);
        s.frame(
            &mut p,
            vec![Event::PointerMoved(over_right)],
            Modifiers::NONE,
        );
        assert_eq!(p.pointing.as_deref(), Some("id0"));
        s.frame(&mut p, vec![press(over_right, false)], Modifiers::NONE);
        s.settle(&mut p);
        assert_eq!(p.pointing.as_deref(), Some("id1"));
    }

    #[test]
    fn hardware_sliders_come_when_the_monitor_answers() {
        let cfg = AppConfig::default();
        let mut p = page(2);
        p.store.advanced = true;
        p.tab = Tab::Monitor;
        p.controls.remove("id0");
        p.locked.insert(("id0".into(), monitors::BACKLIGHT));
        for size in sizes(2) {
            check("no answer", size, &mut p);
        }
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        s.settle(&mut p);
        s.find("Ask again");
        let c = |now| Control { now, max: 100 };
        let mut answer = |list| p.on_worker(worker::Event::Controls("id0".into(), list), &cfg);
        answer(vec![(monitors::BACKLIGHT, c(70))]);
        answer(vec![
            (monitors::CONTRAST, c(60)),
            (monitors::PICTURE_MODE, c(5)),
        ]);
        assert_eq!(p.control_values("id0").len(), 2, "the first one was lost");
        assert_eq!(p.store.originals["id0"].len(), 3);
        assert!(p.locked.is_empty());
        s.settle(&mut p);
        s.find("70");
        assert!(!s.texts().iter().any(|t| t.0 == "Ask again"));
    }

    #[test]
    fn a_test_screen_comes_to_the_front_only_when_picked() {
        let mut p = page(2);
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        s.settle(&mut p);
        assert_eq!(p.picked, 0);
        s.press(&mut p, glyph::NEXT);
        assert_eq!((p.screen, p.picked), (Some(0), 1));
        s.settle(&mut p);
        assert_eq!(p.picked, 1, "it would keep covering other windows");
        // The same one again, from the list.
        let name = p.screens[0].name.clone();
        s.press(&mut p, &name);
        s.press(&mut p, &name);
        assert_eq!((p.screen, p.picked), (Some(0), 2));
    }

    #[test]
    fn a_reset_goes_back_to_the_selected_profile() {
        let mut p = page(2);
        p.store.advanced = true;
        let set = |p: &mut ColorPage, v: f64| {
            p.values.get_mut("id0").unwrap().set(engine::CONTRAST, v);
        };
        set(&mut p, 90.0);
        p.save_profile("id0", None, "Day").unwrap();
        set(&mut p, 120.0);
        p.values.get_mut("id0").unwrap().set(engine::SHADOWS, 30.0);
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        s.settle(&mut p);
        // The first of the arrows in the table is the one of contrast.
        let row = s.find("Contrast").y;
        let arrows = s.texts();
        let arrow = arrows
            .iter()
            .find(|t| t.0 == glyph::UNDO && (t.1.center().y - row).abs() < 6.0);
        s.click(&mut p, arrow.unwrap().1.center());
        assert_eq!(contrast(&p), 90.0, "not the profile's value");
        assert_eq!(p.value("id0")[engine::SHADOWS], 30.0);
        s.settle(&mut p);
        s.press(&mut p, "Reset");
        s.press(&mut p, "All back to Day");
        assert!(!p.is_dirty() && contrast(&p) == 90.0);
        s.press(&mut p, "Reset");
        s.press(&mut p, "All to zero");
        assert!(p.value("id0").is_neutral());
        assert_eq!(p.store.profiles[0].sliders[engine::CONTRAST], 90.0);
    }

    #[test]
    fn a_new_profile_can_be_saved_at_any_point() {
        let mut p = page(2);
        let mut s = Screenless::new([MIN_WIDTH, HEIGHT]);
        // Untouched, with changes, from a profile, and from a changed profile.
        for (n, contrast) in [100.0, 90.0, 90.0, 80.0].into_iter().enumerate() {
            p.values
                .get_mut("id1")
                .unwrap()
                .set(engine::CONTRAST, contrast);
            s.settle(&mut p);
            let before = p.store.profiles.clone();
            s.press(&mut p, glyph::ADD);
            s.press(&mut p, "Save");
            assert_eq!(p.store.of("id1").count(), n + 1);
            assert_eq!(p.store.profiles[..n], before, "an older one was changed");
            assert_eq!(p.store.profiles[n].sliders[engine::CONTRAST], contrast);
        }
    }

    #[test]
    fn a_late_answer_does_not_move_a_slider_back() {
        let cfg = AppConfig::default();
        let mut p = page(1);
        p.controls.clear();
        let answer = |p: &mut ColorPage, now| {
            let c = vec![(monitors::BACKLIGHT, Control { now, max: 100 })];
            p.on_worker(worker::Event::Controls("id0".into(), c), &cfg);
            p.control_values("id0")[&monitors::BACKLIGHT]
        };
        assert_eq!(answer(&mut p, 50), 50);
        // Changed on the monitor itself.
        assert_eq!(answer(&mut p, 55), 55);
        // Dragged to 70 while the monitor was still answering 55.
        let own = p.controls.get_mut("id0").unwrap();
        own.get_mut(&monitors::BACKLIGHT).unwrap().now = 70;
        assert_eq!(answer(&mut p, 55), 70);
    }

    #[test]
    fn a_slider_follows_from_the_first_points() {
        let mut p = page(1);
        let mut s = Screenless::new([560.0, 700.0]);
        s.settle(&mut p);
        let at = s.find("Contrast") + Vec2::new(150.0, 0.0);
        let button = |pressed, pos| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::CTRL,
        };
        s.frame(&mut p, vec![Event::PointerMoved(at)], Modifiers::CTRL);
        s.frame(&mut p, vec![button(true, at)], Modifiers::CTRL);
        assert_eq!(contrast(&p), 100.0, "a click alone moved it");
        // Four single points, which egui would still take for a click.
        for i in 1..=4 {
            let to = at + Vec2::new(i as f32, 0.0);
            s.frame(&mut p, vec![Event::PointerMoved(to)], Modifiers::CTRL);
        }
        let four = contrast(&p) - 100.0;
        for i in 5..=8 {
            let to = at + Vec2::new(i as f32, 0.0);
            s.frame(&mut p, vec![Event::PointerMoved(to)], Modifiers::CTRL);
        }
        let eight = contrast(&p) - 100.0;
        assert!(four > 0.5, "stuck at the start");
        assert!((eight - 2.0 * four).abs() < 1e-3, "{four} then {eight}");
        s.frame(&mut p, vec![button(false, at)], Modifiers::CTRL);
    }

    #[test]
    fn undo_and_redo_go_through_the_changes() {
        let mut p = page(1);
        for v in [90.0, 80.0] {
            p.values.get_mut("id0").unwrap().set(engine::CONTRAST, v);
            p.commit();
        }
        p.travel(true);
        assert_eq!(contrast(&p), 90.0);
        p.travel(true);
        p.travel(true);
        assert_eq!(contrast(&p), 100.0);
        p.travel(false);
        p.travel(false);
        assert_eq!(contrast(&p), 80.0);
    }

    #[test]
    fn the_guide_goes_from_start_to_a_saved_profile() {
        let mut p = page(2);
        let mut s = Screenless::new([560.0, 900.0]);
        p.guided = Some(Guided::Setup);
        s.settle(&mut p);
        // Its button comes before its line in the list of screens.
        let all = s.texts();
        let button = all.iter().find(|t| t.0 == "BenQ EW270Q").unwrap();
        s.click(&mut p, button.1.center());
        for step in &STEPS[..PURE_STEPS] {
            assert_eq!(p.screens[p.screen.unwrap()].name, step.screen);
            // One that no other step sets, as those are balanced at the end.
            let (_, _, _, high) = step.knobs[1];
            let at = s.find(high) - Vec2::new(100.0, 18.0);
            s.drag(&mut p, at, 40.0, Modifiers::NONE);
            s.press(&mut p, "The same");
        }
        assert!(p.screen.is_none(), "the last color stayed on the screen");
        assert!(p.value("id1").is_neutral(), "the reference moved");
        let before = p.value("id0");
        assert!(!before.is_neutral());
        s.press(&mut p, "Check with pictures");
        while matches!(p.guided, Some(Guided::Running(_))) {
            s.press(&mut p, "The same");
        }
        assert!(
            p.value("id0").same(&before),
            "pictures that match changed something"
        );
        s.press(&mut p, "Save");
        assert!(p.guided.is_none() && p.store.profiles.len() == 1);
        assert!(p.store.profiles[0].sliders.same(&before));
    }

    #[test]
    fn leaving_the_guide_puts_everything_back() {
        let mut p = page(2);
        let mut start = Settings::default();
        start.set(engine::CONTRAST, 90.0);
        p.values.insert("id0".into(), start);
        let g = Guide::new("id1".into(), "id0".into(), start, start);
        p.guide_controls = p.control_values("id0");
        p.guided = p.start_step(g);
        p.values
            .get_mut("id0")
            .unwrap()
            .set(engine::WHITE_RGB, 80.0);
        let light = p.controls.get_mut("id0").unwrap();
        light.get_mut(&monitors::BACKLIGHT).unwrap().now = 80;
        let mut s = Screenless::new([560.0, 900.0]);
        s.settle(&mut p);
        s.press(&mut p, glyph::CLOSE);
        assert!(p.guided.is_none() && p.screen.is_none());
        assert_eq!(p.value("id0"), start);
        assert_eq!(p.control_values("id0")[&monitors::BACKLIGHT], 50);
    }

    #[test]
    fn closing_an_untouched_guide_keeps_no_guess() {
        let mut p = page(2);
        let start = Settings::default();
        let guess = engine::set_all(&[(BAND + 1, 12.0)]);
        let begin = |p: &mut ColorPage| {
            p.values.insert("id0".into(), guess);
            p.guide_controls = p.control_values("id0");
            let g = Guide::new("id1".into(), "id0".into(), start, guess);
            p.guided = p.start_step(g);
        };
        begin(&mut p);
        assert!(!p.asks_to_close());
        assert!(p.guided.is_none() && p.value("id0") == start);
        // Once something was set, it is worth asking.
        begin(&mut p);
        let v = p.values.get_mut("id0").unwrap();
        v.set(engine::WHITE_RGB, 90.0);
        assert!(p.asks_to_close());
    }

    #[test]
    fn only_unsaved_changes_are_live() {
        let mut p = page(1);
        let m = p.monitors[0].clone();
        assert_eq!(p.look(&m), Look::Previous(None));
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 90.0);
        assert!(matches!(p.look(&m), Look::Live(_)));
        assert_eq!(p.saved_look(&m), Look::Previous(None));
        p.save_profile("id0", None, "A").unwrap();
        p.store.profiles[0].file = "Keystone A.icc".into();
        assert_eq!(
            p.look(&m),
            Look::Profile("Keystone A.icc".into(), Store::folder())
        );
        p.compare = true;
        assert_eq!(p.look(&m), Look::Plain);
        p.compare = false;
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 95.0);
        assert!(matches!(p.look(&m), Look::Live(_)));
        assert_eq!(
            p.saved_look(&m),
            Look::Profile("Keystone A.icc".into(), Store::folder())
        );
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(ago(unix_now()), "saved just now");
        assert_eq!(ago(unix_now() - 61), "saved 1 minute ago");
        assert_eq!(ago(unix_now() - 3 * 86400), "saved 3 days ago");
    }
}
