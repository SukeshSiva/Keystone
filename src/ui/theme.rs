use eframe::egui::{
    self, text::LayoutJob, text::TextWrapping, Color32, CornerRadius, FontData, FontDefinitions,
    FontFamily, FontId, Margin, RichText, Stroke, Vec2,
};
use std::sync::Arc;

const fn white(alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
}

// Neutral dark glass. White is the accent, green only ever means "on". Surfaces are
// thin layers of white over the blurred window background.
pub const TINT: [u8; 3] = [20, 20, 22];
pub const WINDOW_BG: Color32 = Color32::from_rgba_premultiplied(13, 13, 14, 168);
pub const SIDEBAR_BG: Color32 = Color32::from_rgba_premultiplied(12, 12, 13, 196);
pub const CARD_BG: Color32 = white(15);
pub const CARD_HOVER: Color32 = white(30);
pub const INPUT_BG: Color32 = white(18);
pub const BORDER: Color32 = white(20);
pub const BORDER_STRONG: Color32 = white(48);
/// Menus and dialogs float over other content, so they are not see-through.
pub const SOLID: Color32 = Color32::from_rgb(34, 34, 37);

pub const ACCENT: Color32 = Color32::from_rgb(246, 246, 246);
pub const ON_ACCENT: Color32 = Color32::from_rgb(20, 20, 21);
pub const ACCENT_SOFT: Color32 = white(28);
pub const CYAN: Color32 = Color32::from_rgb(214, 214, 219);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 240, 242);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(190, 190, 197);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(164, 164, 172);

pub const GREEN: Color32 = Color32::from_rgb(76, 195, 122);
pub const GREEN_SOFT: Color32 = Color32::from_rgb(27, 47, 35);
pub const AMBER: Color32 = Color32::from_rgb(232, 180, 88);
pub const AMBER_SOFT: Color32 = Color32::from_rgb(51, 42, 26);
pub const RED: Color32 = Color32::from_rgb(240, 116, 112);

/// Glyphs from Segoe Fluent Icons, which ships with Windows 11.
pub mod glyph {
    pub const DISPLAY: &str = "\u{E7F4}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const APPS: &str = "\u{E71D}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const ADD: &str = "\u{E710}";
    pub const AWAKE: &str = "\u{E706}";
    pub const CLOSE: &str = "\u{E711}";
    pub const EXPAND: &str = "\u{E740}";
    pub const POP_OUT: &str = "\u{E8A7}";
    pub const ARCHIVE: &str = "\u{E7B8}";
    pub const COPY: &str = "\u{E8C8}";
    pub const NOTE: &str = "\u{E70B}";
    pub const BACK: &str = "\u{E72B}";
    pub const MORE: &str = "\u{E712}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const PREVIOUS: &str = "\u{E76B}";
    pub const NEXT: &str = "\u{E76C}";
    pub const PICTURE: &str = "\u{E8B9}";
    pub const POWER: &str = "\u{E7E8}";
    pub const LOCK: &str = "\u{E72E}";
    pub const OPEN: &str = "\u{E70D}";
    pub const MOON: &str = "\u{E708}";
    pub const UP: &str = "\u{E70E}";
    pub const STAR: &str = "\u{E734}";
    pub const STARRED: &str = "\u{E735}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const DELETE: &str = "\u{E74D}";
    pub const CLEAN: &str = "\u{EA99}";
    pub const TOOLS: &str = "\u{E90F}";
    pub const EDIT: &str = "\u{E70F}";
    pub const SPEAKER: &str = "\u{E767}";
    pub const COLOR: &str = "\u{E790}";
    pub const COFFEE: &str = "\u{EC32}";
    pub const PLUGIN: &str = "\u{EA86}";
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn icons() -> FontFamily {
    FontFamily::Name("icons".into())
}

/// Uses the Windows fonts, keeping the built-in ones as a fallback.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let builtin = fonts.families[&FontFamily::Proportional].clone();
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut family = |name: &str, files: &[&str]| {
        let found = files
            .iter()
            .find_map(|f| std::fs::read(format!("{dir}\\Fonts\\{f}")).ok());
        let mut list = builtin.clone();
        if let Some(data) = found {
            fonts
                .font_data
                .insert(name.to_owned(), Arc::new(FontData::from_owned(data)));
            list.insert(0, name.to_owned());
        }
        list
    };
    let regular = family("regular", &["segoeui.ttf"]);
    let bold = family("semibold", &["seguisb.ttf", "segoeuib.ttf"]);
    let icon = family("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    fonts.families.insert(FontFamily::Proportional, regular);
    fonts.families.insert(semibold(), bold);
    fonts.families.insert(icons(), icon);
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &egui::Context) {
    install_fonts(ctx);

    let mut v = egui::Visuals::dark();
    v.panel_fill = WINDOW_BG;
    v.window_fill = SOLID;
    v.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = INPUT_BG;
    v.faint_bg_color = CARD_BG;
    v.code_bg_color = INPUT_BG;
    v.override_text_color = None;
    v.selection.bg_fill = Color32::from_rgb(70, 84, 112);
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD_BG;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    w.noninteractive.corner_radius = r;
    for (state, fill) in [
        (&mut w.inactive, INPUT_BG),
        (&mut w.hovered, white(36)),
        (&mut w.active, white(48)),
        (&mut w.open, white(36)),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        state.corner_radius = r;
        state.expansion = 0.0;
    }
    // Keyboard focus stays visible.
    w.active.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    w.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    ctx.set_visuals(v);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.window_margin = Margin::same(20);
    for (kind, size) in [
        (egui::TextStyle::Body, 13.5),
        (egui::TextStyle::Button, 13.5),
        (egui::TextStyle::Small, 12.0),
    ] {
        style.text_styles.insert(kind, FontId::proportional(size));
    }
    ctx.set_style(style);
}

/// Everything a little smaller and closer together, for a window that shouldn't take
/// much of the screen.
pub fn compact(ctx: &egui::Context) {
    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(6.0, 5.0);
        style.spacing.button_padding = Vec2::new(8.0, 3.0);
        style.spacing.interact_size.y = 24.0;
        style.spacing.window_margin = Margin::same(12);
        let heading = FontId::new(15.0, semibold());
        style.text_styles.insert(egui::TextStyle::Heading, heading);
        for kind in [egui::TextStyle::Body, egui::TextStyle::Button] {
            style.text_styles.insert(kind, FontId::proportional(13.0));
        }
    });
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text)
        .font(FontId::new(size, semibold()))
        .color(TEXT_PRIMARY)
}

