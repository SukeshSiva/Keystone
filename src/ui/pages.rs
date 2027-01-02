//! The pages of the main window that aren't about one of the tools.

use super::shell::{Place, Shell};
use super::theme::{self, glyph};
use crate::config::{AppConfig, PluginShortcut};
use crate::core::hotkeys::HotkeyAction;
use crate::core::plugins::{self, Kind, Plugin};
use crate::core::{autostart, launcher};
use crate::ipc;
use crate::tools::{self, Group, Page};
use eframe::egui::{self, CornerRadius, FontId, RichText, Sense, Vec2};
use serde_json::{Map, Value};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    let text = RichText::new(text).size(12.0);
    ui.label(text.color(theme::TEXT_MUTED));
}

// ---- Everything at a glance ----

pub struct AllTools;

struct Card {
    at: Place,
    icon: String,
    name: String,
    detail: String,
    /// Whether it does something all the time.
    background: bool,
}

impl Page for AllTools {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        for g in Group::ALL {
            let of_group = tools::ALL.iter().filter(|t| t.group == g);
            let card = |t: &&tools::Tool| Card {
                at: Place::Tool(t.id),
                icon: t.icon.to_owned(),
                name: t.name.to_owned(),
                detail: t.detail.to_owned(),
                background: t.background,
            };
            cards(ui, shell, g.name(), &of_group.map(card).collect::<Vec<_>>());
        }
        let card = |p: &Plugin| Card {
            at: Place::Plugin(p.id.clone()),
            icon: p.icon(),
            name: p.name().to_owned(),
            detail: p.problem.clone().unwrap_or(p.about.description.clone()),
            background: p.about.background,
        };
        let mut own: Vec<Card> = shell.plugins.iter().map(card).collect();
        own.push(Card {
            at: Place::Plugins,
            icon: glyph::ADD.to_owned(),
            name: "Get plugins".to_owned(),
            detail: "Add tools that others made, or make your own".to_owned(),
            background: false,
        });
        cards(ui, shell, "Plugins", &own);
    }

    fn width(&self) -> f32 {
        1100.0
    }
}

fn cards(ui: &mut egui::Ui, shell: &mut Shell, title: &str, list: &[Card]) {
    const GAP: f32 = 10.0;
    const HEIGHT: f32 = 90.0;
    theme::section(ui, title);
    ui.add_space(2.0);
    let width = ui.available_width();
    let columns = ((width + GAP) / (222.0 + GAP)).floor().max(1.0);
    let size = Vec2::new((width + GAP) / columns - GAP, HEIGHT);
    for row in list.chunks(columns as usize) {
        let (area, _) = ui.allocate_exact_size(Vec2::new(width, HEIGHT), Sense::hover());
        for (i, c) in row.iter().enumerate() {
            let at = area.min + Vec2::new(i as f32 * (size.x + GAP), 0.0);
            card(ui, shell, egui::Rect::from_min_size(at, size), c);
        }
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }
    ui.add_space(10.0);
}

fn card(ui: &mut egui::Ui, shell: &mut Shell, rect: egui::Rect, c: &Card) {
    let id = ui.id().with(("tool", &c.name));
    let resp = ui.interact(rect, id, Sense::click());
    let hover = resp.hovered() || resp.has_focus();
    let fill = if hover {
        theme::CARD_HOVER
    } else {
        theme::CARD_BG
    };
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    let mut on = shell.is_on(&c.at);
    let inner = rect.shrink2(Vec2::new(14.0, 12.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(id));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut child;
    let strong = match on {
        true => theme::TEXT_PRIMARY,
        false => theme::TEXT_MUTED,
    };
    ui.spacing_mut().item_spacing.y = 5.0;
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        let icon = RichText::new(&c.icon).font(FontId::new(16.0, theme::icons()));
        ui.add(egui::Label::new(icon.color(strong)).selectable(false));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let switches = matches!(c.at, Place::Tool(_) | Place::Plugin(_));
            if switches && theme::toggle(ui, &mut on, &c.name).changed() {
                match &c.at {
                    // Its page tells what it is and what it may do first.
                    Place::Plugin(_) if on => shell.go = Some(c.at.clone()),
                    _ => shell.switch(&c.at, on),
                }
            }
            if c.background && on {
                let dot = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot.0.center(), 3.0, theme::GREEN);
                dot.1
                    .on_hover_text("Works in the background while it is on");
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let name = theme::bold(&c.name, 13.5).color(strong);
                ui.add(egui::Label::new(name).truncate().selectable(false));
            });
        });
    });
    let detail = RichText::new(&c.detail).size(12.0).color(theme::TEXT_MUTED);
    ui.add(egui::Label::new(detail).selectable(false));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.name));
    if resp.clicked() {
        shell.go = Some(c.at.clone());
    }
}

