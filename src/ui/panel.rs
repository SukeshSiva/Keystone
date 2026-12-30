//! The two flyouts of the tray icon: sticky notes and brightness on a left click,
//! controls on a right click. They share one size and place.

use super::note_text;
use crate::color::{levels, monitors};
use crate::config::{unix_now, AppConfig};
use crate::core::keep_awake::KeepAwakeMode;
use crate::core::{display, launcher};
use crate::glass;
use crate::ipc::{self, Messages};
use crate::note_files;
use crate::notes::{self, Note};
use crate::ui::brightness::Brightness;
use crate::ui::theme::{self, glyph};
use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Sense, Vec2};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetCursorPos, GetWindowRect, GetWindowThreadProcessId,
    SetForegroundWindow, SetWindowPos, SWP_NOSIZE, SWP_NOZORDER,
};

pub const SIZE: [f32; 2] = [360.0, 540.0];

pub fn title(controls: bool) -> &'static str {
    if controls {
        "Keystone controls"
    } else {
        "Keystone notes"
    }
}

pub struct Panel {
    controls: bool,
    cfg: AppConfig,
    msgs: Messages,
    logo: egui::TextureHandle,
    notes: Vec<Note>,
    notes_seen: Option<SystemTime>,
    cfg_seen: Option<SystemTime>,
    placed: Option<Instant>,
    had_focus: bool,
    closing: bool,
    error: Option<String>,
    /// Where the notes are saved, once the user has said so.
    folder: Option<PathBuf>,
    ask_folder: bool,
    /// The note open in the panel, its text, and when that was changed but not saved.
    reading: Option<u32>,
    draft: String,
    unsaved: Option<Instant>,
    show_archive: bool,
    search: String,
    undo: Option<Undo>,
    /// Only next to the notes, so that the controls leave the monitors alone.
    brightness: Option<Brightness>,
}

struct Undo {
    label: &'static str,
    id: u32,
    cmd: isize,
    at: Instant,
}

/// What can be done with a note from the panel.
#[derive(Clone, Copy)]
enum Action {
    Read,
    PopOut,
    Copy,
    Command(isize),
}

impl Panel {
    pub fn new(ctx: &egui::Context, msgs: Messages, controls: bool) -> Self {
        let (cfg, _) = AppConfig::load();
        let brightness = (!controls).then(|| {
            let list = monitors::connected(|id, own| cfg.get_display_label(id, own));
            Brightness::new(ctx, list, &levels::load())
        });
        let mut panel = Self {
            controls,
            cfg,
            msgs,
            logo: theme::logo(ctx),
            notes: Vec::new(),
            notes_seen: None,
            cfg_seen: AppConfig::saved_at(),
            placed: None,
            had_focus: false,
            closing: false,
            error: None,
            folder: note_files::folder(),
            ask_folder: false,
            reading: None,
            draft: String::new(),
            unsaved: None,
            show_archive: false,
            search: String::new(),
            undo: None,
            brightness,
        };
        panel.refresh_notes();
        panel
    }

    fn refresh_notes(&mut self) {
        let modified = std::fs::metadata(notes::path())
            .and_then(|m| m.modified())
            .ok();
        if modified == self.notes_seen && modified.is_some() {
            return;
        }
        if let Some(mut list) = notes::read() {
            let reading = self.reading;
            list.retain(|n| !n.text.trim().is_empty() || n.open || reading == Some(n.id));
            list.sort_by_key(|n| std::cmp::Reverse(n.updated));
            self.notes = list;
            self.notes_seen = modified;
        }
    }

    fn refresh_config(&mut self) {
        let saved = AppConfig::saved_at();
        if saved != self.cfg_seen {
            if let Ok(Some(cfg)) = AppConfig::read() {
                self.cfg = cfg;
                self.cfg_seen = saved;
            }
        }
    }

    /// Sends text typed here to the tray process.
    fn save_draft(&mut self) {
        let (Some(id), true) = (self.reading, self.unsaved.is_some()) else {
            return;
        };
        if ipc::send_note_text(id, &self.draft) {
            self.unsaved = None;
            self.notes_seen = None;
            self.refresh_notes();
        } else {
            self.unsaved = Some(Instant::now()); // Tried again shortly.
            self.error = Some("Couldn't save. Is Keystone still running in the tray?".into());
        }
    }

