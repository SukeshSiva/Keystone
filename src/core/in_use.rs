//! Tells which apps use the microphone, the camera or the screen right now.
//!
//! Windows has no single list that covers all of it, so each comes from where it can be
//! told. Nothing here opens the microphone, the camera or the picture on the screen.

use super::launcher::query_process_path;
use super::signature;
use crate::ipc::wide;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_void, CStr};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::core::GUID;
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::{
    CloseHandle, HWND, INVALID_HANDLE_VALUE, STATUS_INFO_LENGTH_MISMATCH,
};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, GWL_EXSTYLE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Microphone,
    Camera,
    Screen,
}

/// The names of the apps that use one thing.
#[derive(Clone, Debug, PartialEq)]
pub struct InUse {
    pub kind: Kind,
    pub apps: Vec<String>,
}

type Pids = BTreeSet<u32>;

/// How often to look. The camera reports by itself.
pub const PAUSE: Duration = Duration::from_secs(1);
/// Going through all handles takes about 60 ms, so it is done on every fifth look only.
const HANDLES_EVERY: u32 = 5;
const CARDS_EVERY: u32 = 30;

/// Looks again and again. To be used on one thread.
pub struct Watcher {
    camera: Option<Camera>,
    cards: Cards,
    names: HashMap<u32, String>,
    surfaces: Pids,
    surface_type: Option<u8>,
    looks: u32,
}

impl Watcher {
    pub fn new() -> Self {
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
        Self {
            camera: Camera::watch(),
            cards: Cards::default(),
            names: HashMap::new(),
            surfaces: Pids::new(),
            surface_type: surface_type(),
            looks: 0,
        }
    }

    pub fn look(&mut self) -> Vec<InUse> {
        if self.looks.is_multiple_of(HANDLES_EVERY) {
            self.surfaces = self.surface_type.map(surface_readers).unwrap_or_default();
        }
        // They change with a new driver or a docking station.
        if self.looks.is_multiple_of(CARDS_EVERY) {
            self.cards = Cards::open();
        }
        self.looks = self.looks.wrapping_add(1);

        let mut screen = self.cards.duplicators();
        screen.extend(sharing_bars());
        screen.extend(&self.surfaces);
        let camera = match &self.camera {
            Some(_) => CAMERA.lock().map(|c| c.clone()).unwrap_or_default(),
            None => Pids::new(),
        };
        let mut found = [
            (Kind::Microphone, microphone()),
            (Kind::Camera, camera),
            (Kind::Screen, screen),
        ];
        for (_, pids) in &mut found {
            pids.remove(&0);
            pids.remove(&std::process::id());
        }
        self.names
            .retain(|id, _| found.iter().any(|(_, pids)| pids.contains(id)));
        let names = &mut self.names;
        found
            .into_iter()
            .filter(|(_, pids)| !pids.is_empty())
            .map(|(kind, pids)| {
                let mut apps: Vec<String> = pids
                    .into_iter()
                    .map(|id| names.entry(id).or_insert_with(|| app_name(id)).clone())
                    .collect();
                apps.sort_by_key(|a| a.to_lowercase());
                apps.dedup();
                InUse { kind, apps }
            })
            .collect()
    }
}

/// A COM object, which `windows-sys` has no types for.
struct Com(*mut c_void);

impl Com {
    /// The function at this place in the object's table.
    ///
    /// # Safety
    /// `F` must be the type of that function.
    unsafe fn method<F: Copy>(&self, index: usize) -> F {
        let table = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*table.add(index))
    }

    /// The object that `make` hands out, if it does.
    unsafe fn from(make: impl FnOnce(*mut *mut c_void) -> i32) -> Option<Self> {
        let mut out = std::ptr::null_mut();
        let code = make(&mut out);
        // Not `then_some`, which would make and release one even without an object.
        (code >= 0 && !out.is_null()).then(|| Self(out))
    }

    /// One of the many functions that only fill in a number.
    unsafe fn number(&self, index: usize) -> Option<u32> {
        let mut out = 0u32;
        let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 = self.method(index);
        (f(self.0, &mut out) >= 0).then_some(out)
    }

    /// One of the many functions that hand out the object with a number.
    unsafe fn item(&self, index: usize, n: u32) -> Option<Self> {
        let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            self.method(index);
        Self::from(|out| f(self.0, n, out))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = self.method(2);
            release(self.0);
        }
    }
}

const DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const I_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
const I_SESSION_MANAGER: GUID = GUID::from_u128(0x77aa99a0_1bd6_484f_8bc7_2c654c9a9b6f);
const I_SESSION_CONTROL: GUID = GUID::from_u128(0xbfb7ff88_7239_4fc9_8fa2_07c950be9c6d);

/// Who records from any microphone. The privacy settings of Windows know this too, but
/// they miss some apps.
fn microphone() -> Pids {
    const CAPTURE: u32 = 1;
    const ACTIVE: u32 = 1;
    let mut pids = Pids::new();
    let mut each = |device: Com| unsafe {
        type Activate = unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            u32,
            *const c_void,
            *mut *mut c_void,
        ) -> i32;
        let activate: Activate = device.method(3);
        let manager = Com::from(|out| {
            activate(
                device.0,
                &I_SESSION_MANAGER,
                CLSCTX_ALL,
                std::ptr::null(),
                out,
            )
        })?;
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            manager.method(5);
        let sessions = Com::from(|out| get(manager.0, out))?;
        for i in 0..sessions.number(3)? {
            let Some(session) = sessions.item(4, i) else {
                continue;
            };
            type Query =
                unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
            let query: Query = session.method(0);
            let control = Com::from(|out| query(session.0, &I_SESSION_CONTROL, out));
            if let Some(control) = control.filter(|c| c.number(3) == Some(ACTIVE)) {
                pids.extend(control.number(14));
            }
        }
        Some(())
    };
    unsafe {
        let Some(devices) = Com::from(|out| {
            CoCreateInstance(
                &DEVICE_ENUMERATOR,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &I_DEVICE_ENUMERATOR,
                out,
            )
        }) else {
            return pids;
        };
        let list: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
            devices.method(3);
        let Some(list) = Com::from(|out| list(devices.0, CAPTURE, ACTIVE, out)) else {
            return pids;
        };
        for i in 0..list.number(3).unwrap_or(0) {
            list.item(4, i).and_then(&mut each);
        }
    }
    pids
}

/// Who uses a camera, as Windows reported last.
static CAMERA: Mutex<Pids> = Mutex::new(Pids::new());

/// Has Windows report who uses a camera, for as long as it is kept.
struct Camera(Com);

