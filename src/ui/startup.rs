//! The Startup page: what starts with Windows, and turning it on and off. It only looks
//! while the page is on screen, so it costs nothing the rest of the time.

use super::app_icon;
use super::theme::{self, glyph};
use crate::config::AppConfig;
use crate::core::keep_off::{is_less, Kept};
use crate::core::startup::{self, Entry, Found, Kind, Setting};
use crate::core::startup_list::{self, Safety};
use crate::core::startup_tree::{short_name, trees, Tree};
use crate::core::usage::{Meter, Use};
use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Rangef, Rect, RichText, Sense, Vec2,
};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;

/// From here on there is room for the date of the list next to the buttons.
const DATE_WIDTH: f32 = 600.0;
/// From here on the favorites are on the right, and above the list before that.
const SIDE_WIDTH: f32 = 860.0;
const STRIP: f32 = 44.0;
const PANEL: f32 = 300.0;
/// A favorite has two lines of text.
const STAR_ROW: f32 = 42.0;
/// Every line is this tall, and every tag and choice has one size.
const ROW: f32 = 30.0;
const TAG: Vec2 = Vec2::new(74.0, 18.0);
/// How wide the choice of how something starts is.
const CHOICE: f32 = 134.0;
/// The columns need this much at least for the name and the type.
const LEAST_ROOM: f32 = 160.0;
/// Below this width there is no column for the tags, and they take the place of the type.
const TAG_WIDTH: f32 = 640.0;
/// Between two apps. The services of one are closer to it than that.
const APP_GAP: f32 = 9.0;
const INDENT: f32 = 22.0;
/// Time between two looks at what everything uses.
const LOOK_EVERY: Duration = Duration::from_millis(2500);
const BLUE: Color32 = Color32::from_rgb(122, 172, 250);
/// At the start of a line that the user changed.
const EDITED: Color32 = Color32::from_rgb(196, 150, 250);

/// How something starts. All kinds of entries have the same three to choose from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Automatic,
    WhenNeeded,
    /// A service that is disabled, but that Keystone doesn't keep that way.
    Off,
    ForceOff,
}

impl Mode {
    const CHOICES: [Self; 3] = [Self::Automatic, Self::WhenNeeded, Self::ForceOff];

    /// Without what Keystone keeps off. An app that doesn't start with Windows can still be
    /// opened, so that is the same as a service that waits.
    fn of(s: &Setting) -> Self {
        match s {
            s if s.is_on() => Self::Automatic,
            Setting::Service { start, .. } if *start != startup::MANUAL => Self::Off,
            _ => Self::WhenNeeded,
        }
    }

    fn now(e: &Entry) -> Self {
        match e.kept {
            true => Self::ForceOff,
            false => Self::of(&e.now),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::WhenNeeded => "When needed",
            Self::Off => "Off",
            Self::ForceOff => "Force off",
        }
    }

    fn about(self, service: bool) -> &'static str {
        match (self, service) {
            (Self::Automatic, _) => "Starts with Windows",
            (Self::WhenNeeded, true) => "Waits until an app or Windows needs it",
            (Self::WhenNeeded, false) => "Doesn't start with Windows. Runs when you open it",
            (Self::Off, _) => "Can't start, until something like an update turns it on",
            (Self::ForceOff, true) => "Can't start at all, and is kept off after updates",
            (Self::ForceOff, false) => "Never starts with Windows, also after updates",
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Automatic => theme::GREEN,
            Self::WhenNeeded => BLUE,
            Self::Off => theme::TEXT_MUTED,
            Self::ForceOff => theme::RED,
        }
    }

    /// What to set for it.
    fn set(self, now: &Setting) -> Setting {
        match (self, now) {
            (Self::Automatic, _) => now.turned(true),
            (Self::WhenNeeded, Setting::Service { .. }) => now.started(startup::MANUAL),
            _ => now.turned(false),
        }
    }

    /// Its sign. They also differ in shape, not only in color.
    fn paint(self, painter: &egui::Painter, at: egui::Pos2) {
        let color = self.color();
        let ring = egui::Stroke::new(1.4_f32, color);
        match self {
            Self::Automatic => {
                painter.circle_filled(at, 4.0, color);
            }
            Self::WhenNeeded => {
                painter.circle_stroke(at, 4.0, ring);
                painter.circle_filled(at, 1.7, color);
            }
            Self::Off => {
                painter.circle_stroke(at, 4.0, ring);
            }
            Self::ForceOff => {
                painter.circle_stroke(at, 4.0, ring);
                let by = Vec2::splat(2.8);
                painter.line_segment([at - by, at + by], ring);
            }
        }
    }
}
/// The groups in their order, with whether they are open at first.
const GROUPS: [(Safety, &str, &str); 4] = [
    (
        Safety::Core,
        "Important for Windows",
        "This PC needs these to run, so they stay on",
    ),
    (
        Safety::Careful,
        "Better left on",
        "Can be turned off, but it isn't recommended",
    ),
    (
        Safety::Safe,
        "Safe to turn off",
        "Services and apps, if you don't need what they do",
    ),
    (
        Safety::Unsure,
        "Not sure",
        "Keystone doesn't know enough about these. Check who made them first",
    ),
];

#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Suggested,
    Edited,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Sort {
    Name,
    Memory,
    Cpu,
    #[default]
    On,
}

#[derive(Clone)]
enum Act {
    Set {
        name: String,
        from: Setting,
        to: Setting,
        keep: Option<bool>,
        /// Favorites to add or take out.
        stars: Vec<(Setting, bool)>,
    },
    Forget(Kept),
    /// Opens or closes the details of an entry.
    Details(String),
    /// Opens or closes a tree.
    Fold(String),
    Ask(Ask),
}

/// A question before something is done, with an answer for each button.
#[derive(Clone)]
struct Ask {
    title: String,
    text: String,
    answers: Vec<(&'static str, Act)>,
}

type Work = (Found, Vec<Tree>, Option<String>);

pub struct StartupPage {
    found: Found,
    trees: Vec<Tree>,
    search: String,
    filter: Filter,
    groups: [bool; 4],
    sort: Sort,
    reversed: bool,
    /// The place of every tree and entry. It only changes when the user sorts or refreshes,
    /// so that nothing moves away under the mouse.
    order: HashMap<String, usize>,
    /// Read when the page is first used.
    widths: Option<Widths>,
    /// Entries whose details show.
    details: HashSet<String>,
    /// Trees that are not as they are at first.
    folded: HashSet<String>,
    /// The app that was just turned off, to ask about its services.
    offer: Option<String>,
    ask: Option<Ask>,
    /// The favorite that is open.
    open_star: Option<String>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    /// Looking, or changing something and then looking again.
    work: Option<JoinHandle<Work>>,
    /// Whether the work changes something.
    changing: bool,
    meter: Meter,
    measuring: Option<JoinHandle<Meter>>,
    measured: Option<Instant>,
    /// The use of every entry, and of every tree.
    uses: Vec<Use>,
    totals: Vec<Use>,
}

impl Default for StartupPage {
    fn default() -> Self {
        Self {
            found: Found::default(),
            trees: Vec::new(),
            search: String::new(),
            filter: Filter::All,
            groups: [false, false, true, false],
            sort: Sort::On,
            reversed: false,
            order: HashMap::new(),
            widths: None,
            details: HashSet::new(),
            folded: HashSet::new(),
            offer: None,
            ask: None,
            open_star: None,
            icons: HashMap::new(),
            work: None,
            changing: false,
            meter: Meter::default(),
            measuring: None,
            measured: None,
            uses: Vec::new(),
            totals: Vec::new(),
        }
    }
}

fn look(message: Option<String>) -> Work {
    let found = Found::look();
    let trees = trees(&found.list);
    (found, trees, message)
}

/// How wide the user made the columns. The others are as wide as they need to be.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Widths {
    name: Option<f32>,
    kind: Option<f32>,
    memory: Option<f32>,
    cpu: Option<f32>,
    choice: Option<f32>,
}

impl Widths {
    fn path() -> std::path::PathBuf {
        AppConfig::config_dir().join("startup-columns.json")
    }

    fn load() -> Self {
        let text = std::fs::read_to_string(Self::path()).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn save(&self) {
        if cfg!(test) {
            return;
        }
        let _ = std::fs::create_dir_all(AppConfig::config_dir());
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        if let Err(e) = std::fs::write(Self::path(), text) {
            AppConfig::log(&format!("The width of the columns couldn't be saved: {e}"));
        }
    }
}

/// Where the parts of a line are. They are the same in every line, so all of it lines up.
struct Columns {
    name: Rangef,
    kind: Rangef,
    text: Rangef,
    tag: Rangef,
    memory: Rangef,
    cpu: Rangef,
    star: Rangef,
    choice: Rangef,
}

impl Columns {
    const GAP: f32 = 10.0;

    fn of(row: Rect, w: &Widths) -> Self {
        let made = Self::with(row, w);
        if made.text.max - made.name.min >= LEAST_ROOM {
            return made;
        }
        // Too narrow by now for what was chosen in a wider window.
        Self::with(row, &Widths::default())
    }

    fn with(row: Rect, w: &Widths) -> Self {
        const GAP: f32 = Columns::GAP;
        let mut right = row.right() - 10.0;
        let mut take = |width: f32| {
            let r = Rangef::new(right - width, right);
            right -= width + GAP;
            r
        };
        let size = |w: Option<f32>, normal: f32, least: f32, most: f32| {
            w.filter(|w| w.is_finite())
                .map_or(normal, |w| w.clamp(least, most))
        };
        let choice = take(size(w.choice, CHOICE, CHOICE, 220.0));
        let star = take(22.0);
        let cpu = take(size(w.cpu, 46.0, 40.0, 140.0));
        let memory = take(size(w.memory, 60.0, 56.0, 160.0));
        let tag = match row.width() < TAG_WIDTH {
            true => Rangef::new(0.0, 0.0),
            false => take(TAG.x),
        };
        let left = row.left() + 32.0;
        let room = right - left;
        let kind = size(w.kind, 58.0, 36.0, 160.0).min((room - 90.0).max(36.0));
        // On a narrow window the name is what counts.
        let normal = (room * 0.42).clamp(120.0, 260.0).min(room);
        let name = size(w.name, normal, 80.0, 600.0).min((room - kind - GAP).max(80.0));
        let name = Rangef::new(left, left + name);
        let kind = Rangef::new(name.max + GAP, name.max + GAP + kind);
        let text = Rangef::new(kind.max + GAP, right);
        Self {
            name,
            kind,
            text,
            tag,
            memory,
            cpu,
            star,
            choice,
        }
    }

