use crate::core::speakers::{Output, LEAST_SHARE, MOST_DELAY, MOST_SHARE};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedMonitorProfile {
    pub stable_id: String,
    pub friendly_name: String,
    pub custom_label: String,
    pub connection_type: String,
    pub source_id: u32,
    pub width: i32,
    pub height: i32,
    pub pos_x: i32,
    pub pos_y: i32,
    pub was_primary: bool,
    pub rotation: u32,
    pub scaling: u32,
    pub refresh_num: u32,
    pub refresh_den: u32,
    pub scan_line_ordering: u32,
    pub raw_source_mode_b64: String,
    pub raw_target_mode_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetMonitorState {
    pub stable_id: String,
    pub enabled: bool,
}

impl Default for PresetMonitorState {
    fn default() -> Self {
        Self {
            stable_id: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayPreset {
    pub id: String,
    pub name: String,
    pub include_in_cycle: bool,
    pub disable_unlisted: bool,
    pub primary_stable_id: String,
    pub hotkey_modifiers: u32,
    pub hotkey_vk: u32,
    pub monitors: Vec<PresetMonitorState>,
}

impl Default for DisplayPreset {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: "New Preset".to_string(),
            include_in_cycle: true,
            disable_unlisted: false,
            primary_stable_id: String::new(),
            hotkey_modifiers: 0,
            hotkey_vk: 0,
            monitors: Vec::new(),
        }
    }
}

impl DisplayPreset {
    pub fn find_monitor_state(&self, stable_id: &str) -> Option<&PresetMonitorState> {
        self.monitors
            .iter()
            .find(|m| m.stable_id.eq_ignore_ascii_case(stable_id))
    }

    pub fn set_monitor_state(&mut self, stable_id: &str, enabled: bool) {
        if let Some(m) = self
            .monitors
            .iter_mut()
            .find(|m| m.stable_id.eq_ignore_ascii_case(stable_id))
        {
            m.enabled = enabled;
        } else {
            self.monitors.push(PresetMonitorState {
                stable_id: stable_id.to_string(),
                enabled,
            });
        }
    }

    pub fn counts_summary(&self) -> String {
        let on = self.monitors.iter().filter(|m| m.enabled).count();
        let off = self.monitors.len().saturating_sub(on);
        if on == 0 && off == 0 {
            "Empty".to_string()
        } else if off == 0 {
            format!("{on} on")
        } else {
            format!("{on} on, {off} off")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppShortcut {
    pub id: String,
    pub name: String,
    pub target: String,
    pub arguments: String,
    pub focus_if_running: bool,
    pub hotkey_modifiers: u32,
    pub hotkey_vk: u32,
}

impl Default for AppShortcut {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            target: String::new(),
            arguments: String::new(),
            focus_if_running: true,
            hotkey_modifiers: 0,
            hotkey_vk: 0,
        }
    }
}

/// A widget in one of the menus of the tray icon.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placed {
    pub widget: String,
    pub size: String,
}

/// How a sound output takes part when several play together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    pub on: bool,
    /// In percent of the output Windows plays to.
    pub volume: u32,
    /// Against the other outputs, so it can be below 0. Only the differences count.
    pub delay_ms: i32,
}

impl Default for Speaker {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            on: true,
            volume: 100,
            delay_ms: 0,
        }
    }
}

