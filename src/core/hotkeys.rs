use crate::config::AppConfig;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT,
};

pub const HOTKEY_CYCLE_ID: i32 = 1001;
pub const HOTKEY_QUICK_TOGGLE_ID: i32 = 1002;
pub const HOTKEY_PRESET_BASE_ID: i32 = 2000;
pub const HOTKEY_APP_BASE_ID: i32 = 3000;

#[derive(Debug, Clone)]
pub enum HotkeyAction {
    CyclePreset,
    QuickToggle,
    ApplyPreset(String),
    LaunchApp(String),
}

pub struct HotkeyManager {
    registered_ids: Vec<i32>,
    by_id: HashMap<i32, HotkeyAction>,
    by_chord: HashMap<u32, HotkeyAction>,
}

impl Default for HotkeyManager {
    fn default() -> Self {
        Self {
            registered_ids: Vec::new(),
            by_id: HashMap::new(),
            by_chord: HashMap::new(),
        }
    }
}

pub fn make_chord_key(mods: u32, vk: u32) -> u32 {
    ((mods & 0x0F) << 16) | (vk & 0xFFFF)
}

impl HotkeyManager {
    pub fn unregister_all(&mut self, hwnd: HWND) {
        if !hwnd.is_null() {
            for id in self.registered_ids.drain(..) {
                unsafe {
                    UnregisterHotKey(hwnd, id);
                }
            }
        } else {
            self.registered_ids.clear();
        }
        self.by_id.clear();
        self.by_chord.clear();
    }

    pub fn register_all(&mut self, hwnd: HWND, cfg: &AppConfig) {
        self.unregister_all(hwnd);

        if cfg.cycle_hotkey_vk != 0 {
            let act = HotkeyAction::CyclePreset;
            self.by_chord.insert(
                make_chord_key(cfg.cycle_hotkey_modifiers, cfg.cycle_hotkey_vk),
                act.clone(),
            );
            self.try_reg(
                hwnd,
                HOTKEY_CYCLE_ID,
                cfg.cycle_hotkey_modifiers,
                cfg.cycle_hotkey_vk,
                act,
            );
        }

        if cfg.hotkey_vk != 0 {
            let act = HotkeyAction::QuickToggle;
            self.by_chord.insert(
                make_chord_key(cfg.hotkey_modifiers, cfg.hotkey_vk),
                act.clone(),
            );
            self.try_reg(
                hwnd,
                HOTKEY_QUICK_TOGGLE_ID,
                cfg.hotkey_modifiers,
                cfg.hotkey_vk,
                act,
            );
        }

        for (i, p) in cfg.presets.iter().enumerate() {
            if p.hotkey_vk == 0 {
                continue;
            }
            let act = HotkeyAction::ApplyPreset(p.id.clone());
            self.by_chord
                .insert(make_chord_key(p.hotkey_modifiers, p.hotkey_vk), act.clone());
            self.try_reg(
                hwnd,
                HOTKEY_PRESET_BASE_ID + i as i32,
                p.hotkey_modifiers,
                p.hotkey_vk,
                act,
            );
        }

        for (i, a) in cfg.app_shortcuts.iter().enumerate() {
            if a.hotkey_vk == 0 {
                continue;
            }
            let act = HotkeyAction::LaunchApp(a.id.clone());
            self.by_chord
                .insert(make_chord_key(a.hotkey_modifiers, a.hotkey_vk), act.clone());
            self.try_reg(
                hwnd,
                HOTKEY_APP_BASE_ID + i as i32,
                a.hotkey_modifiers,
                a.hotkey_vk,
                act,
            );
        }
    }

    fn try_reg(&mut self, hwnd: HWND, id: i32, mods: u32, vk: u32, act: HotkeyAction) {
        if hwnd.is_null() {
            return;
        }
        unsafe {
            if RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, vk) != 0 {
                self.registered_ids.push(id);
                self.by_id.insert(id, act);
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