    /// The borders that can be dragged: where, which width, how wide it is now, and whether
    /// it grows to the left.
    fn borders(&self) -> [(f32, Pick, f32, bool); 5] {
        let half = Self::GAP / 2.0;
        [
            (
                self.name.max + half,
                |w| &mut w.name,
                self.name.span(),
                false,
            ),
            (
                self.kind.max + half,
                |w| &mut w.kind,
                self.kind.span(),
                false,
            ),
            (
                self.memory.min - half,
                |w| &mut w.memory,
                self.memory.span(),
                true,
            ),
            (self.cpu.min - half, |w| &mut w.cpu, self.cpu.span(), true),
            (
                self.choice.min - half,
                |w| &mut w.choice,
                self.choice.span(),
                true,
            ),
        ]
    }
}

type Pick = fn(&mut Widths) -> &mut Option<f32>;
impl StartupPage {
    /// Looks at everything again.
    pub fn refresh(&mut self) {
        self.order.clear();
        self.widths.get_or_insert_with(Widths::load);
        self.start(false, || None);
    }

    /// Waits for a change that is still going on.
    pub fn finish(&mut self) {
        if let Some(work) = self.work.take().filter(|_| self.changing) {
            let _ = work.join();
        }
    }

    fn start(&mut self, changing: bool, what: impl FnOnce() -> Option<String> + Send + 'static) {
        if self.work.is_none() {
            self.changing = changing;
            self.work = Some(std::thread::spawn(move || look(what())));
        }
    }

    fn act(&mut self, act: Act) -> Option<String> {
        match act {
            Act::Details(key) => flip(&mut self.details, key),
            Act::Fold(title) => flip(&mut self.folded, title),
            Act::Ask(ask) => self.ask = Some(ask),
            Act::Forget(kept) => {
                self.start(true, move || {
                    let done = startup::forget(&kept);
                    Some(done.err().unwrap_or_else(|| "Removed".into()))
                });
                return Some("Changing...".into());
            }
            Act::Set {
                name,
                from,
                to,
                keep,
                stars,
            } => {
                self.offer = None;
                if from.is_on() && !to.is_on() {
                    let key = from.key();
                    let list = &self.found.list;
                    let is_it = |t: &&Tree| t.app.is_some_and(|a| list[a].now.key() == key);
                    self.offer = self.trees.iter().find(is_it).map(|t| t.title.clone());
                }
                self.start(true, move || {
                    let starred = stars.first().map(|s| s.1);
                    let same = from == to;
                    let done = startup::change(&from, &to, keep, stars);
                    let said = || match starred {
                        Some(on) if same => match on {
                            true => format!("{name} is a favorite"),
                            false => format!("{name} is no favorite any more"),
                        },
                        _ => said(&name, &to, keep),
                    };
                    Some(done.map_or_else(|e| format!("{name}: {e}"), |_| said()))
                });
                return Some("Changing...".into());
            }
        }
        None
    }

    /// Takes the next look at what everything uses when it is time. This only happens while
    /// the page is drawn, so it stops with it.
    fn measure(&mut self, ctx: &egui::Context) {
        if self.measuring.as_ref().is_some_and(|m| m.is_finished()) {
            let done = self.measuring.take().map(|m| m.join());
            self.meter = done.and_then(|m| m.ok()).unwrap_or_default();
            self.measured = Some(Instant::now());
            self.count();
        }
        if self.measuring.is_some() || ctx.input(|i| i.viewport().minimized == Some(true)) {
            return;
        }
        // The second look comes soon, as the processor use needs two.
        let wait = match self.meter.is_ready() {
            true => LOOK_EVERY,
            false => Duration::from_millis(700),
        };
        let left = self
            .measured
            .map_or(Duration::ZERO, |m| wait.saturating_sub(m.elapsed()));
        if !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        let (meter, ctx) = (std::mem::take(&mut self.meter), ctx.clone());
        self.measuring = Some(std::thread::spawn(move || {
            let next = meter.next();
            // After this thread is done, or nearly.
            ctx.request_repaint_after(Duration::from_millis(5));
            next
        }));
    }

    fn count(&mut self) {
        (self.uses, self.totals) = self.meter.measure(&self.found.list, &self.trees);
        for (e, u) in self.found.list.iter_mut().zip(&self.uses) {
            if e.kind != Kind::Service {
                e.running = u.running;
            }
        }
        // Sorted by something that wasn't known yet.
        if self.order.is_empty() && self.meter.is_ready() {
            self.put_in_order();
        }
    }

    fn sort_by(&mut self, sort: Sort) {
        self.reversed = self.sort == sort && !self.reversed;
        self.sort = sort;
        self.put_in_order();
    }

    fn put_in_order(&mut self) {
        let list = &self.found.list;
        let by_name = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
        // Biggest first, and what isn't known last.
        let most = |a: Option<f64>, b: Option<f64>| b.partial_cmp(&a).unwrap_or(Ordering::Equal);
        let compare = |a: (&str, u8, &Use), b: (&str, u8, &Use)| {
            let memory = |u: &Use| u.memory.map(|m| m as f64);
            let cpu = |u: &Use| u.cpu.map(f64::from);
            let first = match self.sort {
                Sort::Name => by_name(a.0, b.0),
                Sort::On => a.1.cmp(&b.1),
                Sort::Memory => most(memory(a.2), memory(b.2)),
                Sort::Cpu => most(cpu(a.2), cpu(b.2)),
            };
            let first = if self.reversed {
                first.reverse()
            } else {
                first
            };
            first.then_with(|| by_name(a.0, b.0))
        };
        let nothing = Use::default();
        let uses = |i: usize| self.uses.get(i).unwrap_or(&nothing);
        let totals = |i: usize| self.totals.get(i).unwrap_or(&nothing);

        let mut entries: Vec<usize> = (0..list.len()).collect();
        let entry = |i: usize| (list[i].name.as_str(), Mode::now(&list[i]) as u8, uses(i));
        entries.sort_by(|a, b| compare(entry(*a), entry(*b)));
        let mut all: Vec<usize> = (0..self.trees.len()).collect();
        let tree = |i: usize| {
            let t = &self.trees[i];
            let first = t.all().map(|i| Mode::now(&list[i]) as u8).min();
            (t.title.as_str(), first.unwrap_or(u8::MAX), totals(i))
        };
        all.sort_by(|a, b| compare(tree(*a), tree(*b)));

        let entries = entries.into_iter().map(|i| key(&list[i]));
        let all = all.into_iter().map(|i| tree_key(list, &self.trees[i]));
        let order = entries.enumerate().chain(all.enumerate());
        self.order = order.map(|(place, key)| (key, place)).collect();
    }

    fn place(&self, key: &str) -> usize {
        self.order.get(key).copied().unwrap_or(usize::MAX)
    }

