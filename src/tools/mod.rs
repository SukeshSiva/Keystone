//! The tools of Keystone, each in a file of its own: what it is called, its page, its
//! shortcuts, and what it does in the tray. Nothing else has to know how one works.
//!
//! To add one: make a file here like the others, give it a name in
//! `core::features::Feature`, and put its `TOOL` in `ALL`. It then shows up in the
//! sidebar, the search and the list of tools, and can be turned off.

mod app_shortcuts;
mod brightness;
mod clean;
mod colors;
mod hyper_key;
mod keep_awake;
mod notes;
mod presets;
mod privacy_lights;
mod screens_off;
mod sound;
mod startup;
mod videos;

use crate::config::AppConfig;
use crate::core::features::Feature;
use crate::core::hotkeys::HotkeyAction;
use crate::tray::Tray;
pub use crate::ui::shell::Shell;
use eframe::egui;

/// In the order they are listed.
pub static ALL: [&Tool; 13] = [
    &presets::TOOL,
    &brightness::TOOL,
    &colors::TOOL,
    &screens_off::TOOL,
    &hyper_key::TOOL,
    &app_shortcuts::TOOL,
    &clean::TOOL,
    &notes::TOOL,
    &sound::TOOL,
    &videos::TOOL,
    &keep_awake::TOOL,
    &startup::TOOL,
    &privacy_lights::TOOL,
];

/// Takes an action, its modifiers, its key and a name for people.
pub type Shortcuts<'a> = dyn FnMut(HotkeyAction, u32, u32, &str) + 'a;

/// None of this is used while the tool is off, except `tray`, which ends it then.
pub struct Tool {
    pub id: Feature,
    /// Its name in the settings file.
    pub key: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub icon: &'static str,
    pub group: Group,
    /// What else people may search for.
    pub words: &'static str,
    /// Whether it does something all the time, or only when it is used.
    pub background: bool,
    /// Made when its page is opened, and gone when that is left.
    pub page: fn() -> Box<dyn Page>,
    pub shortcuts: fn(&AppConfig, &mut Shortcuts),
    /// Runs in the tray whenever the settings changed, with whether the tool is on.
    pub tray: Option<fn(&mut Tray, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Screens,
    Keyboard,
    Media,
    System,
}

impl Group {
    pub const ALL: [Self; 4] = [Self::Screens, Self::Keyboard, Self::Media, Self::System];

    pub fn name(self) -> &'static str {
        match self {
            Self::Screens => "Screens",
            Self::Keyboard => "Keyboard",
            Self::Media => "Notes and media",
            Self::System => "System",
        }
    }
}

/// A page of the main window. Its title and the switch are drawn for it.
pub trait Page {
    /// Buttons next to the title, from the right.
    fn header(&mut self, _: &mut egui::Ui, _: &mut Shell) {}
    fn draw(&mut self, ui: &mut egui::Ui, shell: &mut Shell);
    /// What is above everything else.
    fn dialogs(&mut self, _: &egui::Context, _: &mut Shell) {}
    /// When another page is opened, the tool is turned off or the window is closed.
    fn leave(&mut self, _: &mut Shell) {}
    /// How wide it may get.
    fn width(&self) -> f32 {
        860.0
    }
    fn scrolls(&self) -> bool {
        true
    }
}

pub fn tool(f: Feature) -> &'static Tool {
    let found = ALL.iter().find(|t| t.id == f);
    found.expect("every feature has a tool")
}

/// Whether what was typed is about this. Every word has to be in it somewhere.
pub fn matches(search: &str, name: &str, detail: &str, words: &str) -> bool {
    let all = format!("{name} {detail} {words}").to_lowercase();
    let search = search.to_lowercase();
    search.split_whitespace().all(|w| all.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feature_has_one_tool() {
        for f in Feature::ALL {
            assert_eq!(ALL.iter().filter(|t| t.id == f).count(), 1, "{f:?}");
        }
        let mut keys: Vec<&str> = ALL.iter().map(|t| t.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), ALL.len());
        // Together in the list, as the sidebar has a title for each group.
        let groups: Vec<Group> = ALL.iter().map(|t| t.group).collect();
        assert_eq!(groups.chunk_by(|a, b| a == b).count(), Group::ALL.len());
    }

    #[test]
    fn a_search_finds_tools_by_what_they_do() {
        let find = |s: &str| -> Vec<Feature> {
            let hit = |t: &&&Tool| matches(s, t.name, t.detail, t.words);
            ALL.iter().filter(hit).map(|t| t.id).collect()
        };
        assert_eq!(find("delay"), [Feature::Sound]);
        assert_eq!(find("caps"), [Feature::HyperKey]);
        assert_eq!(find("YouTube"), [Feature::Videos]);
        assert_eq!(find("monitor bright"), [Feature::Brightness]);
        assert_eq!(find("").len(), ALL.len());
        assert!(find("zebra").is_empty());
    }
}
