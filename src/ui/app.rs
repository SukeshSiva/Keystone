use crate::color::{levels, monitors};
use crate::config::{
    format_vk, normalize_exe_name, unix_now, AppConfig, AppShortcut, DisplayPreset,
};
use crate::core::autostart;
use crate::core::display::{self, MonitorInfo};
use crate::core::features::Feature;
use crate::core::hotkeys::{self, HotkeyAction};
use crate::core::keep_awake::KeepAwakeMode;
use crate::core::launcher::{self, RunningProcess};
use crate::core::screen_timer;
use crate::ipc::{self, Messages};
use crate::lights;
use crate::note_files;
use crate::ui::awake_monitors;
use crate::ui::brightness::Brightness;
use crate::ui::color_card::ColorCard;
use crate::ui::speakers::Speakers;
use crate::ui::startup::StartupPage;
use crate::ui::theme::{self, glyph};
use crate::ui::video::Videos;
use eframe::egui::{self, Margin, RichText, Vec2};
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LWIN, VK_RWIN};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Monitors,
    HyperKey,
    Apps,
    Notes,
    Videos,
    Tools,
    Startup,
    Settings,
}

impl Tab {
    /// Only with something on it that is turned on.
    fn shown(self, cfg: &AppConfig) -> bool {
        let any = |list: &[Feature]| list.iter().any(|f| cfg.has(*f));
        match self {
            Self::Monitors => any(&[Feature::Presets, Feature::Brightness, Feature::Colors]),
            Self::HyperKey => any(&[Feature::HyperKey]),
            Self::Apps => any(&[Feature::Apps]),
            Self::Notes => any(&[Feature::Notes]),
            Self::Videos => any(&[Feature::Videos]),
            Self::Startup => any(&[Feature::Startup]),
            // What is in use can always be seen.
            Self::Tools | Self::Settings => true,
        }
    }
}

const COMMON_GAMES: &[(&str, &str)] = &[
    ("Valorant", "VALORANT-Win64-Shipping.exe"),
    ("Counter-Strike 2", "cs2.exe"),
    ("League of Legends", "League of Legends.exe"),
    ("Apex Legends", "r5apex.exe"),
    ("Overwatch 2", "Overwatch.exe"),
    ("Fortnite", "FortniteClient-Win64-Shipping.exe"),
    ("Rocket League", "RocketLeague.exe"),
    ("Elden Ring", "eldenring.exe"),
];

pub struct KeystoneUi {
    logo: egui::TextureHandle,
    ask_notes_folder: bool,
    cfg: AppConfig,
    msgs: Messages,
    tab: Tab,
    status: String,
    /// Puts back what was just deleted.
    undo: Option<Box<dyn FnOnce(&mut AppConfig)>>,
    cfg_seen: Option<SystemTime>,
    monitors: Vec<MonitorInfo>,
    manual_exe: String,
    autostart_on: bool,
    color: ColorCard,
    startup: StartupPage,
    /// From the first look at the monitors on. It leaves them alone until a slider moves.
    brightness: Option<Brightness>,
    videos: Option<Videos>,
    speakers: Speakers,

    // Modals
    show_proc_picker: bool,
    /// Whether the picker fills in the app shortcut being edited.
    pick_target: bool,
    renaming: Option<(String, String, String)>,
    proc_search: String,
    proc_rows: Vec<RunningProcess>,

    editing_preset: Option<DisplayPreset>,
    editing_app: Option<AppShortcut>,
    recording_for: Option<RecordTarget>,
    /// What the tray process was told is being recorded, and since when.
    recording: Option<(RecordTarget, Instant)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordTarget {
    Preset,
    App,
    Cycle,
    QuickToggle,
    NewNote,
    ToggleNotes,
}

impl KeystoneUi {
    pub fn new(ctx: &egui::Context, mut cfg: AppConfig, msgs: Messages) -> Self {
        let monitors = display::get_monitors(&mut cfg, false);
        let autostart_on = autostart::is_enabled();
        let tab = match Tab::Monitors.shown(&cfg) {
            true => Tab::Monitors,
            false => Tab::Settings,
        };
        Self {
            logo: theme::logo(ctx),
            ask_notes_folder: false,
            cfg,
            msgs,
            tab,
            status: String::new(),
            undo: None,
            cfg_seen: AppConfig::saved_at(),
            monitors,
            manual_exe: String::new(),
            autostart_on,
            color: ColorCard::default(),
            startup: StartupPage::default(),
            brightness: None,
            videos: None,
            speakers: Speakers::default(),
            show_proc_picker: false,
            pick_target: false,
            renaming: None,
            proc_search: String::new(),
            proc_rows: Vec::new(),
            editing_preset: None,
            editing_app: None,
            recording_for: None,
            recording: None,
        }
    }