    /// Returns something to say to the user.
    pub fn draw(&mut self, ui: &mut egui::Ui, address: &str) -> Option<String> {
        let mut message = None;
        if self.work.as_ref().is_some_and(|w| w.is_finished()) {
            self.changing = false;
            match self.work.take().map(|w| w.join()) {
                Some(Ok((found, trees, said))) => {
                    (self.found, self.trees, message) = (found, trees, said);
                    self.count();
                    if self.order.is_empty() {
                        self.put_in_order();
                        // By use, it can only be put in order once that is known.
                        if matches!(self.sort, Sort::Memory | Sort::Cpu) && !self.meter.is_ready() {
                            self.order.clear();
                        }
                    }
                }
                _ => message = Some("Couldn't look at what starts".into()),
            }
        }
        self.measure(ui.ctx());
        let busy = self.work.is_some();
        if busy {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        // Closer together than the rest of Keystone, as there is a lot to show.
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.spacing_mut().button_padding = Vec2::new(10.0, 4.0);
        ui.spacing_mut().interact_size.y = 26.0;

        if let Some(m) = self.draw_top(ui, busy, address) {
            message = Some(m);
        }
        ui.add_space(6.0);
        let mut act = None;
        let stars = self.stars();
        self.load_icons(ui.ctx(), &stars);
        ui.add_enabled_ui(!busy, |ui| {
            if stars.is_empty() && self.found.gone_stars.is_empty() {
                act = self.draw_list(ui, busy);
            } else if ui.available_width() < SIDE_WIDTH {
                act = self.draw_stars_above(ui, &stars);
                ui.add_space(6.0);
                act = self.draw_list(ui, busy).or(act.take());
            } else {
                let mut side = ui.available_rect_before_wrap();
                let open = self.open_star.is_some();
                let width = STRIP + if open { PANEL } else { 0.0 };
                side.min.x = side.max.x - width;
                // Stays in view when the list scrolls.
                side.min.y = side.min.y.max(ui.clip_rect().top());
                side.max.y = ui.clip_rect().bottom();
                let top = ui.cursor().top();
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() - width - 10.0);
                    act = self.draw_list(ui, busy);
                });
                // Room for it, also when the list is short.
                let short = top + 160.0 - ui.cursor().top();
                ui.add_space(short.max(0.0));
                act = self.draw_stars_beside(ui, side, &stars).or(act.take());
            }
        });
        if let Some(a) = self.draw_ask(ui.ctx()) {
            act = Some(a);
        }
        if let Some(m) = act.and_then(|a| self.act(a)) {
            message = Some(m);
        }
        message
    }

    fn draw_list(&mut self, ui: &mut egui::Ui, busy: bool) -> Option<Act> {
        let mut act = None;
        if self.found.list.is_empty() {
            muted(ui, if busy { "Looking..." } else { "Nothing found." });
        } else {
            self.draw_columns(ui);
            act = match self.filter {
                Filter::All => self.draw_groups(ui),
                _ => self.draw_filtered(ui),
            };
        }
        ui.add_space(8.0);
        if ui.available_width() < DATE_WIDTH {
            muted(ui, self.list_date().trim());
        }
        muted(
            ui,
            "At startup is what happens from the next start of Windows on. Memory and CPU show \
             what runs right now, also when it is off at startup. Nothing is deleted, and \
             Windows asks for permission when an entry is for all users.",
        );
        muted(
            ui,
            "An update of an app can turn its service on again. Each time you sign in, Keystone \
             turns Force off entries off again, and favorites on again if something else turned \
             them off.",
        );
        muted(
            ui,
            "Not listed: drivers, add-ons of Explorer and browsers, entries from group policy, \
             tasks that only an administrator can see, and what other apps start by themselves.",
        );
        act
    }

    fn list_date(&self) -> String {
        match self.found.date.as_str() {
            "" => String::new(),
            d => format!(" Service list of {}.", nice_date(d)),
        }
    }

    fn draw_top(&mut self, ui: &mut egui::Ui, busy: bool, address: &str) -> Option<String> {
        let mut message = None;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let mut text = "Choose what starts with Windows.".to_owned();
                if ui.available_width() >= DATE_WIDTH {
                    text += &self.list_date();
                }
                theme::page_title(ui, "Startup", &text);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if ui.button("Refresh").clicked() {
                        self.refresh();
                    }
                    let r = ui.button("Update service list").on_hover_text(
                        "Downloads Keystone's newest descriptions and hints. Nothing about this \
                         PC is sent, and nothing is turned on or off.",
                    );
                    if r.clicked() {
                        let address = address.to_owned();
                        self.start(false, move || Some(startup_list::update(&address)));
                        message = Some("Updating the list...".into());
                    }
                });
            });
        });
        ui.add_space(6.0);
        let list = &self.found.list;
        let suggested = list.iter().filter(|e| is_suggested(e)).count();
        let edited = list.iter().filter(|e| self.is_edited(e)).count() + self.found.gone.len();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (filter, text, tip) in [
                (Filter::All, "All".to_string(), "Everything, in groups"),
                (
                    Filter::Suggested,
                    format!("Suggested ({suggested})"),
                    "Is on, and safe to turn off if the hint fits you",
                ),
                (
                    Filter::Edited,
                    format!("Edited ({edited})"),
                    "Everything you changed here, and how it was before",
                ),
            ] {
                let r = theme::chip(ui, &text, self.filter == filter);
                if r.on_hover_text(tip).clicked() {
                    self.filter = filter;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = RichText::new("Search").color(theme::TEXT_MUTED);
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text(hint)
                        .margin(egui::Margin::symmetric(10, 4))
                        .desired_width(170.0),
                );
            });
        });
        message
    }

    /// The heads of the columns, which also sort.
    fn draw_columns(&mut self, ui: &mut egui::Ui) {
        let size = Vec2::new(ui.available_width(), 22.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let mut widths = self.widths.clone().unwrap_or_default();
        let c = Columns::of(rect, &widths);
        let head = |ui: &mut egui::Ui, x: Rangef, align: Align, text: &str, sort: Sort, tip| {
            let on = self.sort == sort;
            let text = match (on, self.reversed) {
                (true, false) => format!("{text} \u{2193}"),
                (true, true) => format!("{text} \u{2191}"),
                _ => text.to_owned(),
            };
            let color = match on {
                true => theme::TEXT_PRIMARY,
                false => theme::TEXT_MUTED,
            };
            let mut clicked = false;
            cell(ui, rect, x, align, |ui| {
                let label = egui::Label::new(small(&text, color)).selectable(false);
                let r = ui.add(label.sense(Sense::click())).on_hover_text(tip);
                clicked = r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            });
            clicked.then_some(sort)
        };
        let clicked = [
            (c.name, Align::Min, "Name", Sort::Name, "Sort by name"),
            (
                Rangef::new(c.memory.min - 6.0, c.memory.max),
                Align::Max,
                "Memory",
                Sort::Memory,
                "Sort by the memory that each uses right now",
            ),
            (
                Rangef::new(c.cpu.min - 2.0, c.cpu.max),
                Align::Max,
                "CPU",
                Sort::Cpu,
                "Sort by how busy each keeps the processor right now",
            ),
            (
                c.choice,
                Align::Min,
                "At startup",
                Sort::On,
                "Sort by what starts with Windows",
            ),
        ]
        .into_iter()
        .filter_map(|(x, align, text, sort, tip)| head(ui, x, align, text, sort, tip))
        .last();
        cell(ui, rect, c.kind, Align::Min, |ui| muted(ui, "Type"));
        if c.text.span() > 80.0 {
            cell(ui, rect, c.text, Align::Min, |ui| muted(ui, "What it does"));
        }
        if let Some(sort) = clicked {
            self.sort_by(sort);
        }
        let mut done = false;
        for (n, (x, pick, now, to_left)) in c.borders().into_iter().enumerate() {
            let grip = Rect::from_x_y_ranges(x - 4.0..=x + 4.0, rect.y_range());
            let r = ui.interact(grip, ui.id().with(("border", n)), Sense::click_and_drag());
            let r = r.on_hover_text("Drag to resize. Double-click for the normal width");
            let active = r.hovered() || r.dragged();
            let color = match active {
                true => theme::TEXT_PRIMARY,
                false => theme::BORDER_STRONG,
            };
            let y = rect.center().y;
            let stroke = egui::Stroke::new(if active { 2.0 } else { 1.0_f32 }, color);
            ui.painter().vline(x, y - 7.0..=y + 7.0, stroke);
            if active {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if let Some(at) = r.interact_pointer_pos().filter(|_| r.dragged()) {
                let by = if to_left { x - at.x } else { at.x - x };
                let mut new = widths.clone();
                *pick(&mut new) = Some((now + by).max(1.0));
                let made = Columns::with(rect, &new);
                if made.text.max - made.name.min >= LEAST_ROOM {
                    // What it really became, so that it follows the mouse right away.
                    *pick(&mut new) = Some(made.borders()[n].2);
                    widths = new;
                }
            }
            if r.double_clicked() {
                *pick(&mut widths) = None;
            }
            done |= r.drag_stopped() || r.double_clicked();
        }
        if done {
            widths.save();
        }
        self.widths = Some(widths);
    }

    /// How it was before the user changed it here.
    fn original(&self, e: &Entry) -> Option<&Setting> {
        self.found.before.of(&e.now).filter(|b| **b != e.now)
    }

    fn is_edited(&self, e: &Entry) -> bool {
        e.fixed.is_none() && (e.kept || self.original(e).is_some())
    }

    fn matches(&self, e: &Entry) -> bool {
        let wanted = self.search.trim().to_lowercase();
        let facts = &e.facts;
        [
            &e.name,
            &e.maker.name,
            &e.command,
            &facts.product,
            &facts.about,
        ]
        .iter()
        .any(|t| t.to_lowercase().contains(&wanted))
    }

    fn draw_groups(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        let mut act = None;
        let searching = !self.search.trim().is_empty();
        let list = &self.found.list;
        let mut clicked = None;
        for (g, (safety, title, detail)) in GROUPS.iter().enumerate() {
            let mut shown: Vec<usize> = (0..self.trees.len())
                .filter(|t| self.trees[*t].safety == *safety)
                .filter(|t| !searching || self.trees[*t].all().any(|i| self.matches(&list[i])))
                .collect();
            if shown.is_empty() {
                continue;
            }
            shown.sort_by_key(|t| self.place(&tree_key(list, &self.trees[*t])));
            let open = searching || self.groups[g];
            let all = || shown.iter().flat_map(|t| self.trees[*t].all());
            let on = all().filter(|i| list[*i].now.is_on()).count();
            let count = format!("{on} of {} automatic", all().count());
            if group_header(ui, title, detail, &count, open, *safety == Safety::Core) {
                clicked = Some(g);
            }
            if !open {
                continue;
            }
            let (mine, other): (Vec<usize>, Vec<usize>) = shown.iter().partition(|t| {
                let maker = self.trees[**t].all().next().map(|i| &list[i].maker);
                maker.is_some_and(|m| m.windows || m.name.starts_with("Microsoft"))
            });
            let mut parts = vec![("Microsoft", mine), ("Other makers", other)];
            if *safety == Safety::Safe {
                parts.reverse();
            }
            // By use, the biggest should be at the top, whoever made it.
            if matches!(self.sort, Sort::Memory | Sort::Cpu) {
                parts = vec![("", shown)];
            }
            let both = parts.iter().all(|p| !p.0.is_empty() && !p.1.is_empty());
            for (name, trees) in parts {
                if both {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        muted(ui, name);
                    });
                }
                for (n, t) in trees.into_iter().enumerate() {
                    if n > 0 {
                        ui.add_space(APP_GAP - ui.spacing().item_spacing.y);
                    }
                    // What belongs together is close together.
                    let own = ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        self.draw_tree(ui, t)
                    });
                    act = own.inner.or(act);
                }
            }
            ui.add_space(6.0);
        }
        if let Some(g) = clicked.filter(|_| !searching) {
            self.groups[g] = !self.groups[g];
        }
        act
    }

    fn is_open(&self, t: &Tree) -> bool {
        // Long ones are closed at first.
        (t.parts.len() <= 6) != self.folded.contains(&t.title)
    }

    fn draw_tree(&self, ui: &mut egui::Ui, at: usize) -> Option<Act> {
        let t = &self.trees[at];
        if t.parts.is_empty() {
            return self.draw_row(ui, t.app, None, false).1;
        }
        let (parent, mut act) = self.draw_row(ui, t.app, Some(at), false);
        if self.offer.as_ref() == Some(&t.title) {
            act = self.draw_offer(ui, t).or(act);
        }
        if !self.is_open(t) {
            return act;
        }
        let x = parent.left() + 16.0;
        let stroke = egui::Stroke::new(1.0_f32, theme::BORDER_STRONG);
        let mut last = parent.bottom();
        let mut parts = t.parts.clone();
        parts.sort_by_key(|i| self.place(&key(&self.found.list[*i])));
        for i in parts {
            let (rect, a) = self.draw_row(ui, Some(i), None, true);
            act = a.or(act);
            let y = rect.center().y;
            ui.painter().vline(x, last..=y, stroke);
            ui.painter().hline(x..=rect.left(), y, stroke);
            last = y;
        }
        act
    }

    /// Asks about the services that stay on when their app is turned off.
    fn draw_offer(&self, ui: &mut egui::Ui, t: &Tree) -> Option<Act> {
        let list = &self.found.list;
        let on = |i: &&usize| list[**i].now.is_on() && list[**i].fixed.is_none();
        let (safe, other): (Vec<&usize>, Vec<&usize>) = t
            .parts
            .iter()
            .filter(on)
            .partition(|i| list[**i].facts.safety == Safety::Safe && list[**i].star.is_none());
        if safe.is_empty() && other.is_empty() {
            return None;
        }
        let mut act = None;
        ui.horizontal_wrapped(|ui| {
            ui.add_space(32.0 + INDENT);
            if !safe.is_empty() {
                ui.label(small("Only when needed too?", theme::TEXT_PRIMARY));
            }
            for i in safe {
                let e = &list[*i];
                let hint = format!("Safe if {}", e.facts.safe_if);
                if ui.button(short_name(e)).on_hover_text(hint).clicked() {
                    act = Some(self.set(e, Mode::WhenNeeded.set(&e.now), None));
                }
            }
            if !other.is_empty() {
                let names: Vec<String> = other.iter().map(|i| short_name(&list[**i])).collect();
                muted(ui, &format!("Stays automatic: {}", names.join(", ")));
            }
        });
        act
    }

    fn draw_filtered(&self, ui: &mut egui::Ui) -> Option<Act> {
        let mut act = None;
        let suggested = self.filter == Filter::Suggested;
        let list = &self.found.list;
        let wanted = |i: &usize| match suggested {
            true => is_suggested(&list[*i]),
            false => self.is_edited(&list[*i]),
        };
        let mut shown: Vec<usize> = (0..list.len()).filter(wanted).collect();
        shown.sort_by_key(|i| self.place(&key(&list[*i])));
        muted(
            ui,
            match (suggested, shown.is_empty() && self.found.gone.is_empty()) {
                (true, true) => "Nothing to suggest.",
                (true, _) => {
                    "Each one depends on how you use this PC, so read its hint. Nothing is turned \
                     off by itself."
                }
                (_, true) => "You haven't changed anything here yet.",
                _ => "Everything you changed here. Put back sets it to how it was before.",
            },
        );
        shown.retain(|i| self.matches(&list[*i]));
        if suggested {
            for i in shown {
                act = self.draw_row(ui, Some(i), None, false).1.or(act);
            }
            return act;
        }
        for mode in [Mode::ForceOff, Mode::Off, Mode::WhenNeeded, Mode::Automatic] {
            let mine = shown.iter().filter(|i| Mode::now(&list[**i]) == mode);
            let mine: Vec<usize> = mine.copied().collect();
            let gone: &[Kept] = match mode {
                Mode::ForceOff => &self.found.gone,
                _ => &[],
            };
            if mine.is_empty() && gone.is_empty() {
                continue;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let (sign, _) = ui.allocate_exact_size(Vec2::new(26.0, 18.0), Sense::hover());
                mode.paint(ui.painter(), sign.center());
                let count = mine.len() + gone.len();
                let text = format!("{} ({count})", mode.name());
                ui.label(theme::bold(&text, 13.0).color(mode.color()));
            });
            for i in mine {
                act = self.draw_row(ui, Some(i), None, false).1.or(act);
            }
            for k in gone {
                act = draw_gone(ui, k).or(act);
            }
        }
        act
    }
    /// Something to do with an entry. Asks first when it is a favorite that would go off.
    fn set(&self, e: &Entry, to: Setting, keep: Option<bool>) -> Act {
        let name = short_name(e);
        let to = self.found.before.exact(to);
        let act = |stars: Vec<(Setting, bool)>| Act::Set {
            name: name.clone(),
            from: e.now.clone(),
            to: to.clone(),
            keep,
            stars,
        };
        if e.star.is_none() || !(keep == Some(true) || is_less(&to, &e.now)) {
            return act(vec![]);
        }
        let (text, answers) = match keep {
            Some(true) => (
                "It can't be a favorite and Force off. Set it to Force off instead?",
                vec![("Force off", act(vec![(to.clone(), false)]))],
            ),
            _ => (
                "You marked it as one to keep on. Change it anyway? Keystone won't turn it \
                 back on.",
                vec![
                    ("Change it", act(vec![])),
                    ("Change it, no favorite", act(vec![(to.clone(), false)])),
                ],
            ),
        };
        Act::Ask(Ask {
            title: format!("{name} is a favorite"),
            text: text.into(),
            answers,
        })
    }

    /// Makes an entry a favorite, or an app with what it needs, or takes them out.
    fn star(&self, name: &str, of: &[usize], on: bool) -> Option<Act> {
        let list = &self.found.list;
        let first = &list[*of.first()?];
        let act = |to: Setting, stars| Act::Set {
            name: name.to_owned(),
            from: first.now.clone(),
            to,
            keep: None,
            stars,
        };
        if !on {
            let all = of.iter().map(|i| (list[*i].now.clone(), false)).collect();
            return Some(act(first.now.clone(), all));
        }
        let stars = |to: Setting| -> Vec<(Setting, bool)> {
            let rest = of[1..].iter().map(|i| list[*i].now.clone());
            std::iter::once(to).chain(rest).map(|s| (s, true)).collect()
        };
        let as_it_is = act(first.now.clone(), stars(first.now.clone()));
        if starts(&first.now) {
            return Some(as_it_is);
        }
        let to = self.found.before.exact(first.now.turned(true));
        Some(Act::Ask(Ask {
            title: format!("{name} is {}", if first.kept { "Force off" } else { "off" }),
            text: match first.kept {
                true => "It can't be a favorite and Force off. Make it a favorite instead?",
                false => "Turn it on as well? A favorite that is off stays off.",
            }
            .into(),
            answers: vec![
                ("Favorite, and turn on", act(to.clone(), stars(to))),
                ("Only favorite", as_it_is),
            ],
        }))
    }

    /// What the star of a line is for: the entry, or the app with all that is on.
    fn starrable(&self, entry: Option<usize>, tree: Option<usize>) -> Vec<usize> {
        let list = &self.found.list;
        let free = |i: &usize| list[*i].fixed.is_none();
        let mut all: Vec<usize> = entry.into_iter().filter(free).collect();
        if let Some(t) = tree {
            let parts = self.trees[t].parts.iter().copied().filter(free);
            all.extend(parts.filter(|i| !list[*i].kept && starts(&list[*i].now)));
        }
        all
    }

    /// One line. `entry` is what its choice is for, and `tree` the app that it is the head
    /// of. An app can also have no entry of its own.
    fn draw_row(
        &self,
        ui: &mut egui::Ui,
        entry: Option<usize>,
        tree: Option<usize>,
        part: bool,
    ) -> (Rect, Option<Act>) {
        let e = entry.map(|i| &self.found.list[i]);
        let t = tree.map(|i| &self.trees[i]);
        let id = e.map_or_else(|| t.map_or(String::new(), |t| t.title.clone()), key);
        let fill = theme::INPUT_BG;
        let indent = if part { INDENT } else { 0.0 };
        let mut act = None;
        let (rect, clicked) = ui
            .push_id(&id, |ui| {
                line(ui, ROW, indent, fill, |ui, row, _| {
                    let normal = Widths::default();
                    let mut c = Columns::of(row, self.widths.as_ref().unwrap_or(&normal));
                    if part {
                        c.name.min += INDENT;
                    }
                    if let Some(t) = t {
                        let x = Rangef::new(row.left() + 6.0, row.left() + 26.0);
                        cell(ui, row, x, Align::Min, |ui| {
                            if chevron(ui, self.is_open(t)).clicked() {
                                act = Some(Act::Fold(t.title.clone()));
                            }
                        });
                    }
                    self.draw_text(ui, row, &c, e, t, part);
                    let nothing = Use::default();
                    let u = match (tree, entry) {
                        (Some(t), _) => self.totals.get(t),
                        (_, Some(i)) => self.uses.get(i),
                        _ => None,
                    };
                    self.draw_use(
                        ui,
                        row,
                        &c,
                        u.unwrap_or(&nothing),
                        entry.filter(|_| t.is_some()),
                    );
                    act = self.draw_star(ui, row, &c, entry, tree).or(act.take());
                    if let Some(e) = e {
                        if let Some((text, color, tip)) = badge(e, part || t.is_some()) {
                            if c.tag.span() > 0.0 && self.filter != Filter::Edited {
                                tag(ui, row, c.tag, text, color, tip);
                            }
                        }
                        act = self.draw_choice(ui, row, c.choice, e).or(act.take());
                        if self.is_edited(e) {
                            let x = row.left() + indent;
                            let bar = Rangef::new(row.top() + 6.0, row.bottom() - 6.0);
                            let bar = Rect::from_x_y_ranges(x + 1.0..=x + 4.0, bar);
                            ui.painter().rect_filled(bar, 1.5, EDITED);
                            if self.filter == Filter::Edited && c.tag.span() > 0.0 {
                                act = self.draw_put_back(ui, row, c.tag, e).or(act.take());
                            }
                        }
                    }
                })
            })
            .inner;
        if clicked && act.is_none() {
            act = match (e, t) {
                (Some(_), _) => Some(Act::Details(id.clone())),
                (_, Some(t)) => Some(Act::Fold(t.title.clone())),
                _ => None,
            };
        }
        if let Some(e) = e.filter(|_| self.details.contains(&id)) {
            act = self.draw_details(ui, e, indent).or(act);
        }
        (rect, act)
    }

    fn draw_put_back(&self, ui: &mut egui::Ui, row: Rect, x: Rangef, e: &Entry) -> Option<Act> {
        // Without a change of the setting, it is only kept off.
        let to = self.original(e).unwrap_or(&e.now).clone();
        let mut act = None;
        cell(ui, row, x, Align::Max, |ui| {
            ui.spacing_mut().interact_size.y = 22.0;
            ui.spacing_mut().button_padding = Vec2::new(8.0, 1.0);
            let tip = format!("Sets it to {} again", Mode::of(&to).name());
            let text = RichText::new("Put back").size(12.0);
            if ui.button(text).on_hover_text(tip).clicked() {
                act = Some(self.set(e, to, e.kept.then_some(false)));
            }
        });
        act
    }

    /// The name, the type and what it is, as far as there is room.
    fn draw_text(
        &self,
        ui: &mut egui::Ui,
        row: Rect,
        c: &Columns,
        e: Option<&Entry>,
        t: Option<&Tree>,
        part: bool,
    ) {
        let list = &self.found.list;
        let name = match (t, e) {
            (Some(t), _) => t.title.clone(),
            (_, Some(e)) => own_title(list, e, part),
            _ => return,
        };
        let color = match part {
            true => theme::TEXT_SECONDARY,
            false => theme::TEXT_PRIMARY,
        };
        let tip = e.map_or(name.as_str(), |e| &e.name);
        let label = |text: RichText| egui::Label::new(text).truncate();
        cell(ui, row, c.name, Align::Min, |ui| {
            let name = theme::bold(&name, 13.0).color(color);
            ui.add(label(name)).on_hover_text(tip);
        });
        let kind = e.map_or("Group", |e| match e.kind {
            Kind::Once => "Once",
            k => k.label(),
        });
        let badge = e.and_then(|e| badge(e, part || t.is_some()));
        cell(ui, row, c.kind, Align::Min, |ui| {
            match badge.filter(|_| c.tag.span() == 0.0) {
                Some((text, color, tip)) => ui.add(label(small(text, color))).on_hover_text(tip),
                None => ui.add(label(small(kind, theme::TEXT_MUTED))),
            };
        });
        if c.text.span() < 80.0 {
            return;
        }
        let (mut text, mut color) = (String::new(), theme::TEXT_MUTED);
        if let Some(t) = t {
            text = summary(list, t);
        }
        if let Some(e) = e {
            let changed = match (e.again, e.back.filter(|_| starts(&e.now))) {
                (Some(at), _) => Some((format!("Turned off again {}", day(at)), theme::RED)),
                (_, Some(at)) => Some((format!("Turned on again {}", day(at)), theme::GREEN)),
                _ => None,
            };
            let about = describe(e, self.filter == Filter::Suggested);
            let parts = match changed {
                Some((what, how)) => {
                    color = how;
                    [what, text]
                }
                None => {
                    if let (Filter::Edited, Some(was)) = (self.filter, self.original(e)) {
                        text = format!("Was {}", Mode::of(was).name());
                    }
                    [text, about]
                }
            };
            let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            text = parts.join(" \u{B7} ");
        }
        cell(ui, row, c.text, Align::Min, |ui| {
            ui.add(label(small(&text, color))).on_hover_text(&text);
        });
    }

    /// What it uses. `app` is the entry whose own use is a part of it.
    fn draw_use(&self, ui: &mut egui::Ui, row: Rect, c: &Columns, u: &Use, app: Option<usize>) {
        let shared = app.is_none() && u.shared > 0;
        let mut tip = match (u.running, shared) {
            (false, _) => "Keystone doesn't see it running".to_string(),
            (_, true) => format!(
                "Runs in one process with {} other service{}, which uses {} in all",
                u.shared,
                if u.shared == 1 { "" } else { "s" },
                u.memory.map_or("an unknown amount".into(), memory_text),
            ),
            _ => "Running now".to_string(),
        };
        if let Some(own) = app.and_then(|i| self.uses.get(i)).filter(|_| u.running) {
            tip = "Together with its services".into();
            if let Some(m) = own.memory {
                tip += &format!(". The app alone: {}", memory_text(m));
            }
            if u.shared > 0 {
                tip += ". Without those that share a process with others";
            }
        }
        let none = || "\u{2013}".to_string();
        let (memory, cpu) = match shared {
            true => ("Shared".to_string(), none()),
            false => (
                u.memory.map_or_else(none, memory_text),
                u.cpu.map_or_else(none, |c| format!("{c:.1}%")),
            ),
        };
        for (x, text, known) in [
            (c.memory, memory, u.memory.is_some() && !shared),
            (c.cpu, cpu, u.cpu.is_some() && !shared),
        ] {
            let color = match known {
                true => theme::TEXT_SECONDARY,
                false => theme::TEXT_MUTED,
            };
            cell(ui, row, x, Align::Max, |ui| {
                ui.label(small(&text, color)).on_hover_text(&tip);
            });
        }
    }

    fn draw_star(
        &self,
        ui: &mut egui::Ui,
        row: Rect,
        c: &Columns,
        entry: Option<usize>,
        tree: Option<usize>,
    ) -> Option<Act> {
        let list = &self.found.list;
        let of = self.starrable(entry, tree);
        let starred = |i: &usize| list[*i].star.is_some();
        let on = match entry {
            Some(i) => starred(&i),
            None => !of.is_empty() && of.iter().all(starred),
        };
        if of.is_empty() {
            return None;
        }
        let tip = match (on, tree.is_some()) {
            (true, _) => "Favorite. Click to take it out",
            (_, true) => "Favorite: keep the app and its services that are on turned on",
            _ => "Favorite: keep it on, also when something else turns it off",
        };
        let mut act = None;
        cell(ui, row, c.star, Align::Max, |ui| {
            let g = if on { glyph::STARRED } else { glyph::STAR };
            let r = theme::sized_icon_button(ui, g, tip, 22.0);
            if on {
                let font = egui::FontId::new(10.0, egui::FontFamily::Name("icons".into()));
                let middle = egui::Align2::CENTER_CENTER;
                ui.painter()
                    .text(r.rect.center(), middle, g, font, theme::AMBER);
            }
            if r.clicked() {
                let name = match (tree, entry) {
                    (Some(t), _) => self.trees[t].title.clone(),
                    (_, Some(i)) => short_name(&list[i]),
                    _ => String::new(),
                };
                act = match (on, tree) {
                    (true, Some(t)) => {
                        let all: Vec<usize> = self.trees[t].all().filter(starred).collect();
                        self.star(&name, &all, false)
                    }
                    _ => self.star(&name, &of, !on),
                };
            }
        });
        act
    }

    /// How it starts, to choose from a list.
    fn draw_choice(&self, ui: &mut egui::Ui, row: Rect, x: Rangef, e: &Entry) -> Option<Act> {
        let now = Mode::now(e);
        let sign = egui::pos2(x.min + 13.0, row.center().y);
        let mut act = None;
        cell(ui, row, x, Align::Min, |ui| {
            if let Some(why) = e.fixed {
                now.paint(ui.painter(), sign);
                ui.add_space(23.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(small(now.name(), theme::TEXT_MUTED))
                    .on_hover_text(why);
                let lock = theme::icon_text(glyph::LOCK).size(11.0);
                ui.label(lock.color(theme::TEXT_MUTED)).on_hover_text(why);
                return;
            }
            ui.spacing_mut().interact_size.y = 22.0;
            ui.spacing_mut().button_padding = Vec2::new(8.0, 1.0);
            let normal = ui.visuals().clone();
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = now.color().gamma_multiply(0.16);
            widgets.hovered.weak_bg_fill = now.color().gamma_multiply(0.28);
            widgets.open.weak_bg_fill = now.color().gamma_multiply(0.28);
            // Room for the sign.
            let mut text = egui::text::LayoutJob::default();
            let font = egui::FontId::proportional(12.0);
            text.append(
                now.name(),
                15.0,
                egui::TextFormat::simple(font, now.color()),
            );
            let list = egui::ComboBox::from_id_salt("starts")
                .selected_text(text)
                .width(x.span())
                .height(300.0)
                .truncate()
                .icon(|ui, rect, visuals, _, _| {
                    // Always the same, wherever the list opens.
                    let font = egui::FontId::new(8.0, egui::FontFamily::Name("icons".into()));
                    let (middle, color) = (egui::Align2::CENTER_CENTER, visuals.fg_stroke.color);
                    ui.painter()
                        .text(rect.center(), middle, glyph::OPEN, font, color);
                });
            list.show_ui(ui, |ui| {
                *ui.visuals_mut() = normal;
                act = self.draw_modes(ui, e, now);
            });
            now.paint(ui.painter(), sign);
        });
        act
    }

    fn draw_modes(&self, ui: &mut egui::Ui, e: &Entry, now: Mode) -> Option<Act> {
        ui.set_min_width(300.0);
        ui.spacing_mut().button_padding = Vec2::new(8.0, 5.0);
        let service = matches!(e.now, Setting::Service { .. });
        let was = self.original(e).map(Mode::of);
        let mut act = None;
        if now == Mode::Off {
            muted(ui, "Now off. An update can turn it on again");
        }
        for mode in Mode::CHOICES {
            let mut text = egui::text::LayoutJob::default();
            let mut add = |t: &str, space: f32, size: f32, color: Color32| {
                let font = egui::FontId::proportional(size);
                text.append(t, space, egui::TextFormat::simple(font, color));
            };
            add(mode.name(), 20.0, 13.0, theme::TEXT_PRIMARY);
            add("\n", 0.0, 13.0, theme::TEXT_PRIMARY);
            let mut about = mode.about(service).to_owned();
            if was == Some(mode) {
                about += ". It was this before";
            }
            add(&about, 20.0, 11.0, theme::TEXT_MUTED);
            let r = ui.selectable_label(mode == now, text);
            mode.paint(ui.painter(), r.rect.left_top() + Vec2::new(15.0, 14.0));
            if r.clicked() && mode != now {
                let keep = match mode {
                    Mode::ForceOff => Some(true),
                    _ => e.kept.then_some(false),
                };
                act = Some(self.set(e, mode.set(&e.now), keep));
            }
        }
        act
    }
    // ---- favorites ----

    /// The apps with a favorite in them, in the order of their names.
    fn stars(&self) -> Vec<usize> {
        let list = &self.found.list;
        let any = |t: &usize| self.trees[*t].all().any(|i| list[i].star.is_some());
        (0..self.trees.len()).filter(any).collect()
    }

    fn load_icons(&mut self, ctx: &egui::Context, stars: &[usize]) {
        for t in stars {
            let t = &self.trees[*t];
            if self.icons.contains_key(&t.title) {
                continue;
            }
            let mut files = t.all().filter_map(|i| self.found.list[i].file());
            let icon = files.find_map(app_icon::load);
            let icon = icon.map(|i| ctx.load_texture(&t.title, i, Default::default()));
            self.icons.insert(t.title.clone(), icon);
        }
    }

    fn star_button(&self, ui: &mut egui::Ui, title: &str, running: bool) -> bool {
        let (rect, r) = ui.allocate_exact_size(Vec2::splat(ROW), Sense::click());
        let open = self.open_star.as_deref() == Some(title);
        if open || r.hovered() || r.has_focus() {
            let fill = if open {
                theme::ACCENT_SOFT
            } else {
                theme::CARD_HOVER
            };
            ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
        }
        let inside = Rect::from_center_size(rect.center(), Vec2::splat(20.0));
        match self.icons.get(title).and_then(|i| i.as_ref()) {
            Some(icon) => {
                egui::Image::new((icon.id(), inside.size())).paint_at(ui, inside);
            }
            None => {
                let fill = theme::BORDER_STRONG;
                ui.painter()
                    .rect_filled(inside, CornerRadius::same(5), fill);
                let letter = title
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string();
                let (at, font) = (
                    egui::Align2::CENTER_CENTER,
                    egui::FontId::proportional(12.0),
                );
                ui.painter()
                    .text(inside.center(), at, letter, font, theme::TEXT_PRIMARY);
            }
        }
        if running {
            let at = rect.right_bottom() - Vec2::splat(6.0);
            ui.painter().circle_filled(at, 3.0, theme::GREEN);
        }
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
        let tip = format!("{title}{}", if running { ", running" } else { "" });
        r.on_hover_text(tip).clicked()
    }

    fn star_buttons(&mut self, ui: &mut egui::Ui, stars: &[usize]) {
        let mut clicked = None;
        for t in stars {
            let running = self.totals.get(*t).is_some_and(|u| u.running);
            if self.star_button(ui, &self.trees[*t].title, running) {
                clicked = Some(self.trees[*t].title.clone());
            }
        }
        for k in &self.found.gone_stars {
            let name = gone_name(k);
            if self.star_button(ui, &name, false) {
                clicked = Some(name);
            }
        }
        if let Some(title) = clicked {
            self.open_star = (self.open_star.as_ref() != Some(&title)).then_some(title);
        }
    }

    fn draw_stars_beside(&mut self, ui: &mut egui::Ui, side: Rect, stars: &[usize]) -> Option<Act> {
        let mut act = None;
        let strip = Rect::from_min_max(egui::pos2(side.max.x - STRIP, side.min.y), side.max);
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("favorites")
                .max_rect(strip)
                .layout(Layout::top_down(Align::Center)),
        );
        let frame = egui::Frame::new()
            .fill(theme::CARD_BG)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(7, 6));
        frame.show(&mut inner, |ui| {
            let star = theme::icon_text(glyph::STARRED)
                .size(11.0)
                .color(theme::AMBER);
            ui.label(star)
                .on_hover_text("Favorites: what you want to keep on");
            egui::ScrollArea::vertical()
                .max_height(side.height() - 40.0)
                .show(ui, |ui| self.star_buttons(ui, stars));
        });
        if self.open_star.is_some() {
            let mut panel = side;
            panel.max.x = strip.min.x - 6.0;
            let place = egui::UiBuilder::new().id_salt("favorite").max_rect(panel);
            act = self.draw_open_star(&mut ui.new_child(place), stars);
        }
        act
    }

    fn draw_stars_above(&mut self, ui: &mut egui::Ui, stars: &[usize]) -> Option<Act> {
        ui.horizontal_wrapped(|ui| {
            let star = theme::icon_text(glyph::STARRED)
                .size(11.0)
                .color(theme::AMBER);
            ui.label(star)
                .on_hover_text("Favorites: what you want to keep on");
            self.star_buttons(ui, stars);
        });
        self.draw_open_star(ui, stars)
    }

    /// The favorite that was clicked, with its services.
    fn draw_open_star(&self, ui: &mut egui::Ui, stars: &[usize]) -> Option<Act> {
        let title = self.open_star.as_ref()?;
        let mut act = None;
        egui::Frame::new()
            .fill(theme::CARD_BG)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(theme::bold(title, 13.0)).truncate());
                });
                for k in &self.found.gone_stars {
                    if gone_name(k) == *title {
                        act = draw_gone(ui, k).or(act.take());
                    }
                }
                let of = stars.iter().find(|t| self.trees[**t].title == *title);
                for i in of.iter().flat_map(|t| self.trees[**t].all()) {
                    act = self.draw_star_line(ui, i).or(act.take());
                }
            });
        act
    }

    /// The same entry as in the list, with less next to it.
    fn draw_star_line(&self, ui: &mut egui::Ui, i: usize) -> Option<Act> {
        let e = &self.found.list[i];
        let mut act = None;
        ui.push_id(("favorite", i), |ui| {
            line(ui, STAR_ROW, 0.0, theme::INPUT_BG, |ui, row, _| {
                let right = row.right() - 10.0;
                let choice = Rangef::new(right - CHOICE, right);
                let name = Rangef::new(row.left() + 10.0, choice.min - 8.0);
                let half = |down: f32| {
                    row.with_max_y(row.top() + 24.0)
                        .translate(Vec2::new(0.0, down))
                };
                cell(ui, half(1.0), name, Align::Min, |ui| {
                    let text = match e.star.is_some() {
                        true => theme::bold(short_name(e), 13.0),
                        false => theme::bold(short_name(e), 13.0).color(theme::TEXT_SECONDARY),
                    };
                    ui.add(egui::Label::new(text).truncate())
                        .on_hover_text(&e.name);
                });
                cell(ui, half(17.0), name, Align::Min, |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    muted(ui, e.kind.label());
                    let (text, color) = match e.running {
                        true => ("Running now", theme::GREEN),
                        false => ("Not running", theme::TEXT_MUTED),
                    };
                    ui.add(egui::Label::new(small(text, color)).truncate());
                });
                act = self.draw_choice(ui, row, choice, e);
            });
        });
        act
    }
    fn draw_ask(&mut self, ctx: &egui::Context) -> Option<Act> {
        let ask = self.ask.as_ref()?;
        let (mut act, mut close) = (None, false);
        let frame = egui::Frame::window(&ctx.style());
        let answer = egui::Modal::new(egui::Id::new("startup question"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_max_width(400.0);
                ui.label(theme::bold(&ask.title, 15.0));
                ui.label(RichText::new(&ask.text).color(theme::TEXT_SECONDARY));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (n, (text, answer)) in ask.answers.iter().enumerate() {
                        let r = match n {
                            0 => theme::primary_button(ui, text),
                            _ => ui.button(*text),
                        };
                        if r.clicked() {
                            act = Some(answer.clone());
                        }
                    }
                    close = ui.button("Cancel").clicked();
                });
            });
        if act.is_some() || close || answer.should_close() {
            self.ask = None;
        }
        act
    }

    fn draw_details(&self, ui: &mut egui::Ui, e: &Entry, indent: f32) -> Option<Act> {
        let mut act = None;
        let margin = egui::Margin {
            left: (indent + 14.0) as i8,
            right: 10,
            top: 2,
            bottom: 8,
        };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            let facts = &e.facts;
            let fact = |ui: &mut egui::Ui, title: &str, text: &str| {
                if !text.is_empty() {
                    ui.spacing_mut().interact_size.y = 0.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(small(title, theme::TEXT_MUTED));
                        ui.label(small(text, theme::TEXT_SECONDARY));
                    });
                }
            };
            fact(ui, "What it does:", &facts.about);
            if facts.safety == Safety::Safe {
                fact(ui, "Safe to turn off if", &facts.safe_if);
                fact(ui, "What stops:", &facts.stops);
            } else {
                fact(ui, "Why it should stay on:", &facts.why);
            }
            fact(ui, "Name in Windows:", e.own_name());
            fact(ui, "Made by:", &e.maker.name);
            fact(ui, "Runs:", &e.command);
            fact(ui, "Can't be changed here:", e.fixed.unwrap_or(""));
            let star = e.star.as_ref().map(|s| match starts(s) {
                true => "Turned on again when you sign in, if something else turned it off",
                false => "You turned it off here, so it stays off",
            });
            fact(ui, "Favorite:", star.unwrap_or(""));
            if e.fixed.is_some() {
                return;
            }
            ui.horizontal(|ui| {
                if let Some(first) = self.original(e) {
                    if ui.button("Put back how it was").clicked() {
                        act = Some(self.set(e, first.clone(), e.kept.then_some(false)));
                    }
                }
            });
        });
        act
    }
}

