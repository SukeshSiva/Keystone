//! How much memory and processor the startup entries use right now. Nothing runs by itself:
//! the page asks for one look after the other while it is on screen.

use super::launcher::query_process_path;
use super::startup::{self, Entry, Setting};
use super::startup_tree::{home, Tree};
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;

/// What one entry, or an app with its services, uses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Use {
    pub running: bool,
    /// In bytes, like Task Manager counts it. `None` if it can't be told.
    pub memory: Option<u64>,
    /// In percent of the whole processor.
    pub cpu: Option<f32>,
    /// So many other services are in the same process, so its use can't be split.
    pub shared: usize,
}

#[derive(Clone, Debug, Default)]
struct Process {
    id: u32,
    made: i64,
    /// Time on the processor so far, in 100 ns.
    time: i64,
    /// Both in small letters. The path is empty for processes of others.
    name: String,
    path: String,
    memory: u64,
    cpu: Option<f32>,
}

/// One look at all processes. The next one starts from it, to see what changed.
#[derive(Default)]
pub struct Meter {
    processes: Vec<Process>,
    services: HashMap<String, u32>,
    at: Option<Instant>,
}

impl Meter {
    pub fn next(self) -> Self {
        let mut processes = processes();
        let now = Instant::now();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let ticks = self
            .at
            .map(|at| (now - at).as_secs_f64() * 1e7 * cores as f64);
        let old: HashMap<(u32, i64), &Process> =
            self.processes.iter().map(|p| ((p.id, p.made), p)).collect();
        for p in &mut processes {
            match old.get(&(p.id, p.made)) {
                Some(o) => {
                    p.path = o.path.clone();
                    let used = (p.time - o.time).max(0) as f64;
                    p.cpu = ticks.map(|t| (used / t * 100.0).min(100.0) as f32);
                }
                None => {
                    let path = unsafe { query_process_path(p.id) };
                    p.path = path.unwrap_or_default().to_lowercase();
                }
            }
        }
        Self {
            processes,
            services: startup::service_processes(),
            at: Some(now),
        }
    }

    /// Whether there were two looks, which it takes to know the processor use.
    pub fn is_ready(&self) -> bool {
        self.processes.iter().any(|p| p.cpu.is_some())
    }

    /// The use of every entry, and of every app together with its services.
    pub fn measure(&self, list: &[Entry], trees: &[Tree]) -> (Vec<Use>, Vec<Use>) {
        let by_id: HashMap<u32, &Process> = self.processes.iter().map(|p| (p.id, p)).collect();
        let mut in_process: HashMap<u32, usize> = HashMap::new();
        for id in self.services.values() {
            *in_process.entry(*id).or_default() += 1;
        }
        let mut each = vec![Use::default(); list.len()];
        let mut together = Vec::new();
        for t in trees {
            let service = |i: usize| match &list[i].now {
                Setting::Service { name, .. } => self.services.get(&name.to_lowercase()).copied(),
                _ => None,
            };
            let mut own: HashMap<u32, usize> = HashMap::new();
            for id in t.all().filter_map(service) {
                *own.entry(id).or_default() += 1;
            }
            let mut all: HashSet<u32> = HashSet::new();
            let mut running = false;
            for i in t.all() {
                let e = &list[i];
                let ids: Vec<u32> = match (&e.now, service(i)) {
                    (Setting::Service { .. }, id) => id.into_iter().collect(),
                    _ => {
                        let whole = t.app == Some(i);
                        let mine = self.processes.iter().filter(|p| is_of(p, e, whole));
                        mine.map(|p| p.id)
                            .filter(|id| !own.contains_key(id))
                            .collect()
                    }
                };
                running |= !ids.is_empty();
                let others = |id: &u32| in_process.get(id).map_or(0, |n| n - 1);
                let shared = match e.now {
                    Setting::Service { .. } => ids.iter().map(others).max().unwrap_or(0),
                    _ => 0,
                };
                each[i] = Use {
                    shared,
                    ..sum(
                        ids.iter().filter_map(|id| by_id.get(id).copied()),
                        !ids.is_empty(),
                    )
                };
                all.extend(ids);
            }
            // A process that also has services of others in it doesn't count.
            let mine = |id: &&u32| own.get(id).is_none_or(|n| in_process.get(id) == Some(n));
            let counted = all.iter().filter(mine);
            let left_out = all.iter().filter(|id| !mine(id)).count();
            together.push(Use {
                shared: left_out,
                ..sum(counted.filter_map(|id| by_id.get(id).copied()), running)
            });
        }
        (each, together)
    }
}

fn sum<'a>(processes: impl Iterator<Item = &'a Process>, running: bool) -> Use {
    let mut u = Use {
        running,
        ..Default::default()
    };
    for p in processes {
        *u.memory.get_or_insert(0) += p.memory;
        if let Some(cpu) = p.cpu {
            *u.cpu.get_or_insert(0.0) += cpu;
        }
    }
    u
}

/// Whether a process belongs to an entry that isn't a service. `whole` counts everything in
/// the folder of the app, as many are started by a small program next to them.
fn is_of(p: &Process, e: &Entry, whole: bool) -> bool {
    let Some(file) = e.file() else {
        return whole && in_home(p, e);
    };
    // A program that only runs others could be anybody's.
    if startup::host(file).is_some() {
        return false;
    }
    if p.path.is_empty() {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        return p.name == name.to_lowercase();
    }
    p.path == file.to_string_lossy().to_lowercase() || (whole && in_home(p, e))
}