// ---- Keystone itself ----

pub struct Settings {
    autostart: bool,
}

impl Settings {
    pub fn open() -> Self {
        Self {
            autostart: autostart::is_enabled(),
        }
    }
}

impl Page for Settings {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "App");
            if theme::toggle_row(ui, "Start with Windows", "", &mut self.autostart) {
                if autostart::set_enabled(self.autostart) {
                    shell.say("Saved");
                } else {
                    self.autostart = !self.autostart;
                    shell.say("Couldn't change the startup setting");
                }
            }
            if theme::toggle_row(
                ui,
                "Notifications",
                "When a timer ends, a shortcut fails or a plugin has something to say",
                &mut shell.cfg.show_notifications,
            ) {
                shell.save("Saved");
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
                    ipc::notify_daemon(shell.msgs.quit, 0, 0);
                    // Also when the tray isn't running.
                    super::close_windows();
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        ui.add_space(12.0);
        // The menus are arranged where they are used.
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "Tray menus");
            let detail = "Choose what it shows, where and how big. The pencil in it does the same";
            for (title, arg) in [("Left click", "--panel"), ("Right click", "--controls")] {
                theme::setting_row(ui, title, detail, |ui| {
                    if ui.button("Edit").clicked() {
                        if let Err(e) = super::open_with(&[arg, "--edit-menu"]) {
                            shell.say(format!("Couldn't open it: {e}"));
                        }
                    }
                });
            }
        });
    }
}

// ---- Plugins ----

const TRUST: &str = "A plugin is a program that someone made. It can do everything you can do on \
                     this PC, so only turn on those you trust.";

pub struct Plugins;

impl Page for Plugins {
    fn header(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        if theme::primary_button(ui, "Add from folder").clicked() {
            let title = "Choose the folder with the plugin.json";
            if let Some(from) = rfd::FileDialog::new().set_title(title).pick_folder() {
                match plugins::add(&from) {
                    Ok(id) => {
                        shell.plugins = plugins::all();
                        shell.go = Some(Place::Plugin(id));
                    }
                    Err(e) => shell.say(e),
                }
            }
        }
        if ui.button("Refresh").clicked() {
            shell.plugins = plugins::all();
            shell.say(format!("Found {}", shell.plugins.len()));
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section(ui, "Your plugins");
            muted(ui, TRUST);
            ui.add_space(4.0);
            if shell.plugins.is_empty() {
                let text = "None yet. Get one from GitHub, or make your own.";
                ui.label(RichText::new(text).color(theme::TEXT_SECONDARY));
            }
            for p in shell.plugins.clone() {
                let at = Place::Plugin(p.id.clone());
                theme::item_frame().show(ui, |ui| {
                    let detail = p.problem.as_ref().unwrap_or(&p.about.description);
                    theme::setting_row(ui, p.name(), detail, |ui| {
                        let mut on = shell.is_on(&at);
                        if theme::toggle(ui, &mut on, p.name()).changed() {
                            shell.switch(&at, on);
                        }
                        if ui.button("Open").clicked() {
                            shell.go = Some(at);
                        }
                    });
                });
            }
        });
        ui.add_space(12.0);
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "Get more");
            let detail = "Download one, unpack it, and add its folder here";
            theme::setting_row(ui, "Find plugins on GitHub", detail, |ui| {
                if ui.button("Open GitHub").clicked() {
                    launcher::open_link(plugins::FIND);
                }
            });
            let detail = "Any language works. This starts you off with a small one that runs";
            theme::setting_row(ui, "Make your own", detail, |ui| {
                if ui.button("Create").clicked() {
                    match plugins::make_new() {
                        Ok(id) => {
                            shell.plugins = plugins::all();
                            launcher::open_folder(&plugins::folder().join(&id));
                            shell.go = Some(Place::Plugin(id));
                        }
                        Err(e) => shell.say(format!("Couldn't make it: {e}")),
                    }
                }
                if ui.button("Read the guide").clicked() {
                    launcher::open_link(plugins::GUIDE);
                }
            });
            let dir = plugins::folder();
            theme::setting_row(ui, "Plugins folder", &dir.display().to_string(), |ui| {
                if ui.button("Open").clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    launcher::open_folder(&dir);
                }
            });
        });
    }
}