/// The name of an entry on the page, as things are kept by it.
fn key(e: &Entry) -> String {
    format!("{} {}", e.now.key(), e.kind.label())
}

fn tree_key(list: &[Entry], t: &Tree) -> String {
    let first = t.all().next().map(|i| key(&list[i]));
    format!("tree {}", first.unwrap_or_default())
}

/// Whether it can start: by itself, or when another program wants it.
fn starts(s: &Setting) -> bool {
    s.is_on() || matches!(s, Setting::Service { start, .. } if *start == startup::MANUAL)
}

/// Like Task Manager, with a little less behind the point.
fn memory_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    match mb {
        m if m >= 1000.0 => format!("{:.1} GB", m / 1024.0),
        m if m >= 10.0 => format!("{m:.0} MB"),
        m => format!("{m:.1} MB"),
    }
}

/// The only entry of a product goes by the name that people know, not the one in the registry.
fn own_title(list: &[Entry], e: &Entry, part_of_app: bool) -> String {
    let product = &e.facts.product;
    let alone = || list.iter().filter(|o| o.facts.product == *product).count() == 1;
    match e.kind {
        Kind::App | Kind::StoreApp if !part_of_app && !product.is_empty() && alone() => {
            product.clone()
        }
        _ => short_name(e),
    }
}

