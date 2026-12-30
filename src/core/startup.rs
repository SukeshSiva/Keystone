//! What starts with Windows: finding it, and turning it on and off the way that Windows
//! does. Nothing is ever deleted, and how something was before is kept in `startup.json`.

use super::keep_off::{self, KeepOff, Kept};
use super::signature::{self, Maker};
use super::startup_list::{self, Facts, Lists, Safety, Who};
use crate::config::{unix_now, AppConfig};
use crate::ipc::wide;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
use windows_sys::Win32::Storage::FileSystem::SearchPathW;
use windows_sys::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, WaitForSingleObject, CREATE_NO_WINDOW, INFINITE,
};
use windows_sys::Win32::UI::Shell::{
    SHLoadIndirectString, ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

const CURRENT: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion";
const CURRENT_32: &str = "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion";
const SERVICES: &str = "SYSTEM\\CurrentControlSet\\Services";
const PACKAGES: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\\
                        CurrentVersion\\AppModel\\SystemAppData";
const FOLDER: &str = "Microsoft\\Windows\\Start Menu\\Programs\\Startup";
const CANCELLED: u32 = 1223;

pub const AUTOMATIC: u32 = SERVICE_AUTO_START;
pub const MANUAL: u32 = SERVICE_DEMAND_START;
pub const DISABLED: u32 = SERVICE_DISABLED;

/// Where Windows keeps an entry's switch.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Place {
    MyRun,
    AllRun,
    AllRun32,
    MyFolder,
    AllFolder,
}

impl Place {
    fn switches(self) -> (HKEY, String) {
        let (root, name) = match self {
            Self::MyRun => (HKEY_CURRENT_USER, "Run"),
            Self::AllRun => (HKEY_LOCAL_MACHINE, "Run"),
            Self::AllRun32 => (HKEY_LOCAL_MACHINE, "Run32"),
            Self::MyFolder => (HKEY_CURRENT_USER, "StartupFolder"),
            Self::AllFolder => (HKEY_LOCAL_MACHINE, "StartupFolder"),
        };
        (
            root,
            format!("{CURRENT}\\Explorer\\StartupApproved\\{name}"),
        )
    }
}

/// How an entry is set. This is also all it takes to set it that way again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Setting {
    /// The switch that Task Manager uses. Without one, the entry is on.
    Switch {
        place: Place,
        name: String,
        data: Option<Vec<u8>>,
    },
    Service {
        name: String,
        start: u32,
        delayed: bool,
    },
    Task {
        path: String,
        on: bool,
    },
    Package {
        family: String,
        task: String,
        state: u32,
    },
}

impl Setting {
    /// Tells entries apart, no matter how they are set.
    pub fn key(&self) -> String {
        match self {
            Self::Switch { place, name, .. } => format!("{place:?}|{name}"),
            Self::Service { name, .. } => format!("Service|{name}"),
            Self::Task { path, .. } => format!("Task|{path}"),
            Self::Package { family, task, .. } => format!("Package|{family}|{task}"),
        }
    }

    pub fn is_on(&self) -> bool {
        match self {
            // An odd first byte means off.
            Self::Switch { data, .. } => data
                .as_ref()
                .and_then(|d| d.first())
                .is_none_or(|b| b & 1 == 0),
            Self::Service { start, .. } => *start == AUTOMATIC,
            Self::Task { on, .. } => *on,
            Self::Package { state, .. } => matches!(state, 2 | 4),
        }
    }

    /// The same entry turned on or off. A service that is off can't be started at all.
    pub fn turned(&self, to: bool) -> Self {
        let mut s = self.clone();
        match &mut s {
            Self::Switch { data, .. } => *data = Some(switch_data(to)),
            Self::Service { start, .. } => *start = if to { AUTOMATIC } else { DISABLED },
            Self::Task { on, .. } => *on = to,
            Self::Package { state, .. } => *state = if to { 2 } else { 1 },
        }
        s
    }

    pub fn started(&self, how: u32) -> Self {
        let mut s = self.clone();
        if let Self::Service { start, .. } = &mut s {
            *start = how;
        }
        s
    }
}

/// What Windows writes: 2 for on, or 3 and the time it was turned off.
fn switch_data(on: bool) -> Vec<u8> {
    let mut data = vec![0u8; 12];
    data[0] = if on { 2 } else { 3 };
    if !on {
        let time = (unix_now() + 11_644_473_600) * 10_000_000;
        data[4..].copy_from_slice(&time.to_le_bytes());
    }
    data
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    App,
    Once,
    Service,
    Task,
    StoreApp,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::App => "App",
            Self::Once => "Next start only",
            Self::Service => "Service",
            Self::Task => "Task",
            Self::StoreApp => "Store app",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub maker: Maker,
    pub command: String,
    pub kind: Kind,
    pub now: Setting,
    /// Can only be looked at, and why.
    pub fixed: Option<&'static str>,
    /// Only known for services.
    pub running: bool,
    pub facts: Facts,
    /// Set to "Always off", and when that last had to turn it off again.
    pub kept: bool,
    pub again: Option<u64>,
    /// How it should be, for a favorite, and when it last had to be turned on again.
    pub star: Option<Setting>,
    pub back: Option<u64>,
    /// It wasn't there two weeks ago.
    pub new: bool,
    /// The file that decides who made it.
    file: Option<PathBuf>,
    /// What a service says about itself.
    about: String,
    /// For what has no file: whether it belongs to Windows, and who made it.
    known: Option<Maker>,
}

impl Entry {
    fn new(name: String, command: String, kind: Kind, now: Setting) -> Self {
        Self {
            file: program(&command),
            name,
            command,
            kind,
            now,
            maker: Maker {
                name: String::new(),
                windows: false,
            },
            fixed: None,
            running: false,
            facts: Facts::default(),
            kept: false,
            again: None,
            star: None,
            back: None,
            new: false,
            about: String::new(),
            known: None,
        }
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The name that Windows knows it by.
    pub fn own_name(&self) -> &str {
        match &self.now {
            Setting::Switch { name, .. } | Setting::Service { name, .. } => name,
            Setting::Task { path, .. } => path.rsplit('\\').next().unwrap_or(path),
            Setting::Package { task, .. } => task,
        }
    }

    /// Looks up what is known about it, and locks what shouldn't be touched.
    fn look_up(&mut self, lists: &Lists) {
        let file = self.file.as_deref().and_then(|f| f.file_name());
        let file = file.unwrap_or_default().to_string_lossy().into_owned();
        let own = self.own_name();
        // The copy for the signed-in user is named after the real one.
        let base = match (self.kind, own.rsplit_once('_')) {
            (Kind::Service, Some((base, _))) if self.fixed == Some(COPY) => base,
            _ => own,
        };
        let (mut facts, free) = lists.facts(&Who {
            service: self.kind == Kind::Service,
            name: base,
            file: &file,
            command: &self.command,
            maker: &self.maker.name,
            windows: self.maker.windows,
        });
        if matches!(&self.now, Setting::Task { path, .. } if path == keep_off::TASK) {
            facts.product = "Keystone".into();
            facts.about = "Checks your favorites and what is Force off, and ends".into();
            self.fixed = Some("It goes away without favorites and Force off");
        }
        if facts.about.is_empty() && !self.about.is_empty() {
            facts.about = std::mem::take(&mut self.about);
        }
        if facts.about.is_empty() && self.maker.name == signature::GONE {
            facts.about = "Its program is gone, so this does nothing".into();
        }
        if !free && self.fixed.is_none() {
            self.fixed = Some(match facts.safety {
                Safety::Core => "Windows needs this one, so it stays on",
                _ => "A part of Windows that Keystone doesn't know well enough",
            });
        }
        self.facts = facts;
    }
}

const COPY: &str = "A copy that Windows makes when you sign in";

// ---- what was there before ----

/// How entries were before Keystone changed them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Before(BTreeMap<String, Setting>);

impl Before {
    fn path() -> PathBuf {
        AppConfig::config_dir().join("startup.json")
    }

