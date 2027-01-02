//! The two menus of the tray icon are grids of widgets, like a control center: which are
//! shown, in what order and how big is up to the user.

use super::theme::{self, glyph};
use crate::config::{AppConfig, Placed};
use crate::core::features::Feature;
use eframe::egui::{
    self, text::LayoutJob, text::TextWrapping, Color32, CornerRadius, FontId, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

pub const COLUMNS: usize = 4;
pub const GAP: f32 = 8.0;
/// How high one row of the grid is, and how high while it is arranged.
pub const ROW: f32 = 76.0;
const EDIT_ROW: f32 = 58.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Widget {
    InUse,
    Hyper,
    Awake,
    Sound,
    AwakeTimes,
    Video,
    Clean,
    ScreensOff,
    Colors,
    Displays,
    Apps,
    Brightness,
    Notes,
    NewNote,
    Plugins,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub widget: Widget,
    pub size: Size,
}

/// How much of the grid something takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cells {
    pub columns: usize,
    pub rows: usize,
    /// As wide as the menu and as high as it needs to be, instead of whole rows.
    pub own_height: bool,
}

impl Size {
    fn key(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }
}

impl Widget {
    pub const ALL: [Self; 15] = [
        Self::Notes,
        Self::NewNote,
        Self::Brightness,
        Self::Sound,
        Self::ScreensOff,
        Self::Hyper,
        Self::Awake,
        Self::AwakeTimes,
        Self::Video,
        Self::Clean,
        Self::Colors,
        Self::Displays,
        Self::Apps,
        Self::Plugins,
        Self::InUse,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::InUse => "in_use",
            Self::Hyper => "hyper_key",
            Self::Awake => "keep_awake",
            Self::Sound => "sound",
            Self::AwakeTimes => "awake_times",
            Self::Video => "video",
            Self::Clean => "clean",
            Self::ScreensOff => "screens_off",
            Self::Colors => "colors",
            Self::Displays => "displays",
            Self::Apps => "apps",
            Self::Brightness => "brightness",
            Self::Notes => "notes",
            Self::NewNote => "new_note",
            Self::Plugins => "plugins",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::InUse => "In use right now",
            Self::Hyper => "Hyper Key",
            Self::Awake => "Keep Awake",
            Self::Sound => "Combine sound",
            Self::AwakeTimes => "Stay awake for",
            Self::Video => "Download video",
            Self::Clean => "Clean keyboard",
            Self::ScreensOff => "Screens off",
            Self::Colors => "Match colors",
            Self::Displays => "Displays",
            Self::Apps => "App shortcuts",
            Self::Brightness => "Brightness",
            Self::Notes => "Sticky notes",
            Self::NewNote => "New note",
            Self::Plugins => "Plugins",
        }
    }

    /// For the smallest size.
    pub fn short(self) -> &'static str {
        match self {
            Self::Hyper => "Hyper",
            Self::Awake => "Awake",
            Self::Sound => "Sound",
            Self::Video => "Video",
            Self::Clean => "Clean",
            Self::ScreensOff => "Screens",
            Self::Colors => "Colors",
            _ => self.name(),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::InUse => glyph::LOCK,
            Self::Hyper => glyph::KEYBOARD,
            Self::Awake | Self::AwakeTimes | Self::Brightness => glyph::AWAKE,
            Self::Sound => glyph::SPEAKER,
            Self::Video => glyph::DOWNLOAD,
            Self::Clean => glyph::CLEAN,
            Self::ScreensOff => glyph::MOON,
            Self::Colors => glyph::COLOR,
            Self::Displays => glyph::DISPLAY,
            Self::Apps => glyph::APPS,
            Self::Notes => glyph::NOTE,
            Self::NewNote => glyph::ADD,
            Self::Plugins => glyph::PLUGIN,
        }
    }

    /// What has to be on for it. Seeing what is in use works without the lights.
    pub fn feature(self) -> Option<Feature> {
        Some(match self {
            Self::InUse | Self::Plugins => return None,
            Self::Hyper => Feature::HyperKey,
            Self::Awake | Self::AwakeTimes => Feature::KeepAwake,
            Self::Sound => Feature::Sound,
            Self::Video => Feature::Videos,
            Self::Clean => Feature::Clean,
            Self::ScreensOff => Feature::ScreensOff,
            Self::Colors => Feature::Colors,
            Self::Displays => Feature::Presets,
            Self::Apps => Feature::Apps,
            Self::Brightness => Feature::Brightness,
            Self::Notes | Self::NewNote => Feature::Notes,
        })
    }

    pub fn available(self, cfg: &AppConfig) -> bool {
        match self {
            Self::Plugins => !cfg.plugins_on.is_empty(),
            _ => self.feature().is_none_or(|f| cfg.has(f)),
        }
    }

    /// The sizes that suit it. The first one is used when it is added.
    pub fn sizes(self) -> &'static [Size] {
        match self {
            Self::InUse | Self::AwakeTimes | Self::Brightness => &[Size::Large],
            Self::Displays | Self::Apps | Self::Plugins | Self::Notes => {
                &[Size::Large, Size::Medium]
            }
            _ => &[Size::Medium, Size::Large, Size::Small],
        }
    }

    pub fn cells(self, size: Size) -> Cells {
        let fixed = |columns, rows| Cells {
            columns,
            rows,
            own_height: false,
        };
        let own = |rows| Cells {
            columns: COLUMNS,
            rows,
            own_height: true,
        };
        match (self, size) {
            (Self::Notes, Size::Medium) => fixed(4, 3),
            (Self::Notes, _) => own(3),
            (Self::Displays | Self::Apps | Self::Plugins, Size::Medium) => fixed(2, 2),
            (Self::Displays | Self::Apps | Self::Plugins, _) => own(1),
            (Self::InUse | Self::AwakeTimes | Self::Brightness, _) => own(1),
            (_, Size::Small) => fixed(1, 1),
            (_, Size::Medium) => fixed(2, 1),
            (_, Size::Large) => fixed(4, 1),
        }
    }
}