fn flip(set: &mut HashSet<String>, key: String) {
    if !set.remove(&key) {
        set.insert(key);
    }
}

fn said(name: &str, to: &Setting, keep: Option<bool>) -> String {
    match (keep, Mode::of(to)) {
        (Some(true), _) => format!("{name} is forced off, also after updates"),
        (_, Mode::Automatic) => format!("{name} starts with Windows"),
        (_, Mode::Off) => format!("{name} is off from the next start on"),
        _ => format!("{name} only starts when it's needed"),
    }
}
fn is_suggested(e: &Entry) -> bool {
    let known = e.facts.safety == Safety::Safe && !e.facts.safe_if.is_empty();
    known && e.now.is_on() && e.fixed.is_none() && e.star.is_none()
}

fn describe(e: &Entry, hint_only: bool) -> String {
    let facts = &e.facts;
    let hint = format!("Safe to turn off if {}", facts.safe_if);
    match facts.safety {
        Safety::Safe if hint_only => hint,
        Safety::Safe if is_suggested(e) => format!("{}. {hint}", facts.about),
        Safety::Unsure if e.fixed.is_none() => {
            let about = facts.about.trim_end_matches('.');
            let parts = [about, e.maker.name.as_str(), e.command.as_str()];
            let parts: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            parts.join(" \u{B7} ")
        }
        _ => facts.about.clone(),
    }
}