    pub fn load() -> Self {
        let path = Self::path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            // Keep the unusable file rather than overwrite it on the next save.
            let bad = path.with_file_name(format!("startup.unreadable-{}.json", unix_now()));
            let _ = std::fs::rename(&path, &bad);
            AppConfig::log(&format!("What started before couldn't be read ({e})"));
            Self::default()
        })
    }

    fn save(&self) -> Result<(), String> {
        let path = Self::path();
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(AppConfig::config_dir())?;
            let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
            let data = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
            std::fs::write(&tmp, data)?;
            std::fs::rename(&tmp, &path)
        };
        write().map_err(|e| format!("Couldn't save how it was before: {e}"))
    }

    pub fn of(&self, now: &Setting) -> Option<&Setting> {
        self.0.get(&now.key())
    }

    /// Notes a change. Back at the start, there is nothing left to remember.
    fn note(&mut self, from: &Setting, to: &Setting) {
        let key = to.key();
        let first = self.0.entry(key.clone()).or_insert_with(|| from.clone());
        if first == to {
            self.0.remove(&key);
        }
    }

    /// `to`, but exactly as it was when that comes to the same.
    pub fn exact(&self, to: Setting) -> Setting {
        let same = |b: &&Setting| match (*b, &to) {
            (Setting::Service { start: a, .. }, Setting::Service { start: b, .. }) => a == b,
            (b, to) => b.is_on() == to.is_on(),
        };
        self.of(&to).filter(same).cloned().unwrap_or(to)
    }
}

// ---- changing ----

/// One thing to do with admin rights.
#[derive(Serialize, Deserialize)]
struct Job {
    set: Option<Setting>,
    /// Adds these to "Always off", or takes them out.
    #[serde(default)]
    keep: Vec<(Kept, bool)>,
    /// The same for the favorites.
    #[serde(default)]
    star: Vec<(Kept, bool)>,
}

/// Sets an entry and remembers how it was. `keep` puts it on "Always off" or takes it
/// from there, and `stars` does so with favorites. Asks for permission only if Windows
/// wants it.
pub fn change(
    from: &Setting,
    to: &Setting,
    keep: Option<bool>,
    mut stars: Vec<(Setting, bool)>,
) -> Result<(), String> {
    if matches!(to, Setting::Service { name, .. } if startup_list::is_core(name)) {
        return Err("Windows needs this one".into());
    }
    // The startup check must not undo what the user does here.
    let is_it = |s: &(Setting, bool)| s.0.key() == to.key();
    if from != to && keep != Some(true) && !stars.iter().any(is_it) {
        let starred = KeepOff::load().star(to).is_some();
        stars.extend(starred.then(|| (to.clone(), true)));
    }
    if from == to && keep.is_none() && stars.is_empty() {
        return Ok(());
    }
    let old = Before::load();
    let mut new = old.clone();
    new.note(from, to);
    // First, so that it can be put back whatever happens next.
    let mut both = old.clone();
    both.0.entry(to.key()).or_insert_with(|| from.clone());
    both.save()?;
    let as_admin = |set: bool| -> Result<(), u32> {
        let kept = |(s, on): (&Setting, bool)| Some((Kept::new(s.clone())?, on));
        let keep: Option<Vec<_>> = keep.map(|on| (to, on)).into_iter().map(kept).collect();
        let star: Option<Vec<_>> = stars.iter().map(|(s, on)| kept((s, *on))).collect();
        run_as_admin(&Job {
            set: set.then(|| to.clone()),
            keep: keep.ok_or(5u32)?,
            star: star.ok_or(5u32)?,
        })
    };
    let result = match (keep.is_some() || !stars.is_empty(), to.is_personal()) {
        // First what can be refused.
        (true, true) => as_admin(false).and_then(|_| match from == to {
            true => Ok(()),
            false => apply(to, None),
        }),
        (true, false) => as_admin(from != to),
        _ => match apply(to, None) {
            Err(ERROR_ACCESS_DENIED) => as_admin(true),
            r => r,
        },
    };
    match result {
        Ok(()) => {
            AppConfig::log(&format!("Startup: {to:?}, always off: {keep:?}, {stars:?}"));
            new.save()
        }
        Err(code) => {
            old.save()?;
            Err(match code {
                CANCELLED => "Nothing was changed".into(),
                ERROR_ACCESS_DENIED => "Windows doesn't allow changing this one".into(),
                _ => format!("Windows couldn't change it (error {code})"),
            })
        }
    }
}

/// Takes an entry that is gone out of "Always off" and the favorites.
pub fn forget(kept: &Kept) -> Result<(), String> {
    let gone = vec![(kept.clone(), false)];
    let job = Job {
        set: None,
        keep: gone.clone(),
        star: gone,
    };
    run_as_admin(&job).map_err(|code| match code {
        CANCELLED => "Nothing was changed".into(),
        _ => format!("Windows couldn't change it (error {code})"),
    })
}

/// The registry of a certain user, for a program that runs as somebody else.
fn hive(user: Option<&str>, root: HKEY, path: &str) -> (HKEY, String) {
    match user {
        Some(id) if root == HKEY_CURRENT_USER => {
            let classes = path.strip_prefix("Software\\Classes\\");
            let path = classes.map_or(format!("{id}\\{path}"), |p| format!("{id}_Classes\\{p}"));
            (HKEY_USERS, path)
        }
        _ => (root, path.to_owned()),
    }
}