fn item(widget: Widget, size: Size) -> Item {
    Item { widget, size }
}

/// What a menu shows before anything was changed.
pub fn default_items(controls: bool) -> Vec<Item> {
    match controls {
        false => vec![
            item(Widget::Notes, Size::Large),
            item(Widget::Brightness, Size::Large),
        ],
        true => vec![
            item(Widget::InUse, Size::Large),
            item(Widget::Hyper, Size::Medium),
            item(Widget::Awake, Size::Medium),
            item(Widget::Sound, Size::Medium),
            item(Widget::Clean, Size::Small),
            item(Widget::ScreensOff, Size::Small),
            item(Widget::AwakeTimes, Size::Large),
            item(Widget::Video, Size::Large),
            item(Widget::Displays, Size::Large),
            item(Widget::Apps, Size::Large),
        ],
    }
}

/// What a menu shows, with everything that is turned off still in its place.
pub fn load(cfg: &AppConfig, controls: bool) -> Vec<Item> {
    let saved = match controls {
        true => &cfg.right_menu,
        false => &cfg.left_menu,
    };
    let Some(saved) = saved else {
        return default_items(controls);
    };
    let mut out: Vec<Item> = Vec::new();
    for p in saved {
        let Some(w) = Widget::ALL.into_iter().find(|w| w.key() == p.widget) else {
            continue; // From a newer Keystone.
        };
        if out.iter().any(|i| i.widget == w) {
            continue;
        }
        let size = w.sizes().iter().find(|s| s.key() == p.size);
        out.push(item(w, *size.unwrap_or(&w.sizes()[0])));
    }
    out
}

pub fn store(cfg: &mut AppConfig, controls: bool, items: Option<&[Item]>) {
    let placed = items.map(|items| {
        let one = |i: &Item| Placed {
            widget: i.widget.key().to_owned(),
            size: i.size.key().to_owned(),
        };
        items.iter().map(one).collect()
    });
    match controls {
        true => cfg.right_menu = placed,
        false => cfg.left_menu = placed,
    }
}