/// What to know before a plugin is turned on.
pub fn before_on(ui: &mut egui::Ui, shell: &Shell, id: &str) {
    let Some(p) = shell.plugins.iter().find(|p| p.id == id) else {
        return;
    };
    if let Some(problem) = &p.problem {
        ui.label(RichText::new(problem).color(theme::RED));
        return;
    }
    ui.label(RichText::new(TRUST).color(theme::TEXT_SECONDARY));
    let by = match p.about.author.trim() {
        "" => "It doesn't say who made it".to_owned(),
        name => format!("It says it was made by {name}"),
    };
    let when = match p.about.background {
        true => "runs all the time while it is on",
        false => "only runs when you use it",
    };
    muted(ui, format!("{by}. It starts \"{}\" and {when}.", p.runs()));
}

/// The page of one plugin that is on. Keystone draws it, from its `plugin.json`.
pub struct PluginPage {
    plugin: Option<Plugin>,
    values: Map<String, Value>,
    /// An action that is at work, by its name.
    running: Option<(String, Receiver<Result<String, String>>)>,
    status: Option<String>,
    looked: Option<Instant>,
    removing: bool,
    /// Something was changed that isn't saved yet.
    unsaved: bool,
}

impl PluginPage {
    pub fn open(id: &str) -> Self {
        let plugin = plugins::find(id);
        let values = plugin.as_ref().map(Plugin::settings).unwrap_or_default();
        Self {
            plugin,
            values,
            running: None,
            status: None,
            looked: None,
            removing: false,
            unsaved: false,
        }
    }

    fn actions(&mut self, ui: &mut egui::Ui, shell: &mut Shell, p: &Plugin) {
        for a in &p.about.actions {
            let slot = |c: &mut AppConfig| -> usize {
                let own = |s: &PluginShortcut| s.plugin == p.id && s.action == a.id;
                let found = c.plugin_shortcuts.iter().position(own);
                found.unwrap_or_else(|| {
                    c.plugin_shortcuts.push(PluginShortcut {
                        plugin: p.id.clone(),
                        action: a.id.clone(),
                        ..Default::default()
                    });
                    c.plugin_shortcuts.len() - 1
                })
            };
            theme::item_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    let busy = self.running.is_some();
                    let run = ui.add_enabled_ui(!busy, |ui| theme::primary_button(ui, "Run"));
                    if run.inner.clicked() {
                        let (tx, rx) = channel();
                        let (p, id) = (p.clone(), a.id.clone());
                        std::thread::spawn(move || tx.send(p.act(&id)));
                        self.running = Some((a.name.clone(), rx));
                        shell.say(format!("{}...", a.name));
                    }
                    ui.vertical(|ui| {
                        let own = HotkeyAction::Plugin(p.id.clone(), a.id.clone());
                        shell.shortcut_row(ui, own, &a.name, &a.description, |c| {
                            let i = slot(c);
                            let s = &mut c.plugin_shortcuts[i];
                            (&mut s.modifiers, &mut s.vk)
                        });
                    });
                });
            });
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, shell: &mut Shell, p: &Plugin) {
        let mut changed = false;
        for s in &p.about.settings {
            let Some(v) = self.values.get_mut(&s.key) else {
                continue;
            };
            theme::setting_row(ui, &s.name, &s.description, |ui| match s.kind {
                Kind::Toggle => {
                    let mut on = v.as_bool().unwrap_or_default();
                    if theme::toggle(ui, &mut on, &s.name).changed() {
                        *v = Value::from(on);
                        (changed, self.unsaved) = (true, true);
                    }
                }
                Kind::Text => {
                    let mut text = v.as_str().unwrap_or_default().to_owned();
                    let r = theme::text_field(ui, &mut text, "", 220.0);
                    if r.changed() {
                        *v = Value::from(text);
                        self.unsaved = true;
                    }
                    // Not on every letter, as it can start again with each change.
                    changed |= r.lost_focus();
                }
                Kind::Number => {
                    let mut n = v.as_f64().unwrap_or_default();
                    let r = match s.min < s.max {
                        true => ui.add(egui::Slider::new(&mut n, s.min..=s.max)),
                        false => ui.add(egui::DragValue::new(&mut n)),
                    };
                    if r.changed() {
                        *v = Value::from(n);
                        self.unsaved = true;
                    }
                    changed |= r.drag_stopped() || r.lost_focus();
                }
                Kind::Choice => {
                    let now = v.as_str().unwrap_or_default().to_owned();
                    theme::dropdown(ui, &s.key, &now, (200.0, 300.0), |ui| {
                        for o in &s.options {
                            if ui.selectable_label(*o == now, o).clicked() {
                                *v = Value::from(o.as_str());
                                (changed, self.unsaved) = (true, true);
                            }
                        }
                    });
                }
            });
        }
        if changed && self.unsaved {
            self.store(shell, p);
        }
    }

    fn store(&mut self, shell: &mut Shell, p: &Plugin) {
        match p.save_settings(&self.values) {
            Ok(()) => {
                self.unsaved = false;
                shell.say("Saved");
                // One that runs in the background gets to see it.
                ipc::notify_daemon(shell.msgs.reload, 0, 0);
            }
            Err(e) => shell.say(format!("Couldn't save: {e}")),
        }
    }
}

