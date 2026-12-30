//! "Always off" and favorites: turns chosen entries off again when an update of their app
//! turned them on, and favorites on again when something else turned them off.
//!
//! A scheduled task does that shortly after signing in, and ends. It isn't started when
//! Windows boots, because a shutdown with Fast Startup doesn't count as a new start there.
//! It runs with the rights of Windows itself, so its program and its list are in a folder
//! that only administrators can change. Nothing of this exists while no entry is chosen.

use super::startup::{self, Place, Setting};
use super::startup_list;
use crate::config::unix_now;
use crate::ipc::wide;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SetFileSecurityW, TokenUser, DACL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES,
    TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcessToken, CREATE_NO_WINDOW,
};
use windows_sys::Win32::UI::Shell::{SHGetFolderPathW, CSIDL_PROGRAM_FILES};

/// Where the task is among the scheduled tasks.
pub const TASK: &str = "\\Keystone\\Startup check";
const PROGRAM: &str = "keystone-startup-check.exe";
/// Administrators and Windows own it and can change it. Everyone else can only read.
const FOLDER_RIGHTS: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
const FILE_RIGHTS: &str = "O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;BU)";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// How it should be.
    pub to: Setting,
    /// For what belongs to one user only.
    user: Option<String>,
}

impl Kept {
    pub fn new(to: Setting) -> Option<Self> {
        let user = match to.is_personal() {
            true => Some(user_id()?),
            false => None,
        };
        Some(Self { to, user })
    }

    fn id(&self) -> String {
        format!("{}|{}", self.user.as_deref().unwrap_or(""), self.to.key())
    }

    /// Nothing that Windows needs, nothing that turns something on, and no odd user.
    fn is_fine(&self) -> bool {
        let off = match &self.to {
            Setting::Service { name, start, .. } => {
                *start == startup::DISABLED && !startup_list::is_core(name)
            }
            s => !s.is_on(),
        };
        off && self.has_fine_user()
    }

    /// The same for a favorite, which may be on.
    fn is_fine_star(&self) -> bool {
        let fine = match &self.to {
            Setting::Service { name, start, .. } => {
                let known = [startup::AUTOMATIC, startup::MANUAL, startup::DISABLED];
                known.contains(start) && !startup_list::is_core(name)
            }
            _ => true,
        };
        fine && self.has_fine_user()
    }

    fn has_fine_user(&self) -> bool {
        let fine = self.user.as_ref().is_none_or(|u| {
            u.starts_with("S-1-") && u[4..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
        });
        fine && self.user.is_some() == self.to.is_personal()
    }
}

/// What is chosen, and when each was last turned off or on again.
#[derive(Clone, Debug, Default)]
pub struct KeepOff {
    list: Vec<Kept>,
    again: BTreeMap<String, u64>,
    /// The favorites, as the user set them last.
    stars: Vec<Kept>,
    back: BTreeMap<String, u64>,
}

impl KeepOff {
    /// Only what this user can see on the page.
    pub fn load() -> Self {
        let Some(folder) = folder() else {
            return Self::default();
        };
        let me = user_id();
        let mut all = Self::read(&folder);
        for list in [&mut all.list, &mut all.stars] {
            list.retain(|k| k.user.is_none() || k.user == me);
        }
        all
    }

    fn read(folder: &Path) -> Self {
        Self {
            list: read(&folder.join("list.json")).unwrap_or_default(),
            again: read(&folder.join("again.json")).unwrap_or_default(),
            stars: read(&folder.join("stars.json")).unwrap_or_default(),
            back: read(&folder.join("back.json")).unwrap_or_default(),
        }
    }

    pub fn all(&self) -> &[Kept] {
        &self.list
    }

    fn find(&self, s: &Setting) -> Option<&Kept> {
        let key = s.key();
        self.list.iter().find(|k| k.to.key() == key)
    }

    pub fn has(&self, s: &Setting) -> bool {
        self.find(s).is_some()
    }

    pub fn stars(&self) -> &[Kept] {
        &self.stars
    }

    /// How a favorite should be.
    pub fn star(&self, s: &Setting) -> Option<&Setting> {
        let key = s.key();
        self.stars.iter().map(|k| &k.to).find(|t| t.key() == key)
    }

    /// When a favorite was last turned on again.
    pub fn back(&self, s: &Setting) -> Option<u64> {
        let key = s.key();
        let star = self.stars.iter().find(|k| k.to.key() == key)?;
        self.back.get(&star.id()).copied()
    }

