//! The main window: everything Keystone can do is in the sidebar, and can be found there.
//! What a page looks like is up to the tool, in `crate::tools`.

use super::pages;
use super::shell::{Place, Shell};
use crate::config::AppConfig;
use crate::core::plugins;
use crate::ipc::Messages;
use crate::tools::{self, Group, Page};
use crate::ui::theme::{self, glyph};
use eframe::egui::{self, Margin, RichText, Vec2};
use std::time::Duration;

/// What people may search for to get to the settings.
const SETTINGS_WORDS: &str =
    "start with windows notifications folder version quit tray menus edit left right click";

/// And to the plugins.
const PLUGINS_WORDS: &str = "get add more make your own github extensions";

pub struct KeystoneUi {
    logo: egui::TextureHandle,
    shell: Shell,
    at: Place,
    /// What is shown, and whether it is on. An off one has no page.
    opened: Option<(Place, bool)>,
    page: Option<Box<dyn Page>>,
    search: String,
    had_focus: bool,
}

/// One line of the sidebar.
struct Entry {
    at: Place,
    icon: String,
    name: String,
    on: bool,
}

impl KeystoneUi {
    pub fn new(ctx: &egui::Context, cfg: AppConfig, msgs: Messages) -> Self {
        Self {
            logo: theme::logo(ctx),
            shell: Shell::new(cfg, msgs),
            at: Place::All,
            opened: None,
            page: None,
            search: String::new(),
            had_focus: true,
        }
    }

    fn remember_size(&mut self, ctx: &egui::Context) {
        let cfg = &mut self.shell.cfg;
        ctx.input(|i| {
            let v = i.viewport();
            if v.maximized == Some(true) || v.minimized == Some(true) {
                return;
            }
            if let Some(size) = v.inner_rect.map(|r| r.size()) {
                let (w, h) = (cfg.window_width, cfg.window_height);
                if (size.x - w).abs() > 2.0 || (size.y - h).abs() > 2.0 {
                    (cfg.window_width, cfg.window_height) = (size.x, size.y);
                }
            }
        });
    }

    /// Makes the page that is to be shown and lets go of the one before, with all it had.
    fn open_page(&mut self) {
        if let Some(to) = self.shell.go.take() {
            self.at = to;
        }
        if let Place::Plugin(id) = &self.at {
            if !self.shell.plugins.iter().any(|p| p.id == *id) {
                self.at = Place::Plugins; // It was removed.
            }
        }
        let wanted = (self.at.clone(), self.shell.is_on(&self.at));
        if self.opened.as_ref() == Some(&wanted) {
            return;
        }
        if let Some(mut page) = self.page.take() {
            page.leave(&mut self.shell);
        }
        if self.opened.as_ref().is_none_or(|(at, _)| *at != self.at) {
            self.shell.leave_page();
        }
        self.page = wanted.1.then(|| match &self.at {
            Place::All => Box::new(pages::AllTools) as Box<dyn Page>,
            Place::Tool(f) => (tools::tool(*f).page)(),
            Place::Plugins => Box::new(pages::Plugins),
            Place::Plugin(id) => Box::new(pages::PluginPage::open(id)),
            Place::Settings => Box::new(pages::Settings::open()),
        });
        self.opened = Some(wanted);
    }

