//! Combines sound outputs: plays what Windows sends to one on others too, such as the
//! speakers of all monitors, or headphones. Windows plays to one of them, and a copy of that goes to the rest.
//!
//! Nothing of this runs while it is off. While nothing plays, the copies are stopped, so
//! that they don't keep the PC awake.

use super::com::Com;
use super::features::Feature;
use super::in_use::{DEVICE_ENUMERATOR, I_DEVICE_ENUMERATOR};
use crate::config::{AppConfig, Speaker};
use crate::ipc::wide;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows_sys::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, SetEvent,
    WaitForSingleObject,
};

const I_AUDIO_CLIENT: GUID = GUID::from_u128(0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2);
const I_RENDER_CLIENT: GUID = GUID::from_u128(0xf294acfc_3146_4483_a7bf_addca7c260e2);
const I_CAPTURE_CLIENT: GUID = GUID::from_u128(0xc8adbd64_e71e_48a0_a4de_185c395cd317);
const I_ENDPOINT_VOLUME: GUID = GUID::from_u128(0x5cdf2c82_841e_4546_9722_0cf74078229a);

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

const DEVICE_NAME: PropertyKey = PropertyKey {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 2,
};
const FORM_FACTOR: PropertyKey = PropertyKey {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};

/// The longest delay that can be chosen, in milliseconds.
pub const MOST_DELAY: u32 = 400;

/// The volumes that can be chosen, in percent of the main output.
pub const LEAST_SHARE: u32 = 5;
pub const MOST_SHARE: u32 = 200;

/// A sound output that is connected.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub monitor: bool,
    /// The one Windows plays to.
    pub main: bool,
    /// How loud it is set in Windows, from 0 to 1.
    pub level: f32,
}

/// The outputs that are to play together, if the one Windows plays to is one of them.
/// With headphones on, for example, the monitors stay quiet.
pub fn group<'a>(cfg: &AppConfig, all: &'a [Output]) -> Option<(&'a Output, Vec<&'a Output>)> {
    let (main, rest): (Vec<_>, Vec<_>) = all
        .iter()
        .filter(|o| cfg.speaker(o).on)
        .partition(|o| o.main);
    main.first()
        .filter(|_| !rest.is_empty())
        .map(|m| (*m, rest))
}

/// The volume, in percent of the main output, that leaves an output as loud as it is.
pub fn own_share(all: &[Output], o: &Output) -> u32 {
    let main = all.iter().find(|m| m.main).map_or(0.0, |m| m.level);
    match main > 0.0 {
        true => ((o.level / main * 100.0).round() as u32).clamp(LEAST_SHARE, MOST_SHARE),
        false => 50,
    }
}

/// All sound outputs that are connected. Can be called on any thread.
pub fn outputs() -> Vec<Output> {
    let look = || {
        let _com = Apartment::enter();
        Devices::open().map(|d| d.outputs()).unwrap_or_default()
    };
    std::thread::spawn(look).join().unwrap_or_default()
}

/// COM on this thread, for as long as it is kept.
struct Apartment;

