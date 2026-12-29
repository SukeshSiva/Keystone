//! Saved color profiles and what was last being edited, in `color.json`.

use super::engine::Settings;
use super::icc::{self, Tuning};
use super::monitors::{self, Monitor};
use super::panel::Kind;
use crate::config::{new_id, unix_now, AppConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The saved look of one monitor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub saved: u64,
    pub monitor_id: String,
    pub monitor: String,
    pub model: String,
    pub sliders: Settings,
    /// The monitor's own controls, by their DDC/CI code.
    pub controls: BTreeMap<u8, u32>,
    /// The name of the file in Windows. Empty until it was used on this computer.
    pub file: String,
    /// The file in the monitor's folder, from Keystone's color folder.
    pub source: String,
    /// Version 3.1 kept several monitors in one profile.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<OldPart>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OldPart {
    monitor_id: String,
    monitor: String,
    model: String,
    sliders: Settings,
    controls: BTreeMap<u8, u32>,
    file: String,
}

impl Profile {
    /// Where its file is, for the user to find.
    pub fn path(&self) -> PathBuf {
        Store::folder().join(&self.source)
    }

    pub fn bytes(&self) -> Vec<u8> {
        let tuning = Tuning {
            monitor: self.monitor.clone(),
            model: self.model.clone(),
            profile: self.name.clone(),
            sliders: self.sliders,
        };
        // What Windows lists it as.
        let title = match self.name.contains(&self.monitor) {
            true => self.name.clone(),
            false => format!("{} - {}", self.monitor, self.name),
        };
        let reported = monitors::reported_primaries(&self.model);
        icc::build(&title, &tuning, reported.as_ref())
    }

    /// Gives it to Windows, which uses it from then on without Keystone. Always under a
    /// new name, because Windows caches profiles by theirs.
    pub fn install(&mut self) -> Result<(), String> {
        let (monitor, name) = (file_safe(&self.monitor), file_safe(&self.name));
        let file = format!("{monitor} - {name} (Keystone {}).icc", new_id());
        give_to_windows(&file, &self.bytes())?;
        self.file = file;
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub advanced: bool,
    /// The two monitors to calibrate, when there are more.
    pub pair: Vec<String>,
    pub profiles: Vec<Profile>,
    /// Which profile is in use on each monitor.
    pub active: BTreeMap<String, String>,
    pub draft: BTreeMap<String, Settings>,
    /// Profiles from elsewhere that Keystone took the place of, to put back when its own
    /// are turned off.
    pub previous: BTreeMap<String, String>,
    /// The monitors' own controls before Keystone changed them.
    pub originals: BTreeMap<String, BTreeMap<u8, u32>>,
    /// The kind of screen each monitor has, as the user said.
    pub panels: BTreeMap<String, Kind>,
}

impl Store {
    fn path() -> PathBuf {
        AppConfig::config_dir().join("color.json")
    }

    /// Holds a folder for each monitor, with its profiles.
    pub fn folder() -> PathBuf {
        AppConfig::config_dir().join("color")
    }

    pub fn load() -> Self {
        let path = Self::path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let store = serde_json::from_str(&text).unwrap_or_else(|e| {
            // Keep the unusable file rather than overwrite it on the next save.
            let bad = path.with_file_name(format!("color.unreadable-{}.json", unix_now()));
            let _ = std::fs::rename(&path, &bad);
            AppConfig::log(&format!(
                "Color profiles couldn't be read ({e}), kept as {}",
                bad.display()
            ));
            Self::default()
        });
        store.split()
    }