/// Like "1 of 2 services automatic".
fn summary(list: &[Entry], t: &Tree) -> String {
    let on = t.parts.iter().filter(|i| list[**i].now.is_on()).count();
    let all_services = t.parts.iter().all(|i| list[*i].kind == Kind::Service);
    let what = match (all_services, t.parts.len()) {
        (true, 1) => "service",
        (true, _) => "services",
        (_, 1) => "other entry",
        _ => "entries",
    };
    format!("{on} of {} {what} automatic", t.parts.len())
}
fn small(text: &str, color: Color32) -> RichText {
    RichText::new(text).size(12.0).color(color)
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(small(text, theme::TEXT_MUTED));
}

fn chevron(ui: &mut egui::Ui, open: bool) -> egui::Response {
    let (g, tip) = match open {
        true => (glyph::OPEN, "Hide its services"),
        false => (glyph::NEXT, "Show its services"),
    };
    theme::sized_icon_button(ui, g, tip, 20.0)
}

/// A part of a line, between `x`. `add` fills it from the side of `align`.
fn cell(ui: &mut egui::Ui, row: Rect, x: Rangef, align: Align, add: impl FnOnce(&mut egui::Ui)) {
    let layout = match align {
        Align::Max => Layout::right_to_left(Align::Center),
        _ => Layout::left_to_right(Align::Center),
    };
    let rect = Rect::from_x_y_ranges(x, row.y_range());
    add(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout)));
}