impl Page for PluginPage {
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        let Some(p) = self.plugin.clone() else { return };
        if let Some(problem) = &p.problem {
            ui.label(RichText::new(problem).color(theme::RED));
        }
        if let Some((name, answer)) = &self.running {
            if let Ok(r) = answer.try_recv() {
                shell.say(match r {
                    Ok(text) if text.is_empty() => format!("{name}: done"),
                    Ok(text) => text,
                    Err(e) => format!("{name}: {e}"),
                });
                self.running = None;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self
            .looked
            .is_none_or(|at| at.elapsed() > Duration::from_secs(1))
        {
            self.looked = Some(Instant::now());
            self.status = p.status();
        }
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        if let Some(status) = &self.status {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(status);
            });
            ui.add_space(12.0);
        }
        if !p.about.actions.is_empty() {
            theme::card_frame().show(ui, |ui| {
                theme::section(ui, "Actions");
                muted(
                    ui,
                    "Also with a shortcut, or from the tray menus with the Plugins widget.",
                );
                self.actions(ui, shell, &p);
            });
            ui.add_space(12.0);
        }
        if !p.about.settings.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 14.0;
                theme::section(ui, "Settings");
                self.settings(ui, shell, &p);
            });
            ui.add_space(12.0);
        }
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            theme::section(ui, "About");
            let mut about = vec![];
            if !p.about.author.is_empty() {
                about.push(format!("By {}", p.about.author));
            }
            if !p.about.version.is_empty() {
                about.push(format!("Version {}", p.about.version));
            }
            about.push(format!("Starts \"{}\"", p.runs()));
            let site = &p.about.website;
            theme::setting_row(ui, p.name(), &about.join(". "), |ui| {
                // Nothing but a page, whatever the plugin says.
                if site.starts_with("https://") && ui.button("Website").clicked() {
                    launcher::open_link(site);
                }
            });
            theme::setting_row(ui, "Its files", &p.folder.display().to_string(), |ui| {
                if theme::danger_button(ui, "Remove").clicked() {
                    self.removing = true;
                }
                if ui.button("Open").clicked() {
                    launcher::open_folder(&p.folder);
                }
            });
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context, shell: &mut Shell) {
        let Some(p) = self.plugin.as_ref().filter(|_| self.removing) else {
            return;
        };
        let (mut open, mut done) = (true, false);
        egui::Window::new(format!("Remove {}?", p.name()))
            .id(egui::Id::new("remove plugin"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("Its folder goes to the Recycle Bin. Its settings are kept.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    done = ui.button("Cancel").clicked();
                    if theme::danger_button(ui, "Remove").clicked() {
                        done = true;
                        shell.switch(&Place::Plugin(p.id.clone()), false);
                        // The tray process ends it first, or its files would be in use.
                        ipc::ask_daemon(shell.msgs.reload, 0, 0);
                        let gone = launcher::recycle(&p.folder);
                        shell.plugins = plugins::all();
                        shell.say(match gone {
                            true => format!("{} is in the Recycle Bin", p.name()),
                            false => "Couldn't remove it. Is a file of it open?".into(),
                        });
                    }
                });
            });
        self.removing = open && !done;
    }

    fn leave(&mut self, shell: &mut Shell) {
        // What was typed last, when the window is closed right after.
        if let Some(p) = self.plugin.clone().filter(|_| self.unsaved) {
            self.store(shell, &p);
        }
    }
}
