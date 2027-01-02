//! Plugins: tools that others made. Each is a folder with a `plugin.json` that says what it
//! offers, and a program in any language that does it. How to make one is in
//! `docs/plugins.md`. A plugin that is off is never started.

use super::leash::{leash, Leashed};
use crate::config::AppConfig;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// What `api` in a `plugin.json` has to be. Only changes when old plugins would break.
pub const API: u32 = 1;
pub const GUIDE: &str = "https://github.com/SukeshSiva/Keystone/blob/main/docs/plugins.md";
pub const FIND: &str = "https://github.com/topics/keystone-plugin";

const FILE: &str = "plugin.json";
/// Given to the program instead of an action when it is to keep running.
const BACKGROUND: &str = "background";
const LONGEST: Duration = Duration::from_secs(300);

/// What is in a `plugin.json`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub api: u32,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub website: String,
    /// A character of Segoe Fluent Icons, such as "E823".
    pub icon: String,
    pub keywords: Vec<String>,
    /// The program and what it is started with.
    pub run: Vec<String>,
    /// Whether it also runs all the time while it is on.
    pub background: bool,
    pub actions: Vec<Action>,
    pub settings: Vec<Setting>,
}

/// Something it does when asked to.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub key: String,
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub default: Value,
    #[serde(deserialize_with = "number")]
    pub min: f64,
    #[serde(deserialize_with = "number")]
    pub max: f64,
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Toggle,
    #[default]
    Text,
    Number,
    Choice,
}

fn number<'a, D: Deserializer<'a>>(d: D) -> Result<f64, D::Error> {
    f64::deserialize(d)
}

impl Setting {
    /// The value if it fits, or what it is without one.
    fn fit(&self, value: Option<&Value>) -> Value {
        let fits = |v: &Value| match self.kind {
            Kind::Toggle => v.as_bool().map(Value::from),
            Kind::Text => v.as_str().map(Value::from),
            Kind::Choice => {
                let known = |s: &&str| self.options.iter().any(|o| o == s);
                v.as_str().filter(known).map(Value::from)
            }
            Kind::Number => v.as_f64().map(|n| match self.min < self.max {
                true => Value::from(n.clamp(self.min, self.max)),
                false => Value::from(n),
            }),
        };
        let found = value.and_then(fits).or_else(|| fits(&self.default));
        found.unwrap_or_else(|| match self.kind {
            Kind::Toggle => Value::from(false),
            Kind::Text => Value::from(""),
            Kind::Number => Value::from(self.min),
            Kind::Choice => Value::from(self.options.first().cloned().unwrap_or_default()),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Plugin {
    /// The name of its folder.
    pub id: String,
    pub folder: PathBuf,
    pub about: Manifest,
    /// Why it can't be used.
    pub problem: Option<String>,
}

pub fn folder() -> PathBuf {
    AppConfig::config_dir().join("plugins")
}

fn good_id(id: &str) -> bool {
    let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    !id.is_empty() && id.len() <= 64 && id.chars().all(fine) && !id.starts_with('-')
}

/// All that are there, also those with a mistake in them, by name.
pub fn all() -> Vec<Plugin> {
    let Ok(dir) = fs::read_dir(folder()) else {
        return Vec::new();
    };
    let mut list: Vec<Plugin> = dir
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| read(&e.path()))
        .collect();
    list.sort_by_key(|p| p.name().to_lowercase());
    list
}

pub fn find(id: &str) -> Option<Plugin> {
    let path = folder().join(id);
    (good_id(id) && path.is_dir()).then(|| read(&path))
}

fn read(folder: &Path) -> Plugin {
    let name = folder.file_name().unwrap_or_default();
    let id = name.to_string_lossy().into_owned();
    let (about, problem) = match read_about(folder) {
        Ok(a) => {
            let problem = check(&id, folder, &a).err();
            (a, problem)
        }
        Err(e) => (Manifest::default(), Some(e)),
    };
    Plugin {
        id,
        folder: folder.to_owned(),
        about,
        problem,
    }
}

fn read_about(folder: &Path) -> Result<Manifest, String> {
    let text = fs::read_to_string(folder.join(FILE)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("There is no {FILE} in its folder"),
        _ => format!("{FILE}: {e}"),
    })?;
    // Some editors put an invisible mark at the start.
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).map_err(|e| format!("{FILE}: {e}"))
}

fn check(id: &str, folder: &Path, a: &Manifest) -> Result<(), String> {
    if !good_id(id) {
        return Err(format!(
            "The folder \"{id}\" can only have a-z, 0-9 and - in its name"
        ));
    }
    if a.api != API {
        return Err(match a.api > API {
            true => "It needs a newer Keystone".into(),
            false => format!("\"api\" has to be {API}"),
        });
    }
    if a.name.trim().is_empty() {
        return Err("\"name\" is missing".into());
    }
    let Some(first) = a.run.first().filter(|r| !r.trim().is_empty()) else {
        return Err("\"run\" is missing".into());
    };
    let inside = |p: &Path| p.components().all(|c| matches!(c, Component::Normal(_)));
    if !inside(Path::new(first)) {
        return Err(
            "\"run\" has to start with a file in its folder, or the name of a program".into(),
        );
    }
    if first.contains('.') && !folder.join(first).is_file() && !first.ends_with(".exe") {
        return Err(format!("{first} isn't in its folder"));
    }
    for x in &a.actions {
        if !good_id(&x.id) || x.id == BACKGROUND || x.name.trim().is_empty() {
            return Err(format!(
                "The action \"{}\" needs a name, and an id of a-z, 0-9 and -",
                x.id
            ));
        }
    }
    for s in &a.settings {
        if s.key.trim().is_empty() || s.name.trim().is_empty() {
            return Err("Each setting needs a \"key\" and a \"name\"".into());
        }
        if s.kind == Kind::Choice && s.options.is_empty() {
            return Err(format!("The setting \"{}\" needs \"options\"", s.key));
        }
    }
    let twice = |mut keys: Vec<&str>| {
        keys.sort_unstable();
        keys.windows(2).any(|k| k[0] == k[1])
    };
    if twice(a.actions.iter().map(|x| x.id.as_str()).collect())
        || twice(a.settings.iter().map(|s| s.key.as_str()).collect())
    {
        return Err("Two actions or settings have the same id".into());
    }
    Ok(())
}

impl Plugin {
    pub fn name(&self) -> &str {
        match self.about.name.trim() {
            "" => &self.id,
            name => name,
        }
    }