impl Apartment {
    fn enter() -> Self {
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
        Self
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Windows numbers outputs it has seen before, as in "2 - MSI MP275".
fn plain_name(name: &str) -> &str {
    let name = name.trim();
    match name.split_once('-') {
        Some((n, rest)) if !n.trim().is_empty() && n.trim().bytes().all(|b| b.is_ascii_digit()) => {
            rest.trim()
        }
        _ => name,
    }
}

struct Devices(Com);

impl Devices {
    fn open() -> Option<Self> {
        unsafe {
            Com::from(|out| {
                CoCreateInstance(
                    &DEVICE_ENUMERATOR,
                    std::ptr::null_mut(),
                    CLSCTX_ALL,
                    &I_DEVICE_ENUMERATOR,
                    out,
                )
            })
            .map(Self)
        }
    }

    fn outputs(&self) -> Vec<Output> {
        const RENDER: u32 = 0;
        const ACTIVE: u32 = 1;
        let main = self.main_id();
        let mut found = Vec::new();
        unsafe {
            let list: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                self.0.method(3);
            let Some(list) = Com::from(|out| list(self.0 .0, RENDER, ACTIVE, out)) else {
                return found;
            };
            for i in 0..list.number(3).unwrap_or(0) {
                let Some(device) = list.item(4, i) else {
                    continue;
                };
                let Some(id) = device_id(&device) else {
                    continue;
                };
                let (name, monitor) = describe(&device);
                let volume = self.activate(&id, &I_ENDPOINT_VOLUME);
                let level = volume.as_ref().and_then(read_volume).map_or(1.0, |v| v.0);
                found.push(Output {
                    main: main.as_ref() == Some(&id),
                    name: name.unwrap_or_else(|| "Speakers".into()),
                    id,
                    monitor,
                    level,
                });
            }
        }
        found
    }

    fn main_id(&self) -> Option<String> {
        const RENDER: u32 = 0;
        const MULTIMEDIA: u32 = 1;
        unsafe {
            let get: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                self.0.method(4);
            device_id(&Com::from(|out| get(self.0 .0, RENDER, MULTIMEDIA, out))?)
        }
    }

    /// One of the services of a device, such as its volume.
    fn activate(&self, id: &str, service: &GUID) -> Option<Com> {
        type Activate = unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            u32,
            *const c_void,
            *mut *mut c_void,
        ) -> i32;
        let id = wide(id);
        unsafe {
            let get: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32 =
                self.0.method(5);
            let device = Com::from(|out| get(self.0 .0, id.as_ptr(), out))?;
            let activate: Activate = device.method(3);
            Com::from(|out| activate(device.0, service, CLSCTX_ALL, std::ptr::null(), out))
        }
    }
}

/// Takes over a text that Windows made.
unsafe fn take_text(text: *mut u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let len = (0..).take_while(|&i| *text.add(i) != 0).count();
    let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
    CoTaskMemFree(text as *const c_void);
    Some(out)
}

unsafe fn device_id(device: &Com) -> Option<String> {
    let mut text = std::ptr::null_mut();
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 = device.method(5);
    (get(device.0, &mut text) >= 0)
        .then(|| take_text(text))
        .flatten()
}

/// Its name, and whether it is the sound of a monitor.
unsafe fn describe(device: &Com) -> (Option<String>, bool) {
    /// A PROPVARIANT, of which only texts and numbers are read here.
    #[repr(C)]
    struct Value {
        kind: u16,
        reserved: [u16; 3],
        data: [usize; 2],
    }
    const NUMBER: u16 = 19;
    const TEXT: u16 = 31;
    const DISPLAY: u32 = 9;
    type Get = unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut Value) -> i32;

    let Some(store) = device.item(4, 0) else {
        return (None, false);
    };
    let get: Get = store.method(5);
    let read = |key: &PropertyKey, kind: u16| {
        let mut v: Value = std::mem::zeroed();
        (get(store.0, key, &mut v) >= 0 && v.kind == kind).then_some(v.data[0])
    };
    let name = read(&DEVICE_NAME, TEXT).and_then(|p| take_text(p as *mut u16));
    let monitor = read(&FORM_FACTOR, NUMBER).is_some_and(|n| n as u32 == DISPLAY);
    (name.map(|n| plain_name(&n).to_owned()), monitor)
}

// ---- Turning it on and off ----