    /// Makes one profile per monitor out of those for several.
    fn split(mut self) -> Self {
        let mut active = BTreeMap::new();
        for mut p in std::mem::take(&mut self.profiles) {
            if p.parts.is_empty() {
                let on = &p.monitor_id;
                if self.active.get(on) == Some(&p.id) {
                    active.insert(on.clone(), p.id.clone());
                }
                self.profiles.push(p);
                continue;
            }
            for (i, part) in std::mem::take(&mut p.parts).into_iter().enumerate() {
                let id = match i {
                    0 => p.id.clone(),
                    _ => format!("{}-{i}", p.id),
                };
                if self.active.get(&part.monitor_id) == Some(&p.id) {
                    active.insert(part.monitor_id.clone(), id.clone());
                }
                self.profiles.push(Profile {
                    id,
                    name: p.name.clone(),
                    saved: p.saved,
                    monitor_id: part.monitor_id,
                    monitor: part.monitor,
                    model: part.model,
                    sliders: part.sliders,
                    controls: part.controls,
                    file: part.file,
                    ..Default::default()
                });
            }
        }
        self.active = active;
        self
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

    /// The profiles of one monitor.
    pub fn of<'a>(&'a self, monitor_id: &'a str) -> impl Iterator<Item = &'a Profile> {
        self.profiles
            .iter()
            .filter(move |p| p.monitor_id == monitor_id)
    }

    pub fn by_name<'a>(&'a self, monitor_id: &'a str, name: &str) -> Option<&'a Profile> {
        let name = name.trim().to_lowercase();
        self.of(monitor_id).find(|p| p.name.to_lowercase() == name)
    }

    pub fn in_use(&self, monitor_id: &str) -> Option<&Profile> {
        self.profile(self.active.get(monitor_id)?)
    }

    /// `base`, or `base 2`, `base 3`... if this monitor has one with that name.
    pub fn free_name(&self, monitor_id: &str, base: &str) -> String {
        let base = match base.trim() {
            "" => "Color profile",
            b => b,
        };
        (1..)
            .map(|n| match n {
                1 => base.to_owned(),
                n => format!("{base} {n}"),
            })
            .find(|n| self.by_name(monitor_id, n).is_none())
            .unwrap()
    }

    /// Where a profile's file goes: `MSI MP275/Evening.icc`.
    fn place(&self, p: &Profile) -> String {
        let (folder, name) = (file_safe(&p.monitor), file_safe(&p.name));
        let taken = |s: &String| {
            let same = |o: &&Profile| o.id != p.id && o.source.eq_ignore_ascii_case(s);
            self.profiles.iter().any(|o| same(&o))
        };
        (1..)
            .map(|n| match n {
                1 => format!("{folder}/{name}.icc"),
                n => format!("{folder}/{name} ({n}).icc"),
            })
            .find(|s| !taken(s))
            .unwrap()
    }

    /// Writes a profile's file in its monitor's folder, in place of the one it had.
    pub fn write_source(&self, p: &mut Profile) -> Result<(), String> {
        let place = self.place(p);
        let path = Self::folder().join(&place);
        std::fs::create_dir_all(path.parent().unwrap_or(&path))
            .and_then(|_| std::fs::write(&path, p.bytes()))
            .map_err(|e| format!("Couldn't write the color profile: {e}"))?;
        if !p.source.is_empty() && !p.source.eq_ignore_ascii_case(&place) {
            delete_source(&p.source);
        }
        p.source = place;
        Ok(())
    }

    /// Writes the files that aren't there, such as those of split profiles.
    pub fn write_missing(&mut self) -> Result<(), String> {
        for i in 0..self.profiles.len() {
            let mut p = self.profiles[i].clone();
            if p.source.is_empty() || !p.path().is_file() {
                self.write_source(&mut p)?;
                // Version 3.1 had them all in one folder.
                if !p.file.is_empty() {
                    let _ = std::fs::remove_file(Self::folder().join(&p.file));
                }
                self.profiles[i] = p;
            }
        }
        Ok(())
    }

    /// Adds a profile, or replaces the one with its ID.
    pub fn put(&mut self, mut p: Profile) -> String {
        if p.id.is_empty() {
            p.id = new_id();
        }
        let id = p.id.clone();
        match self.profiles.iter_mut().find(|o| o.id == id) {
            Some(old) => *old = p,
            None => self.profiles.push(p),
        }
        id
    }

    /// Takes a profile out, and out of use.
    pub fn remove(&mut self, id: &str) -> Option<Profile> {
        let i = self.profiles.iter().position(|p| p.id == id)?;
        self.active.retain(|_, a| a != id);
        Some(self.profiles.remove(i))
    }

    /// Goes along with what Windows uses on a monitor now, as it can be changed in
    /// Windows' own color settings.
    pub fn follow(&mut self, monitor_id: &str, now: Option<String>) {
        // A neutral one is there only during calibration, or after a crash.
        let Some(now) = now.filter(|n| !is_neutral(n)) else {
            return;
        };
        let id = self.of(monitor_id).find(|p| p.file == now);
        let id = id.map(|p| p.id.clone());
        let before = self.active.get(monitor_id).cloned();
        if id.is_none() {
            if is_ours(&now) || is_kept(&now) {
                return;
            }
            // To be left alone, or put back later.
            self.previous.insert(monitor_id.to_owned(), now);
        }
        if id == before {
            return;
        }
        // Edits that were going on stay. Sliders that only showed the old one don't.
        let old = self.in_use(monitor_id).map(|p| p.sliders);
        let old = old.unwrap_or_default();
        if self.draft.get(monitor_id).is_some_and(|d| d.same(&old)) {
            self.draft.remove(monitor_id);
        }
        match id {
            Some(id) => {
                self.active.insert(monitor_id.to_owned(), id);
            }
            None => {
                self.active.remove(monitor_id);
            }
        }
    }

    /// Remembers whatever profile is there now, unless Keystone made it.
    pub fn note_previous(&mut self, monitor_id: &str, now: Option<String>) {
        if let Some(name) = now.filter(|n| !is_ours(n) && !is_kept(n)) {
            self.previous.insert(monitor_id.to_owned(), name);
        }
    }
}

pub const NEUTRAL: &str = "Keystone neutral.icc";

fn is_neutral(file: &str) -> bool {
    file == NEUTRAL
}

/// Files that are there only for a while. Version 3.2 also named profiles like this.
pub fn is_ours(file: &str) -> bool {
    file.starts_with("Keystone ")
}

/// Whether this is a profile that Keystone handed over to Windows.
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
    match s.trim().trim_end_matches(['.', ' ']) {
        "" => "Monitor".into(),
        s => s.to_owned(),
    }
}

/// Copies a profile to where Windows keeps them.
pub fn give_to_windows(name: &str, icc: &[u8]) -> Result<(), String> {
    // Windows takes the name of the file it copies.
    let dir = std::env::temp_dir().join(format!("keystone-{}", new_id()));
    let path = dir.join(name);
    let made = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, icc));
    let result = made
        .map_err(|e| format!("Couldn't write the color profile: {e}"))
        .and_then(|_| monitors::install_profile(&path));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
    result
}