/// Puts each in the first place that is free, and tells where. Nothing moves up past one
/// that has a height of its own. Also returns the number of rows.
pub fn pack(items: &[Cells]) -> (Vec<(usize, usize)>, usize) {
    let mut taken: Vec<[bool; COLUMNS]> = Vec::new();
    let mut floor = 0;
    let mut places = Vec::new();
    for c in items {
        if c.own_height {
            floor = taken.len();
        }
        let free = |taken: &[[bool; COLUMNS]], column: usize, row: usize| {
            (row..row + c.rows).all(|r| {
                let Some(r) = taken.get(r) else { return true };
                r[column..column + c.columns].iter().all(|t| !t)
            })
        };
        let (column, row) = (floor..)
            .flat_map(|r| (0..=COLUMNS - c.columns).map(move |x| (x, r)))
            .find(|&(x, r)| free(&taken, x, r))
            .unwrap_or_default();
        if taken.len() < row + c.rows {
            taken.resize(row + c.rows, [false; COLUMNS]);
        }
        for r in &mut taken[row..row + c.rows] {
            r[column..column + c.columns].fill(true);
        }
        if c.own_height {
            floor = taken.len();
        }
        places.push((column, row));
    }
    (places, taken.len())
}

/// Where something in the grid is, from its top left corner.
pub fn place(c: Cells, (column, row): (usize, usize), width: f32, height: f32) -> Rect {
    let cell = (width - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
    let at = Pos2::new(column as f32 * (cell + GAP), row as f32 * (height + GAP));
    let size = Vec2::new(
        c.columns as f32 * (cell + GAP) - GAP,
        c.rows as f32 * (height + GAP) - GAP,
    );
    Rect::from_min_size(at, size)
}

/// Text in one line, shortened if there isn't room.
fn line(p: &egui::Painter, at: Pos2, room: f32, text: &str, font: FontId, color: Color32) {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(room.max(1.0));
    let galley = p.layout_job(job);
    let top = at.y - galley.size().y / 2.0;
    p.galley(Pos2::new(at.x, top), galley, color);
}

/// A button of any size. `on` is for those that switch something.
pub fn tile(
    ui: &mut egui::Ui,
    rect: Rect,
    i: Item,
    detail: &str,
    on: Option<bool>,
) -> egui::Response {
    let w = i.widget;
    let resp = ui.interact(rect, ui.id().with(("tile", w.key())), Sense::click());
    let lit = on == Some(true);
    let (bg, fg, sub) = if lit {
        let sub = Color32::from_rgb(92, 92, 98);
        (theme::ACCENT, theme::ON_ACCENT, sub)
    } else if resp.hovered() || resp.has_focus() {
        let (fg, sub) = (theme::TEXT_PRIMARY, theme::TEXT_SECONDARY);
        (theme::CARD_HOVER, fg, sub)
    } else {
        (theme::CARD_BG, theme::TEXT_PRIMARY, theme::TEXT_MUTED)
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(12), bg);
    if i.size == Size::Small {
        let middle = egui::Align2::CENTER_CENTER;
        let at = rect.center() - Vec2::new(0.0, 9.0);
        p.text(at, middle, w.icon(), FontId::new(20.0, theme::icons()), fg);
        let at = rect.center() + Vec2::new(0.0, 20.0);
        p.text(at, middle, w.short(), FontId::proportional(11.0), sub);
    } else {
        let (left, room) = (rect.left() + 14.0, rect.width() - 24.0);
        let at = |y: f32| Pos2::new(left, rect.top() + y);
        let icon = FontId::new(16.0, theme::icons());
        p.text(at(19.0), egui::Align2::LEFT_CENTER, w.icon(), icon, fg);
        let name = FontId::new(13.5, theme::semibold());
        line(&p, at(43.0), room, w.name(), name, fg);
        line(&p, at(60.0), room, detail, FontId::proportional(12.0), sub);
    }
    resp.widget_info(|| match on {
        Some(on) => egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, w.name()),
        None => egui::WidgetInfo::labeled(egui::WidgetType::Button, true, w.name()),
    });
    let tip = match detail {
        "" => w.name().to_owned(),
        d => format!("{}: {d}", w.name()),
    };
    resp.on_hover_text(tip)
}