fn in_home(p: &Process, e: &Entry) -> bool {
    let Some(home) = home(e) else {
        return false;
    };
    match home.strip_prefix("store\\") {
        // Name_maker, where the folder is Name_version_kind__maker.
        Some(family) => {
            let folder = p.path.split("\\windowsapps\\").nth(1);
            let folder = folder.and_then(|f| f.split('\\').next()).unwrap_or("");
            let (name, maker) = (folder.split('_').next(), folder.rsplit('_').next());
            name.zip(maker)
                .is_some_and(|(n, m)| family == format!("{n}_{m}\\"))
        }
        None => p.path.starts_with(&home),
    }
}

/// The start of `SYSTEM_PROCESS_INFORMATION`, with the parts that `windows-sys` leaves out.
#[repr(C)]
struct Info {
    next: u32,
    threads: u32,
    private_memory: i64,
    faults: u32,
    most_threads: u32,
    cycles: u64,
    made: i64,
    user_time: i64,
    kernel_time: i64,
    name_bytes: u16,
    name_room: u16,
    name: *const u16,
    priority: i32,
    id: usize,
}

/// Asks once for all, which also works for those that can't be opened.
fn processes() -> Vec<Process> {
    let mut buf = vec![0u64; 128 * 1024];
    loop {
        let size = (buf.len() * 8) as u32;
        let mut need = 0;
        let what = SystemProcessInformation;
        let code =
            unsafe { NtQuerySystemInformation(what, buf.as_mut_ptr() as _, size, &mut need) };
        match code {
            0 => break,
            STATUS_INFO_LENGTH_MISMATCH if buf.len() < 8 * 1024 * 1024 => {
                buf = vec![0u64; buf.len() * 2];
            }
            _ => return Vec::new(),
        }
    }
    let mut out = Vec::new();
    let mut at = buf.as_ptr() as *const u8;
    loop {
        // Windows filled the buffer with these, each pointing to the next.
        let p = unsafe { &*(at as *const Info) };
        let name = match p.name.is_null() {
            true => String::new(),
            false => {
                let len = p.name_bytes as usize / 2;
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.name, len) })
            }
        };
        if p.id != 0 {
            out.push(Process {
                id: p.id as u32,
                made: p.made,
                time: p.user_time + p.kernel_time,
                name: name.to_lowercase(),
                memory: p.private_memory.max(0) as u64,
                ..Default::default()
            });
        }
        if p.next == 0 {
            return out;
        }
        at = unsafe { at.add(p.next as usize) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::startup::tests::entry;
    use crate::core::startup::Kind;
    use crate::core::startup_tree::trees;

    fn process(id: u32, path: &str, memory: u64) -> Process {
        Process {
            id,
            path: path.to_lowercase(),
            name: path.rsplit('\\').next().unwrap().to_lowercase(),
            memory,
            cpu: Some(1.0),
            ..Default::default()
        }
    }

    fn service(name: &str, file: &str) -> Entry {
        let mut e = entry(Kind::Service, name, file);
        e.now = Setting::Service {
            name: name.into(),
            start: 2,
            delayed: false,
        };
        e
    }

    #[test]
    fn an_app_counts_each_process_once() {
        let list = [
            entry(Kind::App, "Hub", "C:\\Program Files\\Hub\\tray.exe"),
            service("HubA", "C:\\Program Files\\Hub\\a.exe"),
            service("HubB", "C:\\Program Files\\Hub\\b.exe"),
            service("HubC", "C:\\Program Files\\Hub\\c.dll"),
        ];
        let meter = Meter {
            processes: vec![
                process(1, "C:\\Program Files\\Hub\\tray.exe", 10),
                process(2, "C:\\Program Files\\Hub\\sub\\web.exe", 20),
                // Both services of the app are in this one.
                process(3, "C:\\Program Files\\Hub\\a.exe", 40),
                process(4, "C:\\Windows\\System32\\svchost.exe", 80),
                process(5, "C:\\Program Files\\Hubby\\x.exe", 160),
            ],
            services: [("huba", 3), ("hubb", 3), ("hubc", 4), ("other", 4)]
                .map(|(n, id)| (n.to_string(), id))
                .into(),
            at: None,
        };
        let trees = trees(&list);
        assert_eq!(trees.len(), 1);
        let (each, all) = meter.measure(&list, &trees);
        assert_eq!((each[0].memory, each[0].cpu), (Some(30), Some(2.0)));
        assert_eq!((each[1].shared, each[3].shared), (1, 1));
        // Without the one that has a service of somebody else in it.
        assert_eq!((all[0].memory, all[0].shared), (Some(70), 1));
    }

    #[test]
    fn what_does_not_run_uses_nothing() {
        let list = [entry(Kind::App, "A", "C:\\Program Files\\A\\a.exe")];
        let (each, all) = Meter::default().measure(&list, &trees(&list));
        assert_eq!((&each[0], &all[0]), (&Use::default(), &Use::default()));
    }

    #[test]
    fn this_process_is_measured() {
        let one = Meter::default().next();
        assert!(!one.is_ready());
        let until = Instant::now() + std::time::Duration::from_millis(150);
        while Instant::now() < until {}
        let two = one.next();
        assert!(two.is_ready() && !two.services.is_empty());
        let me = two.processes.iter().find(|p| p.id == std::process::id());
        let me = me.unwrap();
        assert!(me.memory > 100_000 && me.cpu.unwrap() > 0.1, "{me:?}");
        assert!(me.path.ends_with(&me.name));
    }
}