    pub fn icon(&self) -> String {
        let code = u32::from_str_radix(self.about.icon.trim(), 16).ok();
        // Only from the part of the font with the icons.
        let code = code.filter(|c| (0xE700..=0xF8FF).contains(c));
        let puzzle = '\u{EA86}';
        code.and_then(char::from_u32).unwrap_or(puzzle).to_string()
    }

    /// For its own files, which stay when the plugin is replaced.
    pub fn data(&self) -> PathBuf {
        AppConfig::config_dir().join("plugin-data").join(&self.id)
    }

    fn settings_file(&self) -> PathBuf {
        self.data().join("settings.json")
    }

    /// Its settings, each with a value that fits.
    pub fn settings(&self) -> Map<String, Value> {
        let saved = fs::read_to_string(self.settings_file()).ok();
        let saved: Map<String, Value> = saved
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let one = |s: &Setting| (s.key.clone(), s.fit(saved.get(&s.key)));
        self.about.settings.iter().map(one).collect()
    }

    pub fn save_settings(&self, values: &Map<String, Value>) -> std::io::Result<()> {
        fs::create_dir_all(self.data())?;
        let new = self.settings_file().with_extension("tmp");
        fs::write(&new, serde_json::to_string_pretty(values)?)?;
        fs::rename(&new, self.settings_file())
    }

    /// One line that it wants to show, from `status.txt` in its data folder.
    pub fn status(&self) -> Option<String> {
        let mut text = String::new();
        let file = File::open(self.data().join("status.txt")).ok()?;
        file.take(2000).read_to_string(&mut text).ok()?;
        let line = text.trim_start_matches('\u{feff}').lines().next()?.trim();
        let short: String = line.chars().take(200).collect();
        (!short.is_empty()).then_some(short)
    }