/// Takes a file that Keystone made out of Windows.
pub fn take_from_windows(file: &str) {
    if is_ours(file) || is_kept(file) {
        monitors::uninstall_profile(file);
    }
}

/// Deletes a profile's file, and its monitor's folder if that was the last one.
pub fn delete_source(source: &str) {
    if source.is_empty() {
        return;
    }
    let path = Store::folder().join(source);
    let _ = std::fs::remove_file(&path);
    if let Some(folder) = path.parent().filter(|f| *f != Store::folder()) {
        let _ = std::fs::remove_dir(folder); // Only works on an empty one.
    }
}

/// Copies a profile into the monitor's folder at a place the user chose.
pub fn export(p: &Profile, to: &Path) -> Result<PathBuf, String> {
    let folder = to.join(file_safe(&p.monitor));
    let path = folder.join(format!("{}.icc", file_safe(&p.name)));
    std::fs::create_dir_all(&folder)
        .and_then(|_| std::fs::write(&path, p.bytes()))
        .map_err(|e| format!("Couldn't export: {e}"))?;
    Ok(path)
}

/// Reads profiles made by Keystone, or the settings file of MonitorMatch, for the
/// monitors that are connected.
pub fn import(files: &[PathBuf], connected: &[Monitor]) -> Result<Vec<Profile>, String> {
    let mut found: Vec<(String, String, String, Settings)> = Vec::new();
    for f in files {
        let data = std::fs::read(f).map_err(|e| format!("Couldn't open that file: {e}"))?;
        if let Some(t) = icc::read_tuning(&data) {
            found.push((t.profile, t.model, t.monitor, t.sliders));
        } else if let Ok(text) = String::from_utf8(data) {
            for (model, s) in text.lines().filter_map(parse_monitormatch) {
                found.push(("MonitorMatch".into(), model, String::new(), s));
            }
        }
    }
    if found.is_empty() {
        return Err("That file has no Keystone sliders in it".into());
    }
    let mut out: Vec<Profile> = Vec::new();
    for (name, model, monitor, sliders) in found {
        let free = |m: &&Monitor| {
            let taken = |p: &Profile| p.monitor_id == m.id && p.name == name;
            m.model == model && !out.iter().any(taken)
        };
        // By name first, for two of the same model.
        let m = connected
            .iter()
            .filter(free)
            .find(|m| m.name == monitor)
            .or_else(|| connected.iter().find(free));
        if let Some(m) = m {
            out.push(Profile {
                name,
                monitor_id: m.id.clone(),
                monitor: m.name.clone(),
                model,
                sliders,
                ..Default::default()
            });
        }
    }
    if out.is_empty() {
        return Err("That profile is for a monitor that isn't connected".into());
    }
    Ok(out)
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
            origin: (0, 0),
            reported: None,
            specs: Default::default(),
        }
    }

    fn profile(id: &str, name: &str, contrast: f64) -> Profile {
        let mut sliders = Settings::default();
        sliders.set_key("con", contrast);
        Profile {
            name: name.into(),
            monitor_id: id.into(),
            monitor: format!("Monitor {id}"),
            sliders,
            ..Default::default()
        }
    }

    #[test]
    fn names_only_collide_on_the_same_monitor() {
        let mut s = Store::default();
        assert_eq!(s.free_name("1", " "), "Color profile");
        s.put(profile("1", "Evening", 90.0));
        assert_eq!(s.free_name("1", "evening"), "evening 2");
        assert_eq!(s.free_name("2", "evening"), "evening");
        assert!(s.by_name("1", " EVENING ").is_some());
        assert!(s.by_name("2", "Evening").is_none());
    }

    #[test]
    fn each_monitor_has_its_own_folder() {
        let mut s = Store::default();
        let mut add = |id: &str, name: &str| {
            let mut p = profile(id, name, 90.0);
            p.id = format!("{id}{name}");
            p.source = s.place(&p);
            s.put(p.clone());
            // Saving it again keeps its place.
            assert_eq!(s.place(&p), p.source);
            p.source
        };
        assert_eq!(add("1", "Evening"), "Monitor 1/Evening.icc");
        assert_eq!(add("2", "Evening"), "Monitor 2/Evening.icc");
        assert_eq!(add("1", "a/b"), "Monitor 1/a-b.icc");
        assert_eq!(add("1", "a:b"), "Monitor 1/a-b (2).icc");
    }

    #[test]
    fn combined_profiles_of_3_1_are_split() {
        let old = r#"{"advanced":true,"hidden":["x"],"editing":"p","profiles":[{"id":"p",
            "name":"Day","saved":5,"parts":[
            {"monitor_id":"1","monitor":"MSI","model":"M","sliders":{"con":90.0},
             "controls":{"16":40},"file":"Keystone MSI.icc"},
            {"monitor_id":"2","monitor":"BenQ","model":"B","sliders":{"con":80.0}}]},
            {"id":"q","name":"Off","saved":6,"parts":[{"monitor_id":"1"}]}],
            "active":{"1":"p","2":"p"}}"#;
        let s = serde_json::from_str::<Store>(old).unwrap().split();
        assert_eq!(s.profiles.len(), 3);
        let (a, b) = (s.in_use("1").unwrap(), s.in_use("2").unwrap());
        assert_eq!((a.monitor.as_str(), a.sliders[0]), ("MSI", 90.0));
        assert_eq!((b.monitor.as_str(), b.sliders[0]), ("BenQ", 80.0));
        assert_eq!((a.controls[&16], a.file.as_str()), (40, "Keystone MSI.icc"));
        assert_ne!(a.id, b.id);
        // Once is enough.
        let text = serde_json::to_string(&s).unwrap();
        assert!(!text.contains("parts"));
        let again = serde_json::from_str::<Store>(&text).unwrap().split();
        assert_eq!((again.profiles, again.active), (s.profiles, s.active));
    }

    #[test]
    fn what_windows_uses_is_what_counts() {
        let mut s = Store::default();
        let mut add = |name: &str, contrast: f64| {
            let mut p = profile("1", name, contrast);
            p.file = format!("Monitor 1 - {name} (Keystone 1).icc");
            s.put(p.clone());
            (s.by_name("1", name).unwrap().id.clone(), p.file, p.sliders)
        };
        let (day, night) = (add("Day", 90.0), add("Night", 70.0));
        s.active.insert("1".into(), day.0.clone());
        s.draft.insert("1".into(), day.2);
        s.follow("1", Some(NEUTRAL.into()));
        s.follow("1", None);
        s.follow("1", Some("Keystone old.icc".into()));
        s.follow("1", Some(day.1));
        assert_eq!((s.active["1"].clone(), s.draft.len()), (day.0, 1));
        // Another one was chosen in Windows.
        s.follow("1", Some(night.1));
        assert_eq!((s.active["1"].clone(), s.draft.len()), (night.0, 0));
        // One from elsewhere. Unsaved sliders stay.
        s.draft.insert("1".into(), profile("1", "", 50.0).sliders);
        s.follow("1", Some("Factory.icc".into()));
        assert!(s.active.is_empty() && s.draft.len() == 1);
        assert_eq!(s.previous["1"], "Factory.icc");
        // And another, with none of ours in use.
        s.follow("1", Some("Mine.icc".into()));
        assert_eq!(s.previous["1"], "Mine.icc");
    }

    #[test]
    fn a_removed_profile_is_no_longer_in_use() {
        let mut s = Store::default();
        let id = s.put(profile("1", "A", 90.0));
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
    }

    #[test]
    fn names_are_safe_as_files() {
        assert_eq!(file_safe("a/b:c \"27\". "), "a-b-c -27-");
        assert_eq!(file_safe(" .."), "Monitor");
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
            let mut p = profile(&m.id, "Evening", c);
            (p.monitor, p.model) = (m.name.clone(), m.model.clone());
            let f = export(&p, &dir).unwrap();
            let folder = f.parent().unwrap().file_name().unwrap();
            assert_eq!(folder.to_str(), Some(m.name.as_str()));
            files.insert(0, f); // The other way around.
        }
        let found = import(&files, &both).unwrap();
        assert!(found.iter().all(|p| p.name == "Evening"));
        let contrast = |id| found.iter().find(|p| p.monitor_id == id).unwrap().sliders[0];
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