/// A shortcut for something a plugin can do.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginShortcut {
    pub plugin: String,
    pub action: String,
    pub modifiers: u32,
    pub vk: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub hotkey_modifiers: u32,
    pub hotkey_vk: u32,
    pub cycle_hotkey_modifiers: u32,
    pub cycle_hotkey_vk: u32,

    pub selected_monitor_ids: Vec<String>,
    pub saved_monitors: Vec<SavedMonitorProfile>,
    pub presets: Vec<DisplayPreset>,

    pub startup_preset_id: String,
    pub last_applied_preset_id: String,
    pub show_notifications: bool,
    /// Orbs on the screen while the microphone, the camera or the screen is in use.
    pub privacy_lights: bool,

    // Hyper Key (CapsLock dual-role engine)
    pub hyper_key_enabled: bool,
    pub hyper_key_tap_timeout_ms: u32,
    pub hyper_key_pause_in_fullscreen: bool,
    pub hyper_key_mod_ctrl: bool,
    pub hyper_key_mod_alt: bool,
    pub hyper_key_mod_shift: bool,
    pub hyper_key_mod_win: bool,
    pub hyper_key_tap_action: String, // "CapsLock" | "Escape" | "None"
    pub hyper_key_excluded_apps: Vec<String>,

    // Window geometry
    pub window_width: f32,
    pub window_height: f32,

    // App Launcher
    pub app_shortcuts: Vec<AppShortcut>,

    // Keep Awake / Caffeinate
    pub keep_awake_always_on: bool,
    pub keep_awake_keep_screen_on: bool,
    /// End of a timed session in seconds since 1970, or 0.
    pub keep_awake_until: u64,

    // Sound on several outputs at once
    pub speakers_together: bool,
    /// Only those that were changed. Monitors take part without.
    pub speakers: Vec<Speaker>,

    /// What was turned off, by `Feature::key`.
    pub features_off: Vec<String>,
    /// The plugins that are on, by the name of their folder.
    pub plugins_on: Vec<String>,
    pub plugin_shortcuts: Vec<PluginShortcut>,
    /// The widgets in the menus of a left and a right click, once they were changed.
    pub left_menu: Option<Vec<Placed>>,
    pub right_menu: Option<Vec<Placed>>,

    // Sticky notes
    pub note_hotkey_modifiers: u32,
    pub note_hotkey_vk: u32,
    pub notes_toggle_hotkey_modifiers: u32,
    pub notes_toggle_hotkey_vk: u32,

    /// Where the Startup page gets its list from. Empty for Keystone's own.
    pub startup_list_address: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            hotkey_modifiers: 0,
            hotkey_vk: 0,
            cycle_hotkey_modifiers: 0,
            cycle_hotkey_vk: 0,
            selected_monitor_ids: Vec::new(),
            saved_monitors: Vec::new(),
            presets: Vec::new(),
            startup_preset_id: String::new(),
            last_applied_preset_id: String::new(),
            show_notifications: true,
            privacy_lights: true,
            hyper_key_enabled: true,
            hyper_key_tap_timeout_ms: 200,
            hyper_key_pause_in_fullscreen: true,
            hyper_key_mod_ctrl: true,
            hyper_key_mod_alt: true,
            hyper_key_mod_shift: true,
            hyper_key_mod_win: true,
            hyper_key_tap_action: "CapsLock".to_string(),
            hyper_key_excluded_apps: vec!["VALORANT-Win64-Shipping.exe".to_string()],
            window_width: 960.0,
            window_height: 660.0,
            app_shortcuts: Vec::new(),
            keep_awake_always_on: false,
            keep_awake_keep_screen_on: true,
            keep_awake_until: 0,
            speakers_together: false,
            speakers: Vec::new(),
            features_off: Vec::new(),
            plugins_on: Vec::new(),
            plugin_shortcuts: Vec::new(),
            left_menu: None,
            right_menu: None,
            note_hotkey_modifiers: 0,
            note_hotkey_vk: 0,
            notes_toggle_hotkey_modifiers: 0,
            notes_toggle_hotkey_vk: 0,
            startup_list_address: String::new(),
        }
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn new_id() -> String {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{ns:x}{:x}", std::process::id())
}

#[allow(dead_code)]
impl AppConfig {
    pub fn config_dir() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.is_empty() {
                return PathBuf::from(appdata).join("Keystone");
            }
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn json_path() -> PathBuf {
        Self::config_dir().join("keystone.json")
    }

    pub fn legacy_xml_path() -> PathBuf {
        Self::config_dir().join("config.xml")
    }

    pub fn log_path() -> PathBuf {
        Self::config_dir().join("keystone-rs.log")
    }