    /// When it was last turned off again, in seconds since 1970.
    pub fn again(&self, s: &Setting) -> Option<u64> {
        self.again.get(&self.find(s)?.id()).copied()
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Not from the environment, which any program of the user can change.
fn folder() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let none = std::ptr::null_mut();
    let csidl = CSIDL_PROGRAM_FILES as i32;
    let ok = unsafe { SHGetFolderPathW(none, csidl, none, 0, buf.as_mut_ptr()) } == 0;
    let len = buf.iter().position(|u| *u == 0)?;
    let base = String::from_utf16_lossy(&buf[..len]);
    (ok && len > 0).then(|| Path::new(&base).join("Keystone Startup Check"))
}

/// The user's number, as the registry has it.
fn user_id() -> Option<String> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buf = [0u64; 32];
        let (size, mut len) = (std::mem::size_of_val(&buf) as u32, 0);
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as _, size, &mut len);
        CloseHandle(token);
        let mut text = std::ptr::null_mut();
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        if ok == 0 || ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return None;
        }
        let id = startup::read_wide(text);
        LocalFree(text as _);
        Some(id)
    }
}

// ---- with admin rights ----

/// Adds entries to "Always off" and to the favorites, or takes them out. None can be both.
/// Sets up what is needed, or removes all of it.
pub fn update(keep: &[(Kept, bool)], star: &[(Kept, bool)]) -> Result<(), u32> {
    let bad = |(k, on): &(Kept, bool)| *on && !k.is_fine();
    let bad_star = |(k, on): &(Kept, bool)| *on && !k.is_fine_star();
    if keep.iter().any(bad) || star.iter().any(bad_star) {
        return Err(13);
    }
    let folder = folder().ok_or(3u32)?;
    let KeepOff {
        mut list,
        mut stars,
        ..
    } = KeepOff::read(&folder);
    choose(&mut list, &mut stars, keep);
    choose(&mut stars, &mut list, star);
    if list.is_empty() && stars.is_empty() {
        return remove(&folder);
    }
    let failed = |e: std::io::Error| e.raw_os_error().unwrap_or(5) as u32;
    protected_folder(&folder)?;
    install(&folder).map_err(failed)?;
    protect(&folder.join(PROGRAM), FILE_RIGHTS)?;
    write(&folder, "list.json", &list)?;
    write(&folder, "stars.json", &stars)?;
    add_task(&folder)
}

fn choose(list: &mut Vec<Kept>, other: &mut Vec<Kept>, changes: &[(Kept, bool)]) {
    for (k, on) in changes {
        list.retain(|o| o.id() != k.id());
        if *on {
            other.retain(|o| o.id() != k.id());
            list.push(k.clone());
        }
    }
}

fn remove(folder: &Path) -> Result<(), u32> {
    let done = schtasks(&["/delete", "/tn", TASK, "/f"]);
    // It may not have been there.
    if !done && schtasks(&["/query", "/tn", TASK]) {
        return Err(5);
    }
    for name in [
        PROGRAM,
        "list.json",
        "again.json",
        "stars.json",
        "back.json",
        "old.exe",
        "task.xml",
    ] {
        let _ = std::fs::remove_file(folder.join(name));
    }
    let _ = std::fs::remove_dir(folder); // Only when it's empty.
    Ok(())
}

/// The task's own copy of this program, as the user can change the other one.
fn install(folder: &Path) -> std::io::Result<()> {
    let (own, copy, old) = (
        std::env::current_exe()?,
        folder.join(PROGRAM),
        folder.join("old.exe"),
    );
    let _ = std::fs::remove_file(&old);
    if copy.exists() {
        std::fs::rename(&copy, &old)?; // Also works while it runs.
    }
    std::fs::copy(own, copy)?;
    let _ = std::fs::remove_file(&old);
    Ok(())
}

fn add_task(folder: &Path) -> Result<(), u32> {
    let file = folder.join("task.xml");
    let xml = task_xml(&folder.join(PROGRAM).to_string_lossy());
    let data: Vec<u8> = std::iter::once(0xFEFF)
        .chain(xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(&file, data).map_err(|_| 5u32)?;
    let path = file.to_string_lossy();
    let done = schtasks(&["/create", "/tn", TASK, "/xml", &path, "/f"]);
    let _ = std::fs::remove_file(&file);
    done.then_some(()).ok_or(5)
}

fn task_xml(program: &str) -> String {
    let program = quick_xml::escape::escape(program);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Keystone</Author>
    <Description>Turns "Always off" entries of Keystone's Startup page off again, and favorites on again.</Description>
    <SecurityDescriptor>D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FR;;;AU)</SecurityDescriptor>
  </RegistrationInfo>
  <Triggers><LogonTrigger><Delay>PT15S</Delay></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT5M</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{program}</Command><Arguments>--startup-check</Arguments></Exec></Actions>
</Task>"#
    )
}