struct Running {
    set: Arc<Mutex<AppConfig>>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// Starts, changes or stops it, as the settings say.
pub fn sync(cfg: &AppConfig) {
    if !cfg.speakers_together || !cfg.has(Feature::Sound) {
        return stop();
    }
    let Ok(mut slot) = RUNNING.lock() else { return };
    if let Some(r) = slot.as_ref() {
        if let Ok(mut set) = r.set.lock() {
            *set = cfg.clone();
        }
        r.thread.thread().unpark();
        return;
    }
    let set = Arc::new(Mutex::new(cfg.clone()));
    let stop = Arc::new(AtomicBool::new(false));
    let (s, e) = (set.clone(), stop.clone());
    let thread = std::thread::Builder::new()
        .name("speakers".into())
        .spawn(move || watch(&s, &e));
    match thread {
        Ok(thread) => *slot = Some(Running { set, stop, thread }),
        Err(e) => AppConfig::log(&format!("Speakers: {e}")),
    }
}

/// Stops it, and puts the volumes back.
pub fn stop() {
    let running = RUNNING.lock().ok().and_then(|mut slot| slot.take());
    if let Some(r) = running {
        r.stop.store(true, Ordering::SeqCst);
        r.thread.thread().unpark();
        let _ = r.thread.join();
    }
}

/// Keeps the copies in line with the settings and with what is connected.
fn watch(set: &Mutex<AppConfig>, stop: &AtomicBool) {
    const LOOK: Duration = Duration::from_secs(2);
    const QUICK: Duration = Duration::from_millis(120);
    let _com = Apartment::enter();
    let Some(devices) = Devices::open() else {
        AppConfig::log("Speakers: Windows has no list of sound outputs");
        return;
    };
    let mut copy: Option<Mirror> = None;
    while !stop.load(Ordering::SeqCst) {
        let Ok(cfg) = set.lock().map(|c| c.clone()) else {
            break;
        };
        let all = devices.outputs();
        let plan = group(&cfg, &all);
        let ids = plan.as_ref().map(|(main, rest)| {
            let rest: Vec<_> = rest.iter().map(|o| o.id.clone()).collect();
            (main.id.clone(), rest)
        });
        let same = match (&copy, &ids) {
            (Some(c), Some((main, rest))) => {
                c.main == *main
                    && c.volumes.iter().map(|v| &v.id).eq(rest)
                    && !c.sound.is_finished()
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some(old) = copy.take() {
                old.end(ids.as_ref().map(|i| i.0.as_str()));
            }
            copy = ids.map(|(main, rest)| Mirror::start(&devices, main, rest));
        }
        if let (Some(c), Some((_, rest))) = (&mut copy, &plan) {
            for (v, o) in c.volumes.iter_mut().zip(rest) {
                v.apply(&cfg.speaker(o));
            }
        }
        // The volume keys are followed quickly, but only while something plays.
        let next = Instant::now() + LOOK;
        loop {
            let mut pause = next.saturating_duration_since(Instant::now());
            if let Some(c) = &mut copy {
                c.follow();
                if c.shared.playing.load(Ordering::Relaxed) {
                    pause = pause.min(QUICK);
                }
            }
            if pause.is_zero() {
                break;
            }
            let asleep = Instant::now();
            std::thread::park_timeout(pause);
            // Woken early: the settings changed.
            if asleep.elapsed() + Duration::from_millis(2) < pause {
                break;
            }
        }
    }
    if let Some(c) = copy {
        c.end(None);
    }
}

/// What the watching and the sound thread tell each other.
struct Shared {
    stop: AtomicBool,
    playing: AtomicBool,
    /// Set by Windows when there is sound, and here to wake the thread.
    event: Event,
}

struct Event(HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct Mirror {
    main: String,
    main_volume: Option<Com>,
    volumes: Vec<Volume>,
    shared: Arc<Shared>,
    sound: JoinHandle<()>,
}

impl Mirror {
    fn start(devices: &Devices, main: String, rest: Vec<String>) -> Self {
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            event: Event(event),
        });
        let volumes: Vec<Volume> = rest.iter().map(|id| Volume::new(devices, id)).collect();
        let to: Vec<_> = volumes
            .iter()
            .map(|v| (v.id.clone(), v.delay.clone()))
            .collect();
        let (from, s) = (main.clone(), shared.clone());
        let sound = std::thread::spawn(move || {
            let _com = Apartment::enter();
            if let Err(e) = play(&from, &to, &s) {
                // Also what happens when a monitor is unplugged. It is tried again.
                AppConfig::log(&format!("Speakers stopped: {e}"));
            }
            s.playing.store(false, Ordering::Relaxed);
        });
        Self {
            main_volume: devices.activate(&main, &I_ENDPOINT_VOLUME),
            main,
            volumes,
            shared,
            sound,
        }
    }

    /// Gives the other outputs the volume of the main one.
    fn follow(&mut self) {
        let Some(now) = self.main_volume.as_ref().and_then(read_volume) else {
            return;
        };
        for v in &mut self.volumes {
            v.follow(now);
        }
    }

    /// `keep` is the output Windows plays to from now on, whose volume is left alone.
    fn end(self, keep: Option<&str>) {
        self.shared.stop.store(true, Ordering::SeqCst);
        unsafe { SetEvent(self.shared.event.0) };
        let _ = self.sound.join();
        for v in &self.volumes {
            if keep != Some(v.id.as_str()) {
                v.put_back();
            }
        }
    }
}

/// How loud, from 0 to 1, and whether it is muted.
type Level = (f32, bool);

fn read_volume(v: &Com) -> Option<Level> {
    let (mut level, mut muted) = (0f32, 0i32);
    unsafe {
        let get: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32 = v.method(9);
        let get_mute: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 = v.method(15);
        (get(v.0, &mut level) >= 0 && get_mute(v.0, &mut muted) >= 0).then_some((level, muted != 0))
    }
}

fn write_volume(v: &Com, (level, muted): Level) {
    unsafe {
        let set: unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> i32 = v.method(7);
        let set_mute: unsafe extern "system" fn(*mut c_void, i32, *const GUID) -> i32 =
            v.method(14);
        set(v.0, level.clamp(0.0, 1.0), std::ptr::null());
        set_mute(v.0, muted as i32, std::ptr::null());
    }
}

/// The volume of an output that plays along.
struct Volume {
    id: String,
    control: Option<Com>,
    before: Option<Level>,
    /// In percent of the main output.
    share: u32,
    delay: Arc<AtomicU32>,
    last: Option<(Level, u32)>,
}

impl Volume {
    fn new(devices: &Devices, id: &str) -> Self {
        let control = devices.activate(id, &I_ENDPOINT_VOLUME);
        Self {
            id: id.to_owned(),
            before: control.as_ref().and_then(read_volume),
            control,
            share: 100,
            delay: Arc::default(),
            last: None,
        }
    }