/// All tags have the same size.
fn tag(ui: &mut egui::Ui, row: Rect, x: Rangef, text: &str, color: Color32, tip: &str) {
    let rect = Rect::from_center_size(egui::pos2(x.center(), row.center().y), TAG);
    let round = CornerRadius::same(5);
    ui.painter()
        .rect_filled(rect, round, color.gamma_multiply(0.14));
    let middle = egui::Align2::CENTER_CENTER;
    let font = egui::FontId::proportional(11.0);
    ui.painter().text(rect.center(), middle, text, font, color);
    if !tip.is_empty() {
        let id = ui.id().with("tag");
        ui.interact(rect, id, Sense::hover()).on_hover_text(tip);
    }
}

/// The one thing that matters most about an entry.
fn badge(e: &Entry, in_tree: bool) -> Option<(&str, Color32, &str)> {
    Some(match e.facts.safety {
        _ if e.kept && e.now.is_on() => (
            "On for now",
            theme::AMBER,
            "Something turned it on again. Keystone turns it off when you sign in",
        ),
        _ if e.new => ("New", theme::GREEN, "It came in the last two weeks"),
        _ if e.fixed.is_some() || e.kept => return None,
        Safety::Careful if in_tree => ("Needed", theme::AMBER, e.facts.why.as_str()),
        Safety::Unsure if in_tree => (
            "Not sure",
            theme::TEXT_SECONDARY,
            "Keystone doesn't know what happens without it",
        ),
        _ => return None,
    })
}

fn gone_name(k: &Kept) -> String {
    let key = k.to.key();
    key.rsplit(['|', '\\']).next().unwrap_or(&key).to_owned()
}

/// Something that was chosen and isn't there any more.
fn draw_gone(ui: &mut egui::Ui, k: &Kept) -> Option<Act> {
    let mut act = None;
    line(ui, ROW, 0.0, theme::INPUT_BG, |ui, row, _| {
        let x = Rangef::new(row.left() + 10.0, row.right() - 10.0);
        cell(ui, row, x, Align::Max, |ui| {
            if ui.button("Remove").clicked() {
                act = Some(Act::Forget(k.clone()));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.label(theme::bold(gone_name(k), 13.0));
                let text = small("Not on this PC any more", theme::TEXT_MUTED);
                ui.add(egui::Label::new(text).truncate());
            });
        });
    });
    act
}

/// A line to click on. `add` fills it, and is told where it would be without its indent and
/// whether the mouse is on it. Returns where it is and whether it was clicked.
fn line(
    ui: &mut egui::Ui,
    height: f32,
    indent: f32,
    fill: Color32,
    add: impl FnOnce(&mut egui::Ui, Rect, bool),
) -> (Rect, bool) {
    let size = Vec2::new(ui.available_width(), height);
    let (row, resp) = ui.allocate_exact_size(size, Sense::click());
    let mut rect = row;
    rect.min.x += indent;
    if ui.is_rect_visible(rect) {
        let hovered = ui.is_enabled() && ui.rect_contains_pointer(rect);
        let corner = CornerRadius::same(7);
        ui.painter().rect_filled(rect, corner, fill);
        if hovered {
            ui.painter().rect_filled(rect, corner, theme::CARD_BG);
        }
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(row));
        inner.style_mut().interaction.selectable_labels = false;
        add(&mut inner, row, hovered);
    }
    (rect, resp.clicked())
}

/// Returns whether it was clicked.
fn group_header(
    ui: &mut egui::Ui,
    title: &str,
    detail: &str,
    count: &str,
    open: bool,
    locked: bool,
) -> bool {
    let (_, clicked) = line(ui, ROW, 0.0, theme::CARD_BG, |ui, row, _| {
        let x = Rangef::new(row.left() + 10.0, row.right() - 10.0);
        cell(ui, row, x, Align::Max, |ui| {
            ui.label(small(count, theme::TEXT_SECONDARY));
            if locked {
                let lock = theme::icon_text(glyph::LOCK).size(12.0);
                ui.label(lock.color(theme::TEXT_MUTED));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let g = if open { glyph::OPEN } else { glyph::NEXT };
                ui.label(theme::icon_text(g).size(10.0).color(theme::TEXT_SECONDARY));
                theme::section(ui, title);
                ui.add(egui::Label::new(small(detail, theme::TEXT_MUTED)).truncate());
            });
        });
    });
    clicked
}
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `2026-12-30` as `Dec 30, 2026`.
fn nice_date(date: &str) -> String {
    let mut parts = date.split('-').filter_map(|p| p.parse::<usize>().ok());
    let (y, m, d) = (parts.next(), parts.next(), parts.next());
    match (y, m.and_then(|m| MONTHS.get(m.wrapping_sub(1))), d) {
        (Some(y), Some(m), Some(d)) => format!("{m} {d}, {y}"),
        _ => date.to_owned(),
    }
}