/// How an entry is set now. `None` if it is gone.
pub(super) fn current(s: &Setting, user: Option<&str>) -> Option<Setting> {
    let mut now = s.clone();
    match &mut now {
        Setting::Switch { place, name, data } => {
            let (root, key) = place.switches();
            let (switches, key) = hive(user, root, &key);
            *data = value(switches, &key, name);
            let run = match place {
                Place::MyRun | Place::AllRun => CURRENT,
                Place::AllRun32 => CURRENT_32,
                Place::MyFolder => {
                    let var = "Volatile Environment";
                    let (root, key) = hive(user, HKEY_CURRENT_USER, var);
                    let base = text(&value(root, &key, "APPDATA")?);
                    return Path::new(&base)
                        .join(FOLDER)
                        .join(name)
                        .exists()
                        .then_some(now);
                }
                Place::AllFolder => {
                    let base = std::env::var_os("ProgramData")?;
                    return Path::new(&base)
                        .join(FOLDER)
                        .join(name)
                        .exists()
                        .then_some(now);
                }
            };
            let (root, key) = hive(user, root, &format!("{run}\\Run"));
            value(root, &key, name)?;
        }
        Setting::Service {
            name,
            start,
            delayed,
        } => unsafe {
            let service = open_service(name, SERVICE_QUERY_CONFIG).ok()?;
            let found = service_config(service.0)?;
            (*start, *delayed) = (found.start, found.delayed);
        },
        Setting::Task { path, on } => {
            let found = std::process::Command::new(system("schtasks.exe"))
                .args(["/query", "/tn", path, "/xml"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .ok()
                .filter(|o| o.status.success())?;
            let xml = String::from_utf8_lossy(&found.stdout);
            let name = quick_xml::escape::escape(path.as_str());
            *on = read_tasks(&format!("<!-- {name} -->{xml}")).first()?.on;
        }
        Setting::Package {
            family,
            task,
            state,
        } => {
            let key = format!("{PACKAGES}\\{family}\\{task}");
            let (root, key) = hive(user, HKEY_CURRENT_USER, &key);
            *state = u32::from_le_bytes(value(root, &key, "State")?.try_into().ok()?);
        }
    }
    Some(now)
}

/// Without asking for anything. The error is the code from Windows.
pub(super) fn apply(to: &Setting, user: Option<&str>) -> Result<(), u32> {
    let result = |code: u32| if code == 0 { Ok(()) } else { Err(code) };
    match to {
        Setting::Switch { place, name, data } => {
            let (root, key) = place.switches();
            let (root, key) = hive(user, root, &key);
            match data {
                Some(d) => result(set_value(root, &key, name, REG_BINARY, d)),
                None => {
                    let (key, name) = (wide(&key), wide(name));
                    match unsafe { RegDeleteKeyValueW(root, key.as_ptr(), name.as_ptr()) } {
                        2 => Ok(()), // There is none, which is what was wanted.
                        code => result(code),
                    }
                }
            }
        }
        Setting::Service {
            name,
            start,
            delayed,
        } => unsafe { set_service(name, *start, *delayed) },
        Setting::Task { path, on } => {
            let what = if *on { "/enable" } else { "/disable" };
            let done = std::process::Command::new(system("schtasks.exe"))
                .args(["/change", "/tn", path, what])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            match done {
                Ok(o) if o.status.success() => Ok(()),
                // It has one code for everything. Nearly always it is missing rights.
                _ => Err(ERROR_ACCESS_DENIED),
            }
        }
        Setting::Package {
            family,
            task,
            state,
        } => {
            let key = format!("{PACKAGES}\\{family}\\{task}");
            let (root, key) = hive(user, HKEY_CURRENT_USER, &key);
            let set = |name: &str, v: u32| set_value(root, &key, name, REG_DWORD, &v.to_le_bytes());
            result(set("State", *state))?;
            if *state == 2 {
                result(set("UserEnabledStartupOnce", 1))?;
            }
            Ok(())
        }
    }
}

/// Closes itself.
struct Service(SC_HANDLE);

impl Drop for Service {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

unsafe fn open_service(name: &str, rights: u32) -> Result<Service, u32> {
    let null = std::ptr::null();
    let manager = OpenSCManagerW(null, null, SC_MANAGER_CONNECT);
    if manager.is_null() {
        return Err(GetLastError());
    }
    let manager = Service(manager);
    let service = OpenServiceW(manager.0, wide(name).as_ptr(), rights);
    if service.is_null() {
        return Err(GetLastError());
    }
    Ok(Service(service))
}

unsafe fn set_service(name: &str, start: u32, delayed: bool) -> Result<(), u32> {
    let service = open_service(name, SERVICE_CHANGE_CONFIG)?;
    let null = std::ptr::null();
    let (same, none) = (SERVICE_NO_CHANGE, std::ptr::null_mut());
    let ok = ChangeServiceConfigW(
        service.0, same, start, same, null, null, none, null, null, null, null,
    );
    if ok == 0 {
        return Err(GetLastError());
    }
    if start == AUTOMATIC {
        let info = SERVICE_DELAYED_AUTO_START_INFO {
            fDelayedAutostart: delayed as i32,
        };
        let level = SERVICE_CONFIG_DELAYED_AUTO_START_INFO;
        if ChangeServiceConfig2W(service.0, level, &info as *const _ as _) == 0 {
            return Err(GetLastError());
        }
    }
    Ok(())
}

/// Asks it to stop. Some can't, and then it is off from the next start on.
pub(super) fn stop_service(name: &str) {
    unsafe {
        if let Ok(service) = open_service(name, SERVICE_STOP) {
            let mut status: SERVICE_STATUS = std::mem::zeroed();
            ControlService(service.0, SERVICE_CONTROL_STOP, &mut status);
        }
    }
}

/// Without waiting for it.
pub(super) fn start_service(name: &str) {
    unsafe {
        if let Ok(service) = open_service(name, SERVICE_START) {
            StartServiceW(service.0, 0, std::ptr::null());
        }
    }
}

/// Starts Keystone once more with admin rights, for this one job.
fn run_as_admin(job: &Job) -> Result<(), u32> {
    let json = serde_json::to_vec(job).map_err(|_| 13u32)?;
    // Names can hold anything, so they go over as plain digits.
    let hex: String = json.iter().map(|b| format!("{b:02x}")).collect();
    let exe = std::env::current_exe().map_err(|_| 2u32)?;
    let (verb, file) = (wide("runas"), wide(&exe.to_string_lossy()));
    let args = wide(&format!("--startup-change {hex}"));
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(GetLastError());
        }
        if info.hProcess.is_null() {
            return Err(6);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        match code {
            0 => Ok(()),
            c => Err(c),
        }
    }
}

/// The other end of `run_as_admin`. Returns the exit code.
pub fn run_change(hex: &str) -> i32 {
    let digits = hex.as_bytes().chunks(2);
    let bytes: Option<Vec<u8>> = digits
        .map(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 16).ok())
        .collect();
    let Some(job) = bytes.and_then(|b| serde_json::from_slice::<Job>(&b).ok()) else {
        return 13; // ERROR_INVALID_DATA
    };
    if matches!(&job.set, Some(Setting::Service { name, .. }) if startup_list::is_core(name)) {
        return ERROR_ACCESS_DENIED as i32;
    }
    let set = |to: &Setting| apply(to, None);
    let done = job.set.as_ref().map_or(Ok(()), set).and_then(|_| {
        match job.keep.is_empty() && job.star.is_empty() {
            true => Ok(()),
            false => keep_off::update(&job.keep, &job.star),
        }
    });
    done.err().unwrap_or(0) as i32
}

// ---- finding ----

/// Everything for the Startup page.
#[derive(Default)]
pub struct Found {
    pub list: Vec<Entry>,
    pub before: Before,
    /// Set to "Always off" or a favorite, but not on this computer any more.
    pub gone: Vec<Kept>,
    pub gone_stars: Vec<Kept>,
    /// The day of the service list.
    pub date: String,
}

impl Found {
    /// Takes a moment, so it belongs on its own thread.
    pub fn look() -> Self {
        let (before, lists, keep) = (Before::load(), Lists::load(), KeepOff::load());
        let mut list = scan(&before, &lists, &keep);
        mark_new(&mut list);
        let is_gone = |k: &&Kept| !list.iter().any(|e| e.now.key() == k.to.key());
        Self {
            gone: keep.all().iter().filter(is_gone).cloned().collect(),
            gone_stars: keep.stars().iter().filter(is_gone).cloned().collect(),
            list,
            before,
            date: lists.date().to_owned(),
        }
    }
}

/// Remembers since when entries are there. An update may bring one back under a new name.
fn mark_new(list: &mut [Entry]) {
    let path = AppConfig::config_dir().join("startup-seen.json");
    let old = std::fs::read_to_string(&path).ok();
    let old: Option<BTreeMap<String, u64>> = old.and_then(|t| serde_json::from_str(&t).ok());
    let now = unix_now();
    // The first time, everything has been there before.
    let first = if old.is_some() { now } else { 0 };
    let mut seen = old.clone().unwrap_or_default();
    for e in list.iter_mut().filter(|e| e.fixed != Some(COPY)) {
        let since = *seen.entry(e.now.key()).or_insert(first);
        e.new = now.saturating_sub(since) < 14 * 24 * 3600;
    }
    if old.as_ref() != Some(&seen) {
        let _ = std::fs::create_dir_all(AppConfig::config_dir());
        let _ = std::fs::write(&path, serde_json::to_string(&seen).unwrap_or_default());
    }
}

fn scan(before: &Before, lists: &Lists, keep: &KeepOff) -> Vec<Entry> {
    let mut all = Vec::new();
    registry(&mut all);
    folders(&mut all);
    services(&mut all, before, keep);
    tasks(&mut all);
    packages(&mut all);

    let mut files: Vec<PathBuf> = all.iter().filter_map(|e| e.file.clone()).collect();
    files.sort();
    files.dedup();
    let makers = makers(&files);
    for e in &mut all {
        let found = e.file.as_ref().and_then(|f| makers.get(f)).cloned();
        let host = e.file.as_deref().and_then(host);
        e.maker = match (e.known.take(), found, host) {
            (Some(known), ..) => known,
            // What it runs is not Windows, only the program that runs it.
            (_, Some(m), Some(host)) if e.kind != Kind::Service => Maker {
                name: format!("Runs through {host}"),
                windows: m.windows && in_windows_folder(&e.now),
            },
            // A program of Windows can still be started by somebody else's task.
            (_, Some(m), _) if e.kind == Kind::Task => Maker {
                windows: m.windows && in_windows_folder(&e.now),
                ..m
            },
            (_, Some(m), _) => m,
            _ => Maker {
                name: "Unknown maker".into(),
                windows: in_windows_folder(&e.now),
            },
        };
        e.look_up(lists);
        (e.kept, e.again) = (keep.has(&e.now), keep.again(&e.now));
        (e.star, e.back) = (keep.star(&e.now).cloned(), keep.back(&e.now));
    }
    // Services that don't start by themselves are of interest when an app keeps them going,
    // or when somebody turned them off.
    all.retain(|e| match &e.now {
        now @ Setting::Service { start, .. } => {
            let others = !e.maker.windows && (e.running || *start == DISABLED);
            now.is_on() || e.kept || e.star.is_some() || others || before.of(now).is_some()
        }
        _ => true,
    });
    all.sort_by_key(|e| (e.maker.name.to_lowercase(), e.name.to_lowercase()));
    all
}

fn in_windows_folder(s: &Setting) -> bool {
    matches!(s, Setting::Task { path, .. } if path.starts_with("\\Microsoft\\Windows\\"))
}

/// Programs that only run others.
pub(super) fn host(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_string_lossy().to_lowercase();
    let hosts = [
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "wscript.exe",
        "cscript.exe",
        "rundll32.exe",
        "regsvr32.exe",
        "mshta.exe",
        "conhost.exe",
        "msiexec.exe",
        "explorer.exe",
        "schtasks.exe",
    ];
    hosts.contains(&name.as_str()).then_some(name)
}

fn makers(files: &[PathBuf]) -> HashMap<PathBuf, Maker> {
    let each = files.len().div_ceil(4).max(1);
    std::thread::scope(|s| {
        let work = |part: &[PathBuf]| -> Vec<_> {
            let one = |f: &PathBuf| (f.clone(), signature::maker(f));
            part.iter().map(one).collect()
        };
        let threads: Vec<_> = files
            .chunks(each)
            .map(|part| s.spawn(move || work(part)))
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap_or_default())
            .collect()
    })
}