    fn apply(&mut self, set: &Speaker) {
        self.share = set.volume;
        self.delay
            .store(set.delay_ms.min(MOST_DELAY), Ordering::Relaxed);
    }

    /// Only after a change, so that it can also be set in Windows.
    fn follow(&mut self, main: Level) {
        let now = Some((main, self.share));
        if self.last != now {
            self.last = now;
            if let Some(c) = &self.control {
                write_volume(c, (main.0 * self.share as f32 / 100.0, main.1));
            }
        }
    }

    fn put_back(&self) {
        if let (Some(c), Some(before)) = (&self.control, self.before) {
            write_volume(c, before);
        }
    }
}

// ---- The sound ----

/// Everything is stereo with this many frames per second here. Windows converts it.
const RATE: u32 = 48_000;
type Frame = [f32; 2];

const fn frames(ms: u32) -> i64 {
    (ms * (RATE / 1000)) as i64
}

/// How much sound waits in an output: as little as works, and more if it ever ran out.
const AHEAD: u32 = 18;
const MOST_AHEAD: u32 = 45;
/// Further off than this is put right at once, and less than this little by little.
const JUMP: i64 = frames(30);
/// Quieter than this counts as silence.
const SILENCE: f32 = 1e-5;
const QUIET_FOR: Duration = Duration::from_secs(5);

fn check(code: i32, what: &str) -> Result<(), String> {
    match code >= 0 {
        true => Ok(()),
        false => Err(format!("{what} ({:#010x})", code as u32)),
    }
}

/// An opened sound stream of an output.
struct Stream(Com);

impl Stream {
    fn open(devices: &Devices, id: &str, flags: u32, buffer_ms: i64) -> Result<Self, String> {
        #[repr(C, packed)]
        struct Format {
            tag: u16,
            channels: u16,
            rate: u32,
            bytes: u32,
            block: u16,
            bits: u16,
            more: u16,
        }
        type Initialize = unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            i64,
            i64,
            *const Format,
            *const GUID,
        ) -> i32;
        const SHARED: u32 = 0;
        const FLOAT: u16 = 3;
        const CONVERT: u32 = 0x8000_0000 | 0x0800_0000;
        let format = Format {
            tag: FLOAT,
            channels: 2,
            rate: RATE,
            bytes: RATE * 8,
            block: 8,
            bits: 32,
            more: 0,
        };
        let client = devices
            .activate(id, &I_AUDIO_CLIENT)
            .ok_or("an output is gone")?;
        unsafe {
            let init: Initialize = client.method(3);
            let code = init(
                client.0,
                SHARED,
                flags | CONVERT,
                buffer_ms * 10_000,
                0,
                &format,
                std::ptr::null(),
            );
            check(code, "opening an output")?;
        }
        Ok(Self(client))
    }