fn schtasks(args: &[&str]) -> bool {
    let done = std::process::Command::new(startup::system("schtasks.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    done.is_ok_and(|o| o.status.success())
}

fn write(folder: &Path, name: &str, what: &impl Serialize) -> Result<(), u32> {
    let (path, tmp) = (folder.join(name), folder.join(format!("{name}.tmp")));
    let text = serde_json::to_string_pretty(what).map_err(|_| 13u32)?;
    std::fs::write(&tmp, text).map_err(|_| 5u32)?;
    protect(&tmp, FILE_RIGHTS)?;
    std::fs::rename(&tmp, &path).map_err(|_| 5u32)
}

/// Runs `then` with a security descriptor made from text.
fn with_rights<T>(rights: &str, then: impl FnOnce(*mut core::ffi::c_void) -> T) -> Result<T, u32> {
    unsafe {
        let (mut sd, size) = (std::ptr::null_mut(), std::ptr::null_mut());
        let text = wide(rights);
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), 1, &mut sd, size)
            == 0
        {
            return Err(GetLastError());
        }
        let result = then(sd);
        LocalFree(sd as _);
        Ok(result)
    }
}

fn protect(path: &Path, rights: &str) -> Result<(), u32> {
    let path = wide(&path.to_string_lossy());
    let what = OWNER_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | PROTECTED_DACL_SECURITY_INFORMATION;
    with_rights(rights, |sd| unsafe {
        match SetFileSecurityW(path.as_ptr(), what, sd) {
            0 => Err(GetLastError()),
            _ => Ok(()),
        }
    })?
}

/// Protected from the moment it exists.
fn protected_folder(folder: &Path) -> Result<(), u32> {
    let path = wide(&folder.to_string_lossy());
    with_rights(FOLDER_RIGHTS, |sd| unsafe {
        let rights = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        CreateDirectoryW(path.as_ptr(), &rights);
    })?;
    protect(folder, FOLDER_RIGHTS)
}

// ---- after signing in ----

/// Checks twice, as some services start late, and ends. Returns the exit code.
pub fn run_check() -> i32 {
    let Some(folder) = folder() else {
        return 3;
    };
    let chosen = KeepOff::read(&folder);
    if chosen.list.is_empty() && chosen.stars.is_empty() {
        return 0;
    }
    check(&folder);
    std::thread::sleep(Duration::from_secs(60));
    check(&folder);
    0
}

fn check(folder: &Path) {
    let KeepOff {
        list,
        mut again,
        stars,
        mut back,
    } = KeepOff::read(folder);
    let mut changed = false;
    for k in list.iter().filter(|k| k.is_fine()) {
        if turn_off_again(k) {
            again.insert(k.id(), unix_now());
            changed = true;
        }
    }
    if changed {
        let _ = write(folder, "again.json", &again);
    }
    let mut changed = false;
    let is_kept = |k: &Kept| list.iter().any(|o| o.id() == k.id());
    for k in stars.iter().filter(|k| k.is_fine_star() && !is_kept(k)) {
        if turn_on_again(k) {
            back.insert(k.id(), unix_now());
            changed = true;
        }
    }
    if changed {
        let _ = write(folder, "back.json", &back);
    }
}

/// Whether `now` starts less than the user wants. One they turned off wants nothing.
pub fn is_less(now: &Setting, wanted: &Setting) -> bool {
    match (now, wanted) {
        // Automatic is 2, manual 3 and disabled 4.
        (Setting::Service { start: a, .. }, Setting::Service { start: b, .. }) => a > b,
        _ => wanted.is_on() && !now.is_on(),
    }
}

/// Returns whether it was off and now is as the user wants it.
fn turn_on_again(k: &Kept) -> bool {
    let user = k.user.as_deref();
    // One that is gone isn't made again.
    let Some(now) = startup::current(&k.to, user) else {
        return false;
    };
    if !is_less(&now, &k.to) || startup::apply(&k.to, user).is_err() {
        return false;
    }
    if let Setting::Service { name, .. } = &k.to {
        if k.to.is_on() {
            startup::start_service(name);
        }
    }
    true
}