    fn stop_reading(&mut self) {
        self.save_draft();
        if self.unsaved.is_some() {
            return; // Not saved: stay, so the text isn't lost.
        }
        let Some(id) = self.reading.take() else {
            return;
        };
        let note = self.notes.iter().find(|n| n.id == id);
        if note.is_some_and(|n| n.text.trim().is_empty() && !n.open) {
            // Emptied: nothing worth keeping.
            ipc::notify_daemon(self.msgs.note_cmd, id as usize, notes::CMD_PUT_AWAY);
        }
    }

    /// Changes one thing in the settings without undoing what another window saved.
    fn change_config(&mut self, change: impl FnOnce(&mut AppConfig)) -> bool {
        match AppConfig::update(change) {
            Ok(cfg) => {
                self.cfg = cfg;
                self.cfg_seen = AppConfig::saved_at();
                true
            }
            Err(e) => {
                self.error = Some(format!("Couldn't save: {e}"));
                false
            }
        }
    }

    fn close(&mut self, ctx: &egui::Context) {
        if !self.closing {
            self.closing = true;
            self.stop_reading();
            ipc::notify_daemon(self.msgs.panel_closed, self.controls as usize, 0);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn act(&mut self, ctx: &egui::Context, id: u32, action: Action) {
        match action {
            Action::Read => {
                self.stop_reading();
                if let Some(n) = self.notes.iter().find(|n| n.id == id) {
                    self.draft = n.text.clone();
                    self.reading = Some(id);
                }
            }
            Action::Copy => {
                if let Some(n) = self.notes.iter().find(|n| n.id == id) {
                    ctx.copy_text(n.text.clone());
                }
            }
            Action::PopOut => {
                self.save_draft();
                self.note_request(ctx, self.msgs.note_open, id)
            }
            Action::Command(cmd) => {
                self.save_draft();
                if ipc::find_daemon_window().is_null() {
                    self.error = Some("Keystone isn't running in the tray.".into());
                    return;
                }
                ipc::notify_daemon(self.msgs.note_cmd, id as usize, cmd);
                let undo = |label, cmd| Undo {
                    label,
                    id,
                    cmd,
                    at: Instant::now(),
                };
                match cmd {
                    notes::CMD_DELETE => {
                        self.undo = Some(undo("Note deleted", notes::CMD_UNDELETE))
                    }
                    notes::CMD_ARCHIVE => {
                        self.undo = Some(undo("Note archived", notes::CMD_RESTORE))
                    }
                    notes::CMD_RESTORE => self.undo = None,
                    _ => return,
                }
                if self.reading == Some(id) {
                    self.reading = None;
                    self.unsaved = None;
                }
            }
        }
    }

    /// Asks the tray process to show a note, letting its window take the focus.
    fn note_request(&mut self, ctx: &egui::Context, msg: u32, id: u32) {
        let daemon = ipc::find_daemon_window();
        if daemon.is_null() {
            self.error = Some("Keystone isn't running in the tray.".into());
            return;
        }
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(daemon, &mut pid);
            AllowSetForegroundWindow(pid);
        }
        ipc::notify_daemon(msg, id as usize, 0);
        self.close(ctx);
    }
}

/// Moves the panel next to the tray of the monitor that was clicked.
fn place_window(title: &str) {
    unsafe {
        let hwnd = super::find_own_window(title);
        if hwnd.is_null() {
            return;
        }
        glass::frost(hwnd, theme::TINT, 178);
        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let mut rc = std::mem::zeroed();
        if GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi) != 0
            && GetWindowRect(hwnd, &mut rc) != 0
        {
            let gap = 12;
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                mi.rcWork.right - (rc.right - rc.left) - gap,
                mi.rcWork.bottom - (rc.bottom - rc.top) - gap,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        SetForegroundWindow(hwnd);
    }
}

fn tile(ui: &mut egui::Ui, width: f32, g: &str, title: &str, detail: &str, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 78.0), Sense::click());
    let (bg, fg, sub) = if on {
        (
            theme::ACCENT,
            theme::ON_ACCENT,
            Color32::from_rgb(92, 92, 98),
        )
    } else if resp.hovered() || resp.has_focus() {
        (
            theme::CARD_HOVER,
            theme::TEXT_PRIMARY,
            theme::TEXT_SECONDARY,
        )
    } else {
        (theme::CARD_BG, theme::TEXT_PRIMARY, theme::TEXT_MUTED)
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(12), bg);
    let left = rect.left() + 14.0;
    let text = |y: f32, s: &str, font: FontId, c: Color32| {
        p.text(
            egui::pos2(left, rect.top() + y),
            egui::Align2::LEFT_CENTER,
            s,
            font,
            c,
        );
    };
    text(
        20.0,
        g,
        FontId::new(16.0, egui::FontFamily::Name("icons".into())),
        fg,
    );
    text(
        44.0,
        title,
        FontId::new(13.5, egui::FontFamily::Name("semibold".into())),
        fg,
    );
    text(61.0, detail, FontId::proportional(12.0), sub);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, title));
    resp.clicked()
}