/// The day of a time in seconds since 1970, where the user is.
fn day(at: u64) -> String {
    let ticks = (at + 11_644_473_600) * 10_000_000;
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = utc;
    unsafe { FileTimeToLocalFileTime(&utc, &mut local) };
    let ticks = (local.dwHighDateTime as u64) << 32 | local.dwLowDateTime as u64;
    let days = (ticks / 10_000_000 / 86400) as i64 - 134_774; // Since 1970.
                                                              // Years that begin in March, so that a leap day is the last one.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let d = of_year - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    let y = year + era * 400 + i64::from(m <= 2);
    nice_date(&format!("{y}-{m}-{d}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_right() {
        assert_eq!(nice_date("2026-12-30"), "Dec 30, 2026");
        assert_eq!(nice_date("2026-13-30"), "2026-13-30");
        // Noon, so that most time zones agree.
        assert_eq!(day(1_709_208_000), "Feb 29, 2024");
        assert_eq!(day(1_798_632_000), "Dec 30, 2026");
    }

    #[test]
    fn only_what_is_known_to_be_safe_is_suggested() {
        use crate::core::startup::tests::entry;
        let mut e = entry(Kind::App, "x", "C:\\x.exe");
        assert!(!is_suggested(&e));
        (e.facts.safety, e.facts.safe_if) = (Safety::Safe, "you never print".into());
        assert!(is_suggested(&e) && describe(&e, true).ends_with("if you never print"));
        e.now = e.now.turned(false);
        assert!(!is_suggested(&e));
    }

    fn page(entries: Vec<Entry>) -> StartupPage {
        let mut page = StartupPage {
            trees: trees(&entries),
            ..Default::default()
        };
        page.found.list = entries;
        page.uses = vec![Use::default(); page.found.list.len()];
        page.totals = vec![Use::default(); page.trees.len()];
        page
    }

    fn app(name: &str, on: bool) -> Entry {
        use crate::core::startup::{tests::entry, Place};
        let mut e = entry(
            Kind::App,
            name,
            &format!("C:\\Program Files\\{name}\\a.exe"),
        );
        e.now = Setting::Switch {
            place: Place::MyRun,
            name: name.into(),
            data: (!on).then(|| vec![3]),
        };
        e
    }

    #[test]
    fn what_is_on_comes_first_and_every_order_turns_around() {
        let mut p = page(vec![app("A", false), app("B", true), app("C", true)]);
        for (i, mb) in [(0, 5), (1, 1), (2, 3)] {
            p.totals[i].memory = Some(mb);
        }
        let order = |p: &StartupPage| -> String {
            let mut all: Vec<&Tree> = p.trees.iter().collect();
            all.sort_by_key(|t| p.place(&tree_key(&p.found.list, t)));
            all.iter().map(|t| t.title.as_str()).collect()
        };
        p.put_in_order();
        assert_eq!(order(&p), "BCA");
        p.sort_by(Sort::On);
        assert_eq!(order(&p), "ABC");
        p.sort_by(Sort::Memory);
        assert_eq!(order(&p), "ACB");
        p.sort_by(Sort::Memory);
        assert_eq!(order(&p), "BCA");
        p.sort_by(Sort::Name);
        assert_eq!(order(&p), "ABC");
        // New numbers alone move nothing.
        p.totals[0].memory = Some(0);
        assert_eq!(order(&p), "ABC");
    }

    #[test]
    fn a_favorite_asks_before_it_goes_off() {
        let mut e = app("A", true);
        let p = page(vec![]);
        let off = e.now.turned(false);
        assert!(matches!(p.set(&e, off.clone(), None), Act::Set { .. }));
        e.star = Some(e.now.clone());
        let Act::Ask(ask) = p.set(&e, off.clone(), None) else {
            panic!("it doesn't ask");
        };
        assert_eq!(ask.answers.len(), 2);
        assert!(matches!(p.set(&e, off, Some(true)), Act::Ask(_)));
        assert!(!is_suggested(&e));
        // Turning it on needs no question.
        e.now = e.now.turned(false);
        let on = e.now.turned(true);
        assert!(matches!(p.set(&e, on, None), Act::Set { .. }));
    }

    #[test]
    fn the_star_of_an_app_leaves_out_what_is_off() {
        use crate::core::startup::tests::entry;
        let service = |name: &str, start: u32| {
            let mut e = entry(Kind::Service, name, "C:\\Program Files\\A\\s.exe");
            e.now = Setting::Service {
                name: name.into(),
                start,
                delayed: false,
            };
            e
        };
        let mut list = vec![app("A", true), service("S1", 2), service("S2", 4)];
        list.push(service("S3", 3));
        let p = page(list);
        assert_eq!(p.trees.len(), 1);
        let of = p.starrable(Some(0), Some(0));
        assert_eq!(of, [0, 1, 3]);
        let Some(Act::Set { stars, .. }) = p.star("A", &of, true) else {
            panic!("nothing to ask when it is on");
        };
        assert_eq!(stars.len(), 3);
        // An app that is off could be turned on along with it.
        let p = page(vec![app("A", false)]);
        assert!(matches!(p.star("A", &[0], true), Some(Act::Ask(_))));
    }

    #[test]
    fn everything_has_the_same_modes() {
        use crate::core::startup::tests::entry;
        let mut s = entry(Kind::Service, "S", "C:\\s.exe");
        s.now = Setting::Service {
            name: "S".into(),
            start: 2,
            delayed: false,
        };
        for mut e in [app("A", true), s.clone()] {
            for mode in Mode::CHOICES {
                e.now = mode.set(&e.now);
                e.kept = mode == Mode::ForceOff;
                assert_eq!(Mode::now(&e), mode);
                assert_eq!(e.now.is_on(), mode == Mode::Automatic);
            }
        }
        // One that waits can still start, and one that is forced off can't.
        assert!(starts(&Mode::WhenNeeded.set(&s.now)));
        assert!(!starts(&Mode::ForceOff.set(&s.now)));
        // Disabled by something else.
        assert_eq!(Mode::of(&s.now.turned(false)), Mode::Off);
    }

    #[test]
    fn what_was_changed_is_edited() {
        let mut e = app("A", true);
        let mut p = page(vec![]);
        assert!(!p.is_edited(&e));
        e.kept = true;
        assert!(p.is_edited(&e));
        e.kept = false;
        let before = serde_json::json!({ e.now.key(): e.now });
        p.found.before = serde_json::from_value(before).unwrap();
        assert!(!p.is_edited(&e));
        let first = e.now.clone();
        e.now = e.now.turned(false);
        assert!(p.is_edited(&e) && p.original(&e) == Some(&first));
    }
    #[test]
    fn columns_never_overlap() {
        let all = |v: f32| Widths {
            name: Some(v),
            kind: Some(v),
            memory: Some(v),
            cpu: Some(v),
            choice: Some(v),
        };
        let widths = [
            Widths::default(),
            all(1.0),
            all(100.0),
            all(9999.0),
            all(f32::NAN),
        ];
        for (n, w) in widths.iter().enumerate() {
            for width in [520.0, 560.0, 700.0, 1020.0, 1300.0] {
                let row = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, ROW));
                let c = Columns::of(row, w);
                let mut x = 0.0;
                let tag = (c.tag.span() > 0.0).then_some(c.tag);
                let text = (c.text.span() > 0.0).then_some(c.text);
                let parts = [Some(c.name), Some(c.kind), text, tag, Some(c.memory)];
                let parts = parts.into_iter().flatten();
                for part in parts.chain([c.cpu, c.star, c.choice]) {
                    assert!(
                        part.min >= x && part.span() > 0.0,
                        "{n} at {width}: {part:?}"
                    );
                    x = part.max;
                }
                assert!(x <= width);
            }
        }
    }

    #[test]
    fn a_border_follows_the_mouse() {
        let mut p = page(vec![app("A", true)]);
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let row = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 22.0));
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(row.min, Vec2::new(1000.0, 400.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::Area::new("head".into())
                    .fixed_pos(row.min)
                    .show(ctx, |ui| {
                        ui.set_width(1000.0);
                        p.draw_columns(ui);
                    });
            });
            Columns::of(row, p.widths.as_ref().unwrap())
                .borders()
                .map(|b| b.0)
        };
        frame(vec![]);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        // The name and the memory, one on each side.
        for (n, by) in [(0, 60.0), (2, -30.0)] {
            let before = frame(vec![]);
            let from = egui::pos2(before[n], 11.0);
            let to = from + Vec2::new(by, 0.0);
            frame(vec![egui::Event::PointerMoved(from)]);
            frame(vec![button(from, true)]);
            frame(vec![egui::Event::PointerMoved(
                from + Vec2::new(by / 2.0, 0.0),
            )]);
            frame(vec![egui::Event::PointerMoved(to)]);
            let after = frame(vec![button(to, false)]);
            assert!((after[n] - to.x).abs() < 1.5, "{n}: {before:?} {after:?}");
        }
    }
    /// Opens the list with a click and takes one with another, without a window.
    #[test]
    fn a_click_takes_a_choice() {
        let p = page(vec![app("A", true)]);
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let frame = |events: Vec<egui::Event>| {
            let row = Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(200.0, ROW));
            let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 500.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut act = None;
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let x = Rangef::new(20.0, 20.0 + CHOICE);
                    act = p.draw_choice(ui, row, x, &p.found.list[0]).or(act.take());
                });
            });
            (act, out.shapes)
        };
        let click = |pos: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![egui::Event::PointerMoved(pos)]);
            frame(vec![button(true)]);
            let act = frame(vec![button(false)]).0;
            frame(vec![]);
            act
        };
        frame(vec![]);
        assert!(click(egui::pos2(50.0, 35.0)).is_none());
        let shapes = frame(vec![]).1;
        let at = shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().starts_with("Force off") => Some(t.pos),
            _ => None,
        });
        let act = click(at.expect("the list is open") + Vec2::new(10.0, 8.0));
        let Some(Act::Set { to, keep, .. }) = act else {
            panic!("nothing was chosen");
        };
        assert!(!to.is_on() && keep == Some(true));
    }

    #[test]
    fn memory_is_short() {
        assert_eq!(memory_text(1_500_000), "1.4 MB");
        assert_eq!(memory_text(150 << 20), "150 MB");
        assert_eq!(memory_text(1536 << 20), "1.5 GB");
    }

    /// Clicks through the page like a user, without a window.
    struct Hand {
        page: StartupPage,
        ctx: egui::Context,
    }

    impl Hand {
        fn new(search: &str) -> Self {
            let ctx = egui::Context::default();
            theme::apply_theme(&ctx);
            let mut page = StartupPage {
                search: search.into(),
                ..Default::default()
            };
            page.refresh();
            let mut hand = Self { page, ctx };
            hand.wait();
            hand
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<egui::Shape> {
            let size = egui::pos2(900.0, 700.0);
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let page = &mut self.page;
            let out = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    page.draw(ui, "");
                });
            });
            out.shapes.into_iter().map(|s| s.shape).collect()
        }

        fn wait(&mut self) {
            for _ in 0..500 {
                self.frame(vec![]);
                if self.page.work.is_none() {
                    self.frame(vec![]);
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("it takes too long");
        }

        /// Chooses from the list of the only entry.
        fn choose(&mut self, now: &str, name: &str) {
            self.click(|t| t.trim() == now);
            self.click(|t| t.starts_with(&format!("{name}\n")));
            self.wait();
        }

        /// Clicks on the only text like this.
        fn click(&mut self, like: impl Fn(&str) -> bool) {
            let shapes = self.frame(vec![]);
            let at: Vec<egui::Pos2> = shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Text(t) if like(t.galley.text()) => Some(t.pos),
                    _ => None,
                })
                .collect();
            assert_eq!(at.len(), 1, "not the only one");
            let pos = at[0] + Vec2::new(18.0, 6.0);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![]);
        }
        fn text(&mut self) -> String {
            let texts = self.frame(vec![]).into_iter().filter_map(|s| match s {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            });
            texts.collect::<Vec<_>>().join("\n")
        }
    }

    /// Point APPDATA somewhere else first.
    #[test]
    #[ignore = "adds a startup entry for a moment"]
    fn a_click_on_the_page_switches_a_real_entry() {
        const NAME: &str = "Keystone page test";
        let dummy = startup::tests::Dummy::new(NAME);
        let mut hand = Hand::new(NAME);
        let first = dummy.now();
        assert!(first.is_on());
        assert!(hand.text().contains("Not sure"), "{}", hand.text());
        hand.choose("Automatic", "When needed");
        assert!(!dummy.now().is_on());
        hand.choose("When needed", "Automatic");
        assert_eq!(dummy.now(), first, "not exactly as before");
    }

    #[test]
    #[ignore = "reads this computer"]
    fn important_services_have_no_choice() {
        let mut hand = Hand::new("rpcss");
        let text = hand.text();
        assert!(text.contains("Important for Windows"), "{text}");
        // The arrow of a list is smaller than the ones that open a group.
        let is_list = |s: &egui::Shape| {
            matches!(s, egui::Shape::Text(t) if t.galley.text() == glyph::OPEN
                && t.galley.job.sections[0].format.font_id.size == 8.0)
        };
        assert!(!hand.frame(vec![]).iter().any(is_list));
    }
}