    /// What is started, for people to read.
    pub fn runs(&self) -> String {
        self.about.run.join(" ")
    }

    fn command(&self, what: &str) -> std::io::Result<Command> {
        // So that it finds all of them, also the ones nobody touched yet.
        self.save_settings(&self.settings())?;
        let mut parts = self.about.run.iter();
        let first = parts.next().cloned().unwrap_or_default();
        let own = self.folder.join(&first);
        let mut c = match own.is_file() {
            // Windows opens these in an editor otherwise.
            true if first.to_lowercase().ends_with(".ps1") => {
                let mut c = Command::new("powershell.exe");
                c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
                c.arg(own);
                c
            }
            true => Command::new(own),
            false => Command::new(first),
        };
        c.args(parts)
            .arg(what)
            .current_dir(&self.folder)
            .env("KEYSTONE_API", API.to_string())
            .env("KEYSTONE_ACTION", what)
            .env("KEYSTONE_SETTINGS", self.settings_file())
            .env("KEYSTONE_DATA", self.data());
        if let Ok(exe) = std::env::current_exe() {
            c.env("KEYSTONE_EXE", exe);
        }
        Ok(c)
    }

    /// Does one of its actions and waits for it. Returns the last line it wrote.
    pub fn act(&self, action: &str) -> Result<String, String> {
        if let Some(p) = &self.problem {
            return Err(p.clone());
        }
        if !self.about.actions.iter().any(|a| a.id == action) {
            return Err(format!("{} has no action \"{action}\"", self.name()));
        }
        let mut child = self
            .command(action)
            .and_then(|mut c| {
                // What it opens stays open, so this one isn't on a leash.
                c.stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
            })
            .map_err(|e| format!("Couldn't start {}: {e}", self.runs()))?;
        let said = listen(child.stdout.take());
        let complained = listen(child.stderr.take());
        let start = Instant::now();
        let code = loop {
            match child.try_wait() {
                Ok(Some(code)) => break code,
                Ok(None) if start.elapsed() < LONGEST => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("It took more than 5 minutes, so it was stopped".into());
                }
            }
        };
        let (said, complained) = (said.last_line(), complained.last_line());
        match code.success() {
            true => Ok(said),
            false if !said.is_empty() => Err(said),
            false if !complained.is_empty() => Err(complained),
            false => Err(format!("It failed ({code})")),
        }
    }
}

/// What a program writes, read on a thread of its own so that the program never waits.
struct Heard {
    text: Arc<Mutex<Vec<u8>>>,
    thread: Option<JoinHandle<()>>,
}

fn listen(from: Option<impl Read + Send + 'static>) -> Heard {
    const MOST: usize = 64 * 1024;
    let text = Arc::new(Mutex::new(Vec::new()));
    let to = text.clone();
    let thread = from.map(|mut from| {
        std::thread::spawn(move || {
            let mut part = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut part) {
                let Ok(mut all) = to.lock() else { break };
                all.extend_from_slice(&part[..n]);
                let extra = all.len().saturating_sub(MOST);
                all.drain(..extra);
            }
        })
    });
    Heard { text, thread }
}

