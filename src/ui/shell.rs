//! What every page of the main window works with: the settings, a line to tell the user
//! something, recording shortcuts and choosing an app that is open.

use super::theme::{self, glyph};
use crate::config::{format_vk, AppConfig};
use crate::core::features::Feature;
use crate::core::hotkeys::{self, HotkeyAction};
use crate::core::launcher::{self, RunningProcess};
use crate::core::plugins::{self, Plugin};
use crate::ipc::{self, Messages};
use eframe::egui::{self, RichText};
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LWIN, VK_RWIN};

/// What the main window can show.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    All,
    Tool(Feature),
    Plugins,
    Plugin(String),
    Settings,
}

pub struct Shell {
    pub cfg: AppConfig,
    pub msgs: Messages,
    /// Shown at the bottom of the sidebar.
    pub status: String,
    /// Set to open another page.
    pub go: Option<Place>,
    pub plugins: Vec<Plugin>,
    pub ask_notes_folder: bool,
    /// The app chosen after `pick_app`.
    pub picked: Option<RunningProcess>,
    /// Has to be done before the window is gone. It can take a moment.
    pub before_exit: Vec<Box<dyn FnOnce()>>,
    picker: Option<Picker>,
    /// Puts back what was just deleted.
    undo: Option<Undo>,
    cfg_seen: Option<SystemTime>,
    recording: Option<Recording>,
    /// The tray process was told that one is being recorded.
    told: bool,
    recorded: Option<(HotkeyAction, u32, u32)>,
}

type Undo = Box<dyn FnOnce(&mut AppConfig)>;

struct Picker {
    rows: Vec<RunningProcess>,
    search: String,
}

struct Recording {
    /// What the shortcut is for.
    own: HotkeyAction,
    since: Instant,
    /// Its button was there in the last frame.
    shown: bool,
}

impl Shell {
    pub fn new(cfg: AppConfig, msgs: Messages) -> Self {
        Self {
            cfg,
            msgs,
            status: String::new(),
            go: None,
            plugins: plugins::all(),
            ask_notes_folder: false,
            picked: None,
            before_exit: Vec::new(),
            picker: None,
            undo: None,
            cfg_seen: AppConfig::saved_at(),
            recording: None,
            told: false,
            recorded: None,
        }
    }

    /// Takes over what the tray or its panels saved, so that saving here keeps it.
    pub fn refresh_config(&mut self) {
        let saved = AppConfig::saved_at();
        if saved != self.cfg_seen {
            if let Ok(Some(mut cfg)) = AppConfig::read() {
                cfg.window_width = self.cfg.window_width;
                cfg.window_height = self.cfg.window_height;
                self.cfg = cfg;
                self.cfg_seen = saved;
            }
        }
    }

    pub fn save(&mut self, status: impl Into<String>) {
        self.undo = None;
        self.cfg.plugin_shortcuts.retain(|s| s.vk != 0);
        if let Err(e) = self.cfg.save() {
            self.status = format!("Save failed: {e}");
            return;
        }
        self.cfg_seen = AppConfig::saved_at();
        ipc::notify_daemon(self.msgs.reload, 0, 0);
        self.status = status.into();
    }

    /// Saves, and offers to put it back.
    pub fn deleted(&mut self, what: String, undo: impl FnOnce(&mut AppConfig) + 'static) {
        self.save(what);
        self.undo = Some(Box::new(undo));
    }

    pub fn can_undo(&self) -> bool {
        self.undo.is_some()
    }

    pub fn undo(&mut self) {
        if let Some(undo) = self.undo.take() {
            undo(&mut self.cfg);
            self.save("Restored");
        }
    }

    /// Says something that has nothing to do with what was deleted before.
    pub fn say(&mut self, status: impl Into<String>) {
        self.undo = None;
        self.status = status.into();
    }

    pub fn is_on(&self, at: &Place) -> bool {
        match at {
            Place::Tool(f) => self.cfg.has(*f),
            Place::Plugin(id) => self.cfg.has_plugin(id),
            _ => true,
        }
    }