impl Camera {
    fn watch() -> Option<Self> {
        unsafe {
            // Not every edition of Windows has these, so they are looked for only now.
            let find = |library: &str, name: &CStr| {
                let library = LoadLibraryExW(
                    wide(library).as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                );
                (!library.is_null())
                    .then(|| GetProcAddress(library, name.as_ptr() as _))
                    .flatten()
            };
            let startup = find("mfplat.dll", c"MFStartup")?;
            let startup: unsafe extern "system" fn(u32, u32) -> i32 = std::mem::transmute(startup);
            let create = find("mfsensorgroup.dll", c"MFCreateSensorActivityMonitor")?;
            let create: unsafe extern "system" fn(*const Listener, *mut *mut c_void) -> i32 =
                std::mem::transmute(create);
            const VERSION: u32 = 0x0002_0070;
            const LITE: u32 = 1;
            if startup(VERSION, LITE) < 0 {
                return None;
            }
            let monitor = Com::from(|out| create(&LISTENER, out))?;
            let start: unsafe extern "system" fn(*mut c_void) -> i32 = monitor.method(3);
            (start(monitor.0) >= 0).then_some(Self(monitor))
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        unsafe {
            let stop: unsafe extern "system" fn(*mut c_void) -> i32 = self.0.method(4);
            stop(self.0 .0);
        }
        if let Ok(mut pids) = CAMERA.lock() {
            pids.clear();
        }
    }
}

/// An `IMFSensorActivitiesReportCallback` that lives as long as the process.
#[repr(C)]
struct Listener(&'static ListenerTable);

#[repr(C)]
struct ListenerTable {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    report: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}

static LISTENER: Listener = Listener(&ListenerTable {
    query: listener_query,
    add: listener_count,
    release: listener_count,
    report: listener_report,
});

unsafe extern "system" fn listener_query(
    this: *mut c_void,
    id: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
    const UNKNOWN: u128 = 0x00000000_0000_0000_c000_000000000046;
    const AGILE: u128 = 0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90;
    const CALLBACK: u128 = 0xde5072ee_dbe3_46dc_8a87_b6f631194751;
    let id = &*id;
    let same = |other: u128| {
        let o = GUID::from_u128(other);
        (id.data1, id.data2, id.data3, id.data4) == (o.data1, o.data2, o.data3, o.data4)
    };
    let known = [UNKNOWN, AGILE, CALLBACK].into_iter().any(same);
    *out = if known { this } else { std::ptr::null_mut() };
    if known {
        0
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn listener_count(_: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn listener_report(_: *mut c_void, report: *mut c_void) -> i32 {
    if report.is_null() {
        return 0;
    }
    // Windows keeps the report, so it must not be released here.
    let report = std::mem::ManuallyDrop::new(Com(report));
    let mut pids = Pids::new();
    for camera in (0..report.number(3).unwrap_or(0)).filter_map(|i| report.item(4, i)) {
        for user in (0..camera.number(5).unwrap_or(0)).filter_map(|i| camera.item(6, i)) {
            if user.number(4).is_some_and(|streaming| streaming != 0) {
                pids.extend(user.number(3));
            }
        }
    }
    if let Ok(mut last) = CAMERA.lock() {
        *last = pids;
    }
    0
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Adapter {
    handle: u32,
    luid: [u32; 2],
    sources: u32,
    precise: i32,
}

#[repr(C)]
struct Adapters {
    count: u32,
    list: *mut Adapter,
}

#[repr(C)]
struct Escape {
    adapter: u32,
    device: u32,
    what: u32,
    flags: u32,
    data: *mut c_void,
    size: u32,
    context: u32,
}

/// `OUTPUTDUPL_CONTEXT_DEBUG_INFO`
#[repr(C)]
#[derive(Clone, Copy)]
struct Duplicator {
    status: u32,
    pid: usize,
    presents: u32,
    times: [i64; 2],
    name: [u8; 16],
}

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTEnumAdapters2(list: *mut Adapters) -> i32;
    fn D3DKMTEscape(what: *const Escape) -> i32;
    fn D3DKMTCloseAdapter(handle: *const u32) -> i32;
}

/// The graphics cards. Opening them takes a while, so they are kept open.
#[derive(Default)]
struct Cards(Vec<u32>);

impl Cards {
    fn open() -> Self {
        let mut adapters = [Adapter {
            handle: 0,
            luid: [0; 2],
            sources: 0,
            precise: 0,
        }; 32];
        let mut list = Adapters {
            count: adapters.len() as u32,
            list: adapters.as_mut_ptr(),
        };
        if unsafe { D3DKMTEnumAdapters2(&mut list) } < 0 {
            return Self::default();
        }
        let count = adapters.len().min(list.count as usize);
        Self(adapters[..count].iter().map(|a| a.handle).collect())
    }

    /// Who gets a copy of a whole screen from them, like screen recorders, remote control
    /// and browsers that share a screen.
    fn duplicators(&self) -> Pids {
        const SNAPSHOT: u32 = 10;
        const ACTIVE: u32 = 1;
        const HEADER: usize = 3;
        let mut pids = Pids::new();
        for card in &self.0 {
            let mut data = vec![0u64; 4096];
            let size = (data.len() * 8) as u32;
            data[0] = size as u64;
            let ask = Escape {
                adapter: *card,
                device: 0,
                what: SNAPSHOT,
                flags: 0,
                data: data.as_mut_ptr() as _,
                size,
                context: 0,
            };
            // Those that only draw in software can't tell.
            if unsafe { D3DKMTEscape(&ask) } < 0 {
                continue;
            }
            // Screens, then places for each of them.
            let count = (data[1] >> 32) as usize * (data[2] & 0xFFFF_FFFF) as usize;
            let room = (data.len() - HEADER) * 8 / std::mem::size_of::<Duplicator>();
            let first = data[HEADER..].as_ptr() as *const Duplicator;
            for i in 0..count.min(room) {
                let d = unsafe { first.add(i).read() };
                if d.status == ACTIVE {
                    pids.insert(d.pid as u32);
                }
            }
            // Each card knows how many there are on all of them. An idle one takes 20 ms
            // to wake up, so it is only asked if somebody is missing.
            if pids.len() >= (data[0] >> 32) as usize {
                break;
            }
        }
        pids
    }
}

impl Drop for Cards {
    fn drop(&mut self) {
        for card in &self.0 {
            unsafe { D3DKMTCloseAdapter(card) };
        }
    }
}

/// The bar that browsers show while a page shares a window or the screen. They read a
/// single window in a way that leaves no other trace. Only known in English.
fn sharing_bars() -> Pids {
    let class = wide("Chrome_WidgetWin_1");
    let mut pids = Pids::new();
    let mut hwnd: HWND = std::ptr::null_mut();
    // A window can close in between, which starts the search over.
    for _ in 0..2000 {
        hwnd =
            unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, class.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            break;
        }
        let bar = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        if unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & bar != bar {
            continue;
        }
        let mut text = [0u16; 512];
        let len = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32) };
        if is_sharing_text(&String::from_utf16_lossy(&text[..len.max(0) as usize])) {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            pids.insert(pid);
        }
    }
    pids
}

fn is_sharing_text(text: &str) -> bool {
    text.rsplit_once(" is sharing ")
        .is_some_and(|(_, what)| what.starts_with("your screen") || what.starts_with("a window"))
}

/// The number that Windows gave the surfaces that windows are drawn on, since it started.
fn surface_type() -> Option<u8> {
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryObject(
            handle: *const c_void,
            what: i32,
            out: *mut c_void,
            size: u32,
            need: *mut u32,
        ) -> i32;
    }
    const ALL_TYPES: i32 = 3;
    const INDEX: usize = 0x5A;
    let mut data = vec![0u64; 16 * 1024];
    let size = data.len() * 8;
    let mut need = 0;
    let out = data.as_mut_ptr();
    if unsafe {
        NtQueryObject(
            std::ptr::null(),
            ALL_TYPES,
            out as _,
            size as u32,
            &mut need,
        )
    } < 0
    {
        return None;
    }
    let base = data.as_ptr() as *const u8;
    let mut at = 8;
    for _ in 0..data[0] as u32 {
        if at + INDEX >= size {
            return None;
        }
        // Each starts with its name, whose text is at its end.
        unsafe {
            let len = *(base.add(at) as *const u16) as usize;
            let room = *(base.add(at + 2) as *const u16) as usize;
            let text = *(base.add(at + 8) as *const *const u16);
            let start = (text as usize).checked_sub(base as usize)?;
            if start + room > size {
                return None;
            }
            let name = std::slice::from_raw_parts(text, len / 2);
            if String::from_utf16_lossy(name) == "DxgkCompositionObject" {
                return Some(*base.add(at + INDEX));
            }
            at = (start + room + 7) & !7;
        }
    }
    None
}

/// Who gets pictures from Windows Graphics Capture. They hold a surface that they can only
/// read, while everybody else draws on theirs. No process is opened for this, which games
/// with cheat protection might not like.
fn surface_readers(surface: u8) -> Pids {
    const ALL_HANDLES: i32 = 64;
    const ENTRY: usize = 5;
    let mut data: Vec<u64> = vec![0; 1 << 20];
    loop {
        let size = (data.len() * 8) as u32;
        let mut need = 0;
        let out = data.as_mut_ptr();
        match unsafe { NtQuerySystemInformation(ALL_HANDLES, out as _, size, &mut need) } {
            0 => break,
            STATUS_INFO_LENGTH_MISMATCH if data.len() < 1 << 25 => {
                let more = (need as usize / 8 + (1 << 16)).max(data.len() + (1 << 16));
                data = vec![0; more];
            }
            _ => return Pids::new(),
        }
    }
    data[2..]
        .chunks_exact(ENTRY)
        .take(data[0] as usize)
        .filter(|h| reads_surface(h, surface))
        .map(|h| h[1] as u32)
        .collect()
}

/// Looks at one `SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX`: the object, the process, the handle,
/// then the rights in 32 bits and the type in the upper 16.
fn reads_surface(entry: &[u64], surface: u8) -> bool {
    const READ: u32 = 1;
    entry[3] as u32 == READ && (entry[3] >> 48) as u16 == surface as u16
}

fn path_of(pid: u32) -> Option<String> {
    unsafe { query_process_path(pid) }
}

/// What people call the app of this process.
fn app_name(pid: u32) -> String {
    let mut pid = pid;
    let mut path = path_of(pid);
    // Apps made of web pages: the one that shows them is meant.
    for _ in 0..4 {
        let web = path
            .as_deref()
            .is_some_and(|p| p.to_lowercase().ends_with("\\msedgewebview2.exe"));
        let Some((parent, above)) = web
            .then(|| parent(pid))
            .flatten()
            .and_then(|id| Some((id, path_of(id)?)))
        else {
            break;
        };
        (pid, path) = (parent, Some(above));
    }
    path.map_or_else(|| "An app".to_string(), |p| name_of(Path::new(&p)))
}

fn name_of(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    if stem.eq_ignore_ascii_case("svchost") {
        return "Windows".to_string();
    }
    signature::detail(path, "FileDescription").unwrap_or_else(|| stem.into_owned())
}

fn parent(pid: u32) -> Option<u32> {
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut p: PROCESSENTRY32W = std::mem::zeroed();
        p.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all, &mut p) != 0;
        while more && p.th32ProcessID != pid {
            more = Process32NextW(all, &mut p) != 0;
        }
        CloseHandle(all);
        more.then_some(p.th32ParentProcessID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sharing_bar_is_told_from_other_windows() {
        assert!(is_sharing_text("meet.google.com is sharing your screen."));
        assert!(is_sharing_text(
            "http://localhost:8791 is sharing a window."
        ));
        assert!(!is_sharing_text("Why everyone is sharing this - Brave"));
        assert!(!is_sharing_text("captest - Microsoft Edge"));
    }

    #[test]
    fn only_reading_a_surface_counts() {
        let entry = |rights: u64, kind: u64| [0, 42, 8, rights | kind << 48, 0];
        assert!(reads_surface(&entry(1, 70), 70));
        assert!(!reads_surface(&entry(3, 70), 70));
        assert!(!reads_surface(&entry(1, 37), 70));
    }

    #[test]
    fn structures_have_the_size_windows_expects() {
        assert_eq!(std::mem::size_of::<Adapter>(), 20);
        assert_eq!(std::mem::size_of::<Escape>(), 32);
        assert_eq!(std::mem::size_of::<Duplicator>(), 56);
    }

    #[test]
    fn apps_have_names() {
        let system = Path::new("C:\\Windows\\System32");
        assert_eq!(name_of(&system.join("svchost.exe")), "Windows");
        assert_eq!(name_of(Path::new("C:\\none\\Some App.exe")), "Some App");
        assert!(!name_of(&system.join("notepad.exe")).is_empty());
        assert_eq!(app_name(u32::MAX), "An app");
        assert!(parent(std::process::id()).is_some());
    }

    #[test]
    fn looking_works_here() {
        assert!(surface_type().is_some());
        let mut watcher = Watcher::new();
        println!("Camera reports: {}", watcher.camera.is_some());
        for _ in 0..3 {
            for found in watcher.look() {
                assert!(!found.apps.is_empty());
            }
        }
    }

    /// `cargo test --release zz_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn zz_cost_of_each_part() {
        let _watcher = Watcher::new();
        let cards = Cards::open();
        let surface = surface_type().unwrap();
        let time = |name: &str, f: &dyn Fn() -> Pids| {
            for _ in 0..4 {
                // Much is only slow after a pause.
                std::thread::sleep(PAUSE);
                let at = std::time::Instant::now();
                let found = f().len();
                println!("{name}: {:?}, {found} found", at.elapsed());
            }
        };
        time("microphone", &microphone);
        time("duplicators", &|| cards.duplicators());
        time("sharing bars", &sharing_bars);
        time("surfaces", &|| surface_readers(surface));
    }

    /// `cargo test --release zz_who -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn zz_who_uses_what_for_20_seconds() {
        let mut watcher = Watcher::new();
        let mut last = None;
        for i in 0..20 {
            let at = std::time::Instant::now();
            let now = watcher.look();
            println!("look {i}: {:?}", at.elapsed());
            if last.as_ref() != Some(&now) {
                println!("{now:?}");
                last = Some(now);
            }
            std::thread::sleep(PAUSE);
        }
    }
}
