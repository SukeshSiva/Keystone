//! A slider for fine work: it never jumps to the pointer, and moves slowly.

use super::theme::{self, glyph};
use eframe::egui::{self, Color32, CornerRadius, Mesh, RichText, Stroke, Vec2};

pub struct Slider<'a> {
    pub label: &'a str,
    /// What it does, in a few words.
    pub hint: &'a str,
    /// What the two ends mean, written under the track.
    pub ends: Option<(&'a str, &'a str)>,
    pub min: f64,
    pub max: f64,
    /// Where it does nothing. Shown as 0.
    pub neutral: f64,
    pub decimals: usize,
    /// The colors along the track.
    pub track: &'a [Color32],
    /// Follows the pointer one to one, and is slow with Shift instead of by itself.
    pub direct: bool,
}

pub const HELP: &str = "Drag anywhere on it. Hold Ctrl for fast or Shift for extra fine. \
                        Arrow keys work too, and a double-click resets it.";

/// Returns whether the value changed.
pub fn show(ui: &mut egui::Ui, id: egui::Id, value: &mut f64, s: &Slider) -> bool {
    let least = 0.5 * 10f64.powi(-(s.decimals as i32));
    let off = (*value - s.neutral).abs() > least;
    draw(ui, id, value, s, off, true)
}

/// For a value from 0 up that has no neutral position.
pub fn show_plain(ui: &mut egui::Ui, id: egui::Id, value: &mut f64, s: &Slider) -> bool {
    draw(ui, id, value, s, false, false)
}

fn draw(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &mut f64,
    s: &Slider,
    off: bool,
    signed: bool,
) -> bool {
    let before = *value;
    let width = ui.available_width();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        header(ui, width, value, s, off, signed);
        track(ui, id, width, value, s, signed);
        if let Some((low, high)) = s.ends {
            ui.allocate_ui_with_layout(
                Vec2::new(width, 16.0),
                egui::Layout::right_to_left(egui::Align::Min),
                |ui| {
                    let small = |t: &str| {
                        let text = RichText::new(t).size(12.0).color(theme::TEXT_MUTED);
                        egui::Label::new(text).selectable(false)
                    };
                    ui.add(small(high));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                        ui.add(small(low).truncate());
                    });
                },
            );
        }
    });
    *value = value.clamp(s.min, s.max);
    *value != before
}

fn header(ui: &mut egui::Ui, width: f32, value: &mut f64, s: &Slider, off: bool, signed: bool) {
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(Vec2::new(width, 24.0), layout, |ui| {
        let mut shown = *value - s.neutral;
        let decimals = s.decimals;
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
        ui.spacing_mut().interact_size = Vec2::new(52.0, 22.0);
        ui.spacing_mut().button_padding = Vec2::new(4.0, 2.0);
        if ui.add(number).on_hover_text("Click to type").changed() {
            *value = shown + s.neutral;
        }
        if off && theme::sized_icon_button(ui, glyph::UNDO, "Reset", 22.0).clicked() {
            *value = s.neutral;
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let mut job = egui::text::LayoutJob::default();
            let font = |size| egui::FontId::proportional(size);
            let plain = |f, color| egui::TextFormat::simple(f, color);
            job.append(s.label, 0.0, plain(font(13.5), theme::TEXT_PRIMARY));
            if !s.hint.is_empty() {
                let mut both = job.clone();
                both.append(s.hint, 8.0, plain(font(12.0), theme::TEXT_MUTED));
                // Where there is no room for the hint, it is only in the tooltip.
                if ui.fonts(|f| f.layout_job(both.clone())).size().x <= ui.available_width() {
                    job = both;
                }
            }
            ui.add(egui::Label::new(job).selectable(false).truncate())
                .on_hover_text(format!("{} {}\n{HELP}", s.label, s.hint));
        });
    });
}

fn track(ui: &mut egui::Ui, id: egui::Id, width: f32, value: &mut f64, s: &Slider, signed: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 20.0), egui::Sense::hover());
    let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
    let bar = rect.shrink2(Vec2::new(8.0, 6.0));
    let span = s.max - s.min;

    let mods = ui.input(|i| i.modifiers);
    if resp.dragged() {
        let direct = span / bar.width().max(1.0) as f64;
        let slow = span / 1000.0;
        let per_point = match (s.direct, mods.shift, mods.ctrl) {
            (true, false, _) | (false, false, true) => direct,
            (false, true, _) => slow / 10.0,
            _ => slow,
        };
        *value += resp.drag_delta().x as f64 * per_point;
    }
    if signed && resp.double_clicked() {
        *value = s.neutral;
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
        let line = rect.top() + 1.0..=bar.top() - 1.0;
        p.vline(at(s.neutral), line, Stroke::new(1.0_f32, theme::TEXT_MUTED));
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