    pub fn log(msg: &str) {
        let _guard = LOG_LOCK.lock().ok();
        let dir = Self::config_dir();
        let _ = fs::create_dir_all(&dir);
        let path = Self::log_path();
        if let Ok(meta) = fs::metadata(&path) {
            if meta.len() > 256 * 1024 {
                let old = dir.join("keystone-rs.log.old");
                let _ = fs::remove_file(&old);
                let _ = fs::rename(&path, &old);
            }
        }
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "[{secs}] {msg}");
        }
    }

    /// Loads `keystone.json`; if missing, automatically imports legacy `config.xml` from C# Keystone.
    /// The saved settings. `Ok(None)` means there are none yet.
    pub fn read() -> std::io::Result<Option<Self>> {
        let mut tries = 0;
        let raw = loop {
            match fs::read_to_string(Self::json_path()) {
                Ok(raw) => break raw,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                // Another Keystone process may be replacing it right now.
                Err(e) if tries == 5 => return Err(e),
                Err(_) => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        };
        let mut cfg: Self = serde_json::from_str(&raw)?;
        cfg.normalize();
        Ok(Some(cfg))
    }

    /// Changes the settings without undoing what another process saved.
    pub fn update(change: impl FnOnce(&mut Self)) -> std::io::Result<Self> {
        let mut cfg = Self::read()?.unwrap_or_default();
        change(&mut cfg);
        cfg.save()?;
        Ok(cfg)
    }

    /// When the settings were last saved, by any process.
    pub fn saved_at() -> Option<SystemTime> {
        fs::metadata(Self::json_path())
            .and_then(|m| m.modified())
            .ok()
    }

    pub fn load() -> (Self, bool) {
        match Self::read() {
            Ok(Some(cfg)) => return (cfg, false),
            Ok(None) => {}
            Err(e) => {
                // Keep the unusable file rather than overwrite it on the next save.
                let bad =
                    Self::config_dir().join(format!("keystone.unreadable-{}.json", unix_now()));
                let _ = fs::rename(Self::json_path(), &bad);
                Self::log(&format!(
                    "Settings couldn't be read ({e}), kept as {}",
                    bad.display()
                ));
            }
        }

        // Seamless migration from C# Keystone config.xml
        let xml_path = Self::legacy_xml_path();
        if xml_path.exists() {
            if let Ok(xml) = fs::read_to_string(&xml_path) {
                let mut cfg = import_from_xml(&xml);
                cfg.normalize();
                let _ = cfg.save();
                Self::log("Imported legacy config.xml into keystone.json");
                return (cfg, false);
            }
        }

        let cfg = Self::default();
        (cfg, true)
    }

    pub fn normalize(&mut self) {
        self.hyper_key_tap_timeout_ms = self.hyper_key_tap_timeout_ms.clamp(80, 800);
        if self.hyper_key_tap_action.is_empty() {
            self.hyper_key_tap_action = "CapsLock".to_string();
        }
        for s in &mut self.speakers {
            s.volume = s.volume.clamp(LEAST_SHARE, MOST_SHARE);
            s.delay_ms = s.delay_ms.clamp(-MOST_DELAY, MOST_DELAY);
        }
        if self.window_width < 760.0 {
            self.window_width = 960.0;
        }
        if self.window_height < 540.0 {
            self.window_height = 660.0;
        }
        // NOTE: Intentionally do NOT reset all 4 Hyper modifiers to true when user disables them (fixes C# bug).
        let mut seen = HashSet::new();
        self.hyper_key_excluded_apps.retain(|s| {
            let t = s.trim();
            if t.is_empty() {
                return false;
            }
            seen.insert(t.to_lowercase())
        });
    }

    pub fn save(&self) -> std::io::Result<()> {
        let dir = Self::config_dir();
        fs::create_dir_all(&dir)?;
        let path = Self::json_path();
        let tmp = dir.join(format!("keystone.json.{}.tmp", std::process::id()));
        let data = serde_json::to_string_pretty(self).map_err(|e| std::io::Error::other(e))?;
        fs::write(&tmp, data)?;
        // Replaces the old file in one step, so there is always a complete one.
        let saved = fs::rename(&tmp, &path);
        if saved.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        saved
    }

    /// The settings of a sound output. Windows can give it a new id when it is plugged in
    /// elsewhere, so its name counts too.
    pub fn speaker(&self, o: &Output) -> Speaker {
        let by_id = self.speakers.iter().find(|s| s.id == o.id);
        let found = by_id.or_else(|| self.speakers.iter().find(|s| s.name == o.name));
        let mut speaker = found.cloned().unwrap_or(Speaker {
            on: o.monitor,
            ..Speaker::default()
        });
        speaker.id.clone_from(&o.id);
        speaker.name.clone_from(&o.name);
        speaker
    }

    pub fn change_speaker(&mut self, o: &Output, change: impl FnOnce(&mut Speaker)) {
        let mut speaker = self.speaker(o);
        change(&mut speaker);
        match self.speakers.iter_mut().find(|s| s.id == o.id) {
            Some(s) => *s = speaker,
            None => self.speakers.push(speaker),
        }
    }

    pub fn hyper_modifier_flags(&self) -> u32 {
        let mut m = 0u32;
        if self.hyper_key_mod_alt {
            m |= 0x0001;
        }
        if self.hyper_key_mod_ctrl {
            m |= 0x0002;
        }
        if self.hyper_key_mod_shift {
            m |= 0x0004;
        }
        if self.hyper_key_mod_win {
            m |= 0x0008;
        }
        m
    }

    /// How a shortcut with these modifiers is made with the Hyper Key, such as "Hyper" or
    /// "Hyper + Shift".
    pub fn hyper_name(&self, mods: u32) -> Option<&'static str> {
        let hyper = self.hyper_modifier_flags();
        if !self.hyper_on() || mods.count_ones() < 2 {
            return None;
        }
        let names = [
            (0, "Hyper"),
            (0x0004, "Hyper + Shift"),
            (0x0002, "Hyper + Ctrl"),
            (0x0001, "Hyper + Alt"),
            (0x0008, "Hyper + Win"),
        ];
        let made = |(held, _): &&(u32, &str)| with_held(hyper, *held) == mods;
        names.iter().find(made).map(|n| n.1)
    }

    pub fn format_hyper_chord(&self) -> String {
        let mut parts = Vec::new();
        if self.hyper_key_mod_ctrl {
            parts.push("Ctrl");
        }
        if self.hyper_key_mod_alt {
            parts.push("Alt");
        }
        if self.hyper_key_mod_shift {
            parts.push("Shift");
        }
        if self.hyper_key_mod_win {
            parts.push("Win");
        }
        if parts.is_empty() {
            "None".to_string()
        } else {
            parts.join(" + ")
        }
    }

    /// A shortcut for display, shortened to "Hyper" where Caps Lock can send it.
    pub fn format_hotkey(&self, mods: u32, vk: u32) -> String {
        match self.hyper_name(mods) {
            Some(name) if vk != 0 => format!("{name} + {}", format_vk(vk)),
            _ => format_hotkey(mods, vk),
        }
    }

    pub fn get_display_label(&self, stable_id: &str, fallback: &str) -> String {
        if let Some(p) = self.find_profile(stable_id) {
            if !p.custom_label.is_empty() {
                return p.custom_label.clone();
            }
            if !p.friendly_name.is_empty() {
                return p.friendly_name.clone();
            }
        }
        if fallback.is_empty() {
            "Display".to_string()
        } else {
            fallback.to_string()
        }
    }

    pub fn find_profile(&self, stable_id: &str) -> Option<&SavedMonitorProfile> {
        self.saved_monitors
            .iter()
            .find(|p| p.stable_id.eq_ignore_ascii_case(stable_id))
    }

    /// Returns whether anything changed.
    pub fn upsert_profile(&mut self, mut profile: SavedMonitorProfile) -> bool {
        if profile.stable_id.is_empty() {
            return false;
        }
        if let Some(existing) = self
            .saved_monitors
            .iter_mut()
            .find(|p| p.stable_id.eq_ignore_ascii_case(&profile.stable_id))
        {
            if profile.custom_label.is_empty() && !existing.custom_label.is_empty() {
                profile.custom_label = existing.custom_label.clone();
            }
            let changed = *existing != profile;
            *existing = profile;
            changed
        } else {
            self.saved_monitors.push(profile);
            true
        }
    }

    pub fn set_custom_label(&mut self, stable_id: &str, fallback: &str, label: &str) {
        if let Some(existing) = self
            .saved_monitors
            .iter_mut()
            .find(|p| p.stable_id.eq_ignore_ascii_case(stable_id))
        {
            existing.custom_label = label.trim().to_string();
        } else {
            self.saved_monitors.push(SavedMonitorProfile {
                stable_id: stable_id.to_string(),
                friendly_name: fallback.to_string(),
                custom_label: label.trim().to_string(),
                connection_type: "Display".to_string(),
                ..Default::default()
            });
        }
    }

    pub fn is_selected(&self, stable_id: &str) -> bool {
        self.selected_monitor_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(stable_id))
    }

    pub fn set_selected(&mut self, stable_id: &str, selected: bool) {
        self.selected_monitor_ids
            .retain(|id| !id.eq_ignore_ascii_case(stable_id));
        if selected {
            self.selected_monitor_ids.push(stable_id.to_string());
        }
    }

    pub fn forget_monitor(&mut self, stable_id: &str) {
        self.set_selected(stable_id, false);
        self.saved_monitors
            .retain(|m| !m.stable_id.eq_ignore_ascii_case(stable_id));
        for p in &mut self.presets {
            p.monitors
                .retain(|m| !m.stable_id.eq_ignore_ascii_case(stable_id));
            if p.primary_stable_id.eq_ignore_ascii_case(stable_id) {
                p.primary_stable_id.clear();
            }
        }
    }

    pub fn find_preset(&self, query: &str) -> Option<&DisplayPreset> {
        let q = query.trim();
        self.presets
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(q))
            .or_else(|| self.presets.iter().find(|p| p.name.eq_ignore_ascii_case(q)))
    }

    pub fn upsert_preset(&mut self, mut preset: DisplayPreset) {
        if preset.id.is_empty() {
            preset.id = new_id();
        }
        if let Some(ex) = self
            .presets
            .iter_mut()
            .find(|p| p.id.eq_ignore_ascii_case(&preset.id))
        {
            *ex = preset;
        } else {
            self.presets.push(preset);
        }
    }

    pub fn delete_preset(&mut self, id: &str) {
        self.presets.retain(|p| !p.id.eq_ignore_ascii_case(id));
        if self.startup_preset_id.eq_ignore_ascii_case(id) {
            self.startup_preset_id.clear();
        }
        if self.last_applied_preset_id.eq_ignore_ascii_case(id) {
            self.last_applied_preset_id.clear();
        }
    }

    pub fn cycle_presets(&self) -> Vec<&DisplayPreset> {
        self.presets.iter().filter(|p| p.include_in_cycle).collect()
    }

    pub fn find_app(&self, query: &str) -> Option<&AppShortcut> {
        let q = query.trim();
        self.app_shortcuts
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(q))
            .or_else(|| {
                self.app_shortcuts
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(q))
            })
    }

    pub fn upsert_app(&mut self, mut item: AppShortcut) {
        if item.id.is_empty() {
            item.id = new_id();
        }
        if let Some(ex) = self
            .app_shortcuts
            .iter_mut()
            .find(|a| a.id.eq_ignore_ascii_case(&item.id))
        {
            *ex = item;
        } else {
            self.app_shortcuts.push(item);
        }
    }

    pub fn delete_app(&mut self, id: &str) {
        self.app_shortcuts
            .retain(|a| !a.id.eq_ignore_ascii_case(id));
    }
}