/// Returns whether it was on and now is off.
fn turn_off_again(k: &Kept) -> bool {
    let user = k.user.as_deref();
    // Gone, or the user isn't signed in.
    let Some(now) = startup::current(&k.to, user) else {
        return false;
    };
    let is_off = match (&now, &k.to) {
        (Setting::Service { start: a, .. }, Setting::Service { start: b, .. }) => a == b,
        _ => !now.is_on(),
    };
    if is_off || startup::apply(&k.to, user).is_err() {
        return false;
    }
    if let Setting::Service { name, .. } = &k.to {
        startup::stop_service(name);
    }
    true
}

impl Setting {
    /// Whether it belongs to the signed-in user rather than to the whole computer.
    pub fn is_personal(&self) -> bool {
        match self {
            Self::Switch { place, .. } => matches!(place, Place::MyRun | Place::MyFolder),
            Self::Package { .. } => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(name: &str, start: u32) -> Setting {
        Setting::Service {
            name: name.into(),
            start,
            delayed: false,
        }
    }

    #[test]
    fn only_harmless_entries_can_be_kept_off() {
        let fine = |s: Setting| Kept::new(s).unwrap().is_fine();
        assert!(fine(service("Dummy", startup::DISABLED)));
        assert!(!fine(service("Dummy", startup::AUTOMATIC)));
        assert!(!fine(service("RpcSs", startup::DISABLED)));
        let mut k = Kept::new(Setting::Package {
            family: "a".into(),
            task: "b".into(),
            state: 1,
        })
        .unwrap();
        assert!(k.is_fine() && k.user.as_ref().unwrap().starts_with("S-1-5-"));
        k.user = Some("S-1-5\\x".into());
        assert!(!k.is_fine());
        k.user = None;
        assert!(!k.is_fine() && !k.is_fine_star());
        let star = |s: Setting| Kept::new(s).unwrap().is_fine_star();
        assert!(star(service("Dummy", startup::AUTOMATIC)));
        assert!(!star(service("Dummy", 0)) && !star(service("RpcSs", 2)));
    }

    #[test]
    fn an_entry_is_a_favorite_or_always_off_but_not_both() {
        let (on, off) = (service("A", 2), service("A", 4));
        let kept = |s: Setting| Kept::new(s).unwrap();
        let (mut list, mut stars) = (Vec::new(), vec![kept(on.clone())]);
        choose(&mut list, &mut stars, &[(kept(off), true)]);
        assert!(list.len() == 1 && stars.is_empty());
        choose(&mut stars, &mut list, &[(kept(on.clone()), true)]);
        choose(&mut stars, &mut list, &[(kept(on.clone()), true)]);
        assert!(list.is_empty() && stars.len() == 1);
        choose(&mut stars, &mut list, &[(kept(on), false)]);
        assert!(stars.is_empty());
    }

    #[test]
    fn only_what_starts_less_than_wanted_comes_back() {
        let s = |start| service("A", start);
        assert!(is_less(&s(4), &s(2)) && is_less(&s(3), &s(2)) && is_less(&s(4), &s(3)));
        // More than wanted is not less, and off by the user stays off.
        assert!(!is_less(&s(2), &s(3)) && !is_less(&s(4), &s(4)) && !is_less(&s(2), &s(2)));
    }

    #[test]
    fn the_task_is_read_back_as_a_startup_task() {
        let xml = format!("<!-- {TASK} -->{}", task_xml("C:\\A & B\\x.exe"));
        let t = startup::read_tasks(&xml);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].command, "\"C:\\A & B\\x.exe\" --startup-check");
    }