    /// Turns a tool or a plugin on or off.
    pub fn switch(&mut self, at: &Place, on: bool) {
        let name = match at {
            Place::Tool(f) => {
                self.cfg.set_feature(*f, on);
                f.name().to_owned()
            }
            Place::Plugin(id) => {
                let Some(p) = plugins::find(id) else {
                    return self.say("Its folder is gone");
                };
                if let Some(problem) = p.problem.as_ref().filter(|_| on) {
                    return self.say(problem.clone());
                }
                self.cfg.set_plugin(id, on);
                p.name().to_owned()
            }
            _ => return,
        };
        let state = if on { "on" } else { "off" };
        self.save(format!("{name} is {state}"));
    }

    /// Starts one of the other windows of Keystone.
    pub fn start_window(&mut self, arg: &str) {
        if let Err(e) = super::open_window(arg) {
            self.status = format!("Couldn't open it: {e}");
        }
    }

    /// When another page is opened.
    pub fn leave_page(&mut self) {
        self.status.clear();
        self.undo = None;
        self.picker = None;
        self.picked = None;
        self.recording = None;
        self.recorded = None;
    }

    pub fn close(&mut self) {
        if self.told {
            ipc::notify_daemon(self.msgs.recording, 0, 0);
        }
        self.before_exit.drain(..).for_each(|f| f());
    }

    // ---- Shortcuts ----

    /// Why this can't be the shortcut for `own`.
    fn shortcut_problem(&self, own: &HotkeyAction, mods: u32, vk: u32) -> Option<String> {
        const SHIFT: u32 = 0x0004;
        let function_key = (0x70..=0x87).contains(&vk);
        if mods & !SHIFT == 0 && !function_key {
            return Some(format!(
                "{} alone would stop working everywhere. Add Ctrl, Alt or the Hyper Key.",
                format_vk(vk)
            ));
        }
        let chord = hotkeys::make_chord_key(mods, vk);
        let used = hotkeys::bindings(&self.cfg)
            .into_iter()
            .find(|b| hotkeys::make_chord_key(b.mods, b.vk) == chord && b.action != *own);
        if let Some(b) = used {
            return Some(format!("Already used for {}. Try another.", b.label));
        }
        // The Hyper Key works even where another app has the same keys.
        let hyper = mods == self.cfg.hyper_modifier_flags() && self.cfg.hyper_on();
        if !hyper && self.cfg.hyper_name(mods).is_none() && !hotkeys::is_free(mods, vk) {
            return Some("Windows or another app already uses that. Try another.".into());
        }
        None
    }