/// Like `note_colors`, for formatted text.
fn note_look(note: &Note, size: f32) -> note_text::Look {
    let (_, _, [r, g, b]) = notes::PALETTE[note.color % notes::PALETTE.len()];
    note_text::Look {
        size,
        text: note_colors(note).1,
        dim: Color32::from_rgb(r, g, b),
    }
}

fn note_colors(note: &Note) -> (Color32, Color32) {
    let ([r, g, b], [tr, tg, tb], _) = notes::PALETTE[note.color % notes::PALETTE.len()];
    // Lifted a little, since the panel behind it is dark too.
    let lift = |c: u8| c.saturating_add(18);
    (
        Color32::from_rgb(lift(r), lift(g), lift(b)),
        Color32::from_rgb(tr, tg, tb),
    )
}

/// Set while a note menu is shown, for the Escape key.
fn menu_shown() -> egui::Id {
    egui::Id::new("note menu shown")
}

/// Returns the color clicked.
fn color_row(ui: &mut egui::Ui, note: &Note) -> Option<usize> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, name) in ["Yellow", "Pink", "Blue", "Green", "Purple", "Gray"]
            .iter()
            .enumerate()
        {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
            let [r, g, b] = notes::PALETTE[i].2;
            let p = ui.painter();
            p.circle_filled(rect.center(), 8.0, Color32::from_rgb(r, g, b));
            if note.color == i || resp.hovered() || resp.has_focus() {
                let ring = egui::Stroke::new(1.5_f32, Color32::WHITE);
                p.circle_stroke(rect.center(), 10.5, ring);
            }
            resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::RadioButton,
                    true,
                    note.color == i,
                    name,
                )
            });
            if resp.on_hover_text(*name).clicked() {
                picked = Some(i);
            }
        }
    });
    picked
}

/// The right-click menu of a note.
fn note_menu(resp: &egui::Response, note: &Note) -> Option<Action> {
    let mut action = None;
    // Deleting takes a second click, forgotten when the menu closes.
    let confirm = resp.id.with("confirm delete");
    resp.context_menu(|ui| {
        ui.set_min_width(170.0);
        let mut item = |ui: &mut egui::Ui, label: &str, a: Action| {
            if ui.button(label).clicked() {
                action = Some(a);
                ui.close_menu();
            }
        };
        let open_label = if note.archived {
            "Read here"
        } else {
            "Open here"
        };
        item(ui, open_label, Action::Read);
        item(ui, "Copy text", Action::Copy);
        if note.archived {
            item(ui, "Restore", Action::Command(notes::CMD_RESTORE));
        } else {
            if note.open {
                item(ui, "Take off desktop", Action::Command(notes::CMD_PUT_AWAY));
            } else {
                item(ui, "Put on desktop", Action::PopOut);
            }
            item(ui, "Archive", Action::Command(notes::CMD_ARCHIVE));
        }
        if let Some(color) = color_row(ui, note) {
            action = Some(Action::Command(notes::CMD_COLOR + color as isize));
            ui.close_menu();
        }
        ui.separator();
        let sure = ui.data(|d| d.get_temp::<bool>(confirm)).unwrap_or(false);
        let label = if sure {
            "Click again to delete"
        } else {
            "Delete"
        };
        if theme::danger_button(ui, label).clicked() {
            if sure {
                action = Some(Action::Command(notes::CMD_DELETE));
                ui.close_menu();
            } else {
                ui.data_mut(|d| d.insert_temp(confirm, true));
            }
        }
    });
    let shown = resp.context_menu_opened();
    resp.ctx.data_mut(|d| {
        if !shown {
            d.remove::<bool>(confirm);
        } else {
            d.insert_temp(menu_shown(), true);
        }
    });
    action
}

