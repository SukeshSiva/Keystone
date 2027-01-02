//! Sticky notes on the desktop and in the tray menu. What they do is in `crate::notes`.

use super::{Group, Page, Shell, Shortcuts, Tool};
use crate::config::AppConfig;
use crate::core::features::Feature;
use crate::core::hotkeys::HotkeyAction;
use crate::core::launcher;
use crate::ui::theme::{self, glyph};
use crate::{ipc, note_files};
use eframe::egui::{self, RichText};

pub static TOOL: Tool = Tool {
    id: Feature::Notes,
    key: "notes",
    name: "Sticky notes",
    detail: "Notes on the desktop and in the tray menu",
    icon: glyph::NOTE,
    group: Group::Media,
    words: "markdown todo task list write text folder",
    background: false,
    page: || Box::<Notes>::default(),
    shortcuts,
    tray: None,
};

fn shortcuts(cfg: &AppConfig, add: &mut Shortcuts) {
    add(
        HotkeyAction::NewNote,
        cfg.note_hotkey_modifiers,
        cfg.note_hotkey_vk,
        "New note",
    );
    add(
        HotkeyAction::ToggleNotes,
        cfg.notes_toggle_hotkey_modifiers,
        cfg.notes_toggle_hotkey_vk,
        "Show or hide notes",
    );
}

#[derive(Default)]
struct Notes;

impl Page for Notes {
    fn header(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        if theme::primary_button(ui, "New note").clicked() {
            ipc::notify_daemon(shell.msgs.note_new, 0, 0);
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell) {
        theme::card_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let folder = note_files::folder();
            let detail = match &folder {
                Some(f) if f.is_dir() => f.display().to_string(),
                Some(f) => format!("Can't find {}", f.display()),
                None => "Not chosen yet".to_owned(),
            };
            theme::setting_row(ui, "Save notes in", &detail, |ui| {
                if ui.button("Choose folder").clicked() {
                    shell.ask_notes_folder = true;
                }
                if let Some(f) = folder.filter(|f| f.is_dir()) {
                    if ui.button("Open").clicked() {
                        launcher::open_folder(&f);
                    }
                }
            });
            shell.shortcut_row(
                ui,
                HotkeyAction::NewNote,
                "New note",
                "From anywhere in Windows",
                |c| (&mut c.note_hotkey_modifiers, &mut c.note_hotkey_vk),
            );
            shell.shortcut_row(
                ui,
                HotkeyAction::ToggleNotes,
                "Show or hide notes",
                "Clears your desktop without closing them",
                |c| {
                    let vk = &mut c.notes_toggle_hotkey_vk;
                    (&mut c.notes_toggle_hotkey_modifiers, vk)
                },
            );
        });
        ui.add_space(12.0);

        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section(ui, "Keys inside a note");
            ui.add_space(4.0);
            egui::Grid::new("note keys")
                .num_columns(2)
                .spacing([28.0, 8.0])
                .show(ui, |ui| {
                    for (keys, what) in [
                        ("Ctrl + N", "New note"),
                        ("Ctrl + W", "Take the note off the desktop"),
                        ("Ctrl + L", "Make a line a task, tick it, or turn it back"),
                        ("Ctrl + plus, minus or 0", "Text size"),
                        ("Enter", "Continues a list; on an empty item, ends it"),
                    ] {
                        ui.label(RichText::new(keys).color(theme::TEXT_SECONDARY));
                        ui.label(what);
                        ui.end_row();
                    }
                });
        });
    }
}