    /// Runs before anything is drawn, so that the keys don't do something else too.
    pub fn record(&mut self, ctx: &egui::Context) {
        let away = ctx.input(|i| i.viewport().focused == Some(false));
        let over = |r: &mut Recording| {
            let gone = !std::mem::replace(&mut r.shown, false);
            gone || away || r.since.elapsed() > Duration::from_secs(25)
        };
        if self.recording.as_mut().is_some_and(over) {
            self.recording = None;
        }
        // The tray process pauses its shortcuts meanwhile, so they can be pressed here.
        let on = self.recording.is_some();
        if on != self.told {
            ipc::ask_daemon(self.msgs.recording, on as usize, 0);
            self.told = on;
            if on {
                self.status.clear();
            }
        }
        let Some(own) = self.recording.as_ref().map(|r| r.own.clone()) else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(50));
        // Taken out, so that Space or Tab don't also press a button.
        let events = ctx.input_mut(|i| {
            let (keys, rest) = std::mem::take(&mut i.events)
                .into_iter()
                .partition::<Vec<_>, _>(|e| matches!(e, egui::Event::Key { .. }));
            i.events = rest;
            keys
        });
        let mut captured = None;
        for ev in events {
            let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = ev
            else {
                continue;
            };
            if key == egui::Key::Escape && modifiers.is_none() {
                self.recording = None;
                self.status.clear();
                return;
            }
            if let Some(vk) = egui_key_to_vk(key) {
                let win =
                    unsafe { GetKeyState(VK_LWIN as i32) < 0 || GetKeyState(VK_RWIN as i32) < 0 };
                let mods = modifiers.alt as u32
                    | (modifiers.ctrl as u32) << 1
                    | (modifiers.shift as u32) << 2
                    | (win as u32) << 3;
                captured = Some((mods, vk));
                break;
            }
        }
        // Hyper Key shortcuts never reach this window: the tray process has them.
        if let Some(chord) = ipc::ask_daemon(self.msgs.recording, 2, 0).filter(|&c| c != 0) {
            captured = Some((chord as u32 >> 16, chord as u32 & 0xFFFF));
        }
        let Some((mods, vk)) = captured else {
            return;
        };
        if let Some(problem) = self.shortcut_problem(&own, mods, vk) {
            self.status = problem;
            return;
        }
        self.recording = None;
        self.status.clear();
        self.recorded = Some((own, mods, vk));
    }

    /// Shows the shortcut for `own` and records a new one on a click. Returns whether
    /// there is a new one.
    pub fn shortcut_button(
        &mut self,
        ui: &mut egui::Ui,
        own: &HotkeyAction,
        mods: &mut u32,
        vk: &mut u32,
    ) -> bool {
        let new = self.recorded.take_if(|(action, ..)| action == own);
        if let Some((_, m, k)) = new {
            (*mods, *vk) = (m, k);
        }
        let recording = self.recording.as_mut().filter(|r| r.own == *own);
        let text = match (recording, *vk) {
            (Some(r), _) => {
                r.shown = true;
                "Press keys, or Esc".into()
            }
            (None, 0) => "Set shortcut".into(),
            (None, vk) => self.cfg.format_hotkey(*mods, vk),
        };
        if ui.button(text).clicked() {
            self.recording = Some(Recording {
                own: own.clone(),
                since: Instant::now(),
                shown: true,
            });
        }
        new.is_some()
    }

    /// A setting that is a shortcut. `slot` is where it is kept.
    pub fn shortcut_row(
        &mut self,
        ui: &mut egui::Ui,
        own: HotkeyAction,
        title: &str,
        detail: &str,
        slot: impl for<'a> Fn(&'a mut AppConfig) -> (&'a mut u32, &'a mut u32),
    ) {
        let (mods, vk) = slot(&mut self.cfg);
        let (mut mods, mut vk) = (*mods, *vk);
        let mut change = None;
        theme::setting_row(ui, title, detail, |ui| {
            if vk != 0 && theme::icon_button(ui, glyph::CLOSE, "Remove shortcut").clicked() {
                change = Some((0, 0, "Shortcut removed"));
            }
            if self.shortcut_button(ui, &own, &mut mods, &mut vk) {
                change = Some((mods, vk, "Shortcut saved"));
            }
        });
        if let Some((mods, vk, status)) = change {
            let (m, k) = slot(&mut self.cfg);
            (*m, *k) = (mods, vk);
            self.save(status);
        }
    }

    // ---- Choosing an app that is open ----

    /// Shows the apps that are open. The chosen one is in `picked` afterwards.
    pub fn pick_app(&mut self) {
        self.picker = Some(Picker {
            rows: launcher::list_running_apps(),
            search: String::new(),
        });
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
    }

    pub fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let mut open = true;
        egui::Window::new("Choose an app")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([520.0, 400.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    theme::text_field(ui, &mut picker.search, "Search open apps", 340.0);
                    if ui.button("Refresh").clicked() {
                        picker.rows = launcher::list_running_apps();
                    }
                });
                ui.add_space(6.0);
                let q = picker.search.to_lowercase();
                let fits = |r: &&RunningProcess| {
                    r.exe_name.to_lowercase().contains(&q) || r.title.to_lowercase().contains(&q)
                };
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for row in picker.rows.iter().filter(fits) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&row.exe_name).strong());
                                let title = RichText::new(&row.title).size(11.5);
                                let right = egui::Layout::right_to_left(egui::Align::Center);
                                ui.with_layout(right, |ui| {
                                    if ui.small_button("Choose").clicked() {
                                        self.picked = Some(row.clone());
                                    }
                                    let left = egui::Layout::left_to_right(egui::Align::Center);
                                    ui.with_layout(left, |ui| {
                                        let title = title.color(theme::TEXT_MUTED);
                                        ui.add(egui::Label::new(title).truncate());
                                    });
                                });
                            });
                        }
                    });
            });
        if !open || self.picked.is_some() {
            self.picker = None;
        }
    }
}