fn note_card(ui: &mut egui::Ui, width: f32, note: &Note) -> Option<Action> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 92.0), Sense::click());
    let (bg, _) = note_colors(note);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(10), bg);
    let text = note.text.trim();
    let shown = if text.is_empty() { "Empty note" } else { text };
    let mut job = note_text::readable(shown, &note_look(note, 12.5));
    job.wrap.max_width = width - 22.0;
    job.wrap.max_rows = 4;
    let galley = ui.fonts(|f| f.layout_job(job));
    p.galley(
        rect.min + Vec2::new(11.0, 10.0),
        galley,
        Color32::PLACEHOLDER,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, shown));

    let mut action = note_menu(&resp, note);
    if resp.clicked() {
        action = Some(Action::Read);
    }
    let menu_open = resp.context_menu_opened();
    if ui.rect_contains_pointer(rect) || resp.has_focus() || menu_open {
        p.rect_stroke(
            rect,
            CornerRadius::same(10),
            egui::Stroke::new(1.5_f32, Color32::from_white_alpha(110)),
            egui::StrokeKind::Inside,
        );
        let mut buttons = vec![(glyph::EXPAND, "Expand", Action::Read)];
        if !note.archived {
            buttons.push((glyph::POP_OUT, "Put on desktop", Action::PopOut));
        }
        for (i, (g, tip, a)) in buttons.into_iter().enumerate() {
            let size = 28.0;
            let min =
                rect.right_bottom() - Vec2::new((size + 4.0) * (i + 1) as f32 + 2.0, size + 6.0);
            let r = egui::Rect::from_min_size(min, Vec2::splat(size));
            let b = ui.interact(r, resp.id.with(tip), Sense::click());
            let fill = if b.hovered() { 70 } else { 12 };
            p.rect_filled(r, CornerRadius::same(8), Color32::from_gray(fill));
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                g,
                FontId::new(13.0, egui::FontFamily::Name("icons".into())),
                Color32::WHITE,
            );
            b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
            if b.on_hover_text(tip).clicked() {
                action = Some(a);
            }
        }
    }
    action
}

impl eframe::App for Panel {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let placed = *self.placed.get_or_insert_with(|| {
            place_window(title(self.controls));
            Instant::now()
        });
        // Like other tray flyouts: gone as soon as something else is clicked.
        let focused = ctx.input(|i| i.viewport().focused);
        match focused {
            Some(true) => self.had_focus = true,
            // Windows can still be handing the focus back from the tray click, or from
            // a window that just closed: take it again instead of vanishing.
            Some(false) if placed.elapsed() < Duration::from_millis(700) => {
                let hwnd = super::find_own_window(title(self.controls));
                if !hwnd.is_null() {
                    unsafe { SetForegroundWindow(hwnd) };
                }
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Some(false) if self.had_focus => self.close(ctx),
            _ => {}
        }
        let menu = ctx
            .data_mut(|d| d.remove_temp::<bool>(menu_shown()))
            .is_some();
        if !menu && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.reading.is_some() {
                self.stop_reading();
            } else if !self.search.is_empty() {
                self.search.clear();
            } else if !std::mem::take(&mut self.show_archive) {
                self.close(ctx);
            }
        }
        if std::mem::take(&mut self.ask_folder) {
            match super::choose_notes_folder(frame, &self.msgs) {
                Ok(_) => self.folder = note_files::folder(),
                Err(e) => self.error = Some(e),
            }
            // The dialog had the focus: don't take that as a click elsewhere.
            self.placed = Some(Instant::now());
            self.had_focus = false;
        }
        if self
            .unsaved
            .is_some_and(|at| at.elapsed() > Duration::from_millis(300))
        {
            self.save_draft();
        }
        if self.controls {
            self.refresh_config();
        } else {
            self.refresh_notes();
        }
        ctx.request_repaint_after(Duration::from_millis(200));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                if self.controls {
                    self.draw_controls(ui);
                } else {
                    self.brightness_row(ui);
                    self.sticky_notes(ui);
                }
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(b) = &mut self.brightness {
            let news = b.finish();
            if !news.is_empty() {
                levels::remember(news);
            }
        }
        self.stop_reading();
        if !self.closing {
            ipc::notify_daemon(self.msgs.panel_closed, self.controls as usize, 0);
        }
    }
}

