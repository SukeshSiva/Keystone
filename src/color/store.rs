//! Saved color profiles and what was last being edited, in `color.json`.

use super::engine::Settings;
use super::icc::{self, Tuning};
use super::monitors::{self, Monitor};
use crate::config::{new_id, unix_now, AppConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// One monitor's part of a color profile.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub monitor_id: String,
    pub monitor: String,
    pub model: String,
    pub sliders: Settings,
    /// The monitor's own controls, by their DDC/CI code.
    pub controls: BTreeMap<u8, u32>,
    /// The file Windows uses. Empty until it was made on this computer.
    pub file: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub saved: u64,
    pub parts: Vec<Part>,
}

impl Profile {
    pub fn part(&self, monitor_id: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.monitor_id == monitor_id)
    }

    pub fn monitor_names(&self) -> String {
        let names: Vec<_> = self.parts.iter().map(|p| p.monitor.as_str()).collect();
        names.join(", ")
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub advanced: bool,
    /// Whether new profiles are also saved to Windows.
    pub to_windows: bool,
    /// Monitors left out of the page.
    pub hidden: Vec<String>,
    /// The monitor the others are matched to.
    pub reference: String,
    pub profiles: Vec<Profile>,
    /// Which profile is in use on each monitor.
    pub active: BTreeMap<String, String>,
    /// The profile the sliders were loaded from.
    pub editing: String,
    pub draft: BTreeMap<String, Settings>,
    /// Profiles from elsewhere that Keystone took the place of, to put back when its own
    /// are turned off.
    pub previous: BTreeMap<String, String>,
    /// The monitors' own controls before Keystone changed them.
    pub originals: BTreeMap<String, BTreeMap<u8, u32>>,
}

impl Store {
    fn path() -> PathBuf {
        AppConfig::config_dir().join("color.json")
    }

    /// Where profile files are made, before Windows copies them.
    pub fn folder() -> PathBuf {
        AppConfig::config_dir().join("color")
    }

    pub fn load() -> Self {
        let path = Self::path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            // Keep the unusable file rather than overwrite it on the next save.
            let bad = path.with_file_name(format!("color.unreadable-{}.json", unix_now()));
            let _ = std::fs::rename(&path, &bad);
            AppConfig::log(&format!(
                "Color profiles couldn't be read ({e}), kept as {}",
                bad.display()
            ));
            Self::default()
        })
    }

    /// When the file last changed, to notice what another window saved.
    pub fn saved_at() -> Option<std::time::SystemTime> {
        std::fs::metadata(Self::path()).ok()?.modified().ok()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path();
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(AppConfig::config_dir())?;
            let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
            let data = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
            std::fs::write(&tmp, data)?;
            // Replaces the old file in one step, so there is always a complete one.
            std::fs::rename(&tmp, &path)
        };
        write().map_err(|e| format!("Couldn't save: {e}"))
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn by_name(&self, name: &str) -> Option<&Profile> {
        let name = name.trim().to_lowercase();
        self.profiles.iter().find(|p| p.name.to_lowercase() == name)
    }

    /// The saved part in use on this monitor.
    pub fn in_use(&self, monitor_id: &str) -> Option<&Part> {
        self.profile(self.active.get(monitor_id)?)?.part(monitor_id)
    }

    /// `base`, or `base 2`, `base 3`... if that is taken.
    pub fn free_name(&self, base: &str) -> String {
        let base = match base.trim() {
            "" => "Color profile",
            b => b,
        };
        (1..)
            .map(|n| match n {
                1 => base.to_owned(),
                n => format!("{base} {n}"),
            })
            .find(|n| self.by_name(n).is_none())
            .unwrap()
    }

    /// Adds a profile, or replaces the one with its ID. The parts it doesn't cover, of
    /// monitors that aren't connected, stay in it.
    pub fn put(&mut self, mut p: Profile) -> String {
        if p.id.is_empty() {
            p.id = new_id();
        }
        p.saved = unix_now();
        let id = p.id.clone();
        match self.profiles.iter_mut().find(|o| o.id == id) {
            Some(old) => {
                for part in std::mem::take(&mut old.parts) {
                    if p.part(&part.monitor_id).is_none() {
                        p.parts.push(part);
                    }
                }
                *old = p;
            }
            None => self.profiles.push(p),
        }
        id
    }

    /// Takes a profile out, and out of use.
    pub fn remove(&mut self, id: &str) -> Option<Profile> {
        let i = self.profiles.iter().position(|p| p.id == id)?;
        self.active.retain(|_, a| a != id);
        if self.editing == id {
            self.editing.clear();
        }
        Some(self.profiles.remove(i))
    }

    /// Remembers whatever profile is there now, unless Keystone made it.
    pub fn note_previous(&mut self, monitor_id: &str, now: Option<String>) {
        if let Some(name) = now.filter(|n| !is_ours(n) && !is_kept(n)) {
            self.previous.insert(monitor_id.to_owned(), name);
        }
    }
}