    /// What fits the search, in the order of the sidebar, with a title for each group.
    fn entries(&self) -> Vec<(Option<&'static str>, Vec<Entry>)> {
        let fits = |name: &str, detail: &str, words: &str| {
            tools::matches(&self.search, name, detail, words)
        };
        let fixed = |at, icon: &str, name: &str| Entry {
            at,
            icon: icon.to_owned(),
            name: name.to_owned(),
            on: true,
        };
        let mut list = Vec::new();
        if fits("All tools", "", "features overview turn on off") {
            let all = fixed(Place::All, glyph::TOOLS, "All tools");
            list.push((None, vec![all]));
        }
        for g in Group::ALL {
            let of_group = tools::ALL.iter().filter(|t| t.group == g);
            let found = of_group.filter(|t| fits(t.name, t.detail, t.words));
            let entry = |t: &&tools::Tool| Entry {
                on: self.shell.cfg.has(t.id),
                ..fixed(Place::Tool(t.id), t.icon, t.name)
            };
            list.push((Some(g.name()), found.map(entry).collect()));
        }
        let mut own = Vec::new();
        for p in &self.shell.plugins {
            let words = format!("{} {} plugin", p.about.keywords.join(" "), p.about.author);
            if fits(p.name(), &p.about.description, &words) {
                own.push(Entry {
                    on: self.shell.cfg.has_plugin(&p.id),
                    ..fixed(Place::Plugin(p.id.clone()), &p.icon(), p.name())
                });
            }
        }
        list.push((Some("Plugins"), own));
        list.retain(|(_, entries)| !entries.is_empty());
        list
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.image((self.logo.id(), Vec2::splat(26.0)));
            ui.label(theme::bold("Keystone", 16.0));
        });
        ui.add_space(10.0);
        let find = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
        let width = ui.available_width() - 20.0;
        let field = theme::text_field(ui, &mut self.search, "Search  (Ctrl + F)", width);
        if find {
            field.request_focus();
        }
        let (enter, escape) = ui.input(|i| {
            let pressed = |key| i.key_pressed(key);
            (pressed(egui::Key::Enter), pressed(egui::Key::Escape))
        });
        let list = self.entries();
        let searching = !self.search.trim().is_empty();
        // Always in view, as the list can be longer than the window.
        let fixed = [
            (Place::Settings, glyph::SETTINGS, "Settings", SETTINGS_WORDS),
            (Place::Plugins, glyph::PLUGIN, "Plugins", PLUGINS_WORDS),
        ];
        let fixed = fixed.map(|f| (tools::matches(&self.search, f.2, "", f.3), f));
        let mut go = None;
        if field.lost_focus() && enter && searching {
            let first = list.first().and_then(|(_, e)| e.first());
            let other = fixed.iter().find(|(fits, _)| *fits);
            go = first.map(|e| &e.at).or(other.map(|(_, f)| &f.0)).cloned();
        }
        if escape && (field.lost_focus() || field.has_focus()) {
            self.search.clear();
        }
        ui.add_space(4.0);

        // The bottom first, as the list gets the room that is left.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (_, (to, icon, name, _)) in fixed.iter().filter(|(fits, _)| *fits) {
                if theme::nav_item(ui, icon, name, self.at == *to, true).clicked() {
                    go = Some(to.clone());
                }
            }
            // Above them, so that they don't move away from the pointer.
            ui.add_space(4.0);
            if self.shell.can_undo() && ui.button("Undo").clicked() {
                self.shell.undo();
            }
            if !self.shell.status.is_empty() {
                let status = RichText::new(&self.shell.status).size(12.0);
                ui.label(status.color(theme::TEXT_SECONDARY));
            }
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if list.is_empty() && !fixed.iter().any(|(fits, _)| *fits) {
                            let text = RichText::new("Nothing found").size(12.5);
                            ui.label(text.color(theme::TEXT_MUTED));
                        }
                        for (title, entries) in &list {
                            if let Some(title) = title {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(6.0);
                                    let text = RichText::new(*title).size(11.5);
                                    ui.label(text.color(theme::TEXT_MUTED));
                                });
                            }
                            for e in entries {
                                let here = self.at == e.at;
                                if theme::nav_item(ui, &e.icon, &e.name, here, e.on).clicked() {
                                    go = Some(e.at.clone());
                                }
                            }
                        }
                    });
            });
        });
        if let Some(to) = go {
            self.at = to;
        }
    }

    /// The title, the buttons of the page and the switch, which are the same everywhere.
    fn header(&mut self, ui: &mut egui::Ui) {
        let (name, detail) = match &self.at {
            Place::All => (
                "All tools".to_owned(),
                "Turn off what you don't need. It doesn't run then, and isn't loaded.".to_owned(),
            ),
            Place::Tool(f) => (f.name().to_owned(), f.detail().to_owned()),
            Place::Plugins => (
                "Plugins".to_owned(),
                "Tools that others made, or you.".to_owned(),
            ),
            Place::Plugin(id) => {
                let p = self.shell.plugins.iter().find(|p| p.id == *id);
                p.map(|p| (p.name().to_owned(), p.about.description.clone()))
                    .unwrap_or_default()
            }
            Place::Settings => (
                "Settings".to_owned(),
                "For Keystone itself. Each tool has its own on its page.".to_owned(),
            ),
        };
        let mut on = self.shell.is_on(&self.at);
        let switches = matches!(self.at, Place::Tool(_) | Place::Plugin(_));
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.label(theme::bold(&name, 24.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if switches && theme::toggle(ui, &mut on, &name).changed() {
                    self.shell.switch(&self.at, on);
                }
                if let Some(page) = &mut self.page {
                    if switches {
                        ui.add_space(6.0);
                    }
                    page.header(ui, &mut self.shell);
                }
            });
        });
        if !detail.is_empty() {
            ui.label(RichText::new(detail).color(theme::TEXT_SECONDARY));
        }
        ui.add_space(12.0);
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        if let Some(page) = &mut self.page {
            return page.draw(ui, &mut self.shell);
        }
        // Turned off: nothing of it is there, so this stands in for it.
        let at = self.at.clone();
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section(ui, "This is off");
            match &at {
                Place::Plugin(id) => pages::before_on(ui, &self.shell, id),
                _ => {
                    let text = "None of it runs or is loaded, and it isn't in the tray menus. \
                                Its settings are kept for when you turn it on again.";
                    ui.label(RichText::new(text).color(theme::TEXT_SECONDARY));
                }
            }
            ui.add_space(6.0);
            if theme::primary_button(ui, "Turn on").clicked() {
                self.shell.switch(&at, true);
            }
        });
    }
}