    /// Everything but the parts that need admin rights, on an entry that does nothing.
    #[test]
    #[ignore = "adds a startup entry for a moment"]
    fn an_app_that_comes_back_is_turned_off_again() {
        let dummy = startup::tests::Dummy::new("Keystone always off test");
        let folder = std::env::temp_dir().join(format!("keystone-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let kept = Kept::new(dummy.now().turned(false)).unwrap();
        let list = serde_json::to_string(&vec![kept.clone()]).unwrap();
        std::fs::write(folder.join("list.json"), list).unwrap();

        assert!(dummy.now().is_on());
        assert!(turn_off_again(&kept), "it stayed on");
        assert!(!dummy.now().is_on());
        assert!(!turn_off_again(&kept), "it was off already");
        // As an update would do it.
        startup::apply(&dummy.now().turned(true), None).unwrap();
        assert!(turn_off_again(&kept));
        drop(dummy);
        assert!(!turn_off_again(&kept), "it is gone");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[ignore = "adds a startup entry for a moment"]
    fn a_favorite_that_was_turned_off_comes_back() {
        let dummy = startup::tests::Dummy::new("Keystone favorite test");
        let first = dummy.now();
        let star = Kept::new(first.clone()).unwrap();
        assert!(!turn_on_again(&star), "it is on");
        startup::apply(&first.turned(false), None).unwrap();
        assert!(!dummy.now().is_on());
        assert!(turn_on_again(&star));
        assert_eq!(dummy.now(), first);
        // Off by the user's own choice.
        let off = Kept::new(first.turned(false)).unwrap();
        startup::apply(&off.to, None).unwrap();
        assert!(!turn_on_again(&off) && !dummy.now().is_on());
        drop(dummy);
        assert!(!turn_on_again(&star), "it is gone, and stays that way");
    }

    /// The whole way, with a service that is made for this and removed. Needs admin rights.
    #[test]
    #[ignore = "adds a service and a scheduled task for a moment"]
    fn zz_admin_a_service_that_comes_back_is_turned_off_again() {
        const NAME: &str = "KeystoneDummyTest";
        let sc = |args: &[&str]| {
            let done = std::process::Command::new(startup::system("sc.exe"))
                .args(args)
                .output();
            done.is_ok_and(|o| o.status.success())
        };
        struct Remove<'a>(&'a dyn Fn(&[&str]) -> bool, Kept);
        impl Drop for Remove<'_> {
            fn drop(&mut self) {
                let gone = [(self.1.clone(), false)];
                let _ = update(&gone, &gone);
                (self.0)(&["delete", NAME]);
            }
        }
        let folder = folder().unwrap();
        assert!(!folder.exists(), "it is in use, so this can't be tested");
        let program = startup::system("cmd.exe");
        let program = format!("{} /c exit", program.display());
        assert!(
            sc(&["create", NAME, "binPath=", &program, "start=", "auto"]),
            "no admin rights"
        );
        let off = service(NAME, startup::DISABLED);
        let kept = Kept::new(off.clone()).unwrap();
        let remove = Remove(&sc, kept.clone());

        startup::apply(&off, None).unwrap();
        assert_eq!(startup::current(&off, None), Some(off.clone()));
        update(&[(kept.clone(), true)], &[]).unwrap();
        assert!(KeepOff::load().has(&off) && schtasks(&["/query", "/tn", TASK]));
        // Taking part as Windows itself is what counts, so the task has to do the rest. It
        // runs the test program here, which knows nothing of this, so only its rights are
        // looked at and the check is run directly.
        let rights = std::process::Command::new(startup::system("icacls.exe"))
            .arg(folder.join("list.json"))
            .output()
            .unwrap();
        println!("{}", String::from_utf8_lossy(&rights.stdout));
        assert!(sc(&["config", NAME, "start=", "auto"]));
        check(&folder);
        assert_eq!(startup::current(&off, None), Some(off.clone()));
        assert!(KeepOff::load().again(&off).is_some());

        // As a favorite it comes back the way it was, with its delay.
        let mut on = service(NAME, startup::AUTOMATIC);
        if let Setting::Service { delayed, .. } = &mut on {
            *delayed = true;
        }
        startup::apply(&on, None).unwrap();
        update(&[], &[(Kept::new(on.clone()).unwrap(), true)]).unwrap();
        assert!(!KeepOff::load().has(&on) && KeepOff::load().star(&on).is_some());
        assert!(sc(&["config", NAME, "start=", "disabled"]));
        check(&folder);
        assert_eq!(startup::current(&on, None), Some(on.clone()));
        assert!(KeepOff::load().back(&on).is_some());
        // Turned off by the user, it stays off.
        startup::apply(&off, None).unwrap();
        update(&[], &[(kept.clone(), true)]).unwrap();
        check(&folder);
        assert_eq!(startup::current(&off, None), Some(off.clone()));

        drop(remove);
        assert!(!folder.exists() && !schtasks(&["/query", "/tn", TASK]));
        assert_eq!(startup::current(&off, None), None);
    }
}
