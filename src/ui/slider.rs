//! A slider for fine work: it never jumps to the pointer, and moves slowly.

use super::theme::{self, glyph};
use eframe::egui::{self, Color32, CornerRadius, Mesh, Stroke, Vec2};

pub struct Slider<'a> {
    pub label: &'a str,
    pub min: f64,
    pub max: f64,
    /// Where it does nothing. Shown as 0.
    pub neutral: f64,
    /// Where a reset goes: the value in the selected profile, or neutral.
    pub home: Option<f64>,
    pub home_name: &'a str,
    pub decimals: usize,
    /// The colors along the track.
    pub track: &'a [Color32],
    /// Whether it goes both ways from neutral. Without, it is a plain value from 0 up.
    pub signed: bool,
    /// Follows the pointer one to one, and is slow with Shift instead of by itself.
    pub direct: bool,
}

pub const HELP: &str = "Drag anywhere on it. Hold Ctrl for fast or Shift for extra fine. \
                        Arrow keys work too, and a double-click resets it.";

pub const HEIGHT: f32 = 22.0;
const NUMBER: f32 = 42.0;
const RESET: f32 = 16.0;
/// What is to the right of the track.
pub const AFTER_TRACK: f32 = NUMBER + RESET + 2.0;

/// Track, number and reset button in one line, as wide as there is room for. Returns
/// whether the value changed.
pub fn show(ui: &mut egui::Ui, id: egui::Id, value: &mut f64, s: &Slider) -> bool {
    let before = *value;
    let size = Vec2::new(ui.available_width(), HEIGHT);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            track(ui, id, size.x - AFTER_TRACK, value, s, s.signed);
            number(ui, value, s);
            let least = 0.5 * 10f64.powi(-(s.decimals as i32));
            match s.home.filter(|h| (*value - h).abs() > least) {
                Some(home) => {
                    let tip = match s.home_name {
                        "" => "Reset".to_owned(),
                        name => format!("Back to {name}"),
                    };
                    if theme::sized_icon_button(ui, glyph::UNDO, &tip, RESET).clicked() {
                        *value = home;
                    }
                }
                None => ui.add_space(RESET),
            }
        },
    );
    *value = value.clamp(s.min, s.max);
    *value != before
}

fn number(ui: &mut egui::Ui, value: &mut f64, s: &Slider) {
    let mut shown = *value - s.neutral;
    let (decimals, signed) = (s.decimals, s.signed);
    let number = egui::DragValue::new(&mut shown)
        .speed((s.max - s.min) / 1000.0)
        .range(s.min - s.neutral..=s.max - s.neutral)
        .update_while_editing(false)
        .custom_formatter(move |v, _| {
            if !signed {
                return format!("{v:.decimals$}");
            }
            let text = format!("{v:+.decimals$}");
            match text.trim_start_matches(['+', '-', '0', '.']).is_empty() {
                true => "0".into(),
                false => text,
            }
        });
    ui.scope(|ui| {
        ui.spacing_mut().interact_size = Vec2::new(NUMBER, 18.0);
        ui.spacing_mut().button_padding = Vec2::new(1.0, 1.0);
        let r = ui.add_sized([NUMBER, 18.0], number);
        r.on_hover_text("Click to type").changed()
    })
    .inner
    .then(|| *value = shown + s.neutral);
}

/// How far the held pointer went since the last frame. egui itself ignores the first few
/// points of a drag, and stops at the edge of the desktop, which both feel stuck.
fn moved(ui: &egui::Ui, id: egui::Id, resp: &egui::Response) -> f64 {
    /// Less than this can still be a click.
    const START: f32 = 1.5;
    let gone = id.with("gone");
    if !resp.is_pointer_button_down_on() {
        ui.data_mut(|d| d.remove::<(f32, bool)>(gone));
        return 0.0;
    }
    let (step, motion) = ui.input(|i| match i.pointer.any_pressed() {
        true => (0.0, 0.0),
        false => (i.pointer.delta().x, i.pointer.motion().map_or(0.0, |m| m.x)),
    });
    let step = match step == 0.0 && motion != 0.0 && at_edge(motion) {
        true => motion / ui.ctx().pixels_per_point(),
        false => step,
    };
    let (before, started) = ui.data(|d| d.get_temp(gone)).unwrap_or((0.0, false));
    let sum = before + step;
    let go = started || sum.abs() >= START;
    // What was held back at the start isn't lost.
    ui.data_mut(|d| d.insert_temp(gone, (if go { 0.0 } else { sum }, go)));
    if go {
        sum as f64
    } else {
        0.0
    }
}

