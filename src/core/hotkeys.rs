use super::features::Feature;
use crate::config::AppConfig;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT,
};

const FIRST_ID: i32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyAction {
    CyclePreset,
    QuickToggle,
    NewNote,
    ToggleNotes,
    ApplyPreset(String),
    LaunchApp(String),
}

pub struct Binding {
    pub action: HotkeyAction,
    pub mods: u32,
    pub vk: u32,
    pub label: String,
}

/// Every shortcut that is set.
pub fn bindings(cfg: &AppConfig) -> Vec<Binding> {
    let mut list = Vec::new();
    let mut add = |action, mods, vk, label: &str| {
        if vk != 0 {
            let label = label.to_owned();
            list.push(Binding {
                action,
                mods,
                vk,
                label,
            });
        }
    };
    if cfg.has(Feature::Presets) {
        add(
            HotkeyAction::CyclePreset,
            cfg.cycle_hotkey_modifiers,
            cfg.cycle_hotkey_vk,
            "Next preset",
        );
        add(
            HotkeyAction::QuickToggle,
            cfg.hotkey_modifiers,
            cfg.hotkey_vk,
            "Toggle selected monitors",
        );
        for p in &cfg.presets {
            let action = HotkeyAction::ApplyPreset(p.id.clone());
            add(action, p.hotkey_modifiers, p.hotkey_vk, &p.name);
        }
    }
    if cfg.has(Feature::Notes) {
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
    if cfg.has(Feature::Apps) {
        for a in &cfg.app_shortcuts {
            let action = HotkeyAction::LaunchApp(a.id.clone());
            add(action, a.hotkey_modifiers, a.hotkey_vk, &a.name);
        }
    }
    list
}

pub fn make_chord_key(mods: u32, vk: u32) -> u32 {
    ((mods & 0x0F) << 16) | (vk & 0xFFFF)
}

/// Whether Windows would still hand out this shortcut.
pub fn is_free(mods: u32, vk: u32) -> bool {
    unsafe {
        let ok = RegisterHotKey(std::ptr::null_mut(), 1, mods | MOD_NOREPEAT, vk) != 0;
        if ok {
            UnregisterHotKey(std::ptr::null_mut(), 1);
        }
        ok
    }
}

#[derive(Default)]
pub struct HotkeyManager {
    by_id: HashMap<i32, HotkeyAction>,
    by_chord: HashMap<u32, HotkeyAction>,
}

impl HotkeyManager {
    pub fn unregister_all(&mut self, hwnd: HWND) {
        for (id, _) in self.by_id.drain() {
            unsafe { UnregisterHotKey(hwnd, id) };
        }
        self.by_chord.clear();
    }

    pub fn register_all(&mut self, hwnd: HWND, cfg: &AppConfig) {
        self.unregister_all(hwnd);
        for (i, b) in bindings(cfg).into_iter().enumerate() {
            let id = FIRST_ID + i as i32;
            let chord = make_chord_key(b.mods, b.vk);
            self.by_chord
                .entry(chord)
                .or_insert_with(|| b.action.clone());
            if unsafe { RegisterHotKey(hwnd, id, b.mods | MOD_NOREPEAT, b.vk) } != 0 {
                self.by_id.insert(id, b.action);
            } else {
                AppConfig::log(&format!("Shortcut for '{}' is taken", b.label));
            }
        }
    }

    pub fn lookup_id(&self, id: i32) -> Option<HotkeyAction> {
        self.by_id.get(&id).cloned()
    }

    pub fn lookup_chord(&self, mods: u32, vk: u32) -> Option<HotkeyAction> {
        self.by_chord.get(&make_chord_key(mods, vk)).cloned()
    }
}
