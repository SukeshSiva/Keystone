//! The two flyouts of the tray icon: sticky notes on a left click, controls on a
//! right click. They share one size and place.

use crate::config::AppConfig;
use crate::core::{display, launcher};
use crate::glass;
use crate::ipc::{self, Messages};
use crate::notes::{self, Note};
use crate::ui::theme::{self, glyph};
use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Sense, Vec2};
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
    /// Status of a running timer, which only the tray process knows.
    awake_status: Option<String>,
    awake_on: bool,
    placed: Option<Instant>,
    had_focus: bool,
    closing: bool,
    error: Option<String>,
}

impl Panel {
    pub fn new(ctx: &egui::Context, msgs: Messages, controls: bool) -> Self {
        let (cfg, _) = AppConfig::load();
        let awake_status = std::env::var("KEYSTONE_AWAKE").ok();
        let awake_on = cfg.keep_awake_always_on || awake_status.is_some();
        let mut panel = Self {
            controls,
            cfg,
            msgs,
            logo: theme::logo(ctx),
            notes: Vec::new(),
            notes_seen: None,
            awake_status,
            awake_on,
            placed: None,
            had_focus: false,
            closing: false,
            error: None,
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
            list.retain(|n| !n.text.trim().is_empty() || n.open);
            list.sort_by_key(|n| std::cmp::Reverse(n.updated));
            self.notes = list;
            self.notes_seen = modified;
        }
    }

    /// Changes one thing in the settings without undoing what another window saved.
    fn change_config(&mut self, change: impl FnOnce(&mut AppConfig)) -> bool {
        let (mut fresh, _) = AppConfig::load();
        change(&mut fresh);
        let saved = fresh.save();
        if let Err(e) = &saved {
            self.error = Some(format!("Couldn't save: {e}"));
        }
        self.cfg = fresh;
        saved.is_ok()
    }

    fn close(&mut self, ctx: &egui::Context) {
        if !self.closing {
            self.closing = true;
            ipc::notify_daemon(self.msgs.panel_closed, self.controls as usize, 0);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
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

fn note_card(ui: &mut egui::Ui, width: f32, note: &Note) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 92.0), Sense::click());
    let ([r, g, b], [tr, tg, tb], _) = notes::PALETTE[note.color % notes::PALETTE.len()];
    // Lifted a little, since the panel behind it is dark too.
    let lift = |c: u8| c.saturating_add(18);
    let bg = Color32::from_rgb(lift(r), lift(g), lift(b));
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(10), bg);
    let text = note.text.trim();
    let shown = if text.is_empty() { "Empty note" } else { text };
    let mut job = egui::text::LayoutJob::simple(
        shown.to_owned(),
        FontId::proportional(12.5),
        Color32::from_rgb(tr, tg, tb),
        width - 22.0,
    );
    job.wrap.max_rows = 4;
    job.wrap.break_anywhere = false;
    let galley = ui.fonts(|f| f.layout_job(job));
    p.galley(
        rect.min + Vec2::new(11.0, 10.0),
        galley,
        Color32::PLACEHOLDER,
    );
    if resp.hovered() || resp.has_focus() {
        p.rect_stroke(
            rect,
            CornerRadius::same(10),
            egui::Stroke::new(2.0_f32, Color32::from_white_alpha(170)),
            egui::StrokeKind::Inside,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, shown));
    resp.clicked()
}

impl eframe::App for Panel {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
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
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.close(ctx);
        }
        self.refresh_notes();
        ctx.request_repaint_after(Duration::from_millis(500));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                if self.controls {
                    self.draw_controls(ui);
                } else {
                    self.sticky_notes(ui);
                }
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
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
        });
        ui.add_space(8.0);
        self.tiles(ui);

        ui.add_space(8.0);
        ui.label(theme::bold("Stay awake for", 13.5));
        ui.horizontal(|ui| {
            for (mins, label) in [
                (30usize, "30 min"),
                (60, "1 hour"),
                (120, "2 hours"),
                (240, "4 hours"),
            ] {
                if ui.button(label).clicked() {
                    ipc::notify_daemon(self.msgs.awake_timed, mins, 0);
                    self.awake_on = true;
                    self.awake_status = Some(format!("For {label}"));
                }
            }
        });
        self.shortcuts(ui);
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(12.0).color(theme::RED));
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.horizontal(|ui| {
                if theme::primary_button(ui, "Open Keystone").clicked() {
                    self.open_app(ui.ctx());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::danger_button(ui, "Quit").clicked() {
                        ipc::notify_daemon(self.msgs.quit, 0, 0);
                        self.close(ui.ctx());
                    }
                });
            });
        });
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

            let on = self.awake_on;
            let detail = match &self.awake_status {
                Some(s) if on => s.clone(),
                _ if on => "On".to_owned(),
                _ => "Off".to_owned(),
            };
            if tile(ui, width, glyph::AWAKE, "Keep Awake", &detail, on)
                && self.change_config(|c| c.keep_awake_always_on = !on)
            {
                self.awake_on = !on;
                self.awake_status = None;
                ipc::notify_daemon(self.msgs.awake_toggle, !on as usize, 0);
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
            ui.label(theme::bold("Apps", 13.5));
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
            let _ = display::toggle_monitors(&mut self.cfg, &ids);
            self.close(ui.ctx());
        }
        if let Some(a) = launch {
            match launcher::execute_shortcut(&a) {
                Ok(_) => self.close(ui.ctx()),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(p) = preset {
            let _ = display::apply_preset(&mut self.cfg, &p);
            self.close(ui.ctx());
        }
    }

    fn sticky_notes(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(theme::bold("Sticky notes", 16.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_button(ui, glyph::ADD, "New note").clicked() {
                    self.note_request(ui.ctx(), self.msgs.note_new, 0);
                }
                if self.notes.len() > 1 && ui.button("Show all").clicked() {
                    self.note_request(ui.ctx(), self.msgs.note_open, 0);
                }
            });
        });
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(12.0).color(theme::RED));
        }
        ui.add_space(4.0);

        if self.notes.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label("Jot something down and it stays on your desktop.");
                ui.add_space(4.0);
                if theme::primary_button(ui, "New note").clicked() {
                    self.note_request(ui.ctx(), self.msgs.note_new, 0);
                }
            });
            return;
        }

        let mut open = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = (ui.available_width() - 8.0) / 2.0;
                for pair in self.notes.chunks(2) {
                    ui.horizontal(|ui| {
                        for n in pair {
                            if note_card(ui, width, n) {
                                open = Some(n.id);
                            }
                        }
                    });
                }
            });
        if let Some(id) = open {
            self.note_request(ui.ctx(), self.msgs.note_open, id);
        }
    }
}