/// Whether the pointer can't go further that way.
fn at_edge(way: f32) -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    unsafe {
        let mut at = POINT { x: 0, y: 0 };
        let next = if way > 0.0 { 1 } else { -1 };
        GetCursorPos(&mut at) != 0 && {
            at.x += next;
            MonitorFromPoint(at, MONITOR_DEFAULTTONULL).is_null()
        }
    }
}

fn track(ui: &mut egui::Ui, id: egui::Id, width: f32, value: &mut f64, s: &Slider, signed: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, HEIGHT), egui::Sense::hover());
    let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
    let bar = rect.shrink2(Vec2::new(8.0, 7.5));
    let span = s.max - s.min;

    let mods = ui.input(|i| i.modifiers);
    let moved = moved(ui, id, &resp);
    if moved != 0.0 {
        let direct = span / bar.width().max(1.0) as f64;
        let slow = span / 1000.0;
        let per_point = match (s.direct, mods.shift, mods.ctrl) {
            (true, false, _) | (false, false, true) => direct,
            (false, true, _) => slow / 10.0,
            _ => slow,
        };
        *value += moved * per_point;
    }
    if let Some(home) = s.home.filter(|_| resp.double_clicked()) {
        *value = home;
    }
    if resp.clicked() || resp.drag_started() {
        resp.request_focus();
    }
    if resp.has_focus() {
        // The arrows would otherwise move on to the next control.
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        let presses = |i: &egui::InputState, k| i.num_presses(k) as f64;
        let by = ui.input(|i| presses(i, egui::Key::ArrowRight) - presses(i, egui::Key::ArrowLeft));
        let step = if s.decimals == 0 { 1.0 } else { span / 2000.0 };
        *value += by * step * if mods.shift { 10.0 } else { 1.0 };
    }
    *value = value.clamp(s.min, s.max);
    let now = *value;
    resp.widget_info(|| egui::WidgetInfo::slider(true, now - s.neutral, s.label));
    let resp = resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);

    let p = ui.painter();
    let middle = ((s.neutral - s.min) / span) as f32;
    gradient(p, bar, s.track, if signed { middle } else { 0.5 });
    let at = |v: f64| bar.left() + bar.width() * ((v - s.min) / span) as f32;
    if signed {
        let line = rect.top() + 2.0..=bar.top() - 1.0;
        p.vline(at(s.neutral), line, Stroke::new(1.0_f32, theme::TEXT_MUTED));
    }
    if let Some(home) = s.home.filter(|h| (h - s.neutral).abs() > span / 200.0) {
        // Where the selected profile has it.
        let line = bar.bottom() + 1.0..=rect.bottom() - 2.0;
        p.vline(at(home), line, Stroke::new(2.0_f32, theme::AMBER));
    }
    let active = resp.hovered() || resp.dragged() || resp.has_focus();
    let center = egui::pos2(at(now), bar.center().y);
    p.circle_filled(center, 8.5, Color32::from_black_alpha(150));
    p.circle_filled(center, if active { 7.5 } else { 6.5 }, Color32::WHITE);
    if resp.has_focus() {
        p.circle_stroke(center, 10.0, Stroke::new(1.5_f32, theme::ACCENT));
    }
}

/// With an odd number of colors, the one in the middle sits at `middle`.
fn gradient(p: &egui::Painter, bar: egui::Rect, colors: &[Color32], middle: f32) {
    let r = bar.height() / 2.0;
    let round = CornerRadius::same(r as u8);
    let (Some(first), Some(last)) = (colors.first(), colors.last()) else {
        return;
    };
    // Round ends in the end colors, and the blend between them.
    let end = Vec2::new(r * 2.0, bar.height());
    p.rect_filled(egui::Rect::from_min_size(bar.min, end), round, *first);
    p.rect_filled(egui::Rect::from_min_size(bar.max - end, end), round, *last);
    let inner = bar.shrink2(Vec2::new(r, 0.0));
    let mut mesh = Mesh::default();
    for (i, c) in colors.iter().enumerate() {
        let t = i as f32 / (colors.len() - 1).max(1) as f32;
        let t = match colors.len() % 2 {
            1 if t <= 0.5 => t * 2.0 * middle,
            1 => middle + (t - 0.5) * 2.0 * (1.0 - middle),
            _ => t,
        };
        let x = egui::lerp(inner.left()..=inner.right(), t);
        mesh.colored_vertex(egui::pos2(x, inner.top()), *c);
        mesh.colored_vertex(egui::pos2(x, inner.bottom()), *c);
        if i > 0 {
            let n = 2 * i as u32;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    p.add(mesh);
}