impl eframe::App for KeystoneUi {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.shell.refresh_config();
        self.shell.record(ctx);
        self.remember_size(ctx);
        // Plugins are often changed in another window.
        let focus = ctx.input(|i| i.viewport().focused != Some(false));
        if focus && !self.had_focus {
            self.shell.plugins = plugins::all();
        }
        self.had_focus = focus;

        egui::SidePanel::left("sidebar")
            .exact_width(216.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::SIDEBAR_BG)
                    .inner_margin(Margin {
                        left: 12,
                        right: 8,
                        top: 18,
                        bottom: 12,
                    }),
            )
            .show(ctx, |ui| self.sidebar(ui));
        self.open_page();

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
                // A comfortable measure on wide windows, clear of the scroll bar.
                let most = self.page.as_ref().map_or(860.0, |p| p.width());
                let width = (ui.available_width() - 12.0).min(most);
                if self.page.as_ref().is_some_and(|p| !p.scrolls()) {
                    let size = Vec2::new(width, ui.available_height());
                    ui.allocate_ui(size, |ui| {
                        self.header(ui);
                        self.body(ui);
                    });
                    return;
                }
                egui::ScrollArea::vertical()
                    // Each page starts at its top.
                    .id_salt(format!("{:?}", self.at))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(width);
                        self.header(ui);
                        self.body(ui);
                    });
            });

        if std::mem::take(&mut self.shell.ask_notes_folder) {
            match super::choose_notes_folder(frame, &self.shell.msgs) {
                Ok(true) => self.shell.say("Saved"),
                Ok(false) => {}
                Err(e) => self.shell.say(e),
            }
        }
        self.shell.dialogs(ctx);
        if let Some(page) = &mut self.page {
            page.dialogs(ctx, &mut self.shell);
        }
        // A switch or a link on a page shows what it did right away.
        if self.shell.go.is_some() {
            ctx.request_repaint_after(Duration::ZERO);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(mut page) = self.page.take() {
            page.leave(&mut self.shell);
        }
        self.shell.close();
        // Only the window size: the rest was saved when it changed, and the tray
        // or the widget panel may have changed it since.
        let (w, h) = (self.shell.cfg.window_width, self.shell.cfg.window_height);
        let _ = AppConfig::update(|c| (c.window_width, c.window_height) = (w, h));
    }
}