pub fn normalize_exe_name(raw: &str) -> String {
    let mut name = raw.trim().to_string();
    if name.contains('\\') || name.contains('/') {
        if let Some(fname) = Path::new(&name).file_name() {
            name = fname.to_string_lossy().to_string();
        }
    }
    if !name.is_empty() && !name.to_lowercase().ends_with(".exe") {
        name.push_str(".exe");
    }
    name.to_lowercase()
}

/// What the Hyper Key sends while other modifiers are held too. One that it already has
/// can't be added, so it is left out instead. Either way it makes another shortcut.
pub fn with_held(hyper: u32, held: u32) -> u32 {
    let mods = hyper ^ held;
    // Shift alone would only type a capital letter.
    match hyper != 0 && mods & !0x0004 == 0 {
        true => hyper,
        false => mods,
    }
}

pub fn format_hotkey(modifiers: u32, vk: u32) -> String {
    if vk == 0 {
        return "Not set".to_string();
    }
    let mut parts = Vec::new();
    if modifiers & 0x0002 != 0 {
        parts.push("Ctrl".to_string());
    }
    if modifiers & 0x0001 != 0 {
        parts.push("Alt".to_string());
    }
    if modifiers & 0x0004 != 0 {
        parts.push("Shift".to_string());
    }
    if modifiers & 0x0008 != 0 {
        parts.push("Win".to_string());
    }
    parts.push(format_vk(vk));
    parts.join(" + ")
}