/// What the arranging wants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Nothing,
    Save,
    Reset,
    Done,
}

/// Arranges a menu: drag to move, and buttons for the size, to remove and to add.
pub fn edit(ui: &mut egui::Ui, items: &mut Vec<Item>, cfg: &AppConfig) -> Edit {
    let mut result = Edit::Nothing;
    ui.horizontal(|ui| {
        ui.label(theme::bold("Edit this menu", 15.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::primary_button(ui, "Done").clicked() {
                result = Edit::Done;
            }
            if ui.button("Reset").clicked() {
                result = Edit::Reset;
            }
        });
    });
    let text = "Drag to move. The arrows change the size.";
    ui.label(RichText::new(text).size(12.0).color(theme::TEXT_MUTED));
    ui.add_space(4.0);
    // Dragging moves the widgets, not the page.
    let changed = egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .drag_to_scroll(false)
        .show(ui, |ui| {
            let moved = grid(ui, items, cfg);
            add_list(ui, items, cfg) || moved
        })
        .inner;
    match result {
        Edit::Nothing if changed => Edit::Save,
        r => r,
    }
}

fn packed(items: &[Item]) -> (Vec<(usize, usize)>, usize) {
    let cells: Vec<Cells> = items.iter().map(|i| i.widget.cells(i.size)).collect();
    pack(&cells)
}

/// Returns whether something changed.
fn grid(ui: &mut egui::Ui, all: &mut Vec<Item>, cfg: &AppConfig) -> bool {
    // What is turned off waits at the end.
    let (mut items, off): (Vec<Item>, Vec<Item>) =
        all.iter().partition(|i| i.widget.available(cfg));
    let width = ui.available_width();
    let (_, rows) = packed(&items);
    let height = (rows as f32 * (EDIT_ROW + GAP) - GAP).max(0.0);
    let (area, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let origin = area.min.to_vec2();
    let base = ui.id();
    let id = |w: Widget| base.with(("edit", w.key()));
    let spot = |items: &[Item], places: &[(usize, usize)], i: usize| {
        let cells = items[i].widget.cells(items[i].size);
        place(cells, places[i], width, EDIT_ROW).translate(origin)
    };
    let mut changed = false;

    // Follow the one that is dragged, wherever that puts the others.
    let held_id = ui.id().with("held");
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let dragged = items
        .iter()
        .position(|i| ui.ctx().is_being_dragged(id(i.widget)));
    let mut floating = None;
    if let (Some(from), Some(pointer)) = (dragged, pointer) {
        let (places, _) = packed(&items);
        let now = spot(&items, &places, from);
        let grab = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(held_id, || pointer - now.min));
        let at = Rect::from_min_size(pointer - grab, now.size());
        floating = Some((items[from].widget, at));
        let mut best = (now.min.distance(at.min), from);
        for to in 0..items.len() {
            let mut other = items.clone();
            let moving = other.remove(from);
            other.insert(to, moving);
            let (places, _) = packed(&other);
            let far = spot(&other, &places, to).min.distance(at.min);
            // Only if it is clearly better, so that nothing flickers.
            if far + 4.0 < best.0 {
                best = (far, to);
            }
        }
        let moving = items.remove(from);
        items.insert(best.1, moving);
        ui.ctx().request_repaint();
    } else {
        ui.data_mut(|d| d.remove_temp::<Vec2>(held_id));
    }

    let (places, _) = packed(&items);
    let (mut remove, mut resize) = (None, None);
    for lifted in [false, true] {
        for (i, it) in items.iter().enumerate() {
            let w = it.widget;
            let float = floating.filter(|f| f.0 == w).map(|f| f.1);
            if float.is_some() != lifted {
                continue;
            }
            let slot = spot(&items, &places, i);
            // Glides to a new place.
            let glide = |part: &str, to: f32| {
                let id = id(w).with(part);
                ui.ctx().animate_value_with_time(id, to, 0.12)
            };
            let at = Pos2::new(
                glide("x", slot.left() - origin.x) + origin.x,
                glide("y", slot.top() - origin.y) + origin.y,
            );
            let rect = float.unwrap_or(Rect::from_min_size(at, slot.size()));
            if lifted {
                let line = Stroke::new(1.5_f32, theme::BORDER_STRONG);
                ui.painter()
                    .rect_stroke(slot, CornerRadius::same(12), line, StrokeKind::Inside);
            }
            let resp = ui.interact(rect, id(w), Sense::drag());
            let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
            changed |= resp.drag_stopped();
            let bg = match lifted {
                true => theme::SOLID,
                false if resp.hovered() => theme::CARD_HOVER,
                false => theme::CARD_BG,
            };
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::same(12), bg);
            let icon = FontId::new(17.0, theme::icons());
            let middle = egui::Align2::CENTER_CENTER;
            if it.widget.cells(it.size).columns == 1 {
                let at = rect.center() + Vec2::new(0.0, 6.0);
                p.text(at, middle, w.icon(), icon, theme::TEXT_SECONDARY);
            } else {
                let y = rect.center().y;
                let at = Pos2::new(rect.left() + 30.0, y);
                p.text(at, middle, w.icon(), icon, theme::TEXT_SECONDARY);
                let font = FontId::new(13.0, theme::semibold());
                let at = Pos2::new(rect.left() + 46.0, y);
                let room = rect.width() - 46.0 - 8.0;
                line(&p, at, room, w.name(), font, theme::TEXT_PRIMARY);
            }
            if corner(
                ui,
                rect.left_top() + Vec2::new(12.0, 12.0),
                w,
                glyph::CLOSE,
                "Remove",
            ) {
                remove = Some(i);
            }
            let sized = rect.right_top() + Vec2::new(-12.0, 12.0);
            if w.sizes().len() > 1 && corner(ui, sized, w, glyph::EXPAND, "Change the size of") {
                resize = Some(i);
            }
        }
    }
    if let Some(i) = resize {
        items[i].size = next_size(items[i]);
        changed = true;
    }
    if let Some(i) = remove {
        items.remove(i);
        changed = true;
    }
    items.extend(off);
    *all = items;
    changed
}

