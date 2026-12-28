//! The Color page: sliders for each monitor, test screens and saved profiles.

use super::slider::{self, Slider};
use super::theme::{self, glyph};
use crate::color::engine::{self, Settings, BAND, BANDS, BAND_HUES, V3};
use crate::color::guide::{Guide, Knob, PURE_STEPS, STEPS};
use crate::color::monitors::{self, Control, Monitor};
use crate::color::patch::{self, Patches};
use crate::color::screens::{self, Screen};
use crate::color::store::{self, Part, Profile, Store};
use crate::color::worker::{self, Look, Wish, Worker};
use crate::config::{unix_now, AppConfig};
use crate::ipc;
use eframe::egui::{self, Color32, Margin, RichText, Vec2};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetCursorPos, SetForegroundWindow, ShowWindow, SW_HIDE, SW_SHOW,
};

type Values = BTreeMap<String, Settings>;

/// The parts that reach outside the window. Left out in tests.
struct Outputs {
    worker: Worker,
    patches: Patches,
    looks: Vec<(String, Look, BTreeMap<u8, u32>)>,
    shown: Option<(String, Vec<(String, engine::M3)>, Option<&'static str>)>,
}

enum Dialog {
    /// The name being typed, and whether Keystone closes after saving.
    SaveAs {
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
    Setup {
        reference: Option<String>,
    },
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
    strength: BTreeMap<String, f64>,
    /// Chosen color of the single-color sliders.
    band: usize,
    compare: bool,
    screens: Vec<Screen>,
    screen: Option<usize>,
    outputs: Option<Outputs>,

    undo: Vec<Values>,
    redo: Vec<Values>,
    last: Values,
    changing: Option<(Values, Instant)>,

    dialog: Option<Dialog>,
    guided: Option<Guided>,
    /// The monitor's own controls when the guide began.
    guide_controls: BTreeMap<u8, u32>,
    ask: Option<Ask>,
    /// The profile that was just deleted, where it was, and on which monitors.
    deleted: Option<(Profile, usize, Vec<String>)>,
    /// Profile files that Windows may still be using.
    trash: Vec<Part>,
    message: Option<String>,
    away: Arc<AtomicBool>,
    on_top: bool,
    /// The size to go back to after the guide, and whether that was maximized.
    small: Option<(Vec2, bool)>,
    close_now: bool,
}

const GUIDE_SIZE: Vec2 = Vec2::new(560.0, 500.0);

impl ColorPage {
    pub fn new(ctx: &egui::Context, cfg: &AppConfig) -> Self {
        let monitors = monitors::connected(|id, own| cfg.get_display_label(id, own));
        let mut page = Self::with(Store::load(), monitors);
        let wake = |ctx: &egui::Context| {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        page.outputs = Some(Outputs {
            worker: Worker::start(wake(ctx)),
            patches: Patches::start(wake(ctx)),
            looks: Vec::new(),
            shown: None,
        });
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
            strength: BTreeMap::new(),
            band: 0,
            compare: false,
            screens: screens::all(),
            screen: None,
            outputs: None,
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
            away: Arc::default(),
            on_top: false,
            small: None,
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

    fn chosen(&self) -> Vec<Monitor> {
        let shown = |m: &&Monitor| !self.store.hidden.contains(&m.id);
        let list: Vec<_> = self.monitors.iter().filter(shown).cloned().collect();
        match list.is_empty() {
            true => self.monitors.clone(),
            false => list,
        }
    }

    pub fn is_dirty(&self) -> bool {
        let saved = self.store.profile(&self.store.editing);
        self.chosen().iter().any(|m| {
            let part = saved.and_then(|p| p.part(&m.id));
            !self
                .value(&m.id)
                .same(&part.map(|p| p.sliders).unwrap_or_default())
        })
    }

    pub fn take_message(&mut self) -> Option<String> {
        self.message.take()
    }

    pub fn close_now(&self) -> bool {
        self.close_now
    }

    pub fn ask_before_closing(&mut self) {
        self.guided = None;
        self.dialog = Some(Dialog::Closing);
    }

    /// Whether the guide has the whole window to itself.
    pub fn is_guiding(&self) -> bool {
        self.guided.is_some()
    }

    /// Whether the window has the guide's size, not one the user picked.
    pub fn is_small(&self) -> bool {
        self.small.is_some()
    }

    // ---- what the screens should show ----

    fn look(&self, m: &Monitor) -> Look {
        let v = self.value(&m.id);
        let saved = self.store.in_use(&m.id);
        if self.compare {
            return Look::Plain;
        }
        match saved {
            Some(p) if !p.file.is_empty() && v.same(&p.sliders) => Look::Profile(p.file.clone()),
            None if v.is_neutral() => Look::Previous(self.store.previous.get(&m.id).cloned()),
            _ if v.is_neutral() => Look::Plain,
            _ => Look::Live(v),
        }
    }

    /// Without what isn't saved, for when Keystone closes.
    fn saved_look(&self, m: &Monitor) -> Look {
        match self.store.in_use(&m.id) {
            Some(p) if !p.file.is_empty() => Look::Profile(p.file.clone()),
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

    fn push_outputs(&mut self) {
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
        let shown = (name, mixes, caption);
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
            let targets = on
                .iter()
                .zip(&shown.1)
                .filter_map(|(m, (_, mix))| {
                    Some(patch::Target {
                        id: m.id.clone(),
                        name: m.name.clone(),
                        area: m.work_area()?,
                        mix: *mix,
                    })
                })
                .collect();
            out.patches.show(patch::Show {
                screen,
                targets,
                caption,
            });
            out.shown = Some(shown);
        }
    }

    // ---- every frame, whichever page is open ----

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
        self.push_outputs();
    }

    fn on_worker(&mut self, e: worker::Event, cfg: &AppConfig) {
        match e {
            worker::Event::Controls(id, list) => {
                let first = !self.store.originals.contains_key(&id);
                if first && !list.is_empty() {
                    let now = list.iter().map(|(c, v)| (*c, v.now)).collect();
                    self.store.originals.insert(id.clone(), now);
                    self.save_store();
                }
                let usable = list
                    .into_iter()
                    .filter(|(c, _)| monitors::CONTROLS.contains(c));
                self.controls.insert(id, usable.collect());
            }
            worker::Event::Set(id, code, asked, now) => {
                let slot = self.controls.get_mut(&id).and_then(|c| c.get_mut(&code));
                // Unless the slider has moved on since.
                if let Some(slot) = slot.filter(|s| s.now == asked) {
                    if let Some(n) = now.filter(|n| n.now != asked) {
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
                self.controls.clear();
                self.locked.clear();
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
    }

    /// The test screens stay under this window, and the guide gets a small one that
    /// leaves the colors in view.
    fn fit_window(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            self.screen = None; // Nothing would be left to close them with.
        }
        let on_top = self.screen.is_some();
        if on_top != self.on_top {
            self.on_top = on_top;
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(match on_top {
                true => egui::WindowLevel::AlwaysOnTop,
                false => egui::WindowLevel::Normal,
            }));
        }
        let small = matches!(self.guided, Some(Guided::Running(_)));
        if small != self.small.is_some() {
            use egui::ViewportCommand::{InnerSize, Maximized, MinInnerSize};
            if small {
                self.small = Some(ctx.input(|i| {
                    let big = i.viewport().maximized == Some(true);
                    (i.screen_rect().size(), big)
                }));
                ctx.send_viewport_cmd(Maximized(false));
                ctx.send_viewport_cmd(MinInnerSize(Vec2::new(420.0, 360.0)));
                ctx.send_viewport_cmd(InnerSize(GUIDE_SIZE));
            } else if let Some((size, maximized)) = self.small.take() {
                ctx.send_viewport_cmd(MinInnerSize(super::MIN_SIZE.into()));
                match maximized {
                    true => ctx.send_viewport_cmd(Maximized(true)),
                    false => ctx.send_viewport_cmd(InnerSize(size)),
                }
            }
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
        if self.outputs.is_some() {
            if let Err(e) = self.store.save() {
                self.message = Some(e);
            }
        }
    }

    /// Writes a part's file and hands it to Windows.
    fn make_file(&self, profile: &str, part: &mut Part) -> Result<(), String> {
        let (Some(m), true) = (self.monitor(&part.monitor_id), self.outputs.is_some()) else {
            return Ok(());
        };
        let path = store::write_file(profile, part, m)?;
        monitors::install_profile(&path)
    }

    /// Saves the sliders under a name and puts them to use. `id` is the profile to
    /// replace, if any.
    fn save_profile(&mut self, id: Option<String>, name: &str) -> Result<(), String> {
        self.commit();
        let mut parts = Vec::new();
        for m in self.chosen() {
            let mut part = Part {
                sliders: self.value(&m.id),
                controls: self.control_values(&m.id),
                monitor_id: m.id.clone(),
                monitor: m.name,
                model: m.model,
                file: String::new(),
            };
            self.make_file(name, &mut part)?;
            parts.push(part);
        }
        if let Some(old) = id.as_deref().and_then(|id| self.store.profile(id)) {
            let replaced = |p: &&Part| parts.iter().any(|n| n.monitor_id == p.monitor_id);
            self.trash
                .extend(old.parts.iter().filter(replaced).cloned());
        }
        let on: Vec<_> = parts.iter().map(|p| p.monitor_id.clone()).collect();
        let id = self.store.put(Profile {
            id: id.unwrap_or_default(),
            name: name.to_owned(),
            parts,
            ..Default::default()
        });
        for m in on {
            self.store.active.insert(m, id.clone());
        }
        self.store.editing = id;
        self.compare = false;
        self.save_store();
        self.message = Some(format!("Saved {name}. It is in use everywhere now."));
        Ok(())
    }

    fn use_profile(&mut self, id: &str) {
        self.commit();
        let Some(mut profile) = self.store.profile(id).cloned() else {
            return;
        };
        let mut used = 0;
        let name = profile.name.clone();
        for part in &mut profile.parts {
            let Some(m) = self.monitor(&part.monitor_id).cloned() else {
                continue;
            };
            let missing = !Store::folder().join(&part.file).is_file();
            if part.file.is_empty() || (missing && self.outputs.is_some()) {
                if let Err(e) = self.make_file(&name, part) {
                    self.message = Some(e);
                    return;
                }
            }
            used += 1;
            self.values.insert(m.id.clone(), part.sliders);
            self.store.active.insert(m.id.clone(), id.to_owned());
            if let Some(controls) = self.controls.get_mut(&m.id) {
                for (code, v) in &part.controls {
                    let locked = self.locked.contains(&(m.id.clone(), *code));
                    if let Some(c) = controls.get_mut(code).filter(|_| !locked) {
                        c.now = (*v).min(c.max);
                    }
                }
            }
        }
        if used == 0 {
            self.message = Some(format!("The monitors of {name} aren't connected"));
            return;
        }
        let saved = profile.saved;
        self.store.put(profile);
        if let Some(p) = self.store.profiles.iter_mut().find(|p| p.id == id) {
            p.saved = saved; // Using it isn't saving it.
        }
        self.store.editing = id.to_owned();
        self.compare = false;
        self.commit();
        self.save_store();
        self.message = Some(format!("Using {name}"));
    }

    fn turn_off(&mut self) {
        self.commit();
        self.store.active.clear();
        self.store.editing.clear();
        for v in self.values.values_mut() {
            *v = Settings::default();
        }
        self.commit();
        self.save_store();
        self.message = Some("Your monitors are back to how they were before Keystone".into());
    }

    fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let Some(mut p) = self.store.profile(id).cloned() else {
            return Ok(());
        };
        let saved = p.saved;
        p.name = name.to_owned();
        for part in &mut p.parts {
            // The name is in the file too, for Windows' own color settings.
            if self.monitor(&part.monitor_id).is_some() {
                let old = part.clone();
                self.make_file(name, part)?;
                self.trash.push(old);
            }
        }
        self.store.put(p);
        if let Some(p) = self.store.profiles.iter_mut().find(|p| p.id == id) {
            p.saved = saved;
        }
        self.save_store();
        self.message = Some(format!("Renamed to {name}"));
        Ok(())
    }

    fn delete(&mut self, id: &str) {
        self.commit();
        self.forget_deleted();
        let on: Vec<String> = self
            .store
            .active
            .iter()
            .filter(|(_, a)| *a == id)
            .map(|(m, _)| m.clone())
            .collect();
        let Some(i) = self.store.profiles.iter().position(|p| p.id == id) else {
            return;
        };
        if let Some(p) = self.store.remove(id) {
            for m in &on {
                self.values.insert(m.clone(), Settings::default());
            }
            self.commit();
            self.deleted = Some((p, i, on));
        }
        self.save_store();
    }

    fn undelete(&mut self) {
        if let Some((p, i, on)) = self.deleted.take() {
            let id = p.id.clone();
            for part in p.parts.iter().filter(|p| on.contains(&p.monitor_id)) {
                self.values.insert(part.monitor_id.clone(), part.sliders);
                self.store
                    .active
                    .insert(part.monitor_id.clone(), id.clone());
            }
            let at = i.min(self.store.profiles.len());
            self.store.profiles.insert(at, p);
            if !on.is_empty() {
                self.store.editing = id;
            }
            self.commit();
            self.save_store();
        }
    }

    fn forget_deleted(&mut self) {
        if let Some((p, ..)) = self.deleted.take() {
            self.trash.extend(p.parts);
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
            self.trash.iter().for_each(store::delete_file);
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
        let (name, parts) = store::import(files, &self.monitors)?;
        let name = self.store.free_name(&name);
        let id = self.store.put(Profile {
            name: name.clone(),
            parts,
            ..Default::default()
        });
        self.save_store();
        self.use_profile(&id);
        self.message = Some(format!("Imported {name}"));
        Ok(())
    }

    fn export(&mut self, id: &str, dir: &std::path::Path) -> Result<(), String> {
        let Some(p) = self.store.profile(id) else {
            return Ok(());
        };
        for part in &p.parts {
            let reported = monitors::reported_primaries(&part.model);
            let data = store::profile_bytes(&p.name, part, reported.as_ref());
            std::fs::write(dir.join(store::export_name(&p.name, &part.monitor)), data)
                .map_err(|e| format!("Couldn't export: {e}"))?;
        }
        self.message = Some(format!("Exported {} to {}", p.name, dir.display()));
        Ok(())
    }

    // ---- an undisturbed look ----

    /// Hides this window for a while. Escape brings it back early.
    fn look_away(&self, ctx: &egui::Context, how: Away) {
        let hwnd = super::find_own_window(super::UI_TITLE) as isize;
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

    fn away_buttons(&mut self, ui: &mut egui::Ui) {
        let tip = "Hides this window so you can see the whole picture. Esc brings it back.";
        if ui.button("Hide for 5 s").on_hover_text(tip).clicked() {
            self.look_away(ui.ctx(), Away::Seconds(5));
        }
        if ui
            .button("Hide until I move the mouse")
            .on_hover_text(tip)
            .clicked()
        {
            self.look_away(ui.ctx(), Away::UntilMouseMoves);
        }
    }

    // ---- the page ----

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        if self.dialog.is_some() {
            ui.disable();
        }
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_max_width((ui.available_width() - 150.0).max(120.0));
                theme::page_title(ui, "Color", "Make your monitors match.");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let two = self.monitors.len() > 1;
                ui.add_enabled_ui(two, |ui| {
                    let b = theme::primary_button(ui, "Guided match");
                    if b.on_disabled_hover_text("Needs two monitors").clicked() {
                        self.commit();
                        self.compare = false;
                        self.guided = Some(Guided::Setup { reference: None });
                    }
                });
            });
        });
        ui.add_space(12.0);
        if self.monitors.is_empty() {
            muted(ui, "No monitor found.");
            return;
        }
        self.draw_profiles(ui);
        ui.add_space(12.0);
        self.draw_look(ui);
        ui.add_space(12.0);
        self.draw_monitors(ui);
    }

    fn draw_profiles(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let dirty = self.is_dirty();
            let editing = self.store.profile(&self.store.editing).cloned();
            ui.horizontal_wrapped(|ui| {
                theme::section(ui, "Profiles");
                match (&editing, dirty) {
                    (Some(p), true) => {
                        let text = format!("{} has unsaved changes", p.name);
                        theme::pill(ui, &text, theme::AMBER, theme::AMBER_SOFT);
                    }
                    (None, true) => theme::pill(ui, "Not saved", theme::AMBER, theme::AMBER_SOFT),
                    _ => {}
                }
            });
            ui.add_space(4.0);
            let can_save = dirty || editing.is_none();
            ui.horizontal_wrapped(|ui| {
                if let Some(p) = &editing {
                    ui.add_enabled_ui(can_save, |ui| {
                        if theme::primary_button(ui, "Save").clicked() {
                            if let Err(e) = self.save_profile(Some(p.id.clone()), &p.name) {
                                self.message = Some(e);
                            }
                        }
                    });
                }
                let save_as = match editing {
                    Some(_) => ui.button("Save as"),
                    None => theme::primary_button(ui, "Save as"),
                };
                if save_as.clicked() {
                    self.dialog = Some(self.save_as_dialog(false));
                }
                if ui.button("Import").clicked() {
                    self.ask = Some(Ask::Import);
                }
                if !self.store.active.is_empty() && ui.button("Turn off").clicked() {
                    self.turn_off();
                }
            });
            if let Some((p, ..)) = &self.deleted {
                let text = format!("Deleted {}", p.name);
                let mut undo = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(text);
                    undo = ui.button("Undo").clicked();
                });
                if undo {
                    self.undelete();
                }
            }
            if self.store.profiles.is_empty() {
                muted(
                    ui,
                    "Nothing saved yet. Saving makes your colors apply to everything in \
                     Windows, also after a restart.",
                );
            }
            for p in self.store.profiles.clone() {
                self.draw_profile(ui, &p);
            }
        });
    }

    fn draw_profile(&mut self, ui: &mut egui::Ui, p: &Profile) {
        let in_use = self.store.active.values().any(|a| *a == p.id);
        theme::item_frame().show(ui, |ui| {
            let width = ui.available_width();
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.allocate_ui(Vec2::new((width - 112.0).max(80.0), 38.0), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            if in_use {
                                theme::pill(ui, "In use", theme::GREEN, theme::GREEN_SOFT);
                            }
                            ui.add(egui::Label::new(theme::bold(&p.name, 13.5)).truncate());
                        });
                        let text = format!("{} · {}", p.monitor_names(), ago(p.saved));
                        let text = RichText::new(text).size(12.0).color(theme::TEXT_MUTED);
                        ui.add(egui::Label::new(text).truncate());
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(theme::icon_text(glyph::MORE), |ui| {
                        if ui.button("Rename").clicked() {
                            self.dialog = Some(Dialog::Rename {
                                id: p.id.clone(),
                                name: p.name.clone(),
                            });
                            ui.close_menu();
                        }
                        if ui.button("Export files").clicked() {
                            self.ask = Some(Ask::Export(p.id.clone()));
                            ui.close_menu();
                        }
                        if theme::danger_button(ui, "Delete").clicked() {
                            self.delete(&p.id);
                            ui.close_menu();
                        }
                    });
                    if ui.button("Use").clicked() {
                        self.use_profile(&p.id);
                    }
                });
            });
        });
    }

    fn draw_look(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section(ui, "Compare");
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let name = |i: usize| self.screens[i].name.clone();
                let mut pick = self.screen;
                egui::ComboBox::from_id_salt("test screen")
                    .selected_text(pick.map_or("No test screen".into(), name))
                    .width(190.0)
                    .height(420.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut pick, None, "No test screen");
                        let mut group = "";
                        for (i, s) in self.screens.iter().enumerate() {
                            if s.group != group {
                                group = s.group;
                                ui.add_space(4.0);
                                muted(ui, group);
                            }
                            ui.selectable_value(&mut pick, Some(i), &s.name);
                        }
                    });
                self.screen = pick;
                if theme::icon_button(ui, glyph::PREVIOUS, "Previous test screen").clicked() {
                    self.step_screen(-1);
                }
                if theme::icon_button(ui, glyph::NEXT, "Next test screen").clicked() {
                    self.step_screen(1);
                }
                if self.screen.is_some() && ui.button("Close").clicked() {
                    self.screen = None;
                }
                if ui.button("Open a picture").clicked() {
                    self.ask = Some(Ask::Picture);
                }
                self.away_buttons(ui);
            });
            ui.horizontal(|ui| {
                theme::toggle(ui, &mut self.compare, "Show without corrections");
                ui.label("Show without corrections");
            });
            if self.monitors.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    muted(ui, "Monitors");
                    for m in self.monitors.clone() {
                        let on = !self.store.hidden.contains(&m.id);
                        let last = on && self.chosen().len() == 1;
                        if theme::chip(ui, &m.name, on).clicked() && !last {
                            match on {
                                true => self.store.hidden.push(m.id),
                                false => self.store.hidden.retain(|h| *h != m.id),
                            }
                            self.save_store();
                        }
                    }
                });
            }
        });
    }

    fn draw_monitors(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            theme::section(ui, "Sliders");
            for (g, tip, back) in [
                (glyph::UNDO, "Undo (Ctrl+Z)", true),
                (glyph::REDO, "Redo (Ctrl+Y)", false),
            ] {
                let any = match back {
                    true => !self.undo.is_empty() || self.values != self.last,
                    false => !self.redo.is_empty(),
                };
                ui.add_enabled_ui(any, |ui| {
                    if theme::icon_button(ui, g, tip).clicked() {
                        self.travel(back);
                    }
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::toggle(ui, &mut self.store.advanced, "Advanced").changed() {
                    self.save_store();
                }
                ui.label("Advanced");
            });
        });
        if self.dialog.is_none() {
            let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, k));
            let (back, forward) = (key(egui::Key::Z), key(egui::Key::Y));
            if back || forward {
                self.travel(back);
            }
        }
        muted(
            ui,
            "Color strength and single colors show on the test screens first, and everywhere \
             once you save. The rest shows everywhere right away.",
        );
        let list = self.chosen();
        const GAP: f32 = 12.0;
        let fit = ((ui.available_width() + GAP) / (236.0 + GAP)) as usize;
        let per_row = fit.clamp(1, list.len().max(1));
        for (n, chunk) in list.chunks(per_row).enumerate() {
            if n > 0 {
                ui.add_space(GAP);
            }
            ui.spacing_mut().item_spacing.x = GAP;
            ui.columns(per_row, |cols| {
                for (ui, m) in cols.iter_mut().zip(chunk) {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let margin = Margin::symmetric(14, 14);
                    theme::card_frame().inner_margin(margin).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.draw_monitor(ui, m);
                    });
                }
            });
        }
    }

    fn draw_monitor(&mut self, ui: &mut egui::Ui, m: &Monitor) {
        let neutral = self.value(&m.id).is_neutral();
        self.header(ui, &m.name, true, !neutral, |page| {
            page.values.insert(m.id.clone(), Settings::default());
        });
        if m.hdr {
            theme::pill(ui, "HDR is on", theme::AMBER, theme::AMBER_SOFT);
            muted(ui, "Turn HDR off in Windows to correct this monitor.");
        }
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        match self.store.advanced {
            true => self.draw_advanced(ui, m),
            false => self.draw_basic(ui, m),
        }
        // At the end, so nothing moves away under the mouse.
        let live = matches!(self.look(m), Look::Live(_));
        let strength = self.strength.get(&m.id).copied().unwrap_or(1.0);
        if live && strength < 0.99 {
            muted(
                ui,
                &format!(
                    "Windows previews {:.0}% of this. Saving gives you all of it.",
                    strength * 100.0
                ),
            );
        }
    }

    /// A heading with a reset button at the right.
    fn header(
        &mut self,
        ui: &mut egui::Ui,
        title: &str,
        big: bool,
        can_reset: bool,
        reset: impl FnOnce(&mut Self),
    ) {
        let size = Vec2::new(ui.available_width(), 26.0);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            if can_reset && ui.small_button("Reset").clicked() {
                reset(self);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let text = theme::bold(title, if big { 15.5 } else { 13.5 });
                ui.add(egui::Label::new(text).truncate());
            });
        });
    }

    fn section(&mut self, ui: &mut egui::Ui, m: &Monitor, title: &str, sliders: &[usize]) {
        ui.add_space(6.0);
        let v = self.value(&m.id);
        let moved = sliders.iter().any(|&i| !v.is_default(i));
        self.header(ui, title, false, moved, |page| {
            let v = page.values.entry(m.id.clone()).or_default();
            v.reset(sliders.iter().copied());
        });
    }

    fn draw_basic(&mut self, ui: &mut egui::Ui, m: &Monitor) {
        const BASIC: [(Knob, &str, &str); 9] = [
            (Knob::Backlight, "Brightness", "the monitor's own light"),
            (
                Knob::Slider(engine::CONTRAST),
                "Contrast",
                "flatter or punchier",
            ),
            (
                Knob::Slider(engine::MIDTONES),
                "Midtones",
                "darker or lighter grays",
            ),
            (
                Knob::Slider(engine::SHADOWS),
                "Shadows",
                "darker or lighter darks",
            ),
            (
                Knob::Warmth(engine::WHITE_RGB),
                "White warmth",
                "bluer or more orange",
            ),
            (
                Knob::Green(engine::WHITE_RGB),
                "White tint",
                "pinker or greener",
            ),
            (
                Knob::Warmth(engine::GRAY_RGB),
                "Gray warmth",
                "bluer or more orange",
            ),
            (
                Knob::Green(engine::GRAY_RGB),
                "Gray tint",
                "pinker or greener",
            ),
            (
                Knob::Slider(engine::SATURATION),
                "Color strength",
                "paler or stronger",
            ),
        ];
        for (knob, label, hint) in BASIC {
            self.knob(ui, m, knob, label, hint, None, false);
        }
        let v = self.value(&m.id);
        let basic = [
            engine::CONTRAST,
            engine::MIDTONES,
            engine::SHADOWS,
            engine::SATURATION,
        ];
        let tints = engine::WHITE_RGB..engine::DARK_RGB;
        let n = (0..engine::COUNT)
            .filter(|i| !basic.contains(i) && !tints.contains(i) && !v.is_default(*i))
            .count();
        if n > 0 {
            let s = if n == 1 { "slider is" } else { "sliders are" };
            muted(ui, &format!("{n} more {s} in use under Advanced."));
        }
    }

    fn draw_advanced(&mut self, ui: &mut egui::Ui, m: &Monitor) {
        const RGB: [&str; 3] = ["Red", "Green", "Blue"];
        self.draw_controls(ui, m);

        let tone = [
            (engine::CONTRAST, "Contrast", "all levels"),
            (engine::WHITES, "Whites", "just below white"),
            (engine::HIGHLIGHTS, "Highlights", "bright parts"),
            (engine::MIDTONES, "Midtones", "middle grays"),
            (engine::SHADOWS, "Shadows", "dark parts"),
            (engine::BLACKS, "Blacks", "just above black"),
            (engine::BLACK_POINT, "Black point", "black itself"),
        ];
        self.section(ui, m, "Tone", &tone.map(|t| t.0));
        draw_curves(ui, &self.value(&m.id));
        for (i, label, hint) in tone {
            self.knob(ui, m, Knob::Slider(i), label, hint, None, false);
        }
        for (title, first) in [
            ("White", engine::WHITE_RGB),
            ("Middle grays", engine::GRAY_RGB),
            ("Dark grays", engine::DARK_RGB),
        ] {
            self.section(ui, m, title, &[first, first + 1, first + 2]);
            for (c, label) in RGB.iter().enumerate() {
                self.knob(ui, m, Knob::Slider(first + c), label, "", None, false);
            }
        }

        self.section(ui, m, "Color", &[engine::SATURATION, engine::SRGB_LIMIT]);
        let all = Knob::Slider(engine::SATURATION);
        self.knob(ui, m, all, "Color strength", "", None, false);
        if m.reported.is_some() {
            let mut on = self.value(&m.id)[engine::SRGB_LIMIT] > 0.0;
            ui.horizontal(|ui| {
                if theme::toggle(ui, &mut on, "Limit to sRGB").changed() {
                    let v = self.values.entry(m.id.clone()).or_default();
                    v.set(engine::SRGB_LIMIT, f64::from(u8::from(on)));
                }
                ui.label("Limit to sRGB").on_hover_text(
                    "Calms a monitor with extra vivid colors down to what most pictures \
                     and websites are made for.",
                );
            });
        }

        let bands: Vec<usize> = (BAND..BAND + 24).collect();
        self.section(ui, m, "Single colors", &bands);
        let v = self.value(&m.id);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(2.0);
            for (i, name) in BANDS.iter().enumerate() {
                let edited = (0..3).any(|k| !v.is_default(BAND + i * 3 + k));
                let color = shade(BAND_HUES[i], 0.85, 0.95);
                if theme::swatch(ui, name, color, self.band == i, edited).clicked() {
                    self.band = i;
                }
            }
        });
        let (name, at) = (BANDS[self.band], BAND + self.band * 3);
        for (k, what) in ["hue", "strength", "brightness"].iter().enumerate() {
            let label = format!("{name} {what}");
            self.knob(ui, m, Knob::Slider(at + k), &label, "", None, false);
        }
        if let Some(other) = engine::side_effect(&v, self.band) {
            let other = BANDS[other].to_lowercase();
            muted(
                ui,
                &format!("This also moves {other}. Windows can't separate them fully."),
            );
        }
    }

    fn draw_controls(&mut self, ui: &mut egui::Ui, m: &Monitor) {
        let Some(controls) = self.controls.get(&m.id).filter(|c| !c.is_empty()) else {
            return;
        };
        let codes: Vec<u8> = controls.keys().copied().collect();
        let original = self.store.originals.get(&m.id).cloned().unwrap_or_default();
        let moved = controls
            .iter()
            .any(|(c, v)| original.get(c).is_some_and(|o| *o != v.now));
        self.header(ui, "The monitor's own controls", false, moved, |page| {
            if let Some(c) = page.controls.get_mut(&m.id) {
                for (code, v) in c {
                    v.now = original.get(code).copied().unwrap_or(v.now);
                }
            }
        });
        for code in codes {
            let label = match code {
                monitors::BACKLIGHT => "Brightness",
                monitors::CONTRAST => "Contrast",
                monitors::RED => "Red",
                monitors::GREEN => "Green",
                _ => "Blue",
            };
            self.control(ui, m, code, label, "", None, false);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn control(
        &mut self,
        ui: &mut egui::Ui,
        m: &Monitor,
        code: u8,
        label: &str,
        hint: &str,
        ends: Option<(&str, &str)>,
        direct: bool,
    ) {
        let Some(c) = self.controls.get(&m.id).and_then(|c| c.get(&code)) else {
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
            hint: if locked { "locked" } else { hint },
            ends,
            min: 0.0,
            max,
            neutral: 0.0,
            decimals: 0,
            track: &[gray(25), to],
            direct,
        };
        let changed = ui.add_enabled_ui(!locked, |ui| {
            // The neutral mark and reset make no sense here.
            slider::show_plain(ui, id, &mut v, &s)
        });
        if locked {
            changed.response.on_disabled_hover_text(why);
        }
        let changed = changed.inner;
        if changed {
            ui.data_mut(|d| d.insert_temp(held, v));
            let c = self.controls.get_mut(&m.id).and_then(|c| c.get_mut(&code));
            if let Some(c) = c {
                c.now = v.round() as u32;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn knob(
        &mut self,
        ui: &mut egui::Ui,
        m: &Monitor,
        knob: Knob,
        label: &str,
        hint: &str,
        ends: Option<(&str, &str)>,
        direct: bool,
    ) {
        if knob == Knob::Backlight {
            self.control(ui, m, monitors::BACKLIGHT, label, hint, ends, direct);
            return;
        }
        let mut v = self.value(&m.id);
        let (min, max, neutral) = match knob {
            Knob::Slider(i) => {
                let p = &engine::PARAMS[i];
                (p.min, p.max, p.default)
            }
            _ => (-30.0, 30.0, 0.0),
        };
        let mut now = match knob {
            Knob::Slider(i) => v[i],
            Knob::Warmth(first) => v.tint(first).0,
            Knob::Green(first) => v.tint(first).1,
            Knob::Backlight => 0.0,
        }
        .clamp(min, max);
        let s = Slider {
            label,
            hint,
            ends,
            min,
            max,
            neutral,
            decimals: 1,
            track: &knob_track(knob),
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

    // ---- the guide ----

    pub fn draw_guide(&mut self, ui: &mut egui::Ui) {
        let Some(guided) = self.guided.take() else {
            return;
        };
        let mut next = match guided {
            Guided::Setup { reference } => self.guide_setup(ui, reference),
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

    fn guide_setup(&mut self, ui: &mut egui::Ui, picked: Option<String>) -> Option<Guided> {
        theme::page_title(
            ui,
            "Guided match",
            "Six quick tests with pure colors, then a few pictures if you like.",
        );
        ui.add_space(16.0);
        let mut reference = picked.clone();
        let mut target = None;
        ui.label(theme::bold(
            match picked {
                None => "Which monitor looks best to you?",
                Some(_) => "Which one should change to match it?",
            },
            16.0,
        ));
        ui.add_space(6.0);
        for m in &self.monitors {
            if picked.as_ref() == Some(&m.id) {
                continue;
            }
            let b = egui::Button::new(theme::bold(&m.name, 14.0)).truncate();
            let width = ui.available_width().min(420.0);
            if ui.add_sized([width, 44.0], b).clicked() {
                match &picked {
                    None => reference = Some(m.id.clone()),
                    Some(_) => target = Some(m.id.clone()),
                }
            }
        }
        // With two monitors there is nothing left to choose.
        if self.monitors.len() == 2 {
            if let Some(r) = &reference {
                target = self
                    .monitors
                    .iter()
                    .map(|m| &m.id)
                    .find(|id| *id != r)
                    .cloned();
            }
        }
        ui.add_space(10.0);
        if ui.button("Cancel").clicked() {
            return None;
        }
        match (reference, target) {
            (Some(r), Some(t)) => {
                self.store.reference = r.clone();
                let start = self.value(&t);
                self.guide_controls = self.control_values(&t);
                self.start_step(Guide::new(r, t, start))
            }
            (reference, _) => Some(Guided::Setup { reference }),
        }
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
                leave = theme::icon_button(ui, glyph::CLOSE, "Leave the guide").clicked();
            });
        });
        ui.add(
            egui::ProgressBar::new((at - 1) as f32 / of as f32)
                .desired_height(4.0)
                .fill(theme::GREEN),
        );
        ui.add_space(8.0);
        ui.label(theme::bold(step.question, 19.0));
        let text = format!(
            "If not, change {} here until it looks like {}.",
            m.name,
            self.name_of(&g.reference)
        );
        ui.label(RichText::new(text).color(theme::TEXT_SECONDARY));
        ui.add_space(8.0);
        for &(knob, label, low, high) in step.knobs {
            self.knob(ui, &m, knob, label, "", Some((low, high)), true);
            ui.add_space(2.0);
        }
        ui.add_space(8.0);
        let mut go = false;
        ui.horizontal_wrapped(|ui| {
            go = theme::primary_button(ui, "They match, next").clicked();
            if g.step > 0 && ui.button("Back").clicked() {
                g.back();
                self.screen = self.find_screen(g.current().screen);
            }
            if self.screen.is_none() && ui.button("Show the color again").clicked() {
                self.screen = self.find_screen(g.current().screen);
            }
        });
        ui.horizontal_wrapped(|ui| self.away_buttons(ui));
        if leave {
            self.screen = None;
            self.undo_guide(&g);
            self.message = Some("Guide left. Your colors are as they were before it.".into());
            return None;
        }
        if go {
            let now = self.value(&g.target);
            let screen = self
                .find_screen(step.screen)
                .map(|i| self.screens[i].clone());
            let more = match screen {
                Some(s) => g.next(&s, &now),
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
        theme::page_title(ui, "Pure colors done", "That's the most important part.");
        ui.add_space(12.0);
        ui.label(
            "Four pictures can catch what single colors don't show. If you change the same \
             slider on several of them, Keystone works out the setting that suits all best.",
        );
        ui.add_space(12.0);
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
        let reported = self.monitor(&g.target).and_then(|m| m.reported);
        let best = g.result(&self.value(&g.target), reported.as_ref());
        self.values.insert(g.target.clone(), best);
        let name = match self.store.profile(&self.store.editing) {
            Some(p) => p.name.clone(),
            None => self.suggested_name(),
        };
        Some(Guided::Done { guide: g, name })
    }

    fn guide_done(&mut self, ui: &mut egui::Ui, g: Guide, mut name: String) -> Option<Guided> {
        let title = format!("{} is matched", self.name_of(&g.target));
        theme::page_title(ui, &title, "Save it to use it everywhere in Windows.");
        ui.add_space(12.0);
        ui.label("Profile name");
        let width = ui.available_width().min(380.0);
        theme::text_field(ui, &mut name, "", width);
        let taken = self.store.by_name(&name).map(|p| p.id.clone());
        if taken.is_some() {
            muted(ui, "This replaces the profile with that name.");
        }
        ui.add_space(8.0);
        let (mut save, mut adjust, mut discard) = (false, false, false);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!name.trim().is_empty(), |ui| {
                save = theme::primary_button(ui, "Save").clicked();
            });
            adjust = ui.button("Adjust it first").clicked();
            discard = ui.button("Undo the match").clicked();
        });
        if save {
            return match self.save_profile(taken, name.trim()) {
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

    fn suggested_name(&self) -> String {
        let names: Vec<_> = self.chosen().into_iter().map(|m| m.name).collect();
        self.store.free_name(&names.join(" + "))
    }

    fn save_as_dialog(&self, closing: bool) -> Dialog {
        let name = match self.store.profile(&self.store.editing) {
            Some(p) => self.store.free_name(&p.name),
            None => self.suggested_name(),
        };
        Dialog::SaveAs { name, closing }
    }

    pub fn draw_dialogs(&mut self, ctx: &egui::Context) {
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
                ui.set_width(360.0);
                next = match dialog {
                    Dialog::SaveAs { name, closing } => self.save_as(ui, name, closing),
                    Dialog::Rename { id, name } => self.rename_dialog(ui, id, name),
                    Dialog::Closing => self.closing(ui),
                };
            });
        if open {
            self.dialog = next;
        }
    }

    fn save_as(&mut self, ui: &mut egui::Ui, mut name: String, closing: bool) -> Option<Dialog> {
        ui.label("Name");
        let r = theme::text_field(ui, &mut name, "", 340.0);
        let mut save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.label("For");
        for m in self.chosen() {
            muted(ui, &m.name);
        }
        let taken = self.store.by_name(&name).map(|p| p.id.clone());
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
            match self.save_profile(taken, name.trim()) {
                Ok(()) => {
                    self.close_now = closing;
                    return None;
                }
                Err(e) => self.message = Some(e),
            }
        }
        (!cancel).then_some(Dialog::SaveAs { name, closing })
    }

    fn rename_dialog(&mut self, ui: &mut egui::Ui, id: String, mut name: String) -> Option<Dialog> {
        let r = theme::text_field(ui, &mut name, "", 340.0);
        let mut save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let taken = self.store.by_name(&name).is_some_and(|p| p.id != id);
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
            "Unsaved colors turn off when Keystone closes. Your sliders will still be here \
             next time.",
        );
        ui.add_space(6.0);
        let mut next = Some(Dialog::Closing);
        ui.horizontal(|ui| {
            if theme::primary_button(ui, "Save").clicked() {
                let editing = self.store.profile(&self.store.editing);
                next = match editing.map(|p| (p.id.clone(), p.name.clone())) {
                    None => Some(self.save_as_dialog(true)),
                    Some((id, name)) => match self.save_profile(Some(id), &name) {
                        Ok(()) => {
                            self.close_now = true;
                            None
                        }
                        Err(e) => {
                            self.message = Some(e);
                            None
                        }
                    },
                };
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
    let size = Vec2::new(ui.available_width(), 96.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, egui::CornerRadius::same(8), theme::INPUT_BG);
    let area = rect.shrink(6.0);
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
            reported: Some(engine::SRGB),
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
                let guiding = p.is_guiding();
                if !guiding {
                    egui::SidePanel::left("s")
                        .exact_width(200.0)
                        .show(ctx, |_| {});
                }
                let margin = match guiding {
                    true => Margin::symmetric(24, 16),
                    false => Margin {
                        left: 28,
                        right: 16,
                        top: 24,
                        bottom: 16,
                    },
                };
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().inner_margin(margin))
                    .show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width() - 12.0);
                                match guiding {
                                    true => p.draw_guide(ui),
                                    false => p.draw(ui),
                                }
                            });
                    });
                p.draw_dialogs(ctx);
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

    const SIZES: [[f32; 2]; 5] = [
        [760.0, 2600.0],
        [860.0, 2600.0],
        [1000.0, 2600.0],
        [1400.0, 2600.0],
        [2500.0, 2600.0],
    ];

    #[test]
    fn nothing_is_cut_off_on_the_page() {
        for size in SIZES {
            for n in 0..=4 {
                for advanced in [false, true] {
                    let mut p = page(n);
                    p.store.advanced = advanced;
                    check("untouched", size, &mut p);
                    if n == 0 {
                        continue;
                    }
                    for v in p.values.values_mut() {
                        for i in 0..engine::COUNT {
                            v.set(i, engine::PARAMS[i].min + 1.0);
                        }
                    }
                    p.strength.insert("id0".into(), 0.55);
                    p.screen = Some(12);
                    p.locked.insert(("id0".into(), monitors::RED));
                    check("every slider moved", size, &mut p);
                    p.save_profile(None, "Evening with a rather long name for everyone")
                        .unwrap();
                    p.save_profile(None, "Day").unwrap();
                    p.values.get_mut("id0").unwrap().set(0, 90.0);
                    p.deleted = Some((p.store.profiles[0].clone(), 0, Vec::new()));
                    let mut s = Screenless::new(size);
                    s.settle(&mut p);
                    let may = [&LONG[..], &["Evening with", "saved"]].concat();
                    let bad = s.problems(&may);
                    assert!(bad.is_empty(), "profiles at {size:?}:\n{}", bad.join("\n"));
                }
            }
        }
    }

    #[test]
    fn nothing_is_cut_off_in_the_guide() {
        for size in [[420.0, 900.0], [560.0, 900.0], [1400.0, 900.0]] {
            let mut p = page(3);
            p.guided = Some(Guided::Setup { reference: None });
            check("guide setup", size, &mut p);
            let guide = || Guide::new("id1".into(), "id0".into(), Settings::default());
            for step in 0..STEPS.len() {
                let mut g = guide();
                g.step = step;
                p.guided = Some(Guided::Running(g));
                check(STEPS[step].title, size, &mut p);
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
    fn each_guide_step_fits_its_window() {
        let mut p = page(2);
        for step in 0..STEPS.len() {
            let mut g = Guide::new("id1".into(), "id0".into(), Settings::default());
            g.step = step;
            p.guided = Some(Guided::Running(g));
            let mut s = Screenless::new(GUIDE_SIZE.into());
            s.settle(&mut p);
            let low = s.texts().iter().map(|t| t.1.bottom()).fold(0.0, f32::max);
            assert!(
                low <= GUIDE_SIZE.y - 8.0,
                "{} needs {low}",
                STEPS[step].title
            );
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
        let label = s
            .texts()
            .into_iter()
            .find(|t| t.0.starts_with("Contrast"))
            .unwrap();
        let track = Pos2::new(label.1.left() + 40.0, label.1.bottom() + 14.0);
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
    fn save_as_makes_a_new_profile_with_the_monitor_names() {
        let mut p = page(2);
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 90.0);
        assert!(p.is_dirty());
        let mut s = Screenless::new([1000.0, 1200.0]);
        s.settle(&mut p);
        s.press(&mut p, "Save as");
        s.press(&mut p, "Save");
        assert_eq!(p.store.profiles.len(), 1);
        assert_eq!(p.store.profiles[0].name, "MSI MP275 + BenQ EW270Q");
        assert_eq!(
            p.store.profiles[0].monitor_names(),
            "MSI MP275, BenQ EW270Q"
        );
        assert!(!p.is_dirty() && p.dialog.is_none());

        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 80.0);
        s.settle(&mut p);
        s.press(&mut p, "Save as");
        s.press(&mut p, "Save");
        assert_eq!(p.store.profiles.len(), 2, "the first one was overwritten");
        let kept = |i: usize| p.store.profiles[i].parts[0].sliders[engine::CONTRAST];
        assert_eq!((kept(0), kept(1)), (90.0, 80.0));
        assert_ne!(p.store.profiles[0].name, p.store.profiles[1].name);

        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 70.0);
        s.settle(&mut p);
        s.press(&mut p, "Save");
        assert_eq!(p.store.profiles.len(), 2);
        assert_eq!(contrast(&p), 70.0);
        assert!(!p.is_dirty());
    }

    #[test]
    fn profiles_can_be_used_renamed_deleted_and_brought_back() {
        let mut p = page(2);
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 90.0);
        p.save_profile(None, "A").unwrap();
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 80.0);
        p.save_profile(None, "B").unwrap();
        let ids: Vec<_> = p.store.profiles.iter().map(|p| p.id.clone()).collect();
        p.use_profile(&ids[0]);
        assert_eq!(contrast(&p), 90.0);
        p.rename(&ids[0], "Day").unwrap();
        assert!(p.store.by_name("Day").is_some());
        p.delete(&ids[0]);
        assert!(p.value("id0").is_neutral() && p.store.active.is_empty());
        p.undelete();
        assert_eq!((contrast(&p), p.store.profiles.len()), (90.0, 2));
        assert_eq!(p.store.profiles[0].id, ids[0]);
        p.turn_off();
        assert!(p.value("id0").is_neutral() && !p.is_dirty());
        assert_eq!(p.store.profiles.len(), 2);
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
        p.guided = Some(Guided::Setup { reference: None });
        s.settle(&mut p);
        s.press(&mut p, "BenQ EW270Q");
        for step in &STEPS[..PURE_STEPS] {
            assert_eq!(p.screens[p.screen.unwrap()].name, step.screen);
            let (_, _, _, high) = step.knobs[step.knobs.len() - 1];
            let at = s.find(high) - Vec2::new(150.0, 18.0);
            s.drag(&mut p, at, 40.0, Modifiers::NONE);
            s.press(&mut p, "They match, next");
        }
        assert!(p.screen.is_none(), "the last color stayed on the screen");
        assert!(p.value("id1").is_neutral(), "the reference moved");
        let before = p.value("id0");
        assert!(!before.is_neutral());
        s.press(&mut p, "Check with pictures");
        while matches!(p.guided, Some(Guided::Running(_))) {
            s.press(&mut p, "They match, next");
        }
        assert!(
            p.value("id0").same(&before),
            "pictures that match changed something"
        );
        s.press(&mut p, "Save");
        assert!(p.guided.is_none() && p.store.profiles.len() == 1);
        assert!(p.store.profiles[0].parts[0].sliders.same(&before));
    }

    #[test]
    fn leaving_the_guide_puts_everything_back() {
        let mut p = page(2);
        let mut start = Settings::default();
        start.set(engine::CONTRAST, 90.0);
        p.values.insert("id0".into(), start);
        let g = Guide::new("id1".into(), "id0".into(), start);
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
    fn only_unsaved_changes_are_live() {
        let mut p = page(1);
        let m = p.monitors[0].clone();
        assert_eq!(p.look(&m), Look::Previous(None));
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 90.0);
        assert!(matches!(p.look(&m), Look::Live(_)));
        assert_eq!(p.saved_look(&m), Look::Previous(None));
        p.save_profile(None, "A").unwrap();
        p.store.profiles[0].parts[0].file = "Keystone A.icc".into();
        assert_eq!(p.look(&m), Look::Profile("Keystone A.icc".into()));
        p.compare = true;
        assert_eq!(p.look(&m), Look::Plain);
        p.compare = false;
        p.values.get_mut("id0").unwrap().set(engine::CONTRAST, 95.0);
        assert!(matches!(p.look(&m), Look::Live(_)));
        assert_eq!(p.saved_look(&m), Look::Profile("Keystone A.icc".into()));
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(ago(unix_now()), "saved just now");
        assert_eq!(ago(unix_now() - 61), "saved 1 minute ago");
        assert_eq!(ago(unix_now() - 3 * 86400), "saved 3 days ago");
    }
}