pub fn format_vk(vk: u32) -> String {
    match vk {
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x13 => "Pause".into(),
        0x14 => "CapsLock".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2C => "PrintScreen".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x30..=0x39 => format!("{}", (vk as u8) as char),
        0x41..=0x5A => format!("{}", (vk as u8) as char),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x6A => "Num *".into(),
        0x6B => "Num +".into(),
        0x6D => "Num -".into(),
        0x6E => "Num .".into(),
        0x6F => "Num /".into(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x91 => "ScrollLock".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        _ => format!("0x{vk:02X}"),
    }
}

/// Minimal XML importer for C# Keystone's `config.xml`.
fn import_from_xml(xml: &str) -> AppConfig {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut cfg = AppConfig::default();
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut stack: Vec<String> = Vec::new();
    let mut cur_text = String::new();
    let mut cur_profile: Option<SavedMonitorProfile> = None;
    let mut cur_preset: Option<DisplayPreset> = None;
    let mut cur_pmon: Option<PresetMonitorState> = None;
    let mut cur_app: Option<AppShortcut> = None;

    cfg.hyper_key_excluded_apps.clear();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                cur_text.clear();
                match name.as_str() {
                    "SavedMonitorProfile" => {
                        cur_profile = Some(SavedMonitorProfile::default());
                    }
                    "DisplayPreset" => {
                        cur_preset = Some(DisplayPreset::default());
                    }
                    "PresetMonitorState" => {
                        cur_pmon = Some(PresetMonitorState::default());
                    }
                    "AppShortcut" => {
                        cur_app = Some(AppShortcut::default());
                    }
                    _ => {}
                }
                stack.push(name);
            }
            Ok(Event::Text(e)) => {
                if let Ok(t) = e.unescape() {
                    cur_text.push_str(&t);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let val = cur_text.trim().to_string();
                let parent = if stack.len() >= 2 {
                    stack[stack.len() - 2].as_str()
                } else {
                    ""
                };

                if let Some(ref mut pm) = cur_pmon {
                    match name.as_str() {
                        "StableId" => pm.stable_id = val,
                        "Enabled" => pm.enabled = parse_bool(&val),
                        "PresetMonitorState" => {
                            if let Some(ref mut preset) = cur_preset {
                                preset.monitors.push(pm.clone());
                            }
                            cur_pmon = None;
                        }
                        _ => {}
                    }
                } else if let Some(ref mut preset) = cur_preset {
                    match name.as_str() {
                        "Id" => preset.id = val,
                        "Name" => preset.name = val,
                        "IncludeInCycle" => preset.include_in_cycle = parse_bool(&val),
                        "DisableUnlisted" => preset.disable_unlisted = parse_bool(&val),
                        "PrimaryStableId" => preset.primary_stable_id = val,
                        "HotkeyModifiers" => preset.hotkey_modifiers = val.parse().unwrap_or(0),
                        "HotkeyVirtualKey" => preset.hotkey_vk = val.parse().unwrap_or(0),
                        "DisplayPreset" => {
                            cfg.presets.push(preset.clone());
                            cur_preset = None;
                        }
                        _ => {}
                    }
                } else if let Some(ref mut app) = cur_app {
                    match name.as_str() {
                        "Id" => app.id = val,
                        "Name" => app.name = val,
                        "Target" => app.target = val,
                        "Arguments" => app.arguments = val,
                        "FocusIfRunning" => app.focus_if_running = parse_bool(&val),
                        "HotkeyModifiers" => app.hotkey_modifiers = val.parse().unwrap_or(0),
                        "HotkeyVirtualKey" => app.hotkey_vk = val.parse().unwrap_or(0),
                        "AppShortcut" => {
                            cfg.app_shortcuts.push(app.clone());
                            cur_app = None;
                        }
                        _ => {}
                    }
                } else if let Some(ref mut prof) = cur_profile {
                    match name.as_str() {
                        "StableId" => prof.stable_id = val,
                        "FriendlyName" => prof.friendly_name = val,
                        "CustomLabel" => prof.custom_label = val,
                        "ConnectionType" => prof.connection_type = val,
                        "SourceId" => prof.source_id = val.parse().unwrap_or(0),
                        "Width" => prof.width = val.parse().unwrap_or(0),
                        "Height" => prof.height = val.parse().unwrap_or(0),
                        "PosX" => prof.pos_x = val.parse().unwrap_or(0),
                        "PosY" => prof.pos_y = val.parse().unwrap_or(0),
                        "WasPrimary" => prof.was_primary = parse_bool(&val),
                        "Rotation" => prof.rotation = val.parse().unwrap_or(0),
                        "Scaling" => prof.scaling = val.parse().unwrap_or(0),
                        "RefreshNum" => prof.refresh_num = val.parse().unwrap_or(0),
                        "RefreshDen" => prof.refresh_den = val.parse().unwrap_or(0),
                        "ScanLineOrdering" => prof.scan_line_ordering = val.parse().unwrap_or(0),
                        "RawSourceModeBase64" => prof.raw_source_mode_b64 = val,
                        "RawTargetModeBase64" => prof.raw_target_mode_b64 = val,
                        "SavedMonitorProfile" => {
                            cfg.saved_monitors.push(prof.clone());
                            cur_profile = None;
                        }
                        _ => {}
                    }
                } else {
                    match (parent, name.as_str()) {
                        ("SelectedMonitorIds", "string") => {
                            if !val.is_empty() {
                                cfg.selected_monitor_ids.push(val);
                            }
                        }
                        ("HyperKeyExcludedApps", "string") => {
                            if !val.is_empty() {
                                cfg.hyper_key_excluded_apps.push(val);
                            }
                        }
                        (_, "HotkeyModifiers") => cfg.hotkey_modifiers = val.parse().unwrap_or(0),
                        (_, "HotkeyVirtualKey") => cfg.hotkey_vk = val.parse().unwrap_or(0),
                        (_, "CycleHotkeyModifiers") => {
                            cfg.cycle_hotkey_modifiers = val.parse().unwrap_or(0)
                        }
                        (_, "CycleHotkeyVirtualKey") => {
                            cfg.cycle_hotkey_vk = val.parse().unwrap_or(0)
                        }
                        (_, "StartupPresetId") => cfg.startup_preset_id = val,
                        (_, "LastAppliedPresetId") => cfg.last_applied_preset_id = val,
                        (_, "ShowNotifications") => cfg.show_notifications = parse_bool(&val),
                        (_, "HyperKeyEnabled") => cfg.hyper_key_enabled = parse_bool(&val),
                        (_, "HyperKeyTapTimeoutMs") => {
                            cfg.hyper_key_tap_timeout_ms = val.parse().unwrap_or(200)
                        }
                        (_, "HyperKeyPauseInFullscreen") => {
                            cfg.hyper_key_pause_in_fullscreen = parse_bool(&val)
                        }
                        (_, "HyperKeyModCtrl") => cfg.hyper_key_mod_ctrl = parse_bool(&val),
                        (_, "HyperKeyModAlt") => cfg.hyper_key_mod_alt = parse_bool(&val),
                        (_, "HyperKeyModShift") => cfg.hyper_key_mod_shift = parse_bool(&val),
                        (_, "HyperKeyModWin") => cfg.hyper_key_mod_win = parse_bool(&val),
                        (_, "HyperKeyTapAction") => cfg.hyper_key_tap_action = val,
                        (_, "WindowWidth") => {
                            cfg.window_width = val.parse::<f32>().unwrap_or(960.0)
                        }
                        (_, "WindowHeight") => {
                            cfg.window_height = val.parse::<f32>().unwrap_or(660.0)
                        }
                        (_, "KeepAwakeAlwaysOn") => cfg.keep_awake_always_on = parse_bool(&val),
                        (_, "KeepAwakeKeepScreenOn") => {
                            cfg.keep_awake_keep_screen_on = parse_bool(&val)
                        }
                        _ => {}
                    }
                }

                cur_text.clear();
                stack.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    cfg
}

fn parse_bool(s: &str) -> bool {
    s.eq_ignore_ascii_case("true") || s == "1"
}
