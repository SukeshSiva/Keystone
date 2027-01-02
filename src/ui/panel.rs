//! The two flyouts of the tray icon, for a left and a right click. Each shows the widgets
//! that were chosen for it. They share one size and place.

use super::note_text;
use crate::color::{levels, monitors};
use crate::config::{unix_now, AppConfig};
use crate::core::features::Feature;
use crate::core::in_use::InUse;
use crate::core::keep_awake::KeepAwakeMode;
use crate::core::plugins::{self, Plugin};
use crate::core::{display, launcher, screen_timer};
use crate::glass;
use crate::ipc::{self, Messages};
use crate::lights;
use crate::note_files;
use crate::note_format::{self, Choice};
use crate::notes::{self, Note};
use crate::ui::awake_monitors;
use crate::ui::brightness::Brightness;
use crate::ui::clean;
use crate::ui::speakers::Speakers;
use crate::ui::theme::{self, glyph};
use crate::ui::video::Videos;
use crate::ui::widgets::{self, Cells, Edit, Item, Widget, GAP, ROW};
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

pub const SIZE: [f32; 2] = [360.0, 600.0];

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
    /// The selection that was right-clicked, in characters. The click itself would clear it.
    clicked: Option<(usize, usize)>,
    show_archive: bool,
    search: String,
    undo: Option<Undo>,
    /// From the first time they are shown. They leave the monitors alone until then.
    brightness: Option<Brightness>,
    /// The times to clean the keyboard are shown.
    cleaning: bool,
    /// The video downloads, while they fill the controls.
    videos: Option<Videos>,
    speakers: Speakers,
    /// Those that are on, once they are shown.
    plugins: Option<(Vec<String>, Vec<Plugin>)>,
    items: Vec<Item>,
    /// The menu is being arranged.
    editing: bool,
    /// How high everything but the notes is, which get the rest.
    others: f32,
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
        let items = widgets::load(&cfg, controls);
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
            clicked: None,
            show_archive: false,
            search: String::new(),
            undo: None,
            brightness: None,
            cleaning: false,
            videos: None,
            speakers: Speakers::default(),
            plugins: None,
            items,
            editing: false,
            others: 0.0,
        };
        panel.refresh_notes();
        panel
    }

    /// Starts arranging the menu.
    pub fn edit(&mut self) {
        self.editing = true;
    }

    pub fn open_videos(&mut self, link: &str) {
        self.error = None;
        self.videos = Some(Videos::open(link));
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
                if !self.editing {
                    self.items = widgets::load(&self.cfg, self.controls);
                }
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

/// Which apps use the microphone, the camera or the screen, in the colors of the tray icon.
pub fn in_use(ui: &mut egui::Ui, found: &[InUse]) {
    let small = |text: &str, color| RichText::new(text).size(12.0).color(color);
    if found.is_empty() {
        let text = "No app is using your mic, camera or screen";
        ui.label(small(text, theme::TEXT_MUTED));
    }
    let row = Vec2::new(ui.available_width(), 18.0);
    for f in found {
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(row, left, |ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::new(10.0, 18.0), Sense::hover());
            let [r, g, b] = lights::color(f.kind);
            let color = Color32::from_rgb(r, g, b);
            ui.painter().circle_filled(dot.center(), 4.0, color);
            ui.label(small(lights::label(f.kind), theme::TEXT_SECONDARY));
            let apps = f.apps.join(", ");
            let name = theme::bold(&apps, 12.5);
            ui.add(egui::Label::new(name).truncate())
                .on_hover_text(apps);
        });
    }
    ui.add_space(2.0);
}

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

fn select(state: &mut egui::text_edit::TextEditState, (from, to): (usize, usize)) {
    use egui::text::{CCursor, CCursorRange};
    let range = CCursorRange::two(CCursor::new(from), CCursor::new(to));
    state.cursor.set_char_range(Some(range));
}