pub fn is_ours(file: &str) -> bool {
    file.starts_with("Keystone ")
}

/// Whether Keystone saved this file to Windows for good. It stays in Windows' color
/// settings when another look is used or its profile is deleted here.
pub fn is_kept(file: &str) -> bool {
    !is_ours(file) && file.contains(" (Keystone ") && file.ends_with(").icc")
}

fn file_safe(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(60)
        .collect();
    s.trim().trim_end_matches('.').to_owned()
}

/// `Evening - MSI MP275.icc`, for a file the user keeps.
pub fn export_name(profile: &str, monitor: &str) -> String {
    format!("{} - {}.icc", file_safe(profile), file_safe(monitor))
}

/// Writes the profile file of one part, ready for Windows, and notes its name in it.
/// `keep` gives it a name that stands on its own in Windows' color settings.
pub fn write_file(
    profile: &str,
    part: &mut Part,
    m: &Monitor,
    keep: bool,
) -> Result<PathBuf, String> {
    let icc = profile_bytes(profile, part, m.reported.as_ref());
    let folder = Store::folder();
    // Windows caches profiles by file name, so every save gets a new one.
    let (monitor, profile) = (file_safe(&part.monitor), file_safe(profile));
    let name = match keep {
        true => format!("{monitor} - {profile} (Keystone {}).icc", new_id()),
        false => format!("Keystone {monitor} {profile} {}.icc", new_id()),
    };
    let path = folder.join(&name);
    std::fs::create_dir_all(&folder)
        .and_then(|_| std::fs::write(&path, icc))
        .map_err(|e| format!("Couldn't write the color profile: {e}"))?;
    part.file = name;
    Ok(path)
}

pub fn profile_bytes(profile: &str, part: &Part, reported: Option<&[f64; 8]>) -> Vec<u8> {
    let tuning = Tuning {
        monitor: part.monitor.clone(),
        model: part.model.clone(),
        profile: profile.to_owned(),
        sliders: part.sliders,
    };
    icc::build(&format!("{} - {profile}", part.monitor), &tuning, reported)
}

pub fn delete_file(part: &Part) {
    if is_ours(&part.file) || is_kept(&part.file) {
        monitors::uninstall_profile(&part.file);
        let _ = std::fs::remove_file(Store::folder().join(&part.file));
    }
}

/// Reads profiles made by Keystone, or the settings file of MonitorMatch, for the
/// monitors that are connected. Returns a name for them and their parts.
pub fn import(files: &[PathBuf], connected: &[Monitor]) -> Result<(String, Vec<Part>), String> {
    let mut name = String::new();
    let mut found: Vec<(String, String, Settings)> = Vec::new();
    for f in files {
        let data = std::fs::read(f).map_err(|e| format!("Couldn't open that file: {e}"))?;
        if let Some(t) = icc::read_tuning(&data) {
            name = t.profile;
            found.push((t.model, t.monitor, t.sliders));
        } else if let Ok(text) = String::from_utf8(data) {
            for (model, s) in text.lines().filter_map(parse_monitormatch) {
                name = "MonitorMatch".into();
                found.push((model, String::new(), s));
            }
        }
    }
    if found.is_empty() {
        return Err("That file has no Keystone sliders in it".into());
    }
    let mut parts: Vec<Part> = Vec::new();
    for (model, monitor, sliders) in found {
        let free = |m: &&Monitor| m.model == model && !parts.iter().any(|p| p.monitor_id == m.id);
        // By name first, for two of the same model.
        let m = connected
            .iter()
            .filter(free)
            .find(|m| m.name == monitor)
            .or_else(|| connected.iter().find(free));
        if let Some(m) = m {
            parts.push(Part {
                monitor_id: m.id.clone(),
                monitor: m.name.clone(),
                model,
                sliders,
                ..Default::default()
            });
        }
    }
    if parts.is_empty() {
        return Err("That profile is for a monitor that isn't connected".into());
    }
    Ok((name, parts))
}