pub fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(bold(title, 14.5));
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD_BG)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(18, 16))
}

/// A row inside a card.
pub fn item_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(INPUT_BG)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(14, 10))
}

pub fn pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).size(12.0));
        });
}

pub fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(bold(text, 13.5).color(ON_ACCENT))
            .fill(ACCENT)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8)),
    )
}

pub fn danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).color(RED)))
}

pub fn icon_button(ui: &mut egui::Ui, g: &str, tip: &str) -> egui::Response {
    sized_icon_button(ui, g, tip, 30.0)
}

pub fn sized_icon_button(ui: &mut egui::Ui, g: &str, tip: &str, size: f32) -> egui::Response {
    let resp = icon_in(ui, g, tip, size, TEXT_SECONDARY, TEXT_PRIMARY);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    resp
}

/// An icon that is green while what it switches is on.
pub fn icon_switch(ui: &mut egui::Ui, g: &str, name: &str, tip: &str, size: f32, on: bool) -> bool {
    let (color, hover) = match on {
        true => (GREEN, GREEN),
        false => (TEXT_SECONDARY, TEXT_PRIMARY),
    };
    let resp = icon_in(ui, g, tip, size, color, hover);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, name));
    resp.clicked()
}

fn icon_in(
    ui: &mut egui::Ui,
    g: &str,
    tip: &str,
    size: f32,
    color: Color32,
    hover: Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    if resp.hovered() || resp.has_focus() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), CARD_HOVER);
    }
    let color = if resp.hovered() { hover } else { color };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        g,
        FontId::new((size * 0.47).round(), icons()),
        color,
    );
    resp.on_hover_text(tip)
}

pub fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(40.0, 22.0), egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let value = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, value, label));
    let t = ui.ctx().animate_bool_responsive(resp.id, value);
    let track = if value { GREEN } else { BORDER_STRONG };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(11), track);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(13),
            Stroke::new(1.5_f32, ACCENT),
            egui::StrokeKind::Outside,
        );
    }
    let x = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), t);
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), 8.0, Color32::WHITE);
    resp
}

/// A setting: name and explanation on the left, its control on the right.
pub fn setting_row(
    ui: &mut egui::Ui,
    title: &str,
    detail: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.set_max_width((ui.available_width() - 260.0).max(160.0));
            ui.label(title);
            if !detail.is_empty() {
                ui.label(RichText::new(detail).size(12.0).color(TEXT_MUTED));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

pub fn toggle_row(ui: &mut egui::Ui, title: &str, detail: &str, on: &mut bool) -> bool {
    let mut changed = false;
    setting_row(ui, title, detail, |ui| {
        changed = toggle(ui, on, title).changed();
    });
    changed
}

/// A one-line text field as tall as the buttons next to it.
pub fn text_field(ui: &mut egui::Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let hint = RichText::new(hint).color(TEXT_MUTED);
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .margin(Margin::symmetric(10, 7))
            .desired_width(width),
    )
}

/// Mutually exclusive options in one control, for `setting_row`. Returns the option clicked.
pub fn segmented<'a>(
    ui: &mut egui::Ui,
    options: &[(&'a str, &str)],
    current: &str,
) -> Option<&'a str> {
    let mut picked = None;
    egui::Frame::new()
        .fill(INPUT_BG)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            // Reversed, because it sits in a layout that runs from the right.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (value, label) in options.iter().rev() {
                    let active = *value == current;
                    let text = RichText::new(*label).color(if active {
                        ON_ACCENT
                    } else {
                        TEXT_SECONDARY
                    });
                    let b = egui::Button::new(text)
                        .fill(if active { ACCENT } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(0.0, 26.0));
                    if ui.add(b).clicked() && !active {
                        picked = Some(*value);
                    }
                }
            });
        });
    picked
}