/// The right-click menu of the text, like the one of the notes on the desktop.
fn format_menu(ui: &mut egui::Ui, can_copy: bool) -> Option<Choice> {
    const ROW: Vec2 = Vec2::new(204.0, 27.0);
    let mut chosen = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, group) in note_format::MENU.iter().enumerate() {
        if i > 0 {
            ui.add_space(3.0);
            ui.separator();
            ui.add_space(3.0);
        }
        for item in group.iter() {
            let can = match item.choice {
                Choice::Cut | Choice::Copy => can_copy,
                Choice::Paste => ipc::has_text(),
                Choice::Format(_) => true,
            };
            let sense = if can { Sense::click() } else { Sense::hover() };
            let (rect, resp) = ui.allocate_exact_size(ROW, sense);
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, can, item.label)
            });
            if can && (resp.hovered() || resp.has_focus()) {
                let round = CornerRadius::same(6);
                ui.painter().rect_filled(rect, round, theme::CARD_HOVER);
            }
            let fade = |c: Color32| if can { c } else { c.gamma_multiply(0.4) };
            let is_icon = item.icon.chars().all(|c| c > '\u{E000}');
            let icon = match is_icon {
                true => FontId::new(14.0, theme::icons()),
                false => FontId::proportional(12.0),
            };
            let middle = rect.left_center();
            let text = |x: f32, align, text: &str, font, color| {
                let at = middle + Vec2::new(x, 0.0);
                ui.painter().text(at, align, text, font, fade(color));
            };
            use egui::Align2;
            let (strong, weak) = (theme::TEXT_PRIMARY, theme::TEXT_MUTED);
            let small = FontId::proportional(11.5);
            text(18.0, Align2::CENTER_CENTER, item.icon, icon, weak);
            let label = FontId::proportional(13.5);
            text(38.0, Align2::LEFT_CENTER, item.label, label, strong);
            text(ROW.x - 8.0, Align2::RIGHT_CENTER, item.keys, small, weak);
            if resp.clicked() {
                chosen = Some(item.choice);
                ui.close_menu();
            }
        }
    }
    chosen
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
            if let Some(v) = &mut self.videos {
                if !v.back() {
                    self.videos = None;
                }
            } else if std::mem::take(&mut self.editing) {
            } else if self.reading.is_some() {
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
        self.refresh_config();
        // Looks while this window is open. There is no window to tell: it draws anyway.
        // So it also works for those who don't want the lights in the tray all the time.
        lights::set_on(self.shows(Widget::InUse), std::ptr::null_mut(), 0);
        if self.shows(Widget::Notes) {
            self.refresh_notes();
        }
        ctx.request_repaint_after(Duration::from_millis(200));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                self.draw(ui);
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
    fn shows(&self, w: Widget) -> bool {
        self.items.iter().any(|i| i.widget == w) && w.available(&self.cfg)
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        if let Some(v) = &mut self.videos {
            if v.show(ui) {
                self.videos = None;
            }
            return;
        }
        if self.editing {
            return self.arrange(ui);
        }
        // An open note gets all the room.
        if self.reading.is_some() {
            return self.sticky_notes(ui);
        }
        ui.horizontal(|ui| {
            ui.image((self.logo.id(), Vec2::splat(24.0)));
            ui.label(theme::bold("Keystone", 15.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.controls && theme::danger_button(ui, "Quit").clicked() {
                    ipc::notify_daemon(self.msgs.quit, 0, 0);
                    self.close(ui.ctx());
                }
                if self.controls && theme::primary_button(ui, "Open Keystone").clicked() {
                    self.open_app(ui.ctx());
                }
                if theme::icon_button(ui, glyph::EDIT, "Edit this menu").clicked() {
                    self.edit();
                }
            });
        });
        ui.add_space(8.0);
        // There can be more than fits.
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| self.quick_controls(ui));
    }

    fn arrange(&mut self, ui: &mut egui::Ui) {
        let result = widgets::edit(ui, &mut self.items, &self.cfg);
        let controls = self.controls;
        match result {
            Edit::Nothing => {}
            Edit::Done => self.editing = false,
            Edit::Save => {
                let items = self.items.clone();
                self.change_config(|c| widgets::store(c, controls, Some(&items)));
            }
            Edit::Reset => {
                self.change_config(|c| widgets::store(c, controls, None));
                self.items = widgets::default_items(controls);
            }
        }
    }

    /// The widgets, in rows that are filled from the left.
    fn quick_controls(&mut self, ui: &mut egui::Ui) {
        if let Some(e) = self.error.as_ref().filter(|_| !self.shows(Widget::Notes)) {
            ui.label(RichText::new(e).size(12.0).color(theme::RED));
        }
        let room = ui.available_height().min(ui.clip_rect().height());
        let top = ui.cursor().top();
        let mut notes_height = 0.0;
        let shown = |i: &&Item| i.widget.available(&self.cfg);
        let items: Vec<Item> = self.items.iter().filter(shown).copied().collect();
        if items.is_empty() {
            let text = "Nothing here. Click the pencil to add something.";
            ui.label(RichText::new(text).color(theme::TEXT_MUTED));
        }
        ui.spacing_mut().item_spacing.y = GAP;
        let own = |i: &Item| i.widget.cells(i.size).own_height;
        for part in items.chunk_by(|a, b| !own(a) && !own(b)) {
            if own(&part[0]) {
                if part[0].widget == Widget::Notes {
                    notes_height = (room - self.others).max(240.0);
                    let size = Vec2::new(ui.available_width(), notes_height);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    self.inside(ui, rect, part[0].widget);
                } else {
                    self.content(ui, part[0].widget);
                }
                continue;
            }
            let cells: Vec<Cells> = part.iter().map(|i| i.widget.cells(i.size)).collect();
            let (places, rows) = widgets::pack(&cells);
            let width = ui.available_width();
            let size = Vec2::new(width, rows as f32 * (ROW + GAP) - GAP);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            for ((i, c), at) in part.iter().zip(cells).zip(places) {
                let rect = widgets::place(c, at, width, ROW).translate(area.min.to_vec2());
                match i.widget {
                    Widget::Notes | Widget::Displays | Widget::Apps | Widget::Plugins => {
                        self.inside(ui, rect, i.widget)
                    }
                    _ => self.button(ui, rect, *i),
                }
            }
            if self.cleaning && part.iter().any(|i| i.widget == Widget::Clean) {
                self.clean_times(ui);
            }
        }
        // Not the size of the page, which is never less than the window.
        let others = ui.cursor().top() - GAP - top - notes_height;
        if notes_height > 0.0 && (others - self.others).abs() > 0.5 {
            self.others = others;
            ui.ctx().request_repaint();
        }
    }

    /// A widget with more in it than a button, in a place of a fixed size.
    fn inside(&mut self, ui: &mut egui::Ui, rect: egui::Rect, w: Widget) {
        // A child that takes no room itself, or what follows would move up to its end.
        let child = |ui: &mut egui::Ui, rect: egui::Rect| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(w.key()));
            child.set_clip_rect(rect.expand(1.0).intersect(ui.clip_rect()));
            child
        };
        if w == Widget::Notes {
            return self.sticky_notes(&mut child(ui, rect));
        }
        ui.painter()
            .rect_filled(rect, CornerRadius::same(12), theme::CARD_BG);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut child(ui, rect.shrink(10.0)), |ui| self.content(ui, w));
    }

    /// A widget that is as high as it needs to be.
    fn content(&mut self, ui: &mut egui::Ui, w: Widget) {
        match w {
            Widget::InUse => in_use(ui, &lights::found()),
            Widget::AwakeTimes => self.awake_card(ui),
            Widget::Displays => self.displays(ui),
            Widget::Apps => self.apps(ui),
            Widget::Plugins => self.plugins(ui),
            Widget::Brightness => self.brightness_row(ui),
            _ => {}
        }
    }

    fn button(&mut self, ui: &mut egui::Ui, rect: egui::Rect, i: Item) {
        let on_off = |on: bool| if on { "On" } else { "Off" };
        let awake = KeepAwakeMode::from_config(&self.cfg);
        let (detail, on) = match i.widget {
            Widget::Hyper => {
                let on = self.cfg.hyper_key_enabled;
                (on_off(on).to_owned(), Some(on))
            }
            Widget::Awake => (awake.status_text(), Some(awake != KeepAwakeMode::Off)),
            Widget::Sound => {
                self.speakers.refresh();
                let on = self.cfg.speakers_together;
                (self.speakers.status(&self.cfg), Some(on))
            }
            Widget::Video => ("Instagram, YouTube and more".to_owned(), None),
            Widget::Clean => ("Keys off for a while".to_owned(), None),
            Widget::ScreensOff => ("Until you move the mouse".to_owned(), None),
            Widget::Colors => ("Make monitors look alike".to_owned(), None),
            Widget::NewNote => ("On the desktop".to_owned(), None),
            _ => return,
        };
        if !widgets::tile(ui, rect, i, &detail, on).clicked() {
            return;
        }
        match i.widget {
            Widget::Hyper => {
                if self.change_config(|c| c.hyper_key_enabled = !c.hyper_key_enabled) {
                    ipc::notify_daemon(self.msgs.hyper_toggle, 0, 0);
                }
            }
            Widget::Awake => {
                let change = |c: &mut AppConfig| {
                    c.keep_awake_always_on = awake == KeepAwakeMode::Off;
                    c.keep_awake_until = 0;
                };
                if self.change_config(change) {
                    ipc::notify_daemon(self.msgs.awake_toggle, 0, 0);
                }
            }
            Widget::Sound => self.switch_sound(),
            Widget::Video => self.open_videos(""),
            Widget::Clean => self.cleaning = !self.cleaning,
            Widget::ScreensOff => self.screens_off(ui.ctx()),
            Widget::Colors => match super::open_window("--color") {
                Ok(()) => self.close(ui.ctx()),
                Err(e) => self.error = Some(format!("Couldn't open it: {e}")),
            },
            Widget::NewNote => self.note_request(ui.ctx(), self.msgs.note_new, 0),
            _ => {}
        }
    }

    fn clean_times(&mut self, ui: &mut egui::Ui) {
        if let Some(seconds) = clean::choices(ui) {
            match super::clean_keyboard(seconds) {
                Ok(()) => self.close(ui.ctx()),
                Err(e) => self.error = Some(format!("Couldn't start: {e}")),
            }
        }
    }

    fn brightness_row(&mut self, ui: &mut egui::Ui) {
        let (cfg, ctx) = (&self.cfg, ui.ctx().clone());
        let b = self.brightness.get_or_insert_with(|| {
            let list = monitors::connected(|id, own| cfg.get_display_label(id, own));
            Brightness::new(&ctx, list, &levels::load())
        });
        let sound = self.speakers.button(&self.cfg);
        let moon = self.cfg.has(Feature::ScreensOff);
        let clicked = ui.scope(|ui| b.show(ui, moon, sound)).inner;
        if clicked.screens_off {
            self.screens_off(ui.ctx());
        }
        if clicked.sound {
            self.switch_sound();
        }
    }

    /// All there is to Keep Awake: for how long, and what the monitors do meanwhile.
    fn awake_card(&mut self, ui: &mut egui::Ui) {
        let on = KeepAwakeMode::from_config(&self.cfg) != KeepAwakeMode::Off;
        let stay_on = self.cfg.keep_awake_keep_screen_on;
        let (mut minutes, mut change) = (None, None);
        let card = theme::card_frame().inner_margin(Margin::symmetric(12, 10));
        card.show(ui, |ui| {
            ui.label(theme::bold("Stay awake for", 13.0));
            let times = [
                (30, "30 min"),
                (60, "1 hour"),
                (120, "2 hours"),
                (240, "4 hours"),
            ];
            minutes = theme::equal_buttons(ui, &times);
            // Only counts while Keep Awake is on, so it is gray without it.
            let rows = ui.add_enabled_ui(on, |ui| {
                change = awake_monitors::rows(ui, stay_on, screen_timer::get());
            });
            if !on {
                let tip = "Turn on Keep Awake to choose what the monitors do meanwhile.";
                rows.response.on_hover_text(tip).on_disabled_hover_text(tip);
            }
        });
        if let Some(m) = minutes {
            let until = |c: &mut AppConfig| {
                c.keep_awake_always_on = false;
                c.keep_awake_until = unix_now() + m * 60;
            };
            if self.change_config(until) {
                ipc::notify_daemon(self.msgs.awake_toggle, 0, 0);
            }
        }
        let Some(change) = change else { return };
        if !change.set_timer() {
            self.error = Some("Windows didn't take the new time.".into());
        } else if self.change_config(|c| change.apply(c)) {
            ipc::notify_daemon(self.msgs.awake_toggle, 0, 0);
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

    fn switch_sound(&mut self) {
        if self.change_config(|c| c.speakers_together = !c.speakers_together) {
            ipc::notify_daemon(self.msgs.reload, 0, 0);
        }
    }

    fn displays(&mut self, ui: &mut egui::Ui) {
        ui.label(theme::bold("Displays", 13.5));
        let any = !self.cfg.selected_monitor_ids.is_empty();
        if self.cfg.presets.is_empty() && !any {
            let text = "Save a layout under Display presets first.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            return;
        }
        let (mut preset, mut toggle) = (None, false);
        ui.horizontal_wrapped(|ui| {
            for p in self.cfg.presets.iter().take(6) {
                if ui.button(&p.name).clicked() {
                    preset = Some(p.clone());
                }
            }
            if any {
                toggle = ui.button("Toggle selected").clicked();
            }
        });
        if toggle {
            let ids = self.cfg.selected_monitor_ids.clone();
            let r = display::toggle_monitors(&mut self.cfg, &ids);
            self.display_done(ui.ctx(), r);
        }
        if let Some(p) = preset {
            let r = display::apply_preset(&mut self.cfg, &p);
            self.display_done(ui.ctx(), r);
        }
    }

    fn apps(&mut self, ui: &mut egui::Ui) {
        ui.label(theme::bold("App shortcuts", 13.5));
        if self.cfg.app_shortcuts.is_empty() {
            let text = "Add apps under App shortcuts first.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
            return;
        }
        let mut launch = None;
        ui.horizontal_wrapped(|ui| {
            for a in self.cfg.app_shortcuts.iter().take(8) {
                if ui.button(&a.name).clicked() {
                    launch = Some(a.clone());
                }
            }
        });
        if let Some(a) = launch {
            match launcher::execute_shortcut(&a) {
                Ok(_) => self.close(ui.ctx()),
                Err(e) => self.error = Some(e),
            }
        }
    }

    /// What the plugins that are on can do.
    fn plugins(&mut self, ui: &mut egui::Ui) {
        ui.label(theme::bold("Plugins", 13.5));
        if self
            .plugins
            .as_ref()
            .is_none_or(|(on, _)| *on != self.cfg.plugins_on)
        {
            let found = plugins::on(&self.cfg);
            self.plugins = Some((self.cfg.plugins_on.clone(), found));
        }
        let Some((_, list)) = &self.plugins else {
            return;
        };
        let mut run = None;
        ui.horizontal_wrapped(|ui| {
            for p in list {
                for a in &p.about.actions {
                    if ui.button(&a.name).on_hover_text(p.name()).clicked() {
                        run = Some((p.id.clone(), a.id.clone()));
                    }
                }
            }
        });
        if list.iter().all(|p| p.about.actions.is_empty()) {
            let text = "Those that are on work by themselves.";
            ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
        }
        // The tray process runs it, so that this menu can close.
        if let Some((id, action)) = run {
            if ipc::send_pair(ipc::RUN_PLUGIN, &id, &action) {
                self.close(ui.ctx());
            } else {
                self.error = Some("Keystone isn't running in the tray.".into());
            }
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
    /// Does what was chosen in the right-click menu of the text. Returns what to select.
    fn choose(
        &mut self,
        ctx: &egui::Context,
        (from, to): (usize, usize),
        choice: Choice,
    ) -> Option<(usize, usize)> {
        let byte = |text: &str, c: usize| {
            let found = text.char_indices().nth(c);
            found.map_or(text.len(), |i| i.0)
        };
        let range = byte(&self.draft, from)..byte(&self.draft, to);
        let change = match choice {
            Choice::Paste => {
                // Arrives in the next frame, as if Ctrl+V was pressed.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                return None;
            }
            Choice::Copy | Choice::Cut => {
                ctx.copy_text(self.draft[range.clone()].to_owned());
                if choice == Choice::Copy {
                    return None;
                }
                note_format::Edit {
                    select: range.start..range.start,
                    range,
                    text: String::new(),
                }
            }
            Choice::Format(f) => note_format::apply(&self.draft, range, f),
        };
        self.draft.replace_range(change.range, &change.text);
        self.unsaved.get_or_insert_with(Instant::now);
        let count = |to: usize| self.draft[..to].chars().count();
        Some((count(change.select.start), count(change.select.end)))
    }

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
                    let out = edit.show(ui);
                    let mut state = out.state;
                    let resp = out.response;
                    if resp.changed() {
                        self.unsaved.get_or_insert_with(Instant::now);
                    }
                    let (pressed, held, at) = ui.input(|i| {
                        let p = &i.pointer;
                        let held = p.secondary_down() || p.secondary_released();
                        (p.secondary_pressed(), held, p.interact_pos())
                    });
                    if let Some(at) = at.filter(|_| pressed && resp.hovered()) {
                        let at = out.galley.cursor_from_pos(at - out.galley_pos);
                        let on_it = |&(from, to): &(usize, usize)| {
                            from < to && (from..=to).contains(&at.ccursor.index)
                        };
                        self.clicked = caret.filter(on_it);
                    }
                    if !held {
                        self.clicked = None;
                    } else if let Some(range) = self.clicked {
                        select(&mut state, range);
                        state.clone().store(ui.ctx(), id);
                    }
                    let mut choice = None;
                    let selected = state.cursor.char_range().map_or((0, 0), |r| {
                        let (a, b) = (r.primary.index, r.secondary.index);
                        (a.min(b), a.max(b))
                    });
                    resp.context_menu(|ui| {
                        choice = format_menu(ui, selected.0 < selected.1);
                    });
                    if let Some(choice) = choice {
                        if let Some(range) = self.choose(ui.ctx(), selected, choice) {
                            select(&mut state, range);
                            state.store(ui.ctx(), id);
                        }
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                });
        });
        if let Some(a) = action {
            self.act(ui.ctx(), note.id, a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::Size;
    use egui::{pos2, Event, PointerButton, Pos2};

    struct Screen {
        ctx: egui::Context,
        panel: Panel,
        time: f64,
    }

    impl Screen {
        /// Runs one frame, and tells where each text was drawn.
        fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
            self.time += 0.02;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SIZE.into())),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let note = Note {
                id: 1,
                text: self.panel.draft.clone(),
                ..Default::default()
            };
            let out = self.ctx.clone().run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| self.panel.read_note(ui, &note));
            });
            let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            });
            texts.collect()
        }

        fn button(&mut self, at: Pos2, button: PointerButton) {
            self.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton {
                    pos: at,
                    button,
                    pressed,
                    modifiers: Default::default(),
                }]);
                self.frame(vec![]);
            }
        }

        fn choose(&mut self, at: Pos2, label: &str) {
            self.button(at, PointerButton::Secondary);
            let texts = self.frame(vec![]);
            let place = texts.iter().find(|t| t.0 == label);
            let place = place.unwrap_or_else(|| panic!("no {label} in {texts:?}")).1;
            self.button(place, PointerButton::Primary);
            // A second click soon after would be a double click.
            self.time += 1.0;
        }
    }

    #[test]
    fn the_apps_in_use_are_named_with_their_color() {
        use crate::core::in_use::Kind;
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let using = |kind, app: &str| InUse {
            kind,
            apps: vec![app.into(), "Zoom".into()],
        };
        let shown = |found: &[InUse]| {
            let out = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| in_use(ui, found));
            });
            let (mut texts, mut dots) = (Vec::new(), Vec::new());
            for s in out.shapes {
                match s.shape {
                    egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                    egui::Shape::Circle(c) => dots.push(c.fill),
                    _ => {}
                }
            }
            (texts, dots)
        };
        let (texts, dots) = shown(&[
            using(Kind::Microphone, "Discord"),
            using(Kind::Screen, "OBS"),
        ]);
        assert_eq!(
            texts,
            ["Microphone", "Discord, Zoom", "Screen", "OBS, Zoom"]
        );
        let colors = [
            Color32::from_rgb(48, 209, 88),
            Color32::from_rgb(50, 155, 255),
        ];
        assert_eq!(dots, colors);
        let (texts, dots) = shown(&[]);
        assert!(texts.len() == 1 && dots.is_empty());
    }

    #[test]
    fn the_right_click_menu_formats_the_text() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut panel = Panel::new(&ctx, Messages::register(), true);
        panel.draft = "one two\nthree".into();
        let mut screen = Screen {
            ctx,
            panel,
            time: 0.0,
        };
        screen.frame(vec![]);
        let texts = screen.frame(vec![]);
        let middle = texts.iter().find(|t| t.0 == "one two\nthree").unwrap().1;
        // In the first line, near its start.
        let at = pos2(middle.x - 15.0, middle.y - 9.0);
        screen.button(at, PointerButton::Primary);
        screen.time += 1.0;
        let id = egui::Id::new(("note text", 1u32));
        let mut state = egui::TextEdit::load_state(&screen.ctx, id).unwrap();
        select(&mut state, (0, 7));
        state.store(&screen.ctx, id);

        // The click on the selection keeps it.
        screen.choose(at, "Bold");
        assert_eq!(screen.panel.draft, "**one two**\nthree");
        screen.choose(at, "Bold");
        assert_eq!(screen.panel.draft, "one two\nthree");
        screen.choose(at, "Bullet list");
        assert_eq!(screen.panel.draft, "- one two\nthree");
        // Elsewhere it is for the line that was clicked.
        screen.choose(at + Vec2::new(0.0, 18.0), "Subheading");
        assert_eq!(screen.panel.draft, "- one two\n## three");
        // Nothing is selected now, so there is nothing to cut.
        screen.choose(at + Vec2::new(0.0, 18.0), "Cut");
        assert_eq!(screen.panel.draft, "- one two\n## three");
        assert!(screen.panel.unsaved.is_some());
    }

    #[test]
    fn everything_in_the_controls_has_its_place() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut panel = Panel::new(&ctx, Messages::register(), true);
        panel.cfg.keep_awake_always_on = true;
        panel.cfg.keep_awake_keep_screen_on = false;
        panel.cleaning = true;
        panel.cfg.features_off.clear();
        panel.items = widgets::default_items(true);
        let last = panel.items.len() - 2;
        panel.items.insert(
            last,
            Item {
                widget: Widget::Colors,
                size: Size::Medium,
            },
        );
        let mut texts = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(SIZE[0], 900.0),
                )),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                let frame = egui::Frame::new().inner_margin(Margin::same(16));
                let all = egui::CentralPanel::default().frame(frame);
                all.show(ctx, |ui| panel.quick_controls(ui));
            });
            let shapes = out.shapes.into_iter();
            texts = shapes
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
        }
        // From top to bottom, and nothing next to the window.
        let mut last = 0.0;
        for label in [
            "Keep Awake",
            "Combine sound",
            "Clean",
            "5 min",
            "Stay awake for",
            "4 hours",
            "Monitors",
            "Sleep after",
            "Download video",
            "Match colors",
            "Displays",
            "App shortcuts",
        ] {
            let place = texts.iter().find(|t| t.0 == label);
            let rect = place.unwrap_or_else(|| panic!("no {label} in {texts:?}")).1;
            assert!(rect.top() > last, "{label} is too high up");
            assert!(
                rect.left() >= 16.0 && rect.right() <= 344.0,
                "{label}: {rect}"
            );
            last = rect.top();
        }
    }

    #[test]
    fn the_notes_get_the_room_that_is_left() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut panel = Panel::new(&ctx, Messages::register(), false);
        panel.cfg.features_off.clear();
        panel.notes.clear();
        // A button is added below the notes, and then the notes are made smaller.
        let button = Item {
            widget: Widget::ScreensOff,
            size: Size::Medium,
        };
        let notes = |size| Item {
            widget: Widget::Notes,
            size,
        };
        let mut bottom = |items: Vec<Item>| {
            panel.items = items;
            let mut at = 0.0;
            for _ in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SIZE.into())),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    let frame = egui::Frame::new().inner_margin(Margin::same(16));
                    let all = egui::CentralPanel::default().frame(frame);
                    all.show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| panel.quick_controls(ui));
                    });
                });
                let found = out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Screens off" => {
                        Some(t.visual_bounding_rect().center().y)
                    }
                    _ => None,
                });
                at = found.expect("the button is shown");
            }
            at
        };
        // The name is 43 points into the button, which ends at the bottom margin.
        let want = SIZE[1] - 16.0 - ROW + 43.0;
        let at = bottom(vec![notes(Size::Large), button]);
        assert!((at - want).abs() < 4.0, "{at} is not {want}");
        let at = bottom(vec![notes(Size::Medium), button]);
        let want = 16.0 + 3.0 * (ROW + GAP) + 43.0;
        assert!((at - want).abs() < 4.0, "{at} is not {want}");
    }

    /// Saves settings and changes the screen timer of Windows for a moment, so give it an
    /// APPDATA of its own.
    #[test]
    #[ignore]
    fn zz_the_monitors_choice_is_saved() {
        let before = screen_timer::get().unwrap();
        let start = |c: &mut AppConfig| {
            c.keep_awake_always_on = true;
            c.keep_awake_keep_screen_on = true;
        };
        AppConfig::update(start).unwrap();
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        theme::compact(&ctx);
        let mut panel = Panel::new(&ctx, Messages::register(), true);
        let mut time = 0.0;
        let mut frame = |events: Vec<Event>| {
            time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SIZE.into())),
                time: Some(time),
                events,
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| panel.quick_controls(ui));
            });
            let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            });
            texts.collect::<Vec<_>>()
        };
        let mut click = |label: &str| {
            (0..8).for_each(|_| drop(frame(vec![])));
            let texts = frame(vec![]);
            let place = texts.iter().find(|t| t.0 == label);
            let pos = place.unwrap_or_else(|| panic!("no {label} in {texts:?}")).1;
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }]);
            }
            let saved = AppConfig::load().0.keep_awake_keep_screen_on;
            (saved, screen_timer::get().unwrap())
        };
        let slept = click("Sleep");
        click(&screen_timer::label(before));
        let new = if before == 15 { 30 } else { 15 };
        let picked = click(&screen_timer::label(new));
        assert!(screen_timer::set(before));
        let stayed = click("Stay on");
        assert_eq!(slept, (false, before));
        assert_eq!(picked, (false, new));
        assert_eq!(stayed, (true, before));
    }
}