fn egui_key_to_vk(key: egui::Key) -> Option<u32> {
    use egui::Key::*;
    Some(match key {
        A => 0x41,
        B => 0x42,
        C => 0x43,
        D => 0x44,
        E => 0x45,
        F => 0x46,
        G => 0x47,
        H => 0x48,
        I => 0x49,
        J => 0x4A,
        K => 0x4B,
        L => 0x4C,
        M => 0x4D,
        N => 0x4E,
        O => 0x4F,
        P => 0x50,
        Q => 0x51,
        R => 0x52,
        S => 0x53,
        T => 0x54,
        U => 0x55,
        V => 0x56,
        W => 0x57,
        X => 0x58,
        Y => 0x59,
        Z => 0x5A,
        Num0 => 0x30,
        Num1 => 0x31,
        Num2 => 0x32,
        Num3 => 0x33,
        Num4 => 0x34,
        Num5 => 0x35,
        Num6 => 0x36,
        Num7 => 0x37,
        Num8 => 0x38,
        Num9 => 0x39,
        F1 => 0x70,
        F2 => 0x71,
        F3 => 0x72,
        F4 => 0x73,
        F5 => 0x74,
        F6 => 0x75,
        F7 => 0x76,
        F8 => 0x77,
        F9 => 0x78,
        F10 => 0x79,
        F11 => 0x7A,
        F12 => 0x7B,
        Space => 0x20,
        Enter => 0x0D,
        Tab => 0x09,
        Backspace => 0x08,
        Delete => 0x2E,
        Insert => 0x2D,
        Home => 0x24,
        End => 0x23,
        PageUp => 0x21,
        PageDown => 0x22,
        ArrowLeft => 0x25,
        ArrowUp => 0x26,
        ArrowRight => 0x27,
        ArrowDown => 0x28,
        Minus => 0xBD,
        Equals => 0xBB,
        OpenBracket => 0xDB,
        CloseBracket => 0xDD,
        Backslash => 0xDC,
        Semicolon => 0xBA,
        Quote => 0xDE,
        Comma => 0xBC,
        Period => 0xBE,
        Slash => 0xBF,
        Backtick => 0xC0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_is_recorded_for_the_button_that_asked() {
        // The tray process takes no notice of message 0.
        let msgs = Messages {
            reload: 0,
            show_ui: 0,
            hyper_toggle: 0,
            awake_toggle: 0,
            recording: 0,
            quit: 0,
            note_new: 0,
            note_open: 0,
            note_cmd: 0,
            panel_closed: 0,
        };
        let mut shell = Shell::new(AppConfig::default(), msgs);
        let ctx = egui::Context::default();
        let action = |id: &str| HotkeyAction::Plugin("test".into(), id.into());
        let start = |shell: &mut Shell| {
            shell.recording = Some(Recording {
                own: action("b"),
                since: Instant::now(),
                shown: true,
            });
        };
        let mut keys = [(0u32, 0u32); 2];
        let mut frame = |shell: &mut Shell, key: Option<egui::Key>, show: bool| {
            let modifiers = egui::Modifiers::CTRL | egui::Modifiers::ALT;
            let press = key.map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            let input = egui::RawInput {
                events: press.into_iter().collect(),
                modifiers,
                ..Default::default()
            };
            let mut new = [false; 2];
            let _ = ctx.run(input, |ctx| {
                shell.record(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    for (i, id) in ["a", "b"].iter().enumerate().filter(|_| show) {
                        let (m, k) = &mut keys[i];
                        new[i] = shell.shortcut_button(ui, &action(id), m, k);
                    }
                });
            });
            (new, keys)
        };
        start(&mut shell);
        assert_eq!(frame(&mut shell, None, true).0, [false; 2]);
        let (new, keys) = frame(&mut shell, Some(egui::Key::F9), true);
        assert_eq!((new, keys), ([false, true], [(0, 0), (3, 0x78)]));
        assert!(shell.recording.is_none());
        assert_eq!(frame(&mut shell, None, true).0, [false; 2]);
        // It ends when its button is gone, such as with the dialog it was in.
        start(&mut shell);
        frame(&mut shell, None, false);
        frame(&mut shell, None, false);
        assert!(shell.recording.is_none());
    }
}