fn registry(all: &mut Vec<Entry>) {
    let (me, everyone) = (HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE);
    for (root, base, place) in [
        (me, CURRENT, Place::MyRun),
        (everyone, CURRENT, Place::AllRun),
        (everyone, CURRENT_32, Place::AllRun32),
    ] {
        for (kind, key) in [(Kind::App, "Run"), (Kind::Once, "RunOnce")] {
            for (name, _, data) in values(root, &format!("{base}\\{key}")) {
                let command = text(&data);
                if command.is_empty() {
                    continue;
                }
                let mut e = Entry::new(name.clone(), command, kind, switch(place, name));
                if kind == Kind::Once {
                    e.fixed = Some("Runs one time and is gone after that");
                }
                all.push(e);
            }
        }
    }
}

fn switch(place: Place, name: String) -> Setting {
    let (root, key) = place.switches();
    let data = value(root, &key, &name);
    Setting::Switch { place, name, data }
}

fn folders(all: &mut Vec<Entry>) {
    for (var, place) in [
        ("APPDATA", Place::MyFolder),
        ("ProgramData", Place::AllFolder),
    ] {
        let Some(base) = std::env::var_os(var) else {
            continue;
        };
        let Ok(list) = std::fs::read_dir(Path::new(&base).join(FOLDER)) else {
            continue;
        };
        for f in list.flatten().map(|f| f.path()).filter(|f| f.is_file()) {
            let file = f.file_name().unwrap_or_default().to_string_lossy();
            if file.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let name = f.file_stem().unwrap_or_default().to_string_lossy();
            let target = std::fs::read(&f).ok().and_then(|d| shortcut_target(&d));
            let path = target.map_or(f.clone(), PathBuf::from);
            let command = path.to_string_lossy().into_owned();
            let now = switch(place, file.into_owned());
            let mut e = Entry::new(name.into_owned(), command, Kind::App, now);
            e.file = Some(path);
            all.push(e);
        }
    }
}