impl Heard {
    fn last_line(self) -> String {
        // Something it started can keep this open, so it isn't waited for.
        let until = Instant::now() + Duration::from_millis(300);
        while self.thread.as_ref().is_some_and(|t| !t.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let text = self.text.lock().map(|t| t.clone()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let line = text.lines().map(str::trim).rfind(|l| !l.is_empty());
        line.unwrap_or_default().chars().take(300).collect()
    }
}

/// Adds a plugin from a folder anywhere on the PC. It is off until it is turned on.
pub fn add(from: &Path) -> Result<String, String> {
    let a = read_about(from)?;
    let id: String = from
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
        // What GitHub adds to the name of a download.
        .trim_end_matches("-main")
        .trim_end_matches("-master")
        .replace([' ', '_'], "-");
    check(&id, from, &a)?;
    let to = folder().join(&id);
    if to.exists() {
        return Err(format!(
            "{} is here already. Delete its folder first to replace it",
            a.name
        ));
    }
    let new = folder().join(format!(".new-{id}"));
    let _ = fs::remove_dir_all(&new);
    let mut room = 200 * 1024 * 1024;
    let done = copy(from, &new, &mut room).and_then(|_| fs::rename(&new, &to));
    done.map_err(|e| {
        let _ = fs::remove_dir_all(&new);
        format!("Couldn't copy it: {e}")
    })?;
    Ok(id)
}

fn copy(from: &Path, to: &Path, room: &mut u64) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let (kind, to) = (e.file_type()?, to.join(e.file_name()));
        if kind.is_dir() && e.file_name() != ".git" {
            copy(&e.path(), &to, room)?;
        } else if kind.is_file() {
            let size = e.metadata()?.len();
            *room = room
                .checked_sub(size)
                .ok_or_else(|| std::io::Error::other("it is larger than 200 MB"))?;
            fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

/// Makes a small plugin that works, to start from.
pub fn make_new() -> std::io::Result<String> {
    let id = (1..)
        .map(|n| match n {
            1 => "my-plugin".to_owned(),
            n => format!("my-plugin-{n}"),
        })
        .find(|id| !folder().join(id).exists())
        .unwrap_or_default();
    let dir = folder().join(&id);
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join(FILE),
        include_str!("../../examples/plugins/my-plugin/plugin.json"),
    )?;
    fs::write(
        dir.join("main.ps1"),
        include_str!("../../examples/plugins/my-plugin/main.ps1"),
    )?;
    Ok(id)
}

impl AppConfig {
    pub fn has_plugin(&self, id: &str) -> bool {
        self.plugins_on.iter().any(|p| p == id)
    }

    pub fn set_plugin(&mut self, id: &str, on: bool) {
        self.plugins_on.retain(|p| p != id);
        if on {
            self.plugins_on.push(id.to_owned());
        }
    }
}

/// Those that are on and work.
pub fn on(cfg: &AppConfig) -> Vec<Plugin> {
    let found = cfg.plugins_on.iter().filter_map(|id| find(id));
    found.filter(|p| p.problem.is_none()).collect()
}

// ---- Those that keep running ----

struct Keeper {
    wanted: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

static KEEPER: Mutex<Option<Keeper>> = Mutex::new(None);

/// Starts and stops them, as the settings say. Without any, nothing runs here either.
pub fn sync(cfg: &AppConfig) {
    let wanted: Vec<String> = match cfg.plugins_on.is_empty() {
        true => Vec::new(),
        false => on(cfg)
            .into_iter()
            .filter(|p| p.about.background)
            .map(|p| p.id)
            .collect(),
    };
    if wanted.is_empty() {
        return stop();
    }
    let Ok(mut slot) = KEEPER.lock() else { return };
    if let Some(k) = slot.as_ref() {
        if let Ok(mut w) = k.wanted.lock() {
            *w = wanted;
        }
        k.thread.thread().unpark();
        return;
    }
    let wanted = Arc::new(Mutex::new(wanted));
    let stop = Arc::new(AtomicBool::new(false));
    let (w, s) = (wanted.clone(), stop.clone());
    let thread = std::thread::spawn(move || keep(&w, &s));
    *slot = Some(Keeper {
        wanted,
        stop,
        thread,
    });
}

/// Ends all of them, with everything they started.
pub fn stop() {
    let keeper = KEEPER.lock().ok().and_then(|mut slot| slot.take());
    if let Some(k) = keeper {
        k.stop.store(true, Ordering::SeqCst);
        k.thread.thread().unpark();
        let _ = k.thread.join();
    }
}

/// When its files were changed, so that it starts again with the new ones.
type Stamp = [Option<SystemTime>; 2];

struct Running {
    program: Option<Leashed>,
    stamp: Stamp,
    failed: u32,
    again: Instant,
}

fn stamp(p: &Plugin) -> Stamp {
    [p.settings_file(), p.folder.join(FILE)]
        .map(|f| fs::metadata(f).and_then(|m| m.modified()).ok())
}

fn keep(wanted: &Mutex<Vec<String>>, stop: &AtomicBool) {
    /// How often one that fails is started again.
    const TRIES: u32 = 3;
    let mut running: HashMap<String, Running> = HashMap::new();
    while !stop.load(Ordering::SeqCst) {
        let ids = wanted.lock().map(|w| w.clone()).unwrap_or_default();
        running.retain(|id, _| ids.contains(id));
        for id in ids {
            let Some(p) = find(&id).filter(|p| p.problem.is_none()) else {
                running.remove(&id);
                continue;
            };
            let now = stamp(&p);
            if running.get(&id).is_some_and(|r| r.stamp != now) {
                running.remove(&id); // Ends it.
            }
            let r = running.entry(id).or_insert_with(|| Running {
                program: None,
                stamp: now,
                failed: 0,
                again: Instant::now(),
            });
            if let Some(ended) = r.program.as_mut().and_then(|l| l.child.try_wait().ok()?) {
                r.program = None;
                // One that ends well is done.
                r.failed = if ended.success() { TRIES } else { r.failed + 1 };
                r.again = Instant::now() + Duration::from_secs(5) * r.failed;
                if !ended.success() {
                    let more = match r.failed < TRIES {
                        true => "starting it again",
                        false => "it stays off until it is changed or turned on again",
                    };
                    let text = format!("Plugin {} ended ({ended}), {more}", p.id);
                    AppConfig::log(&text);
                }
            }
            if r.program.is_none() && r.failed < TRIES && Instant::now() >= r.again {
                match start(&p) {
                    Ok(l) => r.program = Some(l),
                    Err(e) => {
                        r.failed = TRIES;
                        AppConfig::log(&format!("Plugin {} didn't start: {e}", p.id));
                    }
                }
                // Starting it can write its settings for the first time.
                r.stamp = stamp(&p);
            }
        }
        std::thread::park_timeout(Duration::from_secs(3));
    }
}

fn start(p: &Plugin) -> std::io::Result<Leashed> {
    let mut c = p.command(BACKGROUND)?;
    let log = File::create(p.data().join("log.txt"))?;
    leash(c.stdout(log.try_clone()?).stderr(log))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keystone-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn about(text: &str) -> Manifest {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_plugin_says_what_is_wrong_with_it() {
        let dir = temp("wrong");
        fs::write(dir.join("main.ps1"), "").unwrap();
        let try_it = |id: &str, text: &str| check(id, &dir, &about(text));
        let good = r#"{"api":1,"name":"A","run":["main.ps1"]}"#;
        assert_eq!(try_it("a-b2", good), Ok(()));
        for id in ["", "A", "a b", "..", "-a", "a/b"] {
            assert!(try_it(id, good).is_err(), "{id}");
        }
        for (text, part) in [
            (r#"{"name":"A","run":["main.ps1"]}"#, "api"),
            (r#"{"api":2,"name":"A","run":["main.ps1"]}"#, "newer"),
            (r#"{"api":1,"run":["main.ps1"]}"#, "name"),
            (r#"{"api":1,"name":"A"}"#, "run"),
            (r#"{"api":1,"name":"A","run":["../x.ps1"]}"#, "folder"),
            (r#"{"api":1,"name":"A","run":["C:\\x.exe"]}"#, "folder"),
            (r#"{"api":1,"name":"A","run":["x.ps1"]}"#, "x.ps1"),
            (
                r#"{"api":1,"name":"A","run":["main.ps1"],"actions":[{"id":"background","name":"B"}]}"#,
                "action",
            ),
            (
                r#"{"api":1,"name":"A","run":["main.ps1"],"actions":[{"id":"b","name":"B"},{"id":"b","name":"C"}]}"#,
                "same",
            ),
            (
                r#"{"api":1,"name":"A","run":["main.ps1"],"settings":[{"key":"b","name":"B","type":"choice"}]}"#,
                "options",
            ),
        ] {
            let e = try_it("a", text).unwrap_err();
            assert!(e.contains(part), "{e} has no {part}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_setting_always_has_a_value_that_fits() {
        let s = |text: &str| -> Setting { serde_json::from_str(text).unwrap() };
        let n = s(r#"{"type":"number","default":5,"min":1,"max":9}"#);
        assert_eq!(n.fit(None), Value::from(5.0));
        assert_eq!(n.fit(Some(&Value::from(50))), Value::from(9.0));
        assert_eq!(n.fit(Some(&Value::from("x"))), Value::from(5.0));
        let c = s(r#"{"type":"choice","options":["a","b"]}"#);
        assert_eq!(c.fit(None), Value::from("a"));
        assert_eq!(c.fit(Some(&Value::from("b"))), Value::from("b"));
        assert_eq!(c.fit(Some(&Value::from("z"))), Value::from("a"));
        assert_eq!(s(r#"{"type":"toggle"}"#).fit(None), Value::from(false));
        assert_eq!(s(r#"{"default":"hi"}"#).fit(None), Value::from("hi"));
    }

    #[test]
    fn the_examples_are_right() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins");
        let mut n = 0;
        for e in fs::read_dir(dir).unwrap() {
            let p = read(&e.unwrap().path());
            assert_eq!(p.problem, None, "{}", p.id);
            n += 1;
        }
        assert_eq!(n, 3);
    }

    /// Needs an APPDATA of its own, as it adds and starts plugins.
    #[test]
    #[ignore]
    fn zz_a_plugin_is_added_acts_runs_and_ends() {
        let sandbox = std::env::var("KEYSTONE_SANDBOX").unwrap();
        assert_eq!(std::env::var("APPDATA").unwrap(), sandbox);
        let from = temp("plugin").join("Test_Plugin-main");
        fs::create_dir_all(&from).unwrap();
        fs::write(
            from.join(FILE),
            r#"{"api":1,"name":"Test","run":["main.ps1"],"background":true,
                "actions":[{"id":"say","name":"Say"},{"id":"fail","name":"Fail"}],
                "settings":[{"key":"word","name":"Word","default":"hello"}]}"#,
        )
        .unwrap();
        fs::write(
            from.join("main.ps1"),
            r#"param($what)
$s = Get-Content $env:KEYSTONE_SETTINGS -Raw | ConvertFrom-Json
if ($what -eq 'say') { "first"; $s.word; "" }
if ($what -eq 'fail') { "no good"; exit 3 }
if ($what -eq 'background') {
  Set-Content "$env:KEYSTONE_DATA\status.txt" "running with $($s.word)" -Encoding UTF8
  Set-Content "$env:KEYSTONE_DATA\pid.txt" $PID
  Start-Sleep 600
}"#,
        )
        .unwrap();
        let id = add(&from).unwrap();
        assert_eq!(id, "test-plugin");
        assert!(add(&from).unwrap_err().contains("already"));
        let p = find(&id).unwrap();
        assert_eq!(p.act("say"), Ok("hello".into()));
        assert_eq!(p.act("fail"), Err("no good".into()));
        assert!(p.act("background").is_err());

        let mut cfg = AppConfig::default();
        sync(&cfg);
        assert!(KEEPER.lock().unwrap().is_none(), "nothing is on");
        cfg.set_plugin(&id, true);
        sync(&cfg);
        let wait_for = |text: &str| {
            let until = Instant::now() + Duration::from_secs(15);
            while p.status().as_deref() != Some(text) {
                assert!(Instant::now() < until, "{:?} is not {text}", p.status());
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        wait_for("running with hello");
        let pid = || -> u32 {
            std::thread::sleep(Duration::from_millis(300));
            let t = fs::read_to_string(p.data().join("pid.txt")).unwrap();
            t.trim().parse().unwrap()
        };
        let runs = |pid| unsafe { crate::core::launcher::query_process_path(pid) }.is_some();
        let first = pid();
        assert!(runs(first));
        // With a new setting it starts again.
        let mut values = p.settings();
        values.insert("word".into(), Value::from("new"));
        p.save_settings(&values).unwrap();
        sync(&cfg);
        wait_for("running with new");
        let second = pid();
        assert!(!runs(first) && runs(second));
        // Turned off, nothing of it is left.
        cfg.set_plugin(&id, false);
        sync(&cfg);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!runs(second));
        assert!(KEEPER.lock().unwrap().is_none());
        fs::remove_dir_all(&p.folder).unwrap();
    }
}