    fn service(&self, id: &GUID) -> Result<Com, String> {
        type Get = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        unsafe {
            let get: Get = self.0.method(14);
            Com::from(|out| get(self.0 .0, id, out)).ok_or_else(|| "an output is busy".into())
        }
    }

    fn call(&self, index: usize, what: &str) -> Result<(), String> {
        let f: unsafe extern "system" fn(*mut c_void) -> i32 = unsafe { self.0.method(index) };
        check(unsafe { f(self.0 .0) }, what)
    }

    fn start(&self) -> Result<(), String> {
        self.call(10, "starting")
    }

    /// Stops, and forgets what was still to be played.
    fn clear(&self) -> Result<(), String> {
        self.call(11, "stopping")?;
        self.call(12, "clearing")
    }
}

/// Copies what `from` plays until it is stopped or an output goes away.
fn play(from: &str, to: &[(String, Arc<AtomicU32>)], shared: &Shared) -> Result<(), String> {
    const LOOPBACK: u32 = 0x0002_0000;
    const EVENTS: u32 = 0x0004_0000;
    type Get = unsafe extern "system" fn(
        *mut c_void,
        *mut *const Frame,
        *mut u32,
        *mut u32,
        *mut u64,
        *mut u64,
    ) -> i32;
    const SILENT: u32 = 2;

    let devices = Devices::open().ok_or("no list of outputs")?;
    let mut targets = Vec::new();
    for (id, delay) in to {
        targets.push(Target::open(&devices, id, delay.clone())?);
    }
    let source = Stream::open(&devices, from, LOOPBACK | EVENTS, 200)?;
    let capture = source.service(&I_CAPTURE_CLIENT)?;
    unsafe {
        let set: unsafe extern "system" fn(*mut c_void, HANDLE) -> i32 = source.0.method(13);
        check(set(source.0 .0, shared.event.0), "listening")?;
    }
    let _first = Priority::raise();
    source.start()?;

    let mut heard: Option<Instant> = None;
    let mut sound: Vec<Frame> = Vec::new();
    while !shared.stop.load(Ordering::SeqCst) {
        unsafe { WaitForSingleObject(shared.event.0, 1000) };
        loop {
            sound.clear();
            unsafe {
                let size: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
                    capture.method(5);
                let get: Get = capture.method(3);
                let release: unsafe extern "system" fn(*mut c_void, u32) -> i32 = capture.method(4);
                let (mut data, mut n, mut flags) = (std::ptr::null(), 0u32, 0u32);
                check(size(capture.0, &mut n), "the main output")?;
                if n == 0 {
                    break;
                }
                let none = std::ptr::null_mut();
                let code = get(capture.0, &mut data, &mut n, &mut flags, none, none);
                check(code, "reading")?;
                if flags & SILENT != 0 || data.is_null() {
                    sound.resize(n as usize, [0.0; 2]);
                } else {
                    sound.extend_from_slice(std::slice::from_raw_parts(data, n as usize));
                }
                check(release(capture.0, n), "reading")?;
            }
            if sound.iter().flatten().any(|s| s.abs() > SILENCE) {
                heard = Some(Instant::now());
            }
            if heard.is_some() {
                for t in &mut targets {
                    t.write(&sound)?;
                }
            }
        }
        if heard.is_some_and(|at| at.elapsed() > QUIET_FOR) {
            heard = None;
            for t in &mut targets {
                t.rest()?;
            }
        }
        shared.playing.store(heard.is_some(), Ordering::Relaxed);
    }
    Ok(())
}