/// One `MODEL=key:value;key:value` line. A second monitor of a model is `MODEL-2`.
pub fn parse_monitormatch(line: &str) -> Option<(String, Settings)> {
    let (id, values) = line.trim().split_once('=')?;
    let mut s = Settings::default();
    let mut any = false;
    for (key, v) in values.split(';').filter_map(|kv| kv.split_once(':')) {
        if let Ok(v) = v.parse() {
            any |= s.set_key(key, v);
        }
    }
    let model = id.split('-').next().unwrap_or(id);
    any.then(|| (model.to_owned(), s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(id: &str, name: &str, model: &str) -> Monitor {
        Monitor {
            id: id.into(),
            name: name.into(),
            model: model.into(),
            device: String::new(),
            adapter: (0, 0),
            source: 0,
            hdr: false,
            reported: None,
        }
    }

    fn part(id: &str, contrast: f64) -> Part {
        let mut sliders = Settings::default();
        sliders.set_key("con", contrast);
        Part {
            monitor_id: id.into(),
            monitor: format!("Monitor {id}"),
            sliders,
            ..Default::default()
        }
    }

    #[test]
    fn names_never_collide() {
        let mut s = Store::default();
        assert_eq!(s.free_name(" "), "Color profile");
        s.put(Profile {
            name: "Evening".into(),
            ..Default::default()
        });
        assert_eq!(s.free_name("evening"), "evening 2");
        assert!(s.by_name(" EVENING ").is_some());
    }

    #[test]
    fn saving_over_a_profile_keeps_monitors_that_are_away() {
        let mut s = Store::default();
        let id = s.put(Profile {
            name: "A".into(),
            parts: vec![part("1", 90.0), part("2", 80.0)],
            ..Default::default()
        });
        s.put(Profile {
            id: id.clone(),
            name: "A".into(),
            parts: vec![part("1", 120.0)],
            ..Default::default()
        });
        assert_eq!(s.profiles.len(), 1);
        let p = s.profile(&id).unwrap();
        assert_eq!(p.part("1").unwrap().sliders[0], 120.0);
        assert_eq!(p.part("2").unwrap().sliders[0], 80.0);
    }

    #[test]
    fn a_removed_profile_is_no_longer_in_use() {
        let mut s = Store::default();
        let id = s.put(Profile {
            parts: vec![part("1", 90.0)],
            ..Default::default()
        });
        s.active.insert("1".into(), id.clone());
        assert!(s.in_use("1").is_some());
        assert!(s.remove(&id).is_some());
        assert!(s.in_use("1").is_none() && s.active.is_empty());
    }

    #[test]
    fn only_profiles_from_elsewhere_are_put_back() {
        let mut s = Store::default();
        s.note_previous("1", Some("Keystone x.icc".into()));
        s.note_previous("1", Some("MSI - Day (Keystone 1a).icc".into()));
        s.note_previous("1", None);
        assert!(s.previous.is_empty());
        s.note_previous("1", Some("MP275.icm".into()));
        assert_eq!(s.previous["1"], "MP275.icm");
    }

    #[test]
    fn files_kept_in_windows_are_told_apart() {
        assert!(is_kept("MSI MP275 - Day (Keystone 18a2f).icc"));
        assert!(!is_kept("Keystone MSI MP275 Day 18a2f.icc"));
        assert!(!is_kept("Keystone Dell (Keystone 1).icc"));
        assert!(!is_kept(&export_name("Day", "MSI MP275")));
    }

    #[test]
    fn names_are_safe_as_files() {
        assert_eq!(export_name("a/b:c", "Dell \"27\""), "a-b-c - Dell -27-.icc");
    }

    #[test]
    fn exported_files_import_onto_the_right_monitor() {
        let dir = std::env::temp_dir().join(format!("keystone-test-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let both = [
            monitor("a", "Dell (1)", "DEL1"),
            monitor("b", "Dell (2)", "DEL1"),
        ];
        let mut files = Vec::new();
        for (m, c) in both.iter().zip([70.0, 130.0]) {
            let mut p = part(&m.id, c);
            (p.monitor, p.model) = (m.name.clone(), m.model.clone());
            let f = dir.join(export_name("Evening", &p.monitor));
            std::fs::write(&f, profile_bytes("Evening", &p, None)).unwrap();
            files.insert(0, f); // The other way around.
        }
        let (name, parts) = import(&files, &both).unwrap();
        assert_eq!(name, "Evening");
        let contrast = |id| parts.iter().find(|p| p.monitor_id == id).unwrap().sliders[0];
        assert_eq!((contrast("a"), contrast("b")), (70.0, 130.0));
        let away = import(&files, &[monitor("c", "Acer", "ACR1")]);
        assert!(away.unwrap_err().contains("isn't connected"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_monitormatch_settings() {
        let (model, s) =
            parse_monitormatch("MSI30C3=con:105.5;s0:-17.1;orig16:50;profile:x y.icc").unwrap();
        assert_eq!(model, "MSI30C3");
        assert_eq!((s[0], s[super::super::engine::BAND + 1]), (105.5, -17.1));
        assert!(parse_monitormatch("nothing here").is_none());
    }
}