/// Buttons that share the whole width evenly. Returns the value of the one that was clicked.
pub fn equal_buttons<T: Copy>(ui: &mut egui::Ui, options: &[(T, &str)]) -> Option<T> {
    let mut picked = None;
    ui.horizontal(|ui| {
        let gap = 6.0;
        ui.spacing_mut().item_spacing.x = gap;
        ui.spacing_mut().button_padding.x = 2.0;
        let n = options.len() as f32;
        let size = Vec2::new((ui.available_width() - gap * (n - 1.0)) / n, 30.0);
        for (value, label) in options {
            if ui.add_sized(size, egui::Button::new(*label)).clicked() {
                picked = Some(*value);
            }
        }
    });
    picked
}

/// A line of the sidebar. `on` is false for what is turned off.
pub fn nav_item(ui: &mut egui::Ui, g: &str, label: &str, active: bool, on: bool) -> egui::Response {
    let size = Vec2::new(ui.available_width(), 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(9), ACCENT_SOFT);
    } else if resp.hovered() || resp.has_focus() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(9), CARD_BG);
    }
    let color = match (active || resp.hovered(), on) {
        (true, _) => TEXT_PRIMARY,
        (false, true) => TEXT_SECONDARY,
        (false, false) => TEXT_MUTED.gamma_multiply(0.75),
    };
    let mut room = size.x - 46.0;
    if !on {
        room -= 24.0;
        ui.painter().text(
            rect.right_center() - Vec2::new(10.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            "Off",
            FontId::proportional(11.5),
            TEXT_MUTED,
        );
    }
    ui.painter().text(
        rect.left_center() + Vec2::new(20.0, 0.0),
        egui::Align2::CENTER_CENTER,
        g,
        FontId::new(15.0, icons()),
        color,
    );
    // A plugin can have any name.
    let mut job = LayoutJob::simple_singleline(label.into(), FontId::proportional(13.5), color);
    job.wrap = TextWrapping::truncate_at_width(room);
    let text = ui.painter().layout_job(job);
    let at = rect.left_center() + Vec2::new(40.0, -text.size().y / 2.0);
    ui.painter().galley(at, text, color);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, label)
    });
    resp
}

/// The Keystone mark as a texture.
pub fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let n = 96;
    let rgba = crate::icon::render(n, crate::icon::Style::App);
    let image = egui::ColorImage::from_rgba_unmultiplied([n as usize; 2], &rgba);
    ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
}

/// A checkbox whose empty box stands out against the glass.
pub fn checkbox(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.5_f32, TEXT_MUTED);
        ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);
        ui.checkbox(on, "")
    })
    .inner
}

pub fn icon_text(g: &str) -> RichText {
    RichText::new(g).font(FontId::new(14.0, icons()))
}

/// A choice that can be on or off next to others.
pub fn chip(ui: &mut egui::Ui, text: &str, on: bool) -> egui::Response {
    let (fg, bg) = match on {
        true => (ON_ACCENT, ACCENT),
        false => (TEXT_SECONDARY, INPUT_BG),
    };
    let r = ui.add(egui::Button::new(RichText::new(text).color(fg)).fill(bg));
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, text));
    r
}

/// A round color to pick, with a dot under it when that color was edited.
pub fn swatch(
    ui: &mut egui::Ui,
    name: &str,
    color: Color32,
    active: bool,
    edited: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 30.0), egui::Sense::click());
    let center = rect.center_top() + Vec2::new(0.0, 12.0);
    ui.painter().circle_filled(center, 8.0, color);
    if active || resp.hovered() || resp.has_focus() {
        let ring = if active { ACCENT } else { TEXT_MUTED };
        ui.painter()
            .circle_stroke(center, 10.5, Stroke::new(1.5_f32, ring));
    }
    if edited {
        let dot = rect.center_bottom() - Vec2::new(0.0, 3.0);
        ui.painter().circle_filled(dot, 2.0, TEXT_PRIMARY);
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, active, name)
    });
    resp.on_hover_text(name)
}

/// A list to choose from that is exactly this wide, and shortens what doesn't fit.
pub fn dropdown(
    ui: &mut egui::Ui,
    id: &str,
    text: impl Into<egui::WidgetText>,
    (width, height): (f32, f32),
    list: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let size = Vec2::new(width, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(text)
            .width(width)
            .height(height)
            .truncate()
            .show_ui(ui, list)
            .response
    })
    .inner
}