/// The file that a shortcut (.lnk) opens, if it says so in plain text.
fn shortcut_target(d: &[u8]) -> Option<String> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?) as usize);
    let u32_at = |i: usize| Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize);
    let flags = u32_at(20)?;
    if u32_at(0)? != 0x4C || flags & 2 == 0 {
        return None;
    }
    let mut info = 0x4C;
    if flags & 1 != 0 {
        info += 2 + u16_at(info)?;
    }
    // Only for files on a drive of this computer.
    if u32_at(info + 8)? & 1 == 0 {
        return None;
    }
    let found = if u32_at(info + 4)? >= 0x24 {
        let at = info + u32_at(info + 28)?;
        let units = d.get(at..)?.chunks_exact(2);
        let units = units.map(|b| u16::from_le_bytes([b[0], b[1]]));
        String::from_utf16_lossy(&units.take_while(|u| *u != 0).collect::<Vec<_>>())
    } else {
        let at = info + u32_at(info + 16)?;
        let bytes: Vec<u8> = d
            .get(at..)?
            .iter()
            .copied()
            .take_while(|b| *b != 0)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    (!found.is_empty()).then_some(found)
}

fn services(all: &mut Vec<Entry>, before: &Before, keep: &KeepOff) {
    unsafe {
        let null = std::ptr::null();
        let rights = SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE;
        let manager = OpenSCManagerW(null, null, rights);
        if manager.is_null() {
            return;
        }
        for (name, title, running, _) in service_names(manager) {
            let service = OpenServiceW(manager, wide(&name).as_ptr(), SERVICE_QUERY_CONFIG);
            if service.is_null() {
                continue;
            }
            let found = service_config(service);
            CloseServiceHandle(service);
            let Some(found) = found else {
                continue;
            };
            let (start, delayed) = (found.start, found.delayed);
            let now = Setting::Service {
                name: name.clone(),
                start,
                delayed,
            };
            let chosen = keep.has(&now) || keep.star(&now).is_some();
            let known = before.of(&now).is_some() || chosen;
            if start == MANUAL && !running && !known {
                continue;
            }
            let mut e = Entry::new(title, found.command, Kind::Service, now);
            e.running = running;
            e.about = found.about;
            let mut own = name.as_str();
            if found.kind & 0x80 != 0 {
                // A copy for the signed-in user, named after the real one.
                own = name.rsplit_once('_').map_or(own, |n| n.0);
                e.fixed = Some(COPY);
            }
            let shared = e.file.as_ref().and_then(|f| f.file_name());
            if shared.is_some_and(|f| f.eq_ignore_ascii_case("svchost.exe")) {
                // The program is always the same one. What counts is the library in it.
                let dll = [
                    format!("{SERVICES}\\{own}\\Parameters"),
                    format!("{SERVICES}\\{own}"),
                ]
                .iter()
                .find_map(|k| value(HKEY_LOCAL_MACHINE, k, "ServiceDll"));
                match dll.map(|d| expand(&text(&d))) {
                    Some(dll) => {
                        e.file = Some(PathBuf::from(&dll));
                        e.command = dll;
                    }
                    None => {
                        // Windows keeps that to itself for a few. Their title is in it too.
                        let title = value(
                            HKEY_LOCAL_MACHINE,
                            &format!("{SERVICES}\\{own}"),
                            "DisplayName",
                        );
                        let title = title.map(|t| expand(&text(&t))).unwrap_or_default();
                        let dll = title.strip_prefix('@').and_then(|t| t.split(',').next());
                        e.fixed = Some("Windows doesn't say which file this one runs");
                        match dll {
                            Some(dll) => e.file = Some(PathBuf::from(dll)),
                            None => {
                                e.known = Some(Maker {
                                    name: "Unknown maker".into(),
                                    windows: false,
                                })
                            }
                        }
                    }
                }
            }
            all.push(e);
        }
        CloseServiceHandle(manager);
    }
}

/// The process of every service that runs, under its name in small letters.
pub(super) fn service_processes() -> HashMap<String, u32> {
    unsafe {
        let null = std::ptr::null();
        let rights = SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE;
        let manager = OpenSCManagerW(null, null, rights);
        if manager.is_null() {
            return HashMap::new();
        }
        let manager = Service(manager);
        let all = service_names(manager.0).into_iter();
        all.filter(|s| s.3 != 0)
            .map(|s| (s.0.to_lowercase(), s.3))
            .collect()
    }
}

/// Name, title, whether it runs, and its process.
unsafe fn service_names(manager: SC_HANDLE) -> Vec<(String, String, bool, u32)> {
    let (mut need, mut count) = (0, 0);
    let mut ask = |buf: *mut u8, size: u32, need: &mut u32| {
        EnumServicesStatusExW(
            manager,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            buf,
            size,
            need,
            &mut count,
            std::ptr::null_mut(),
            std::ptr::null(),
        ) != 0
    };
    ask(std::ptr::null_mut(), 0, &mut need);
    // A little more, in case one is added in between. In u64 to be aligned.
    let mut buf = vec![0u64; need as usize / 8 + 1024];
    let size = (buf.len() * 8) as u32;
    if !ask(buf.as_mut_ptr() as _, size, &mut need) {
        return Vec::new();
    }
    let list = buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW;
    std::slice::from_raw_parts(list, count as usize)
        .iter()
        .map(|s| {
            (
                read_wide(s.lpServiceName),
                read_wide(s.lpDisplayName),
                s.ServiceStatusProcess.dwCurrentState != SERVICE_STOPPED,
                s.ServiceStatusProcess.dwProcessId,
            )
        })
        .collect()
}

struct ServiceConfig {
    kind: u32,
    start: u32,
    delayed: bool,
    command: String,
    about: String,
}

unsafe fn service_config(service: SC_HANDLE) -> Option<ServiceConfig> {
    let mut buf = vec![0u64; 1024]; // The most it can be is 8 KB.
    let size = (buf.len() * 8) as u32;
    let mut need = 0;
    if QueryServiceConfigW(service, buf.as_mut_ptr() as _, size, &mut need) == 0 {
        return None;
    }
    let c = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
    let mut late = SERVICE_DELAYED_AUTO_START_INFO {
        fDelayedAutostart: 0,
    };
    let len = std::mem::size_of_val(&late) as u32;
    let level = SERVICE_CONFIG_DELAYED_AUTO_START_INFO;
    QueryServiceConfig2W(service, level, &mut late as *mut _ as _, len, &mut need);
    let mut text = vec![0u64; 1024];
    let level = SERVICE_CONFIG_DESCRIPTION;
    let ok = QueryServiceConfig2W(service, level, text.as_mut_ptr() as _, size, &mut need) != 0;
    let about = &*(text.as_ptr() as *const SERVICE_DESCRIPTIONW);
    let about = if ok {
        read_wide(about.lpDescription)
    } else {
        String::new()
    };
    // Some have invisible marks around their text.
    let about: String = about
        .chars()
        .filter(|c| !('\u{202A}'..='\u{202E}').contains(c))
        .collect();
    let about = about.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(ServiceConfig {
        kind: c.dwServiceType,
        start: c.dwStartType,
        delayed: late.fDelayedAutostart != 0,
        command: read_wide(c.lpBinaryPathName),
        about,
    })
}