/// From small to large and around.
fn next_size(i: Item) -> Size {
    let order = [Size::Small, Size::Medium, Size::Large];
    let from = order.iter().position(|s| *s == i.size).unwrap_or(0);
    let mut next = (1..=3).map(|n| order[(from + n) % 3]);
    next.find(|s| i.widget.sizes().contains(s))
        .unwrap_or(i.size)
}

/// A small round button in the corner of a widget.
fn corner(ui: &mut egui::Ui, at: Pos2, w: Widget, g: &str, what: &str) -> bool {
    let rect = Rect::from_center_size(at, Vec2::splat(20.0));
    let resp = ui.interact(rect, ui.id().with((what, w.key())), Sense::click());
    let (bg, fg) = match resp.hovered() || resp.has_focus() {
        true => (theme::ACCENT, theme::ON_ACCENT),
        false => (theme::CARD_HOVER, theme::TEXT_PRIMARY),
    };
    ui.painter().circle_filled(at, 8.5, bg);
    let icon = FontId::new(8.0, theme::icons());
    ui.painter()
        .text(at, egui::Align2::CENTER_CENTER, g, icon, fg);
    let name = format!("{what} {}", w.name());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    resp.on_hover_text(&name).clicked()
}

/// What can be added. Returns whether something was.
fn add_list(ui: &mut egui::Ui, items: &mut Vec<Item>, cfg: &AppConfig) -> bool {
    let shown = |w: &Widget| items.iter().any(|i| i.widget == *w);
    let left: Vec<Widget> = Widget::ALL
        .into_iter()
        .filter(|w| !shown(w) && w.available(cfg))
        .collect();
    if left.is_empty() {
        return false;
    }
    ui.add_space(12.0);
    ui.label(theme::bold("Add", 13.5));
    let width = (ui.available_width() - GAP) / 2.0;
    let mut added = None;
    for pair in left.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for w in pair {
                let size = Vec2::new(width, 38.0);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                let bg = match resp.hovered() || resp.has_focus() {
                    true => theme::CARD_HOVER,
                    false => theme::CARD_BG,
                };
                let p = ui.painter_at(rect);
                p.rect_filled(rect, CornerRadius::same(10), bg);
                let y = rect.center().y;
                let middle = egui::Align2::CENTER_CENTER;
                let icon = FontId::new(14.0, theme::icons());
                let at = Pos2::new(rect.left() + 18.0, y);
                p.text(at, middle, w.icon(), icon, theme::TEXT_SECONDARY);
                let font = FontId::proportional(13.0);
                let at = Pos2::new(rect.left() + 34.0, y);
                line(&p, at, width - 60.0, w.name(), font, theme::TEXT_PRIMARY);
                let plus = FontId::new(11.0, theme::icons());
                let at = Pos2::new(rect.right() - 15.0, y);
                p.text(at, middle, glyph::ADD, plus, theme::GREEN);
                let name = format!("Add {}", w.name());
                let kind = egui::WidgetType::Button;
                resp.widget_info(|| egui::WidgetInfo::labeled(kind, true, &name));
                if resp.clicked() {
                    added = Some(*w);
                }
            }
        });
    }
    if let Some(w) = added {
        items.push(item(w, w.sizes()[0]));
    }
    added.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton};

    fn cells(items: &[Item]) -> Vec<Cells> {
        items.iter().map(|i| i.widget.cells(i.size)).collect()
    }

    #[test]
    fn small_ones_fill_the_gaps() {
        let items = [
            item(Widget::Clean, Size::Small),
            item(Widget::Hyper, Size::Medium),
            item(Widget::Awake, Size::Medium),
            item(Widget::ScreensOff, Size::Small),
            item(Widget::Brightness, Size::Large),
            item(Widget::Colors, Size::Small),
        ];
        let (places, rows) = pack(&cells(&items));
        // The last one doesn't go above the brightness, though there is room.
        assert_eq!(places, [(0, 0), (1, 0), (0, 1), (3, 0), (0, 2), (0, 3)]);
        assert_eq!(rows, 4);
    }

    #[test]
    fn nothing_overlaps_in_any_order_or_size() {
        let mut items: Vec<Item> = Widget::ALL.map(|w| item(w, w.sizes()[0])).into();
        for turn in 0..60 {
            let n = items.len();
            items.rotate_left(1);
            items.swap(turn % n, (turn * 7 + 3) % n);
            let i = (turn * 5) % n;
            items[i].size = next_size(items[i]);
            let c = cells(&items);
            let (places, _) = pack(&c);
            let rects: Vec<Rect> = c
                .iter()
                .zip(places)
                .map(|(c, p)| place(*c, p, 328.0, ROW).shrink(0.5))
                .collect();
            for (a, r) in rects.iter().enumerate() {
                assert!(r.left() >= 0.0 && r.right() <= 328.0);
                assert!(rects[a + 1..].iter().all(|o| !r.intersects(*o)));
            }
        }
    }

    #[test]
    fn a_menu_is_remembered() {
        let mut cfg = AppConfig::default();
        assert_eq!(load(&cfg, true), default_items(true));
        assert!(!load(&cfg, true).iter().any(|i| i.widget == Widget::Colors));
        let mine = [
            item(Widget::Notes, Size::Medium),
            item(Widget::Sound, Size::Small),
        ];
        store(&mut cfg, true, Some(&mine));
        let text = serde_json::to_string(&cfg).unwrap();
        let mut cfg: AppConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(load(&cfg, true), mine);
        assert_eq!(load(&cfg, false), default_items(false));

        // An empty menu stays empty, and what isn't known is left out.
        store(&mut cfg, false, Some(&[]));
        assert!(load(&cfg, false).is_empty());
        let odd = |widget: &str, size: &str| Placed {
            widget: widget.into(),
            size: size.into(),
        };
        cfg.left_menu = Some(vec![odd("later", "large"), odd("brightness", "huge")]);
        assert_eq!(load(&cfg, false), [item(Widget::Brightness, Size::Large)]);
        store(&mut cfg, true, None);
        assert_eq!(load(&cfg, true), default_items(true));
    }

    struct Screen {
        ctx: egui::Context,
        cfg: AppConfig,
        items: Vec<Item>,
        time: f64,
    }

    impl Screen {
        fn frame(&mut self, events: Vec<Event>) -> (Edit, Vec<(String, Pos2)>) {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(328.0, 900.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut result = Edit::Nothing;
            let out = self.ctx.clone().run(input, |ctx| {
                let all = egui::CentralPanel::default().frame(egui::Frame::NONE);
                all.show(ctx, |ui| result = edit(ui, &mut self.items, &self.cfg));
            });
            let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            });
            (result, texts.collect())
        }

        fn find(&mut self, name: &str) -> Pos2 {
            (0..4).for_each(|_| drop(self.frame(vec![])));
            let texts = self.frame(vec![]).1;
            let found = texts.iter().find(|t| t.0 == name);
            found.unwrap_or_else(|| panic!("no {name} in {texts:?}")).1
        }

        fn button(&mut self, pos: Pos2, pressed: bool) -> Edit {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }])
            .0
        }

        fn click(&mut self, pos: Pos2) -> Edit {
            self.frame(vec![Event::PointerMoved(pos)]);
            self.button(pos, true);
            self.button(pos, false)
        }

        fn order(&self) -> Vec<Widget> {
            self.items.iter().map(|i| i.widget).collect()
        }
    }

    #[test]
    fn widgets_are_dragged_sized_removed_and_added() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut s = Screen {
            ctx,
            cfg: AppConfig::default(),
            items: vec![
                item(Widget::Hyper, Size::Medium),
                item(Widget::Awake, Size::Medium),
                item(Widget::Video, Size::Medium),
            ],
            time: 0.0,
        };
        use Widget::*;

        // The first one goes to the place of the last.
        let (from, to) = (s.find("Hyper Key"), s.find("Download video"));
        s.frame(vec![Event::PointerMoved(from)]);
        s.button(from, true);
        for step in 1..=10 {
            let at = from + (to - from) * step as f32 / 10.0;
            assert_eq!(s.frame(vec![Event::PointerMoved(at)]).0, Edit::Nothing);
        }
        assert_eq!(s.order(), [Awake, Video, Hyper]);
        // Holding still changes nothing more.
        (0..10).for_each(|_| drop(s.frame(vec![])));
        assert_eq!(s.order(), [Awake, Video, Hyper]);
        assert_eq!(s.button(to, false), Edit::Save);

        // The buttons are in the corners of each.
        let corner = |place: (usize, usize), top: f32, x: f32| {
            let c = Video.cells(Size::Medium);
            let r = place_of(c, place).translate(Vec2::new(0.0, top));
            Pos2::new(
                if x < 0.0 { r.right() + x } else { r.left() + x },
                r.top() + 12.0,
            )
        };
        fn place_of(c: Cells, at: (usize, usize)) -> Rect {
            super::place(c, at, 328.0, EDIT_ROW)
        }
        let top = s.find("Keep Awake").y - EDIT_ROW / 2.0;
        assert_eq!(s.click(corner((2, 0), top, -12.0)), Edit::Save);
        assert_eq!(s.items[1], item(Video, Size::Large));
        assert_eq!(s.click(corner((0, 0), top, 12.0)), Edit::Save);
        assert_eq!(s.order(), [Video, Hyper]);

        let at = s.find("Match colors");
        assert_eq!(s.click(at), Edit::Save);
        assert_eq!(s.order(), [Video, Hyper, Colors]);

        // What is turned off can't be seen or added, and comes back in the end.
        s.cfg.set_feature(Feature::HyperKey, false);
        let texts = s.frame(vec![]).1;
        assert!(!texts.iter().any(|t| t.0 == "Hyper Key"));
        assert_eq!(s.order(), [Video, Colors, Hyper]);
        let done = s.find("Done");
        assert_eq!(s.click(done), Edit::Done);
    }
}
