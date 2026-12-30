//! The formatted text of a note in the panel.

use super::theme;
use crate::markdown::{self, Style};
use eframe::egui::{
    text::{LayoutJob, TextFormat},
    Color32, FontFamily, FontId, Stroke,
};

pub struct Look {
    pub size: f32,
    pub text: Color32,
    pub dim: Color32,
}

/// Text to edit. It keeps every character, so marks that are hidden become tiny. `caret` is
/// the selection in characters, whose lines show their marks.
pub fn editable(text: &str, look: &Look, caret: Option<(usize, usize)>) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut at = 0;
    for (i, line) in markdown::read(text).into_iter().enumerate() {
        let first = line.parts.first().map(|p| p.1).unwrap_or_default();
        let end = at + text[line.range.clone()].chars().count();
        let marks = caret.is_some_and(|(from, to)| from <= end && to >= at);
        if i > 0 {
            let plain = Style {
                heading: first.heading,
                ..Default::default()
            };
            job.append("\n", 0.0, format(plain, look));
        }
        for (range, style) in line.parts {
            let mut format = format(style, look);
            if style.mark && !marks {
                format.font_id.size = 0.01;
                format.color = Color32::TRANSPARENT;
                format.background = Color32::TRANSPARENT;
            }
            job.append(&text[range], 0.0, format);
        }
        at = end + 1;
    }
    job
}

/// Text to read, without the marks.
pub fn readable(text: &str, look: &Look) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (i, line) in markdown::read(text).into_iter().enumerate() {
        if i > 0 {
            job.append("\n", 0.0, format(Style::default(), look));
        }
        for (range, style) in line.parts {
            if !style.mark {
                job.append(&text[range], 0.0, format(style, look));
            }
        }
    }
    job
}

fn format(s: Style, look: &Look) -> TextFormat {
    let larger = [1.0, 1.5, 1.35, 1.2, 1.1, 1.05, 1.0][s.heading.min(6) as usize];
    let family = match s {
        _ if s.code => FontFamily::Monospace,
        _ if s.bold || s.heading > 0 => theme::semibold(),
        _ => FontFamily::Proportional,
    };
    let color = match s {
        _ if s.mark || s.dim => look.dim,
        _ if s.bullet || s.tag => Color32::from_rgb(255, 184, 108),
        _ if s.link => Color32::from_rgb(130, 190, 255),
        _ => look.text,
    };
    let line = |on: bool| {
        if on {
            Stroke::new(1.0_f32, color)
        } else {
            Stroke::NONE
        }
    };
    TextFormat {
        font_id: FontId::new(look.size * larger, family),
        color,
        background: match s {
            _ if s.highlight => Color32::from_rgb(128, 106, 10),
            _ if s.code => Color32::from_white_alpha(22),
            _ => Color32::TRANSPARENT,
        },
        italics: s.italic,
        strikethrough: line(s.strike),
        underline: line(s.link && !s.mark),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    const LOOK: Look = Look {
        size: 14.0,
        text: Color32::WHITE,
        dim: Color32::GRAY,
    };

    #[test]
    fn editing_keeps_every_character() {
        for text in [
            "# A\n- [ ] **b** `c`\n\n[d](https://e.f)",
            "",
            "\n",
            "**ä**\n",
        ] {
            for caret in [None, Some((0, 0)), Some((2, 9))] {
                assert_eq!(editable(text, &LOOK, caret).text, text);
            }
        }
        let read = readable("# A\n- [ ] **b** [d](https://e.f)", &LOOK);
        assert_eq!(read.text, "A\n[ ] b d");
    }

    #[test]
    fn hidden_marks_take_no_room() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut widths = Vec::new();
        let _ = ctx.run(Default::default(), |ctx| {
            widths.clear();
            for (text, caret) in [
                ("[ab](https://example.com/a/long/address)", None),
                ("[ab](https://example.com/a/long/address)", Some((1, 1))),
                ("ab", None),
            ] {
                let job = editable(text, &LOOK, caret);
                widths.push(ctx.fonts(|f| f.layout_job(job)).size().x);
            }
        });
        assert!(widths[0] < widths[2] + 2.0, "{widths:?}");
        assert!(widths[1] > widths[2] + 50.0, "{widths:?}");
    }
}