impl Panel {
    fn draw_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.image((self.logo.id(), Vec2::splat(24.0)));
            ui.label(theme::bold("Keystone", 15.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::danger_button(ui, "Quit").clicked() {
                    ipc::notify_daemon(self.msgs.quit, 0, 0);
                    self.close(ui.ctx());
                }
                if theme::primary_button(ui, "Open Keystone").clicked() {
                    self.open_app(ui.ctx());
                }
            });
        });
        ui.add_space(8.0);
        // There can be more presets and shortcuts than fit.
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| self.quick_controls(ui));
    }

    fn quick_controls(&mut self, ui: &mut egui::Ui) {
        self.tiles(ui);

        ui.add_space(8.0);
        ui.label(theme::bold("Stay awake for", 13.5));
        ui.horizontal(|ui| {
            for (mins, label) in [
                (30u64, "30 min"),
                (60, "1 hour"),
                (120, "2 hours"),
                (240, "4 hours"),
            ] {
                if ui.button(label).clicked()
                    && self.change_config(|c| {
                        c.keep_awake_always_on = false;
                        c.keep_awake_until = unix_now() + mins * 60;
                    })
                {
                    ipc::notify_daemon(self.msgs.awake_toggle, 0, 0);
                }
            }
        });
        self.shortcuts(ui);
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(12.0).color(theme::RED));
        }
    }

    fn open_app(&mut self, ctx: &egui::Context) {
        let started = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).arg("--ui").spawn());
        match started {
            Ok(child) => {
                unsafe { AllowSetForegroundWindow(child.id()) };
                self.close(ctx);
            }
            Err(e) => self.error = Some(format!("Couldn't open Keystone: {e}")),
        }
    }

    fn tiles(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() - 8.0) / 2.0;
        ui.horizontal(|ui| {
            let on = self.cfg.hyper_key_enabled;
            let detail = if on { "On" } else { "Off" };
            if tile(ui, width, glyph::KEYBOARD, "Hyper Key", detail, on)
                && self.change_config(|c| c.hyper_key_enabled = !on)
            {
                ipc::notify_daemon(self.msgs.hyper_toggle, !on as usize, 0);
            }

            let mode = KeepAwakeMode::from_config(&self.cfg);
            let on = mode != KeepAwakeMode::Off;
            if tile(
                ui,
                width,
                glyph::AWAKE,
                "Keep Awake",
                &mode.status_text(),
                on,
            ) && self.change_config(|c| {
                c.keep_awake_always_on = !on;
                c.keep_awake_until = 0;
            }) {
                ipc::notify_daemon(self.msgs.awake_toggle, 0, 0);
            }
        });
    }

    fn shortcuts(&mut self, ui: &mut egui::Ui) {
        let mut launch = None;
        let mut preset = None;
        let mut toggle = false;
        if !self.cfg.presets.is_empty() || !self.cfg.selected_monitor_ids.is_empty() {
            ui.add_space(8.0);
            ui.label(theme::bold("Displays", 13.5));
            ui.horizontal_wrapped(|ui| {
                for p in self.cfg.presets.iter().take(6) {
                    if ui.button(&p.name).clicked() {
                        preset = Some(p.clone());
                    }
                }
                if !self.cfg.selected_monitor_ids.is_empty() {
                    toggle = ui.button("Toggle selected").clicked();
                }
            });
        }
        if !self.cfg.app_shortcuts.is_empty() {
            ui.add_space(8.0);
            ui.label(theme::bold("App shortcuts", 13.5));
            ui.horizontal_wrapped(|ui| {
                for a in self.cfg.app_shortcuts.iter().take(8) {
                    if ui.button(&a.name).clicked() {
                        launch = Some(a.clone());
                    }
                }
            });
        }
        if toggle {
            let ids = self.cfg.selected_monitor_ids.clone();
            let r = display::toggle_monitors(&mut self.cfg, &ids);
            self.display_done(ui.ctx(), r);
        }
        if let Some(a) = launch {
            match launcher::execute_shortcut(&a) {
                Ok(_) => self.close(ui.ctx()),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(p) = preset {
            let r = display::apply_preset(&mut self.cfg, &p);
            self.display_done(ui.ctx(), r);
        }
    }

    fn display_done(&mut self, ctx: &egui::Context, r: display::DisplayResult) {
        if r.ok {
            self.close(ctx);
        } else {
            self.error = Some(r.message);
        }
    }

    /// Offers to take back the last delete or archive for a while.
    fn undo_bar(&mut self, ui: &mut egui::Ui) {
        let Some(u) = self.undo.as_ref().filter(|u| u.at.elapsed().as_secs() < 10) else {
            self.undo = None;
            return;
        };
        let (label, id, cmd) = (u.label, u.id, u.cmd);
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(theme::TEXT_SECONDARY));
            if ui.button("Undo").clicked() {
                ipc::notify_daemon(self.msgs.note_cmd, id as usize, cmd);
                self.undo = None;
            }
        });
        ui.add_space(4.0);
    }

    /// Stays at the bottom, below the notes. An open note gets all the room.
    fn brightness_row(&mut self, ui: &mut egui::Ui) {
        let Some(b) = self.brightness.as_mut().filter(|_| self.reading.is_none()) else {
            return;
        };
        let screens_off = egui::TopBottomPanel::bottom("brightness")
            .frame(egui::Frame::new().inner_margin(Margin {
                top: 8,
                ..Margin::ZERO
            }))
            .show_separator_line(false)
            .show_inside(ui, |ui| b.show(ui))
            .inner;
        if screens_off {
            self.screens_off(ui.ctx());
        }
    }

    /// Leaves it to a process that stays until the screens are on again.
    fn screens_off(&mut self, ctx: &egui::Context) {
        let started = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).arg("--screens-off").spawn());
        match started {
            Ok(_) => self.close(ctx),
            Err(e) => self.error = Some(format!("Couldn't turn off the screens: {e}")),
        }
    }

    fn sticky_notes(&mut self, ui: &mut egui::Ui) {
        if let Some(id) = self.reading {
            if let Some(note) = self.notes.iter().find(|n| n.id == id).cloned() {
                return self.read_note(ui, &note);
            }
            self.reading = None;
        }

        let archived = self.notes.iter().filter(|n| n.archived).count();
        let active = self.notes.len() - archived;
        ui.horizontal(|ui| {
            if self.show_archive {
                if theme::icon_button(ui, glyph::BACK, "Back").clicked() {
                    self.show_archive = false;
                    self.search.clear();
                }
                ui.label(theme::bold("Archive", 16.0));
                return;
            }
            ui.label(theme::bold("Sticky notes", 16.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_button(ui, glyph::ADD, "New note").clicked() {
                    self.note_request(ui.ctx(), self.msgs.note_new, 0);
                }
                if theme::icon_button(ui, glyph::ARCHIVE, "Archive").clicked() {
                    self.show_archive = true;
                    self.search.clear();
                }
                if active > 0 && ui.button("Show all").clicked() {
                    self.note_request(ui.ctx(), self.msgs.note_open, 0);
                }
            });
        });
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(12.0).color(theme::RED));
        }
        ui.add_space(4.0);
        if !self.show_archive {
            self.folder_prompt(ui);
        }

        self.undo_bar(ui);
        let in_view = if self.show_archive { archived } else { active };
        if in_view > 0 {
            let r = theme::text_field(ui, &mut self.search, "Search notes", f32::INFINITY);
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::F)) {
                r.request_focus();
            }
            ui.add_space(2.0);
        }
        let query = self.search.trim().to_lowercase();

        let shown: Vec<Note> = self
            .notes
            .iter()
            .filter(|n| n.archived == self.show_archive)
            .filter(|n| query.is_empty() || n.text.to_lowercase().contains(&query))
            .cloned()
            .collect();
        if shown.is_empty() && in_view > 0 {
            ui.label(RichText::new("No notes match.").color(theme::TEXT_SECONDARY));
            return;
        }
        if shown.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                if self.show_archive {
                    ui.label("Nothing archived. Right-click a note to archive it.");
                    return;
                }
                ui.label("Jot something down and it stays on your desktop.");
                ui.add_space(4.0);
                if theme::primary_button(ui, "New note").clicked() {
                    self.note_request(ui.ctx(), self.msgs.note_new, 0);
                }
            });
            return;
        }

        let mut picked = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = (ui.available_width() - 8.0) / 2.0;
                for pair in shown.chunks(2) {
                    ui.horizontal(|ui| {
                        for n in pair {
                            let action = ui.push_id(n.id, |ui| note_card(ui, width, n)).inner;
                            picked = picked.or(action.map(|a| (n.id, a)));
                        }
                    });
                }
            });
        if let Some((id, action)) = picked {
            self.act(ui.ctx(), id, action);
        }
    }

    /// Asks where to save the notes, or says that the folder is gone.
    fn folder_prompt(&mut self, ui: &mut egui::Ui) {
        let (text, button) = match &self.folder {
            Some(f) if f.is_dir() => return,
            Some(f) => (
                format!(
                    "Can't find {}. Your notes are still in Keystone.",
                    f.display()
                ),
                "Choose another folder",
            ),
            None => (
                "Where should your notes be saved? Each one becomes a .md file there.".to_owned(),
                "Choose folder",
            ),
        };
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(text);
            ui.add_space(4.0);
            if theme::primary_button(ui, button).clicked() {
                self.ask_folder = true;
                ui.ctx().request_repaint();
            }
        });
        ui.add_space(4.0);
    }

    /// The whole note, to read or edit inside the panel.
    fn read_note(&mut self, ui: &mut egui::Ui, note: &Note) {
        let mut action = None;
        ui.horizontal(|ui| {
            if theme::icon_button(ui, glyph::BACK, "Back").clicked() {
                self.stop_reading();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_button(ui, glyph::COPY, "Copy text").clicked() {
                    action = Some(Action::Copy);
                }
                if note.archived {
                    if ui.button("Restore").clicked() {
                        action = Some(Action::Command(notes::CMD_RESTORE));
                    }
                    return;
                }
                if theme::icon_button(ui, glyph::POP_OUT, "Put on desktop").clicked() {
                    action = Some(Action::PopOut);
                }
                if theme::icon_button(ui, glyph::ARCHIVE, "Archive this note").clicked() {
                    action = Some(Action::Command(notes::CMD_ARCHIVE));
                }
            });
        });
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(12.0).color(theme::RED));
        }
        ui.add_space(4.0);
        if self.unsaved.is_none() && self.draft != note.text {
            self.draft = note.text.clone(); // Changed on the desktop meanwhile.
        }
        let (bg, fg) = note_colors(note);
        let look = note_look(note, 14.0);
        let frame = egui::Frame::new()
            .fill(bg)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16));
        frame.show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if note.archived {
                        let text = note_text::readable(note.text.trim(), &look);
                        ui.add(egui::Label::new(text).wrap().selectable(true));
                        return;
                    }
                    let id = egui::Id::new(("note text", note.id));
                    // Where the caret was in the last frame, which is close enough.
                    let caret = egui::TextEdit::load_state(ui.ctx(), id)
                        .filter(|_| ui.memory(|m| m.has_focus(id)))
                        .and_then(|s| s.cursor.char_range())
                        .map(|r| {
                            let (a, b) = (r.primary.index, r.secondary.index);
                            (a.min(b), a.max(b))
                        });
                    let mut layout = |ui: &egui::Ui, text: &str, width: f32| {
                        let mut job = note_text::editable(text, &look, caret);
                        job.wrap.max_width = width;
                        ui.fonts(|f| f.layout_job(job))
                    };
                    let edit = egui::TextEdit::multiline(&mut self.draft)
                        .id(id)
                        .layouter(&mut layout)
                        .frame(false)
                        .margin(Margin::ZERO)
                        .font(FontId::proportional(14.0))
                        .text_color(fg)
                        .desired_width(f32::INFINITY)
                        .min_size(ui.available_size());
                    if ui.add(edit).changed() {
                        self.unsaved.get_or_insert_with(Instant::now);
                    }
                });
        });
        if let Some(a) = action {
            self.act(ui.ctx(), note.id, a);
        }
    }
}