fn tasks(all: &mut Vec<Entry>) {
    let listed = std::process::Command::new(system("schtasks.exe"))
        .args(["/query", "/xml", "ONE"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(listed) = listed else {
        return;
    };
    for t in read_tasks(&String::from_utf8_lossy(&listed.stdout)) {
        let name = t.path.rsplit('\\').next().unwrap_or(&t.path).to_owned();
        let windows = t.path.starts_with("\\Microsoft\\Windows\\");
        let garbled = t.path.contains('\u{FFFD}');
        let now = Setting::Task {
            path: t.path,
            on: t.on,
        };
        let mut e = Entry::new(name, t.command, Kind::Task, now);
        if garbled {
            e.fixed = Some("Its name has letters that Keystone can't pass on");
        }
        if e.command.is_empty() {
            // It runs a part of an app rather than a program.
            let name = match (windows, t.author.is_empty()) {
                (true, _) => "Microsoft Windows".into(),
                (_, true) => "Unknown maker".into(),
                _ => t.author,
            };
            e.known = Some(Maker { name, windows });
        }
        all.push(e);
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct TaskInfo {
    path: String,
    pub command: String,
    author: String,
    on: bool,
}

/// The tasks that run at startup or sign-in, out of what `schtasks` lists.
pub(super) fn read_tasks(xml: &str) -> Vec<TaskInfo> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut found = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let (mut path, mut now) = (String::new(), TaskInfo::default());
    let (mut starts, mut trigger_on, mut value) = (false, true, String::new());
    let is_start = |n: &str| matches!(n, "LogonTrigger" | "BootTrigger");
    loop {
        match reader.read_event() {
            // Its path is only in the comment before it.
            Ok(Event::Comment(c)) if stack.len() <= 1 => {
                path = c.unescape().unwrap_or_default().trim().to_owned();
            }
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "Task" {
                    now = TaskInfo {
                        path: std::mem::take(&mut path),
                        on: true,
                        ..Default::default()
                    };
                    starts = false;
                } else if is_start(&name) {
                    trigger_on = true;
                }
                value.clear();
                stack.push(name);
            }
            Ok(Event::Empty(e)) => {
                starts |= is_start(&String::from_utf8_lossy(e.local_name().as_ref()));
            }
            Ok(Event::Text(t)) => value += &t.unescape().unwrap_or_default(),
            Ok(Event::End(_)) => {
                let name = stack.pop().unwrap_or_default();
                let text = value.trim();
                let parent = stack.last().map_or("", |s| s.as_str());
                match (parent, name.as_str()) {
                    ("RegistrationInfo", "Author") => now.author = text.to_owned(),
                    ("Settings", "Enabled") => now.on = text != "false",
                    ("LogonTrigger" | "BootTrigger", "Enabled") => trigger_on = text != "false",
                    ("Exec", "Command") if now.command.is_empty() => {
                        now.command = text.to_owned();
                    }
                    ("Exec", "Arguments") if !text.is_empty() && !now.command.contains('\n') => {
                        // Quoted, so that the program can be told from the rest.
                        let program = now.command.trim_matches('"');
                        now.command = format!("\"{program}\" {text}\n");
                    }
                    (_, "Task") if starts && !now.path.is_empty() => {
                        now.command = now.command.trim_end().to_owned();
                        found.push(std::mem::take(&mut now));
                    }
                    (_, n) if is_start(n) => starts |= trigger_on,
                    _ => {}
                }
                value.clear();
            }
            Ok(Event::Eof) | Err(_) => return found,
            _ => {}
        }
    }
}

fn packages(all: &mut Vec<Entry>) {
    for family in subkeys(HKEY_CURRENT_USER, PACKAGES) {
        let key = format!("{PACKAGES}\\{family}");
        let mut about = None;
        for task in subkeys(HKEY_CURRENT_USER, &key) {
            let state = value(HKEY_CURRENT_USER, &format!("{key}\\{task}"), "State");
            let Some(state) = state.and_then(|d| Some(u32::from_le_bytes(d.try_into().ok()?)))
            else {
                continue;
            };
            // Settings of apps that are gone stay behind.
            let Some((name, maker)) = about.get_or_insert_with(|| about_package(&family)).clone()
            else {
                break;
            };
            let now = Setting::Package {
                family: family.clone(),
                task: task.clone(),
                state,
            };
            let mut e = Entry::new(name, task, Kind::StoreApp, now);
            e.file = None;
            e.known = Some(Maker {
                name: maker,
                windows: family.ends_with("_cw5n1h2txyewy"),
            });
            if matches!(state, 3 | 4) {
                e.fixed = Some("Set by your organization");
            }
            all.push(e);
        }
    }
}

/// The name and maker of an installed store app.
fn about_package(family: &str) -> Option<(String, String)> {
    let full = unsafe {
        let family = wide(family);
        let (mut count, mut len) = (0, 0);
        let none = std::ptr::null_mut();
        GetPackagesByPackageFamily(family.as_ptr(), &mut count, none, &mut len, none as _);
        if count == 0 {
            return None;
        }
        let mut names = vec![std::ptr::null_mut(); count as usize];
        let mut buf = vec![0u16; len as usize];
        let (n, b) = (names.as_mut_ptr(), buf.as_mut_ptr());
        if GetPackagesByPackageFamily(family.as_ptr(), &mut count, n, &mut len, b) != 0 {
            return None;
        }
        read_wide(*names.first()?)
    };
    let short = family.split('_').next().unwrap_or(family);
    let short = short.rsplit('.').next().unwrap_or(short).to_owned();
    let manifest = unsafe {
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let rc = GetPackagePathByFullName(wide(&full).as_ptr(), &mut len, path.as_mut_ptr());
        let root = String::from_utf16_lossy(&path[..(len as usize).saturating_sub(1).min(1023)]);
        let file = Path::new(&root).join("AppxManifest.xml");
        (rc == 0)
            .then(|| std::fs::read_to_string(file).ok())
            .flatten()
    };
    let part = |tag: &str| -> Option<String> {
        let text = manifest.as_ref()?;
        let from = text.find(&format!("<{tag}>"))? + tag.len() + 2;
        let raw = text.get(from..from + text[from..].find("</")?)?.trim();
        let raw = quick_xml::escape::unescape(raw).ok()?.into_owned();
        match raw.strip_prefix("ms-resource:") {
            None => Some(raw),
            Some(key) => package_text(&full, key),
        }
    };
    let name = part("DisplayName").unwrap_or(short);
    let maker = part("PublisherDisplayName").unwrap_or_else(|| "Store app".into());
    Some((name, maker))
}

/// A text that an app keeps in its translations.
fn package_text(full: &str, key: &str) -> Option<String> {
    let name = full.split('_').next()?;
    let address = match (key.starts_with("//"), key.contains('/')) {
        (true, _) => format!("ms-resource:{key}"),
        (_, true) => format!("ms-resource://{name}/{}", key.trim_start_matches('/')),
        _ => format!("ms-resource://{name}/Resources/{key}"),
    };
    let source = wide(&format!("@{{{full}?{address}}}"));
    let mut buf = [0u16; 256];
    let len = buf.len() as u32;
    let hr =
        unsafe { SHLoadIndirectString(source.as_ptr(), buf.as_mut_ptr(), len, std::ptr::null()) };
    let text = unsafe { read_wide(buf.as_ptr()) };
    (hr == 0 && !text.is_empty()).then_some(text)
}

// ---- commands and the registry ----

/// A program of Windows. Not from the environment, which any program of the user can change.
pub(super) fn system(file: &str) -> PathBuf {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    match len > 0 && len < buf.len() {
        true => Path::new(&String::from_utf16_lossy(&buf[..len])).join(file),
        false => Path::new("C:\\Windows\\System32").join(file),
    }
}

/// The program in a command line, which often has spaces but no quotes.
fn program(command: &str) -> Option<PathBuf> {
    let command = expand(command);
    let command = command.trim().trim_start_matches("\\??\\");
    if let Some(quoted) = command.strip_prefix('"') {
        return find(quoted.split('"').next()?);
    }
    let ends = command.match_indices(' ').map(|(i, _)| i);
    for end in ends.chain([command.len()]) {
        if let Some(p) = find(&command[..end]).filter(|p| p.is_file()) {
            return Some(p);
        }
    }
    // It isn't there. Up to its ending is the best guess.
    let end = command.to_lowercase().find(".exe").map(|i| i + 4);
    let end = end.filter(|e| command.is_char_boundary(*e));
    let guess = end.map_or(command.split(' ').next()?, |e| &command[..e]);
    (!guess.is_empty()).then(|| PathBuf::from(guess))
}

fn find(name: &str) -> Option<PathBuf> {
    let lower = name.to_lowercase();
    let root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    if name.trim().is_empty() {
        return None;
    }
    if let Some(rest) = lower.strip_prefix("\\systemroot\\") {
        return Some(Path::new(&root).join(rest));
    }
    if lower.starts_with("system32\\") {
        return Some(Path::new(&root).join(name));
    }
    let path = Path::new(name);
    if path.is_absolute() {
        let with_ending = PathBuf::from(format!("{name}.exe"));
        return Some(match !path.is_file() && with_ending.is_file() {
            true => with_ending,
            false => path.to_owned(),
        });
    }
    let mut buf = [0u16; 1024];
    let len = unsafe {
        SearchPathW(
            std::ptr::null(),
            wide(name).as_ptr(),
            wide(".exe").as_ptr(),
            buf.len() as u32,
            buf.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    } as usize;
    (len > 0 && len < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

fn expand(s: &str) -> String {
    let mut buf = vec![0u16; 8192];
    let len =
        unsafe { ExpandEnvironmentStringsW(wide(s).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) }
            as usize;
    match len > 0 && len <= buf.len() {
        true => String::from_utf16_lossy(&buf[..len - 1]),
        false => s.to_owned(),
    }
}

pub(super) unsafe fn read_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|&i| *p.add(i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

/// Text as the registry has it.
fn text(data: &[u8]) -> String {
    let units = data.chunks_exact(2);
    let units = units.map(|b| u16::from_le_bytes([b[0], b[1]]));
    String::from_utf16_lossy(&units.take_while(|u| *u != 0).collect::<Vec<_>>())
}

fn open(root: HKEY, path: &str) -> Option<HKEY> {
    let mut key = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut key) };
    (rc == 0).then_some(key)
}

fn values(root: HKEY, path: &str) -> Vec<(String, u32, Vec<u8>)> {
    let Some(key) = open(root, path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut name = vec![0u16; 16384];
    let mut data = vec![0u8; 65536];
    for i in 0.. {
        let (mut n, mut d, mut kind) = (name.len() as u32, data.len() as u32, 0);
        let rc = unsafe {
            RegEnumValueW(
                key,
                i,
                name.as_mut_ptr(),
                &mut n,
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut d,
            )
        };
        match rc {
            0 => out.push((
                String::from_utf16_lossy(&name[..n as usize]),
                kind,
                data[..d as usize].to_vec(),
            )),
            234 => {} // Too long to be a command.
            _ => break,
        }
    }
    unsafe { RegCloseKey(key) };
    out
}

fn value(root: HKEY, path: &str, name: &str) -> Option<Vec<u8>> {
    let key = open(root, path)?;
    let mut data = vec![0u8; 8192];
    let mut len = data.len() as u32;
    let none = std::ptr::null_mut();
    let rc = unsafe {
        let name = wide(name);
        let rc = RegQueryValueExW(
            key,
            name.as_ptr(),
            none,
            none as _,
            data.as_mut_ptr(),
            &mut len,
        );
        RegCloseKey(key);
        rc
    };
    data.truncate(len as usize);
    (rc == 0).then_some(data)
}

fn set_value(root: HKEY, path: &str, name: &str, kind: u32, data: &[u8]) -> u32 {
    let (path, name) = (wide(path), wide(name));
    let len = data.len() as u32;
    unsafe {
        RegSetKeyValueW(
            root,
            path.as_ptr(),
            name.as_ptr(),
            kind,
            data.as_ptr() as _,
            len,
        )
    }
}

fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let Some(key) = open(root, path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    loop {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let none = std::ptr::null_mut();
        let i = out.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                key,
                i,
                name.as_mut_ptr(),
                &mut len,
                none as _,
                none as _,
                none as _,
                none as _,
            )
        };
        if rc != 0 {
            break;
        }
        out.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    unsafe { RegCloseKey(key) };
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn entry(kind: Kind, name: &str, file: &str) -> Entry {
        let now = match kind {
            Kind::Service => service(AUTOMATIC, false),
            _ => run(None),
        };
        let mut e = Entry::new(name.into(), file.into(), kind, now);
        e.file = Some(file.into());
        e
    }

    fn run(data: Option<Vec<u8>>) -> Setting {
        Setting::Switch {
            place: Place::MyRun,
            name: "x".into(),
            data,
        }
    }

    fn service(start: u32, delayed: bool) -> Setting {
        Setting::Service {
            name: "x".into(),
            start,
            delayed,
        }
    }

    #[test]
    fn switches_read_like_task_manager() {
        assert!(run(None).is_on());
        assert!(run(Some(vec![2, 0, 0])).is_on() && run(Some(vec![6])).is_on());
        assert!(!run(Some(vec![3, 0, 0])).is_on());
        assert!(!run(None).turned(false).is_on() && run(None).turned(true).is_on());
        assert_eq!(switch_data(false).len(), 12);
    }

    #[test]
    fn going_back_is_exact_and_then_forgotten() {
        let mut b = Before::default();
        let (first, off) = (run(None), run(None).turned(false));
        b.note(&first, &off);
        assert_eq!(b.of(&off), Some(&first));
        // Not a 2, as there was nothing before.
        let on = b.exact(off.turned(true));
        assert_eq!(on, first);
        b.note(&off, &on);
        assert!(b.0.is_empty());

        // Over two steps, a service remembers the first and its delay.
        let first = service(AUTOMATIC, true);
        b.note(&first, &service(MANUAL, false));
        b.note(&service(MANUAL, false), &service(DISABLED, false));
        assert_eq!(b.of(&first), Some(&first));
        assert_eq!(b.exact(service(AUTOMATIC, false)), first);
        assert_eq!(b.exact(service(MANUAL, false)), service(MANUAL, false));
    }

    #[test]
    fn a_change_survives_the_way_to_the_admin_process() {
        let s = Setting::Task {
            path: "\\A \"b\" é".into(),
            on: false,
        };
        let job = |set: Setting| Job {
            set: Some(set),
            keep: Vec::new(),
            star: Vec::new(),
        };
        let json = serde_json::to_vec(&job(s.clone())).unwrap();
        assert_eq!(serde_json::from_slice::<Job>(&json).unwrap().set, Some(s));
        assert_eq!(run_change("zz"), 13);
        assert_eq!(run_change("7b"), 13);
        // What Windows needs is refused there too.
        let core = Setting::Service {
            name: "RpcSs".into(),
            start: DISABLED,
            delayed: false,
        };
        assert!(change(&core.started(AUTOMATIC), &core, None, vec![]).is_err());
        let json = serde_json::to_vec(&job(core)).unwrap();
        let hex: String = json.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(run_change(&hex), 5);
    }

    #[test]
    fn only_tasks_that_run_at_startup_are_read() {
        let xml = r#"<Tasks>
<!-- \Mine\A &amp; B -->
<Task version="1.2" xmlns="x"><RegistrationInfo><Author>Me</Author></RegistrationInfo>
<Settings><Enabled>false</Enabled></Settings><Triggers><LogonTrigger /></Triggers>
<Actions><Exec><Command>"C:\a b\c.exe"</Command><Arguments>-x</Arguments></Exec></Actions></Task>
<!-- \Daily -->
<Task><Triggers><CalendarTrigger><Enabled>true</Enabled></CalendarTrigger></Triggers></Task>
<!-- \Off trigger -->
<Task><Triggers><BootTrigger><Enabled>false</Enabled></BootTrigger></Triggers></Task>
<!-- \Boot -->
<Task><Triggers><BootTrigger><Delay>PT1M</Delay></BootTrigger></Triggers>
<Settings><IdleSettings><Enabled>false</Enabled></IdleSettings></Settings></Task>
</Tasks>"#;
        let t = read_tasks(xml);
        assert_eq!(t.len(), 2, "{t:?}");
        assert!(t[0].path.starts_with("\\Mine\\A") && t[0].author == "Me" && !t[0].on);
        assert_eq!(t[0].command, "\"C:\\a b\\c.exe\" -x");
        assert!(t[1].path == "\\Boot" && t[1].on);
    }

    #[test]
    fn programs_are_found_in_commands() {
        let cmd = system("cmd.exe");
        let same = |c: &str| {
            let p = program(c).unwrap_or_default();
            let (a, b) = (p.to_string_lossy(), cmd.to_string_lossy());
            assert!(a.eq_ignore_ascii_case(&b), "{c}: {a}");
        };
        let path = cmd.to_string_lossy();
        for c in [
            format!("\"{path}\" /c x"),
            format!("{path} /c x"),
            "%windir%\\system32\\cmd.exe".into(),
            "\\SystemRoot\\System32\\cmd.exe".into(),
            "system32\\cmd.exe".into(),
            "cmd /c x".into(),
        ] {
            same(&c);
        }
        let gone = program("C:\\No Such\\app.exe -x").unwrap();
        assert_eq!(gone, Path::new("C:\\No Such\\app.exe"));
        assert_eq!(host(&cmd).as_deref(), Some("cmd.exe"));
    }

    #[test]
    fn broken_shortcuts_are_refused() {
        assert_eq!(shortcut_target(&[]), None);
        let mut d = vec![0u8; 90];
        (d[0], d[20]) = (0x4C, 3);
        (d[76], d[77]) = (0xFF, 0xFF);
        assert_eq!(shortcut_target(&d), None);
    }

    /// Lists what starts on this computer. Changes nothing.
    #[test]
    #[ignore = "reads this computer"]
    fn zz_list() {
        let began = std::time::Instant::now();
        let look = || scan(&Before::default(), &Lists::load(), &KeepOff::load());
        let all = look();
        let first = began.elapsed();
        look();
        let second = began.elapsed() - first;
        for e in &all {
            println!(
                "{:?} | {} | {} | {} | {} | on={} run={} | {:?} | {}",
                e.facts.safety,
                e.facts.product,
                e.kind.label(),
                e.name,
                e.maker.name,
                e.now.is_on(),
                e.running,
                e.fixed,
                e.command
            );
        }
        println!("TIME {first:?}, then {second:?}");
    }

    /// An entry that does nothing, and is removed again.
    pub struct Dummy(&'static str);

    impl Dummy {
        pub fn new(name: &'static str) -> Self {
            let command = format!("\"{}\" /c exit", system("cmd.exe").display());
            let data: Vec<u8> = wide(&command)
                .iter()
                .flat_map(|u| u.to_le_bytes())
                .collect();
            let run = format!("{CURRENT}\\Run");
            assert_eq!(set_value(HKEY_CURRENT_USER, &run, name, REG_SZ, &data), 0);
            Self(name)
        }

        pub fn now(&self) -> Setting {
            switch(Place::MyRun, self.0.into())
        }
    }

    impl Drop for Dummy {
        fn drop(&mut self) {
            let (_, switches) = Place::MyRun.switches();
            for key in [format!("{CURRENT}\\Run"), switches] {
                let (key, name) = (wide(&key), wide(self.0));
                unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
            }
        }
    }

    /// Makes an entry that does nothing, turns it off, on and back, and removes it.
    /// Point APPDATA somewhere else first.
    #[test]
    #[ignore = "adds a startup entry for a moment"]
    fn a_real_entry_can_be_switched() {
        const NAME: &str = "Keystone self test";
        let _dummy = Dummy::new(NAME);
        let find = || {
            let e = Found::look().list.into_iter().find(|e| e.name == NAME);
            e.expect("it isn't listed")
        };
        let first = find();
        assert!(first.now.is_on() && !first.maker.windows, "{first:?}");
        assert!(first.facts.safety == Safety::Unsure && first.fixed.is_none());
        change(&first.now, &first.now.turned(false), None, vec![]).unwrap();
        let off = find();
        assert!(!off.now.is_on());
        assert_eq!(Before::load().of(&off.now), Some(&first.now));
        let back = Before::load().exact(off.now.turned(true));
        change(&off.now, &back, None, vec![]).unwrap();
        assert_eq!(find().now, first.now, "not exactly as before");
        assert!(Before::load().of(&first.now).is_none());
    }
}