/// Lets Windows run this thread in time, as it does for other sound.
struct Priority(HANDLE);

impl Priority {
    fn raise() -> Self {
        let mut task = 0;
        Self(unsafe { AvSetMmThreadCharacteristicsW(wide("Pro Audio").as_ptr(), &mut task) })
    }
}

impl Drop for Priority {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { AvRevertMmThreadCharacteristics(self.0) };
        }
    }
}

/// An output that plays along.
struct Target {
    stream: Stream,
    render: Com,
    size: i64,
    delay: Arc<AtomicU32>,
    pace: Pace,
    stretch: Stretch,
    running: bool,
    last: Instant,
    ready: Vec<Frame>,
}

impl Target {
    fn open(devices: &Devices, id: &str, delay: Arc<AtomicU32>) -> Result<Self, String> {
        let stream = Stream::open(devices, id, 0, 600)?;
        let render = stream.service(&I_RENDER_CLIENT)?;
        let size = unsafe { stream.0.number(4) }.ok_or("an output has no room")?;
        Ok(Self {
            stream,
            render,
            size: size as i64,
            delay,
            pace: Pace::default(),
            stretch: Stretch::default(),
            running: false,
            last: Instant::now(),
            ready: Vec::new(),
        })
    }

    fn write(&mut self, sound: &[Frame]) -> Result<(), String> {
        let waiting = unsafe { self.stream.0.number(6) }.ok_or("an output is gone")? as i64;
        // After a pause it is empty because there was nothing to play.
        let paused = !self.running || self.last.elapsed() > Duration::from_millis(100);
        self.last = Instant::now();
        let delay = self.delay.load(Ordering::Relaxed);
        self.ready.clear();
        match self.pace.next(waiting, delay, paused) {
            Step::Skip => return Ok(()),
            Step::Fill(n) => {
                self.ready.resize(n as usize, [0.0; 2]);
                self.stretch.run(sound, 1.0, &mut self.ready);
            }
            Step::Play(speed) => self.stretch.run(sound, speed, &mut self.ready),
        }
        self.ready.truncate((self.size - waiting).max(0) as usize);
        if !self.ready.is_empty() {
            self.put()?;
        }
        if !self.running {
            self.stream.start()?;
            self.running = true;
        }
        Ok(())
    }

    fn put(&self) -> Result<(), String> {
        let n = self.ready.len() as u32;
        unsafe {
            let get: unsafe extern "system" fn(*mut c_void, u32, *mut *mut Frame) -> i32 =
                self.render.method(3);
            let release: unsafe extern "system" fn(*mut c_void, u32, u32) -> i32 =
                self.render.method(4);
            let mut to = std::ptr::null_mut();
            check(get(self.render.0, n, &mut to), "playing")?;
            std::ptr::copy_nonoverlapping(self.ready.as_ptr(), to, self.ready.len());
            check(release(self.render.0, n, 0), "playing")
        }
    }

    /// Until there is sound again.
    fn rest(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.running) {
            self.stream.clear()?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    /// This much silence first.
    Fill(i64),
    /// Too much is waiting, so this is left out.
    Skip,
    /// At this speed, which is very close to 1.
    Play(f64),
}

/// Keeps the same amount of sound waiting, as no two outputs run equally fast.
struct Pace {
    ahead: u32,
    off: f64,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            ahead: AHEAD,
            off: 0.0,
        }
    }
}