    /// Takes over what the tray or its panels saved, so that saving here keeps it.
    fn refresh_config(&mut self) {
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

    fn deleted(&mut self, what: String, undo: impl FnOnce(&mut AppConfig) + 'static) {
        self.save_and_reload(what);
        self.undo = Some(Box::new(undo));
    }

    fn save_and_reload(&mut self, status_msg: impl Into<String>) {
        self.undo = None;
        if let Err(e) = self.cfg.save() {
            self.status = format!("Save failed: {e}");
            return;
        }
        self.cfg_seen = AppConfig::saved_at();
        ipc::notify_daemon(self.msgs.reload, 0, 0);
        self.status = status_msg.into();
    }

    fn refresh_monitors(&mut self) {
        self.keep_brightness();
        self.monitors = display::get_monitors(&mut self.cfg, true);
        self.status = format!("Detected {} display(s)", self.monitors.len());
    }

    fn slot(&mut self, target: RecordTarget) -> Option<(&mut u32, &mut u32)> {
        let c = &mut self.cfg;
        Some(match target {
            RecordTarget::Cycle => (&mut c.cycle_hotkey_modifiers, &mut c.cycle_hotkey_vk),
            RecordTarget::QuickToggle => (&mut c.hotkey_modifiers, &mut c.hotkey_vk),
            RecordTarget::NewNote => (&mut c.note_hotkey_modifiers, &mut c.note_hotkey_vk),
            RecordTarget::ToggleNotes => (
                &mut c.notes_toggle_hotkey_modifiers,
                &mut c.notes_toggle_hotkey_vk,
            ),
            RecordTarget::Preset => {
                let p = self.editing_preset.as_mut()?;
                (&mut p.hotkey_modifiers, &mut p.hotkey_vk)
            }
            RecordTarget::App => {
                let a = self.editing_app.as_mut()?;
                (&mut a.hotkey_modifiers, &mut a.hotkey_vk)
            }
        })
    }

    fn action_of(&self, target: RecordTarget) -> Option<HotkeyAction> {
        Some(match target {
            RecordTarget::Cycle => HotkeyAction::CyclePreset,
            RecordTarget::QuickToggle => HotkeyAction::QuickToggle,
            RecordTarget::NewNote => HotkeyAction::NewNote,
            RecordTarget::ToggleNotes => HotkeyAction::ToggleNotes,
            RecordTarget::Preset => {
                HotkeyAction::ApplyPreset(self.editing_preset.as_ref()?.id.clone())
            }
            RecordTarget::App => HotkeyAction::LaunchApp(self.editing_app.as_ref()?.id.clone()),
        })
    }

    /// Why this can't be the shortcut for `target`.
    fn shortcut_problem(&self, target: RecordTarget, mods: u32, vk: u32) -> Option<String> {
        const SHIFT: u32 = 0x0004;
        let function_key = (0x70..=0x87).contains(&vk);
        if mods & !SHIFT == 0 && !function_key {
            return Some(format!(
                "{} alone would stop working everywhere. Add Ctrl, Alt or the Hyper Key.",
                format_vk(vk)
            ));
        }
        let own = self.action_of(target);
        let chord = hotkeys::make_chord_key(mods, vk);
        let used = hotkeys::bindings(&self.cfg).into_iter().find(|b| {
            hotkeys::make_chord_key(b.mods, b.vk) == chord && Some(&b.action) != own.as_ref()
        });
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

    fn capture_hotkey(&mut self, ctx: &egui::Context) {
        let gone = match self.recording_for {
            Some(RecordTarget::Preset) => self.editing_preset.is_none(),
            Some(RecordTarget::App) => self.editing_app.is_none(),
            _ => false,
        };
        let expired = self
            .recording
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(25));
        let away = ctx.input(|i| i.viewport().focused == Some(false));
        if gone || expired || away {
            self.recording_for = None;
        }
        // The tray process pauses its shortcuts meanwhile, so they can be pressed here.
        if self.recording_for != self.recording.map(|(t, _)| t) {
            let on = self.recording_for.is_some();
            ipc::ask_daemon(self.msgs.recording, on as usize, 0);
            self.recording = self.recording_for.map(|t| (t, Instant::now()));
            if on {
                self.status.clear();
            }
        }
        let Some(target) = self.recording_for else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(50));

        let mut captured = None;
        let mut cancel = false;
        // Taken out, so that Space or Tab don't also press a button.
        let events = ctx.input_mut(|i| {
            let (keys, rest) = std::mem::take(&mut i.events)
                .into_iter()
                .partition::<Vec<_>, _>(|e| matches!(e, egui::Event::Key { .. }));
            i.events = rest;
            keys
        });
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
                cancel = true;
                break;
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
        if cancel {
            self.recording_for = None;
            self.status.clear();
            return;
        }
        let Some((mods, vk)) = captured else {
            return;
        };
        if let Some(problem) = self.shortcut_problem(target, mods, vk) {
            self.status = problem;
            return;
        }
        if let Some((m, k)) = self.slot(target) {
            (*m, *k) = (mods, vk);
        }
        self.recording_for = None;
        self.status.clear();
        if !matches!(target, RecordTarget::Preset | RecordTarget::App) {
            self.save_and_reload("Shortcut saved");
        }
    }

    fn shortcut_text(&self, target: RecordTarget, mods: u32, vk: u32) -> String {
        if self.recording_for == Some(target) {
            "Press keys, or Esc".into()
        } else if vk == 0 {
            "Set shortcut".into()
        } else {
            self.cfg.format_hotkey(mods, vk)
        }
    }

    fn shortcut_row(&mut self, ui: &mut egui::Ui, target: RecordTarget, title: &str, detail: &str) {
        let Some((mods, vk)) = self.slot(target).map(|(m, k)| (*m, *k)) else {
            return;
        };
        let text = self.shortcut_text(target, mods, vk);
        let mut clear = false;
        theme::setting_row(ui, title, detail, |ui| {
            if vk != 0 && theme::icon_button(ui, glyph::CLOSE, "Remove shortcut").clicked() {
                clear = true;
            }
            if ui.button(text).clicked() {
                self.recording_for = Some(target);
            }
        });
        if clear {
            if let Some((m, k)) = self.slot(target) {
                (*m, *k) = (0, 0);
            }
            self.save_and_reload("Shortcut removed");
        }
    }

    fn exclude(&mut self, exe: &str) {
        let norm = normalize_exe_name(exe);
        let list = &mut self.cfg.hyper_key_excluded_apps;
        if list.iter().any(|e| e.eq_ignore_ascii_case(&norm)) {
            self.status = format!("{norm} is already in the list");
        } else {
            list.push(norm.clone());
            self.save_and_reload(format!("Off in {norm}"));
        }
    }