impl Pace {
    fn next(&mut self, waiting: i64, delay: u32, paused: bool) -> Step {
        if waiting == 0 && !paused {
            self.ahead = (self.ahead + 5).min(MOST_AHEAD);
        }
        let want = frames(self.ahead + delay);
        let off = waiting - want;
        if waiting == 0 || off < -JUMP {
            self.off = 0.0;
            return Step::Fill(-off);
        }
        if off > JUMP {
            self.off = 0.0;
            return Step::Skip;
        }
        // Smoothed, as Windows takes the sound in pieces. Evened out over five seconds.
        self.off += (off as f64 - self.off) * 0.02;
        let change = self.off / (5.0 * RATE as f64);
        Step::Play(1.0 + change.clamp(-0.004, 0.004))
    }
}

/// Plays a little faster or slower, by drawing a smooth curve through the sound.
#[derive(Default)]
struct Stretch {
    last: [Frame; 4],
    at: f64,
}

impl Stretch {
    fn run(&mut self, sound: &[Frame], speed: f64, out: &mut Vec<Frame>) {
        for &frame in sound {
            self.last.rotate_left(1);
            self.last[3] = frame;
            while self.at < 1.0 {
                let t = self.at as f32;
                out.push(std::array::from_fn(|c| {
                    let [a, b, d, e] = self.last.map(|f| f[c]);
                    let slope = (d - a) * 0.5;
                    let bend = a - 2.5 * b + 2.0 * d - 0.5 * e;
                    let twist = 0.5 * (e - a) + 1.5 * (b - d);
                    ((twist * t + bend) * t + slope) * t + b
                }));
                self.at += speed;
            }
            self.at -= 1.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(name: &str, monitor: bool, main: bool) -> Output {
        Output {
            id: name.into(),
            name: name.into(),
            monitor,
            main,
            level: 0.5,
        }
    }

    #[test]
    fn numbers_from_windows_are_left_out_of_names() {
        assert_eq!(plain_name("2 - MSI MP275"), "MSI MP275");
        assert_eq!(plain_name("2- MSI MP275"), "MSI MP275");
        assert_eq!(plain_name(" BenQ EW270Q"), "BenQ EW270Q");
        assert_eq!(plain_name("WH-1000XM5"), "WH-1000XM5");
    }

    #[test]
    fn monitors_play_together_and_headphones_stay_private() {
        let mut cfg = AppConfig::default();
        let mut all = vec![
            output("BenQ", true, true),
            output("MSI", true, false),
            output("Headphones", false, false),
        ];
        let (main, rest) = group(&cfg, &all).unwrap();
        assert_eq!(main.name, "BenQ");
        assert_eq!(rest, [&all[1]]);

        all[0].main = false;
        all[2].main = true;
        assert!(group(&cfg, &all).is_none());

        all[0].main = true;
        all[2].main = false;
        cfg.change_speaker(&all[1], |s| s.on = false);
        assert!(group(&cfg, &all).is_none());
    }

    #[test]
    fn headphones_can_join_and_keep_their_volume() {
        let mut cfg = AppConfig::default();
        let mut all = vec![
            output("MSI", true, true),
            output("BenQ", true, false),
            output("Headphones", false, false),
        ];
        (all[0].level, all[2].level) = (1.0, 0.2);
        assert_eq!(own_share(&all, &all[2]), 20);
        cfg.change_speaker(&all[2], |s| s.on = true);
        assert_eq!(group(&cfg, &all).unwrap().1.len(), 2);
    }

    #[test]
    fn an_output_keeps_its_settings_under_a_new_id() {
        let mut cfg = AppConfig::default();
        let old = output("MSI", true, false);
        cfg.change_speaker(&old, |s| s.volume = 60);
        let new = Output {
            id: "another".into(),
            ..old
        };
        assert_eq!(cfg.speaker(&new).volume, 60);
    }

    #[test]
    fn at_normal_speed_the_sound_is_untouched() {
        let sound: Vec<Frame> = (0..480).map(|i| [(i as f32 * 0.1).sin(), 0.5]).collect();
        let mut out = Vec::new();
        let mut s = Stretch::default();
        sound.chunks(100).for_each(|c| s.run(c, 1.0, &mut out));
        assert_eq!(out[2..], sound[..478]);
    }

    #[test]
    fn outputs_that_run_apart_are_kept_together() {
        for drift in [-0.0005, 0.0005] {
            let (mut pace, mut s) = (Pace::default(), Stretch::default());
            let sound = vec![[0.1; 2]; 480];
            let mut waiting = 0.0f64;
            // Ten minutes.
            for i in 0..60_000 {
                let mut out = Vec::new();
                match pace.next(waiting as i64, 40, i == 0) {
                    Step::Fill(n) => {
                        assert_eq!(i, 0, "it ran out");
                        waiting += n as f64;
                        s.run(&sound, 1.0, &mut out);
                    }
                    Step::Play(speed) => s.run(&sound, speed, &mut out),
                    Step::Skip => panic!("sound was left out"),
                }
                waiting += out.len() as f64 - 480.0 * (1.0 + drift);
            }
            let off = waiting - frames(AHEAD + 40) as f64;
            assert!(off.abs() < frames(5) as f64, "{off} frames off");
        }
    }

    #[test]
    fn a_new_delay_counts_at_once() {
        let mut pace = Pace::default();
        let now = frames(AHEAD);
        assert_eq!(pace.next(now, 100, false), Step::Fill(frames(100)));
        assert_eq!(pace.next(now + frames(100), 0, false), Step::Skip);
    }

    /// Plays a soft tone through the main output and measures the others, so it is heard.
    #[test]
    #[ignore]
    fn zz_all_monitors_play() {
        const I_METER: GUID = GUID::from_u128(0xc02216f6_8c67_4b5b_9d00_d008e73e0064);
        let _com = Apartment::enter();
        let devices = Devices::open().unwrap();
        let all = devices.outputs();
        println!("{all:#?}");
        let mut cfg = AppConfig::default();
        cfg.speakers_together = true;
        let (main, rest) = group(&cfg, &all).expect("nothing to play together");
        let volume = |o: &Output| {
            let v = devices.activate(&o.id, &I_ENDPOINT_VOLUME).unwrap();
            read_volume(&v).unwrap()
        };
        let before: Vec<Level> = rest.iter().map(|o| volume(o)).collect();
        println!("main {:?}, others {before:?}", volume(main));
        let peak = |o: &Output| {
            let m = devices.activate(&o.id, &I_METER).unwrap();
            let mut p = 0f32;
            unsafe {
                let get: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32 = m.method(3);
                get(m.0, &mut p);
            }
            p
        };

        sync(&cfg);
        std::thread::sleep(Duration::from_millis(800));
        let mut tone = Target::open(&devices, &main.id, Arc::default()).unwrap();
        let (mut i, mut loud) = (0u32, vec![0f32; rest.len()]);
        let (mut waits, start) = (Vec::new(), Instant::now());
        while start.elapsed() < Duration::from_secs(4) {
            let sound: Vec<Frame> = (0..480)
                .map(|_| {
                    i += 1;
                    [(i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.03; 2]
                })
                .collect();
            tone.write(&sound).unwrap();
            for (l, o) in loud.iter_mut().zip(&rest) {
                *l = l.max(peak(o));
            }
            waits.push(unsafe { tone.stream.0.number(6) });
            std::thread::sleep(Duration::from_millis(8));
        }
        let during: Vec<Level> = rest.iter().map(|o| volume(o)).collect();
        println!("peaks {loud:?}, volumes {during:?}");
        tone.rest().unwrap();
        assert!(loud.iter().all(|&l| l > 0.02), "silent: {loud:?}");
        assert!(during.iter().all(|d| (d.0 - volume(main).0).abs() < 0.02));
        stop();
        let after: Vec<Level> = rest.iter().map(|o| volume(o)).collect();
        for (a, b) in after.iter().zip(&before) {
            assert!((a.0 - b.0).abs() < 0.01 && a.1 == b.1, "{after:?}");
        }
    }
}