    fn pick_app(&mut self, for_shortcut: bool) {
        self.proc_rows = launcher::list_running_apps();
        self.proc_search.clear();
        self.pick_target = for_shortcut;
        self.show_proc_picker = true;
    }
}

impl eframe::App for KeystoneUi {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.refresh_config();
        self.capture_hotkey(ctx);
        if !self.tab.shown(&self.cfg) {
            self.tab = Tab::Settings;
        }
        if self.cfg.keep_awake_until > unix_now() {
            ctx.request_repaint_after(Duration::from_secs(5)); // The time left is shown.
        }

        // Remember window geometry
        ctx.input(|i| {
            let v = i.viewport();
            if v.maximized == Some(true) || v.minimized == Some(true) {
                return;
            }
            if let Some(rect) = v.inner_rect {
                let w = rect.width();
                let h = rect.height();
                if (w - self.cfg.window_width).abs() > 2.0
                    || (h - self.cfg.window_height).abs() > 2.0
                {
                    self.cfg.window_width = w;
                    self.cfg.window_height = h;
                }
            }
        });

        egui::SidePanel::left("sidebar")
            .exact_width(200.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::SIDEBAR_BG)
                    .inner_margin(Margin::symmetric(12, 18)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.image((self.logo.id(), Vec2::splat(26.0)));
                    ui.label(theme::bold("Keystone", 16.0));
                });
                ui.add_space(18.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                for (tab, icon, label) in [
                    (Tab::Monitors, glyph::DISPLAY, "Monitors"),
                    (Tab::HyperKey, glyph::KEYBOARD, "Hyper Key"),
                    (Tab::Apps, glyph::APPS, "App shortcuts"),
                    (Tab::Notes, glyph::NOTE, "Sticky notes"),
                    (Tab::Videos, glyph::DOWNLOAD, "Videos"),
                    (Tab::Tools, glyph::TOOLS, "Tools"),
                    (Tab::Startup, glyph::POWER, "Startup"),
                    (Tab::Settings, glyph::SETTINGS, "Settings"),
                ] {
                    if !tab.shown(&self.cfg) {
                        continue;
                    }
                    if theme::nav_item(ui, icon, label, self.tab == tab).clicked() {
                        if tab == Tab::Startup && self.tab != tab {
                            self.startup.refresh();
                        }
                        if tab == Tab::Videos && self.tab != tab {
                            self.videos = Some(Videos::open(""));
                        }
                        // Only looks while that page is shown.
                        lights::set_on(tab == Tab::Tools, std::ptr::null_mut(), 0);
                        self.speakers.leave();
                        self.tab = tab;
                        self.status.clear();
                        self.undo = None;
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    if self.undo.is_some() && ui.button("Undo").clicked() {
                        if let Some(undo) = self.undo.take() {
                            undo(&mut self.cfg);
                            self.save_and_reload("Restored");
                        }
                    }
                    ui.label(
                        RichText::new(&self.status)
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::WINDOW_BG)
                    .inner_margin(Margin {
                        left: 28,
                        right: 16,
                        top: 24,
                        bottom: 16,
                    }),
            )
            .show(ctx, |ui| {
                // Its lists scroll by themselves.
                if let (Tab::Videos, Some(v)) = (self.tab, &mut self.videos) {
                    let room = ui.available_size();
                    let size = Vec2::new((room.x - 12.0).min(860.0), room.y);
                    ui.allocate_ui(size, |ui| v.page(ui));
                    return;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // A comfortable measure on wide windows, clear of the scroll bar.
                        // The list of what starts has more to say in a line.
                        let most = if self.tab == Tab::Startup {
                            1300.0
                        } else {
                            860.0
                        };
                        ui.set_max_width((ui.available_width() - 12.0).min(most));
                        match self.tab {
                            Tab::Monitors => self.draw_monitors_tab(ui),
                            Tab::HyperKey => self.draw_hyper_tab(ui),
                            Tab::Apps => self.draw_apps_tab(ui),
                            Tab::Notes => self.draw_notes_tab(ui),
                            Tab::Videos => {}
                            Tab::Tools => self.draw_tools_tab(ui),
                            Tab::Startup => {
                                let address = &self.cfg.startup_list_address;
                                if let Some(m) = self.startup.draw(ui, address) {
                                    self.status = m;
                                    self.autostart_on = autostart::is_enabled();
                                }
                            }
                            Tab::Settings => self.draw_settings_tab(ui),
                        }
                    });
            });

        if std::mem::take(&mut self.ask_notes_folder) {
            match super::choose_notes_folder(frame, &self.msgs) {
                Ok(true) => self.status = "Saved".to_string(),
                Ok(false) => {}
                Err(e) => self.status = e,
            }
        }
        self.draw_modals(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Only the window size: the rest was saved when it changed, and the tray
        // or the widget panel may have changed it since.
        if self.recording.is_some() {
            ipc::notify_daemon(self.msgs.recording, 0, 0);
        }
        self.color.finish();
        self.keep_brightness();
        self.startup.finish();
        let (w, h) = (self.cfg.window_width, self.cfg.window_height);
        let _ = AppConfig::update(|c| (c.window_width, c.window_height) = (w, h));
    }
}

impl KeystoneUi {
    fn draw_monitors_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                theme::page_title(ui, "Monitors", "Layouts, brightness and colors.");
            });
            if !self.cfg.has(Feature::Presets) {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Refresh").clicked() {
                    self.refresh_monitors();
                }
                if theme::primary_button(ui, "Save current layout").clicked() {
                    let p = display::capture_preset_from_current(&mut self.cfg, "");
                    self.editing_preset = Some(p);
                }
            });
        });

        ui.add_space(12.0);
        if self.cfg.has(Feature::Presets) {
            self.presets_card(ui);
            ui.add_space(12.0);
            self.monitors_card(ui);
            ui.add_space(12.0);
        }
        if self.cfg.has(Feature::Brightness) {
            self.brightness_card(ui);
            ui.add_space(12.0);
        }
        if self.cfg.has(Feature::Colors) {
            if let Some(m) = self.color.draw(ui, &self.cfg, &self.monitors) {
                self.status = m;
                self.undo = None;
            }
            ui.add_space(12.0);
        }
        if self.cfg.has(Feature::Presets) {
            self.preset_shortcuts(ui);
        }
    }

    fn presets_card(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section(ui, "Presets");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Next preset").clicked() {
                        let r = display::cycle_preset(&mut self.cfg);
                        self.status = r.message;
                        self.monitors = display::get_monitors(&mut self.cfg, false);
                    }
                    if ui.button("New preset").clicked() {
                        let mut p = DisplayPreset::default();
                        for m in &self.monitors {
                            p.set_monitor_state(&m.stable_id, m.is_active);
                        }
                        self.editing_preset = Some(p);
                    }
                });
            });
            ui.add_space(8.0);

            if self.cfg.presets.is_empty() {
                ui.label(
                    RichText::new(
                        "No presets yet. Save your current layout to make the first one.",
                    )
                    .color(theme::TEXT_MUTED),
                );
            } else {
                let mut apply_id: Option<String> = None;
                let mut edit_preset: Option<DisplayPreset> = None;
                let mut delete_id: Option<String> = None;

                for p in &self.cfg.presets {
                    theme::item_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(theme::bold(&p.name, 13.5));
                                    theme::pill(
                                        ui,
                                        &p.counts_summary(),
                                        theme::CYAN,
                                        theme::ACCENT_SOFT,
                                    );
                                    if p.hotkey_vk != 0 {
                                        theme::pill(
                                            ui,
                                            &self
                                                .cfg
                                                .format_hotkey(p.hotkey_modifiers, p.hotkey_vk),
                                            theme::TEXT_SECONDARY,
                                            theme::CARD_HOVER,
                                        );
                                    }
                                });
                                ui.label(
                                    RichText::new(display::build_preset_summary(&self.cfg, p))
                                        .size(11.5)
                                        .color(theme::TEXT_MUTED),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::danger_button(ui, "Delete").clicked() {
                                        delete_id = Some(p.id.clone());
                                    }
                                    if ui.button("Edit").clicked() {
                                        edit_preset = Some(p.clone());
                                    }
                                    if theme::primary_button(ui, "Apply").clicked() {
                                        apply_id = Some(p.id.clone());
                                    }
                                },
                            );
                        });
                    });
                }

                if let Some(id) = apply_id {
                    if let Some(p) = self.cfg.find_preset(&id).cloned() {
                        let r = display::apply_preset(&mut self.cfg, &p);
                        self.status = r.message;
                        self.monitors = display::get_monitors(&mut self.cfg, false);
                    }
                }
                if let Some(p) = edit_preset {
                    self.editing_preset = Some(p);
                }
                if let Some(id) = delete_id {
                    if let Some(i) = self.cfg.presets.iter().position(|p| p.id == id) {
                        let p = self.cfg.presets[i].clone();
                        let startup = self.cfg.startup_preset_id == id;
                        self.cfg.delete_preset(&id);
                        self.deleted(format!("Deleted {}", p.name), move |c| {
                            if startup {
                                c.startup_preset_id = p.id.clone();
                            }
                            c.presets.insert(i.min(c.presets.len()), p);
                        });
                    }
                }
            }
        });
    }

    fn monitors_card(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section(ui, "Your monitors");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Toggle selected").clicked() {
                        let ids = self.cfg.selected_monitor_ids.clone();
                        let r = display::toggle_monitors(&mut self.cfg, &ids);
                        self.status = r.message;
                        self.monitors = display::get_monitors(&mut self.cfg, false);
                    }
                });
            });
            ui.add_space(8.0);

            let mut changed_sel = false;
            let mut forget_id: Option<String> = None;
            if !self.monitors.is_empty() {
                let text = "Tick the monitors that \"Toggle selected\" turns on or off.";
                ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            }

            for m in &self.monitors {
                let mut checked = self.cfg.is_selected(&m.stable_id);
                theme::item_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if theme::checkbox(ui, &mut checked).changed() {
                            self.cfg.set_selected(&m.stable_id, checked);
                            changed_sel = true;
                        }
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(theme::bold(&m.friendly_name, 13.5));
                                if !m.is_connected {
                                    theme::pill(ui, "Offline", theme::TEXT_MUTED, theme::CARD_BG);
                                } else if m.is_active {
                                    theme::pill(
                                        ui,
                                        if m.is_primary { "Primary" } else { "On" },
                                        theme::GREEN,
                                        theme::GREEN_SOFT,
                                    );
                                } else {
                                    theme::pill(ui, "Off", theme::AMBER, theme::AMBER_SOFT);
                                }
                            });
                            ui.label(
                                RichText::new(m.details())
                                    .size(11.5)
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !m.is_connected && ui.button("Forget").clicked() {
                                forget_id = Some(m.stable_id.clone());
                            }
                            if ui.button("Rename").clicked() {
                                self.renaming = Some((
                                    m.stable_id.clone(),
                                    m.hardware_name.clone(),
                                    m.friendly_name.clone(),
                                ));
                            }
                        });
                    });
                });
            }

            if changed_sel {
                self.save_and_reload("Updated quick-toggle monitor selection");
            }
            if let Some(id) = forget_id {
                self.cfg.forget_monitor(&id);
                self.save_and_reload("Forgot offline monitor");
                self.monitors = display::get_monitors(&mut self.cfg, false);
            }
        });
    }

    fn preset_shortcuts(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "Shortcuts and startup");
            self.shortcut_row(
                ui,
                RecordTarget::Cycle,
                "Next preset",
                "Switches between your presets",
            );
            self.shortcut_row(
                ui,
                RecordTarget::QuickToggle,
                "Toggle selected monitors",
                "Turns the ticked monitors on or off",
            );
            let before = self.cfg.startup_preset_id.clone();
            theme::setting_row(ui, "When Keystone starts", "", |ui| {
                let current = self.cfg.find_preset(&before);
                let text = current
                    .map_or("Leave displays alone", |p| &p.name)
                    .to_owned();
                let chosen = &mut self.cfg.startup_preset_id;
                egui::ComboBox::from_id_salt("startup preset")
                    .selected_text(text)
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(chosen, String::new(), "Leave displays alone");
                        for p in &self.cfg.presets {
                            ui.selectable_value(chosen, p.id.clone(), format!("Apply {}", p.name));
                        }
                    });
            });
            if self.cfg.startup_preset_id != before {
                self.save_and_reload("Saved");
            }
        });
    }

    fn draw_hyper_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                theme::page_title(
                    ui,
                    "Hyper Key",
                    "Turn Caps Lock into an extra modifier key.",
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut on = self.cfg.hyper_key_enabled;
                if theme::toggle(ui, &mut on, "Hyper Key").changed() {
                    self.cfg.hyper_key_enabled = on;
                    self.save_and_reload(if on {
                        "Hyper Key is on"
                    } else {
                        "Hyper Key is off"
                    });
                }
            });
        });

        ui.add_space(12.0);

        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let mut changed = false;
            let chord = format!("Sends {}", self.cfg.format_hyper_chord());
            theme::setting_row(ui, "While held", &chord, |ui| {
                // Laid out from the right.
                for (on, label) in [
                    (&mut self.cfg.hyper_key_mod_win, "Win"),
                    (&mut self.cfg.hyper_key_mod_shift, "Shift"),
                    (&mut self.cfg.hyper_key_mod_alt, "Alt"),
                    (&mut self.cfg.hyper_key_mod_ctrl, "Ctrl"),
                ] {
                    let (fg, bg) = if *on {
                        (theme::ON_ACCENT, theme::ACCENT)
                    } else {
                        (theme::TEXT_SECONDARY, theme::INPUT_BG)
                    };
                    let key = egui::Button::new(RichText::new(label).color(fg)).fill(bg);
                    if ui.add(key).clicked() {
                        *on = !*on;
                        changed = true;
                    }
                }
            });
            theme::setting_row(
                ui,
                "More shortcuts",
                "Hold Shift, Ctrl, Alt or Win with it for another set each",
                |_| {},
            );
            theme::setting_row(ui, "When tapped", "", |ui| {
                let options = [
                    ("CapsLock", "Caps Lock"),
                    ("Escape", "Escape"),
                    ("None", "Nothing"),
                ];
                if let Some(v) = theme::segmented(ui, &options, &self.cfg.hyper_key_tap_action) {
                    self.cfg.hyper_key_tap_action = v.to_string();
                    changed = true;
                }
            });
            theme::setting_row(ui, "Tap length", "Holding it longer isn't a tap", |ui| {
                let slider = egui::Slider::new(&mut self.cfg.hyper_key_tap_timeout_ms, 80..=800)
                    .suffix(" ms");
                // Saved on release, not on every step of a drag.
                let r = ui.add(slider);
                changed |= r.drag_stopped() || (r.changed() && !r.dragged());
            });
            changed |= theme::toggle_row(
                ui,
                "Pause in fullscreen",
                "Caps Lock works normally in fullscreen apps and games",
                &mut self.cfg.hyper_key_pause_in_fullscreen,
            );
            if changed {
                self.save_and_reload("Saved");
            }
        });

        ui.add_space(12.0);

        // Exclusions card
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section(ui, "Off in these apps");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("Common games", |ui| {
                        for (label, exe) in COMMON_GAMES {
                            if ui.button(format!("{label} ({exe})")).clicked() {
                                self.exclude(exe);
                                ui.close_menu();
                            }
                        }
                    });
                    if theme::primary_button(ui, "Choose app").clicked() {
                        self.pick_app(false);
                    }
                });
            });
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                let resp = theme::text_field(ui, &mut self.manual_exe, "e.g. cs2.exe", 260.0);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Add").clicked() || enter) && !self.manual_exe.trim().is_empty() {
                    let exe = std::mem::take(&mut self.manual_exe);
                    self.exclude(&exe);
                }
            });

            ui.add_space(8.0);
            let mut remove_idx: Option<usize> = None;
            for (i, exe) in self.cfg.hyper_key_excluded_apps.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(exe);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Remove").clicked() {
                            remove_idx = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove_idx {
                let exe = self.cfg.hyper_key_excluded_apps.remove(i);
                self.deleted(format!("Removed {exe}"), move |c| {
                    let list = &mut c.hyper_key_excluded_apps;
                    list.insert(i.min(list.len()), exe);
                });
            }
        });
    }

    fn draw_apps_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                theme::page_title(
                    ui,
                    "App shortcuts",
                    "Open or switch to anything with a shortcut.",
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::primary_button(ui, "New shortcut").clicked() {
                    self.editing_app = Some(AppShortcut::default());
                }
            });
        });

        ui.add_space(12.0);

        theme::card_frame().show(ui, |ui| {
            if self.cfg.app_shortcuts.is_empty() {
                ui.label(
                    RichText::new(
                        "No shortcuts yet. Add an app, folder or website to open it with a key.",
                    )
                    .color(theme::TEXT_MUTED),
                );
            } else {
                let mut run_item: Option<AppShortcut> = None;
                let mut edit_item: Option<AppShortcut> = None;
                let mut delete_id: Option<String> = None;

                for a in &self.cfg.app_shortcuts {
                    theme::item_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(theme::bold(&a.name, 13.5));
                                    if a.hotkey_vk != 0 {
                                        theme::pill(
                                            ui,
                                            &self
                                                .cfg
                                                .format_hotkey(a.hotkey_modifiers, a.hotkey_vk),
                                            theme::CYAN,
                                            theme::ACCENT_SOFT,
                                        );
                                    }
                                    if !a.focus_if_running {
                                        theme::pill(
                                            ui,
                                            "New window",
                                            theme::TEXT_SECONDARY,
                                            theme::CARD_HOVER,
                                        );
                                    }
                                });
                                // Room for the buttons; hover shows the whole path.
                                ui.set_max_width((ui.available_width() - 240.0).max(120.0));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&a.target)
                                            .size(12.0)
                                            .color(theme::TEXT_MUTED),
                                    )
                                    .truncate(),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::danger_button(ui, "Delete").clicked() {
                                        delete_id = Some(a.id.clone());
                                    }
                                    if ui.button("Edit").clicked() {
                                        edit_item = Some(a.clone());
                                    }
                                    if theme::primary_button(ui, "Launch").clicked() {
                                        run_item = Some(a.clone());
                                    }
                                },
                            );
                        });
                    });
                }

                if let Some(a) = run_item {
                    match launcher::execute_shortcut(&a) {
                        Ok(m) => self.status = m,
                        Err(e) => self.status = e,
                    }
                }
                if let Some(a) = edit_item {
                    self.editing_app = Some(a);
                }
                if let Some(id) = delete_id {
                    if let Some(i) = self.cfg.app_shortcuts.iter().position(|a| a.id == id) {
                        let a = self.cfg.app_shortcuts[i].clone();
                        self.cfg.delete_app(&id);
                        self.deleted(format!("Deleted {}", a.name), move |c| {
                            c.app_shortcuts.insert(i.min(c.app_shortcuts.len()), a);
                        });
                    }
                }
            }
        });
    }

    fn draw_notes_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                theme::page_title(
                    ui,
                    "Sticky notes",
                    "Left-click the tray icon to see them all.",
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::primary_button(ui, "New note").clicked() {
                    ipc::notify_daemon(self.msgs.note_new, 0, 0);
                }
            });
        });
        ui.add_space(12.0);

        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let folder = note_files::folder();
            let detail = match &folder {
                Some(f) if f.is_dir() => f.display().to_string(),
                Some(f) => format!("Can't find {}", f.display()),
                None => "Not chosen yet".to_owned(),
            };
            theme::setting_row(ui, "Save notes in", &detail, |ui| {
                if ui.button("Choose folder").clicked() {
                    self.ask_notes_folder = true;
                }
                if let Some(f) = folder.filter(|f| f.is_dir()) {
                    if ui.button("Open").clicked() {
                        launcher::open_folder(&f);
                    }
                }
            });
            self.shortcut_row(
                ui,
                RecordTarget::NewNote,
                "New note",
                "From anywhere in Windows",
            );
            self.shortcut_row(
                ui,
                RecordTarget::ToggleNotes,
                "Show or hide notes",
                "Clears your desktop without closing them",
            );
        });
        ui.add_space(12.0);

        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section(ui, "Keys inside a note");
            ui.add_space(4.0);
            egui::Grid::new("note keys")
                .num_columns(2)
                .spacing([28.0, 8.0])
                .show(ui, |ui| {
                    for (keys, what) in [
                        ("Ctrl + N", "New note"),
                        ("Ctrl + W", "Take the note off the desktop"),
                        ("Ctrl + L", "Make a line a task, tick it, or turn it back"),
                        ("Ctrl + plus, minus or 0", "Text size"),
                        ("Enter", "Continues a list; on an empty item, ends it"),
                    ] {
                        ui.label(RichText::new(keys).color(theme::TEXT_SECONDARY));
                        ui.label(what);
                        ui.end_row();
                    }
                });
        });
    }

    /// Remembers the levels, and forgets the monitors.
    fn keep_brightness(&mut self) {
        if let Some(mut b) = self.brightness.take() {
            let news = b.finish();
            if !news.is_empty() {
                levels::remember(news);
            }
        }
    }

    fn brightness_card(&mut self, ui: &mut egui::Ui) {
        let (cfg, ctx) = (&self.cfg, ui.ctx().clone());
        let b = self.brightness.get_or_insert_with(|| {
            let list = monitors::connected(|id, own| cfg.get_display_label(id, own));
            Brightness::new(&ctx, list, &levels::load())
        });
        let sound = self.speakers.button(&self.cfg);
        let moon = self.cfg.has(Feature::ScreensOff);
        let card = theme::card_frame().show(ui, |ui| b.show(ui, moon, sound));
        let clicked = card.inner;
        if clicked.screens_off {
            self.start_window("--screens-off");
        }
        if clicked.sound {
            self.cfg.speakers_together = !self.cfg.speakers_together;
            self.save_and_reload("Saved");
        }
    }

    fn start_window(&mut self, arg: &str) {
        if let Err(e) = super::open_window(arg) {
            self.status = format!("Couldn't start: {e}");
        }
    }

    fn draw_tools_tab(&mut self, ui: &mut egui::Ui) {
        theme::page_title(
            ui,
            "Tools",
            "Small helpers, and what uses your microphone, camera and screen right now.",
        );
        ui.add_space(12.0);
        if self.cfg.has(Feature::KeepAwake) {
            self.awake_card(ui);
            ui.add_space(12.0);
        }
        if self.cfg.has(Feature::Clean) {
            theme::card_frame().show(ui, |ui| {
                theme::section(ui, "Clean the keyboard");
                let text =
                "Turns the keyboard off for a while, so you can wipe it. The mouse still works.";
                ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
                if let Some(seconds) = super::clean::choices(ui) {
                    if let Err(e) = super::clean_keyboard(seconds) {
                        self.status = format!("Couldn't start: {e}");
                    }
                }
            });
            ui.add_space(12.0);
        }
        if self.cfg.has(Feature::ScreensOff) {
            theme::card_frame().show(ui, |ui| {
                let detail = "Until you move the mouse or press a key. The PC keeps running";
                theme::setting_row(ui, "Turn off the screens", detail, |ui| {
                    if ui.button("Turn off").clicked() {
                        self.start_window("--screens-off");
                    }
                });
            });
            ui.add_space(12.0);
        }
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section(ui, "In use right now");
            super::panel::in_use(ui, &lights::found());
        });
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    fn awake_card(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let mode = KeepAwakeMode::from_config(&self.cfg);
            ui.horizontal(|ui| {
                theme::section(ui, "Keep Awake");
                if mode != KeepAwakeMode::Off {
                    theme::pill(ui, &mode.status_text(), theme::GREEN, theme::GREEN_SOFT);
                }
            });
            let mut changed = theme::toggle_row(
                ui,
                "Never sleep",
                "Stays on after a restart",
                &mut self.cfg.keep_awake_always_on,
            );
            if changed {
                self.cfg.keep_awake_until = 0;
            }
            theme::setting_row(ui, "Stay awake for a while", "", |ui| {
                for (mins, label) in [
                    (240u64, "4 hours"),
                    (120, "2 hours"),
                    (60, "1 hour"),
                    (30, "30 min"),
                ] {
                    if ui.button(label).clicked() {
                        self.cfg.keep_awake_always_on = false;
                        self.cfg.keep_awake_until = unix_now() + mins * 60;
                        changed = true;
                    }
                }
                if matches!(mode, KeepAwakeMode::Until(_)) && ui.button("Stop").clicked() {
                    self.cfg.keep_awake_until = 0;
                    changed = true;
                }
            });
            let stay_on = self.cfg.keep_awake_keep_screen_on;
            let detail = match stay_on {
                true => "Stay on while Keep Awake is on",
                false => "Sleep while the PC stays awake",
            };
            let mut change = None;
            theme::setting_row(ui, "Monitors", detail, |ui| {
                change = awake_monitors::show(ui, stay_on, screen_timer::get());
            });
            let timer_set = change.is_none_or(|c| c.set_timer());
            if let Some(c) = change.filter(|_| timer_set) {
                c.apply(&mut self.cfg);
                changed = true;
            }
            if changed {
                self.save_and_reload("Saved");
            }
            if !timer_set {
                self.status = "Windows didn't take the new time".to_string();
            }
        });
    }

    fn draw_settings_tab(&mut self, ui: &mut egui::Ui) {
        theme::page_title(ui, "Settings", "What Keystone does, its menus, and sound.");
        ui.add_space(12.0);

        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "App");
            if theme::toggle_row(ui, "Start with Windows", "", &mut self.autostart_on) {
                if autostart::set_enabled(self.autostart_on) {
                    self.status = "Saved".to_string();
                } else {
                    self.autostart_on = !self.autostart_on;
                    self.status = "Couldn't change the startup setting".to_string();
                }
            }
            if theme::toggle_row(
                ui,
                "Notifications",
                "When a timer ends or a shortcut fails",
                &mut self.cfg.show_notifications,
            ) {
                self.save_and_reload("Saved");
            }
            let dir = AppConfig::config_dir();
            theme::setting_row(ui, "Settings folder", &dir.display().to_string(), |ui| {
                if ui.button("Open").clicked() {
                    launcher::open_folder(&dir);
                }
            });
            let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
            theme::setting_row(ui, "Keystone", version, |ui| {
                if theme::danger_button(ui, "Quit").clicked() {
                    ipc::notify_daemon(self.msgs.quit, 0, 0);
                    // Also when the tray isn't running.
                    super::close_windows();
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        ui.add_space(12.0);
        self.menus_card(ui);
        ui.add_space(12.0);
        if self.cfg.has(Feature::Sound) {
            if self.speakers.card(ui, &mut self.cfg) {
                self.save_and_reload("Saved");
            }
            ui.add_space(12.0);
        }
        self.features_card(ui);
        // What is plugged in shows up by itself.
        ui.ctx().request_repaint_after(Duration::from_secs(2));
    }

    /// The menus are arranged where they are used.
    fn menus_card(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "Tray menus");
            let detail = "Choose what it shows, where and how big. The pencil in it does the same";
            for (title, arg) in [("Left click", "--panel"), ("Right click", "--controls")] {
                theme::setting_row(ui, title, detail, |ui| {
                    if ui.button("Edit").clicked() {
                        if let Err(e) = super::open_with(&[arg, "--edit-menu"]) {
                            self.status = format!("Couldn't open it: {e}");
                        }
                    }
                });
            }
        });
    }

    fn features_card(&mut self, ui: &mut egui::Ui) {
        let mut change = None;
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "Features");
            let text = "Turn off what you don't need. It doesn't run then and isn't shown \
                        anywhere, and everything is as it was when you turn it on again.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            for f in Feature::ALL {
                let mut on = self.cfg.has(f);
                if theme::toggle_row(ui, f.name(), f.detail(), &mut on) {
                    change = Some((f, on));
                }
            }
        });
        if let Some((f, on)) = change {
            if f == Feature::Brightness && !on {
                self.keep_brightness();
            }
            self.cfg.set_feature(f, on);
            let state = if on { "on" } else { "off" };
            self.save_and_reload(format!("{} is {state}", f.name()));
        }
    }

    fn draw_modals(&mut self, ctx: &egui::Context) {
        if let Some((id, hardware, mut name)) = self.renaming.take() {
            let mut open = true;
            let (mut save, mut cancel) = (false, false);
            egui::Window::new("Rename monitor")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    let r = theme::text_field(ui, &mut name, &hardware, 280.0);
                    save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.label(
                        RichText::new("Leave it empty to use the monitor's own name.")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        save |= theme::primary_button(ui, "Save").clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                });
            if save {
                let name = name.trim();
                let label = if name == hardware { "" } else { name };
                self.cfg.set_custom_label(&id, &hardware, label);
                self.save_and_reload("Saved");
                self.monitors = display::get_monitors(&mut self.cfg, false);
            } else if open && !cancel {
                self.renaming = Some((id, hardware, name));
            }
        }

        // Process Picker Modal
        if self.show_proc_picker {
            let mut open = true;
            egui::Window::new("Choose an app")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([520.0, 400.0])
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        theme::text_field(ui, &mut self.proc_search, "Search open apps", 340.0);
                        if ui.button("Refresh").clicked() {
                            self.proc_rows = launcher::list_running_apps();
                        }
                    });
                    ui.add_space(6.0);
                    let q = self.proc_search.to_lowercase();
                    let mut picked: Option<RunningProcess> = None;
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            for row in &self.proc_rows {
                                if !q.is_empty()
                                    && !row.exe_name.to_lowercase().contains(&q)
                                    && !row.title.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&row.exe_name).strong());
                                    ui.label(
                                        RichText::new(&row.title)
                                            .size(11.5)
                                            .color(theme::TEXT_MUTED),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("Choose").clicked() {
                                                picked = Some(row.clone());
                                            }
                                        },
                                    );
                                });
                            }
                        });
                    if let Some(row) = picked {
                        if !self.pick_target {
                            self.exclude(&row.exe_name);
                        } else if let Some(app) = &mut self.editing_app {
                            if app.name.trim().is_empty() {
                                let exe = &row.exe_name;
                                app.name = exe.rsplit_once('.').map_or(&**exe, |e| e.0).to_owned();
                            }
                            app.target = row.full_path;
                        }
                        self.show_proc_picker = false;
                    }
                });
            if !open || (self.pick_target && self.editing_app.is_none()) {
                self.show_proc_picker = false;
            }
        }

        // Preset editor
        if let Some(mut preset) = self.editing_preset.take() {
            let mut keep_open = true;
            let mut save = false;
            let mut cancel_preset = false;
            egui::Window::new("Display preset")
                .open(&mut keep_open)
                .collapsible(false)
                .resizable(false)
                .default_width(440.0)
                .show(ctx, |ui| {
                    ui.label("Name");
                    theme::text_field(ui, &mut preset.name, "", 380.0);
                    ui.add_space(6.0);
                    ui.label("Monitors to turn on");
                    for m in &self.monitors {
                        let mut on = preset
                            .find_monitor_state(&m.stable_id)
                            .map(|s| s.enabled)
                            .unwrap_or(m.is_active);
                        if ui.checkbox(&mut on, &m.friendly_name).changed() {
                            preset.set_monitor_state(&m.stable_id, on);
                        }
                    }
                    ui.add_space(6.0);
                    ui.checkbox(
                        &mut preset.include_in_cycle,
                        "Include when switching to the next preset",
                    );
                    ui.checkbox(
                        &mut preset.disable_unlisted,
                        "Turn off monitors that aren't listed here",
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Shortcut");
                        let (mods, vk) = (preset.hotkey_modifiers, preset.hotkey_vk);
                        let text = self.shortcut_text(RecordTarget::Preset, mods, vk);
                        if ui.button(text).clicked() {
                            self.recording_for = Some(RecordTarget::Preset);
                        }
                        if vk != 0 && ui.button("Remove").clicked() {
                            preset.hotkey_modifiers = 0;
                            preset.hotkey_vk = 0;
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, "Save").clicked() {
                            save = true;
                        }
                        if ui.button("Cancel").clicked() {
                            save = false;
                            cancel_preset = true;
                        }
                    });
                });
            if save {
                if preset.name.trim().is_empty() {
                    preset.name = "Preset".into();
                }
                self.cfg.upsert_preset(preset);
                self.save_and_reload("Saved preset");
            } else if keep_open && !cancel_preset {
                self.editing_preset = Some(preset);
            }
        }

        // App Shortcut Editor Modal
        if let Some(mut app) = self.editing_app.take() {
            let mut keep_open = true;
            let mut save = false;
            let mut cancel_app = false;
            let mut pick = false;
            egui::Window::new("App shortcut")
                .open(&mut keep_open)
                .collapsible(false)
                .resizable(false)
                .default_width(480.0)
                .show(ctx, |ui| {
                    ui.label("Name");
                    theme::text_field(ui, &mut app.name, "", 440.0);
                    ui.label("App, folder or website");
                    ui.horizontal(|ui| {
                        let hint = "C:\\... or github.com";
                        theme::text_field(ui, &mut app.target, hint, 240.0);
                        if ui.button("Open apps").clicked() {
                            pick = true;
                        }
                        if ui.button("Browse").clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_file() {
                                app.target = path.to_string_lossy().to_string();
                                if app.name.trim().is_empty() {
                                    app.name = path
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                }
                            }
                        }
                    });
                    ui.label("Arguments (optional)");
                    theme::text_field(ui, &mut app.arguments, "", 440.0);
                    ui.checkbox(
                        &mut app.focus_if_running,
                        "Switch to it if it's already open",
                    );
                    ui.horizontal(|ui| {
                        ui.label("Shortcut");
                        let (mods, vk) = (app.hotkey_modifiers, app.hotkey_vk);
                        let text = self.shortcut_text(RecordTarget::App, mods, vk);
                        if ui.button(text).clicked() {
                            self.recording_for = Some(RecordTarget::App);
                        }
                        if vk != 0 && ui.button("Remove").clicked() {
                            app.hotkey_modifiers = 0;
                            app.hotkey_vk = 0;
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, "Save").clicked() {
                            save = true;
                        }
                        if ui.button("Cancel").clicked() {
                            save = false;
                            cancel_app = true;
                        }
                    });
                });
            if pick {
                self.pick_app(true);
            }
            if save && app.target.trim().is_empty() {
                self.status = "Choose what to open first".into();
                save = false;
            }
            if save {
                if app.name.trim().is_empty() {
                    app.name = app.target.clone();
                }
                self.cfg.upsert_app(app);
                self.save_and_reload("Shortcut saved");
            } else if keep_open && !cancel_app {
                self.editing_app = Some(app);
            }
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
