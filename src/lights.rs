//! Privacy lights: a small orb at the top of the main screen for the microphone, the camera
//! and the screen, each while an app uses it. Pointing at them shows which app it is.
//!
//! Clicks go through both windows, so they are never in the way.

use crate::core::hyperkey::is_window_fullscreen;
use crate::core::in_use::{InUse, Kind, Watcher, PAUSE};
use crate::ipc::wide;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread::Thread;
use std::time::Instant;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
    GetMonitorInfoW, GetTextExtentPoint32W, MonitorFromPoint, MonitorFromWindow, SelectObject,
    SetBkMode, SetTextColor, TextOutW, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, HBITMAP, HDC, HFONT, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "KeystoneRs_Lights_v1";
/// What is in use changed. Carries a boxed `Vec<InUse>`.
const WM_FOUND: u32 = WM_APP + 1;
const TIMER: usize = 1;
const TICK: u32 = 100;
const FRAME: u32 = 15;

const KINDS: [Kind; 3] = [Kind::Microphone, Kind::Camera, Kind::Screen];

// In pixels at 100 %.
const ORB: f32 = 10.0;
const STEP: f32 = 18.0;
const EDGE: f32 = 6.0;
const WIDTH: f32 = STEP * 2.0 + ORB + EDGE * 2.0;
const HEIGHT: f32 = ORB + EDGE * 2.0;

fn color(kind: Kind) -> [f32; 3] {
    match kind {
        Kind::Microphone => [48.0, 209.0, 88.0],
        Kind::Camera => [255.0, 149.0, 0.0],
        Kind::Screen => [30.0, 144.0, 255.0],
    }
}

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Microphone => "Microphone",
        Kind::Camera => "Camera",
        Kind::Screen => "Screen",
    }
}

static ON: AtomicBool = AtomicBool::new(false);
static WATCHER: OnceLock<Thread> = OnceLock::new();

/// Turns the lights on or off. Nothing runs before they are turned on for the first time.
pub fn set_on(on: bool) {
    if ON.swap(on, Ordering::SeqCst) == on {
        return;
    }
    if on {
        let watcher = WATCHER.get_or_init(|| std::thread::spawn(watch).thread().clone());
        watcher.unpark();
    }
}

/// Looks for what is in use and tells the window about each change.
fn watch() {
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || show(tell));
    let Some(window) = told.recv().ok().flatten() else {
        crate::config::AppConfig::log("The privacy lights couldn't be made");
        return;
    };
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let mut last = Vec::new();
    let mut tell = |now: Vec<InUse>| {
        if now != last {
            last.clone_from(&now);
            let now = Box::into_raw(Box::new(now));
            unsafe {
                if PostMessageW(window as HWND, WM_FOUND, 0, now as LPARAM) == 0 {
                    drop(Box::from_raw(now));
                }
            }
        }
    };
    loop {
        while !ON.load(Ordering::SeqCst) {
            std::thread::park();
        }
        let mut watcher = Watcher::new();
        while ON.load(Ordering::SeqCst) {
            tell(watcher.look());
            std::thread::sleep(PAUSE);
        }
        tell(Vec::new());
    }
}

/// How one orb looks at the moment.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Orb {
    /// From the middle, in steps.
    at: f32,
    /// From 0 (gone) to 1.
    size: f32,
}

struct Lights {
    orbs: HWND,
    card: HWND,
    found: Vec<InUse>,
    now: [Orb; 3],
    last: Instant,
    /// How often the timer runs, in milliseconds.
    every: Option<u32>,
    visible: bool,
    /// Where the window was drawn last, and at which scale.
    place: Option<(i32, i32, f32)>,
    card_open: bool,
}

thread_local! {
    static LIGHTS: RefCell<Option<Lights>> = const { RefCell::new(None) };
}

/// Owns the windows for as long as the process runs.
fn show(tell: std::sync::mpsc::Sender<Option<usize>>) {
    unsafe {
        let class = wide(CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(std::ptr::null()),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let make = || {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                class.as_ptr(),
                wide("Keystone privacy lights").as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                wc.hInstance,
                std::ptr::null(),
            )
        };
        let (orbs, card) = (make(), make());
        if orbs.is_null() || card.is_null() {
            let _ = tell.send(None);
            return;
        }
        LIGHTS.with(|l| {
            *l.borrow_mut() = Some(Lights {
                orbs,
                card,
                found: Vec::new(),
                now: Default::default(),
                last: Instant::now(),
                every: None,
                visible: false,
                place: None,
                card_open: false,
            })
        });
        let _ = tell.send(Some(orbs as usize));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Both are posted, so they never arrive while the state is in use.
    let with = |f: &mut dyn FnMut(&mut Lights)| {
        LIGHTS.with(|l| {
            if let Some(l) = l.try_borrow_mut().ok().as_mut().and_then(|l| l.as_mut()) {
                f(l);
            }
        })
    };
    match msg {
        WM_FOUND => {
            let mut found = Some(*Box::from_raw(lp as *mut Vec<InUse>));
            with(&mut |l| {
                l.found = found.take().unwrap_or_default();
                l.last = Instant::now();
                l.card_open = false;
                l.tick(true);
            });
            0
        }
        WM_TIMER => {
            with(&mut |l| l.tick(false));
            0
        }
        // Quitting ends the process, so only that may close these.
        WM_CLOSE => 0,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

impl Lights {
    unsafe fn tick(&mut self, changed: bool) {
        let goal = goal(&self.found, &self.now);
        let passed = self.last.elapsed().as_secs_f32();
        self.last = Instant::now();
        let before = self.now;
        self.now = step(&self.now, &goal, passed);
        let moving = self.now != goal;
        let pace = if moving { FRAME } else { TICK };
        let any = self.now.iter().any(|o| o.size > 0.0);

        let main = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let Some((area, scale)) = area(main).filter(|_| any && !is_covered(main)) else {
            self.hide();
            // Something may still be in use behind a full-screen app.
            self.set_timer((any || moving).then_some(pace));
            return;
        };
        let (w, h) = (px(WIDTH, scale), px(HEIGHT, scale));
        let place = ((area.left + area.right - w) / 2, area.top, scale);
        if changed || !self.visible || self.now != before || self.place != Some(place) {
            let mut image = Image::new(w, h);
            for (kind, orb) in KINDS.into_iter().zip(self.now) {
                let x = w as f32 / 2.0 + orb.at * STEP * scale;
                image.orb(x, h as f32 / 2.0, ORB / 2.0 * scale * orb.size, kind);
            }
            image.show(self.orbs, place.0, place.1);
            self.place = Some(place);
        }
        if changed || !self.visible {
            to_front(self.orbs);
            self.visible = true;
        }

        let mut at = POINT { x: 0, y: 0 };
        let over = !self.found.is_empty()
            && GetCursorPos(&mut at) != 0
            && is_over(&self.now, at.x - place.0, at.y - place.1, w, h, scale);
        if over && !self.card_open {
            let image = card(&self.found, scale);
            let x = (area.left + area.right - image.w) / 2;
            image.show(self.card, x, place.1 + h);
            to_front(self.card);
        } else if !over {
            ShowWindow(self.card, SW_HIDE);
        }
        self.card_open = over;
        self.set_timer(Some(pace));
    }

    unsafe fn hide(&mut self) {
        if self.visible {
            ShowWindow(self.orbs, SW_HIDE);
        }
        ShowWindow(self.card, SW_HIDE);
        (self.visible, self.card_open) = (false, false);
    }

    /// Only runs while there is an orb.
    unsafe fn set_timer(&mut self, every: Option<u32>) {
        if every != self.every {
            match every {
                Some(ms) => SetTimer(self.orbs, TIMER, ms, None),
                None => KillTimer(self.orbs, TIMER) as usize,
            };
            self.every = every;
        }
    }
}

/// Where the orbs belong: next to each other around the middle. One that goes away
/// shrinks where it is, and a new one grows in its place.
fn goal(found: &[InUse], now: &[Orb; 3]) -> [Orb; 3] {
    let lit = KINDS.map(|k| found.iter().any(|f| f.kind == k));
    let count = lit.iter().filter(|l| **l).count() as f32;
    let mut next = 0.0;
    let mut out = *now;
    for (orb, lit) in out.iter_mut().zip(lit) {
        orb.size = 0.0;
        if lit {
            *orb = Orb {
                at: next - (count - 1.0) / 2.0,
                size: 1.0,
            };
            next += 1.0;
        }
    }
    out
}

/// Moves the orbs toward their goal, fast first and then slower.
fn step(now: &[Orb; 3], goal: &[Orb; 3], seconds: f32) -> [Orb; 3] {
    let part = 1.0 - (-seconds / 0.07).exp();
    let near = |a: f32, b: f32| {
        let v = a + (b - a) * part;
        if (b - v).abs() < 0.01 {
            b
        } else {
            v
        }
    };
    std::array::from_fn(|i| {
        let (n, g) = (now[i], goal[i]);
        Orb {
            at: if n.size == 0.0 {
                g.at
            } else {
                near(n.at, g.at)
            },
            size: near(n.size, g.size),
        }
    })
}

/// Whether the mouse is on the orbs or right next to them.
fn is_over(orbs: &[Orb; 3], x: i32, y: i32, w: i32, h: i32, scale: f32) -> bool {
    let from_middle = (x as f32 - w as f32 / 2.0) / scale;
    let far = ORB / 2.0 + EDGE;
    (0..h).contains(&y)
        && orbs
            .iter()
            .any(|o| o.size > 0.5 && (from_middle - o.at * STEP).abs() <= far)
}

fn px(v: f32, scale: f32) -> i32 {
    (v * scale).round() as i32
}

/// The part of the screen without the taskbar, and its scale.
unsafe fn area(monitor: HMONITOR) -> Option<(RECT, f32)> {
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return None;
    }
    let (mut dpi, mut same) = (96, 96);
    GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
    Some((info.rcWork, dpi as f32 / 96.0))
}

/// Whether a game, a video or a presentation fills this screen. A window on top of a game
/// can slow it down.
unsafe fn is_covered(monitor: HMONITOR) -> bool {
    let front = GetForegroundWindow();
    !front.is_null()
        && MonitorFromWindow(front, MONITOR_DEFAULTTONULL) == monitor
        // A maximized window is as large if the taskbar hides itself.
        && GetWindowLongW(front, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION
        && is_window_fullscreen(front)
}

unsafe fn to_front(hwnd: HWND) {
    let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, how);
}

/// The list of apps below the orbs.
fn card(found: &[InUse], scale: f32) -> Image {
    let lines: Vec<(Kind, &str, String)> = found
        .iter()
        .map(|f| (f.kind, label(f.kind), short(&f.apps.join(", "))))
        .collect();
    let (pad, row, dot, gap) = (
        px(14.0, scale),
        px(24.0, scale),
        px(18.0, scale),
        px(14.0, scale),
    );
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let font = make_font(px(14.0, scale));
        let old = SelectObject(dc, font as _);
        let widest = |of: &dyn Fn(&(Kind, &str, String)) -> i32| lines.iter().map(of).max();
        let first = widest(&|l| text_size(dc, l.1).cx).unwrap_or(0);
        let second = widest(&|l| text_size(dc, &l.2).cx).unwrap_or(0);
        let w = pad * 2 + dot + first + gap + second;
        let h = row * lines.len() as i32 + px(12.0, scale);
        let mut image = Image::new(w, h);
        image.fill([32.0, 32.0, 35.0]);
        let picture = SelectObject(dc, image.bitmap as _);
        SetBkMode(dc, TRANSPARENT as i32);
        let middle = |i: usize| px(6.0, scale) + row * i as i32 + row / 2;
        for (i, (_, what, apps)) in lines.iter().enumerate() {
            let y = middle(i) - text_size(dc, what).cy / 2;
            let x = pad + dot;
            for (x, text, color) in [(x, *what, 0xB2AAAA), (x + first + gap, apps, 0xF7F5F5)] {
                let text: Vec<u16> = text.encode_utf16().collect();
                SetTextColor(dc, color);
                TextOutW(dc, x, y, text.as_ptr(), text.len() as i32);
            }
        }
        GdiFlush();
        SelectObject(dc, picture);
        SelectObject(dc, old);
        DeleteObject(font as _);
        DeleteDC(dc);
        image.round(9.0 * scale);
        for (i, line) in lines.iter().enumerate() {
            let x = pad as f32 + 4.0 * scale;
            image.orb(x, middle(i) as f32, 4.0 * scale, line.0);
        }
        image
    }
}

/// Keeps a long list of apps on the screen.
fn short(text: &str) -> String {
    const MOST: usize = 60;
    if text.chars().count() <= MOST {
        return text.to_string();
    }
    let start: String = text.chars().take(MOST - 1).collect();
    format!("{}…", start.trim_end_matches([' ', ',']))
}

unsafe fn make_font(height: i32) -> HFONT {
    let face = wide("Segoe UI");
    let quality = ANTIALIASED_QUALITY as u32;
    CreateFontW(
        -height,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        quality,
        0,
        face.as_ptr(),
    )
}

unsafe fn text_size(dc: HDC, text: &str) -> SIZE {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
    size
}

/// A picture with see-through parts, for a layered window.
struct Image {
    w: i32,
    h: i32,
    bitmap: HBITMAP,
    /// Blue, green, red and alpha, with the colors already multiplied by alpha.
    pixels: *mut [u8; 4],
}

impl Image {
    fn new(w: i32, h: i32) -> Self {
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let mut pixels = std::ptr::null_mut();
            let no = std::ptr::null_mut();
            let bitmap = CreateDIBSection(no, &info, 0, &mut pixels, no, 0);
            Self {
                w,
                h,
                bitmap,
                pixels: pixels as _,
            }
        }
    }

    fn pixels(&mut self) -> &mut [[u8; 4]] {
        if self.pixels.is_null() {
            return &mut [];
        }
        // Windows made it this large, and keeps it as long as the bitmap.
        unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.w * self.h) as usize) }
    }

    fn each(&mut self, mut f: impl FnMut(f32, f32, &mut [u8; 4])) {
        let w = self.w as usize;
        for (i, p) in self.pixels().iter_mut().enumerate() {
            f((i % w) as f32 + 0.5, (i / w) as f32 + 0.5, p);
        }
    }

    fn fill(&mut self, [r, g, b]: [f32; 3]) {
        self.pixels().fill([b as u8, g as u8, r as u8, 255]);
    }

    /// Makes it solid, except for its rounded corners. GDI text leaves alpha at 0.
    fn round(&mut self, radius: f32) {
        let (w, h) = (self.w as f32, self.h as f32);
        self.each(|x, y, p| {
            let dx = (radius - x).max(x - (w - radius)).max(0.0);
            let dy = (radius - y).max(y - (h - radius)).max(0.0);
            let cover = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            for c in &mut p[..3] {
                *c = (*c as f32 * cover).round() as u8;
            }
            p[3] = (255.0 * cover).round() as u8;
        });
    }

    /// A glossy ball with a dark rim, which keeps it visible on any background.
    fn orb(&mut self, cx: f32, cy: f32, radius: f32, kind: Kind) {
        if radius <= 0.0 {
            return;
        }
        let rim = radius * 1.35;
        let base = color(kind);
        self.each(|x, y, p| {
            let far = (x - cx).hypot(y - cy);
            let shadow = (rim - far + 0.5).clamp(0.0, 1.0) * 0.55;
            blend(p, [0.0; 3], shadow);
            let cover = (radius - far + 0.5).clamp(0.0, 1.0);
            let shine = (x - cx + radius * 0.35).hypot(y - cy + radius * 0.4) / radius;
            let light = (1.0 - shine).max(0.0) * 0.55;
            blend(p, base.map(|c| c + (255.0 - c) * light), cover);
        });
    }

    unsafe fn show(&self, hwnd: HWND, x: i32, y: i32) {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let old = SelectObject(dc, self.bitmap as _);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            hwnd,
            std::ptr::null_mut(),
            &POINT { x, y },
            &SIZE {
                cx: self.w,
                cy: self.h,
            },
            dc,
            &POINT { x: 0, y: 0 },
            0,
            &blend,
            ULW_ALPHA,
        );
        SelectObject(dc, old);
        DeleteDC(dc);
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.bitmap as _) };
    }
}

fn blend(p: &mut [u8; 4], [r, g, b]: [f32; 3], alpha: f32) {
    for (old, new) in p.iter_mut().zip([b, g, r, 255.0]) {
        *old = (*old as f32 * (1.0 - alpha) + new * alpha).round() as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn using(kinds: &[Kind]) -> Vec<InUse> {
        let one = |k: &Kind| InUse {
            kind: *k,
            apps: vec!["App".into()],
        };
        kinds.iter().map(one).collect()
    }

    fn places(kinds: &[Kind]) -> [Orb; 3] {
        goal(&using(kinds), &Default::default())
    }

    #[test]
    fn orbs_share_the_middle() {
        let at = |o: &[Orb; 3]| o.map(|o| (o.size > 0.0).then_some(o.at));
        assert_eq!(at(&places(&[Kind::Camera])), [None, Some(0.0), None]);
        let two = places(&[Kind::Microphone, Kind::Screen]);
        assert_eq!(at(&two), [Some(-0.5), None, Some(0.5)]);
        assert_eq!(at(&places(&KINDS)), [Some(-1.0), Some(0.0), Some(1.0)]);
    }

    #[test]
    fn orbs_move_over_and_arrive() {
        let one = places(&[Kind::Microphone]);
        let two = goal(&using(&[Kind::Microphone, Kind::Camera]), &one);
        let mut now = step(&one, &two, 0.015);
        assert!(now[0].at < 0.0 && now[0].at > -0.5);
        // The new one grows where it belongs.
        assert!(now[1].at == 0.5 && now[1].size > 0.0 && now[1].size < 1.0);
        for _ in 0..60 {
            now = step(&now, &two, 0.015);
        }
        assert_eq!(now, two);
        // And one that goes away shrinks where it was.
        let gone = goal(&using(&[Kind::Microphone]), &now);
        assert_eq!((gone[1].at, gone[1].size), (0.5, 0.0));
    }

    #[test]
    fn only_the_orbs_react_to_the_mouse() {
        let one = places(&[Kind::Microphone]);
        let (w, h) = (WIDTH as i32, HEIGHT as i32);
        assert!(is_over(&one, w / 2, h / 2, w, h, 1.0));
        assert!(!is_over(&one, 2, h / 2, w, h, 1.0));
        assert!(!is_over(&one, w / 2, h + 1, w, h, 1.0));
        assert!(is_over(&places(&KINDS), 8, h / 2, w, h, 1.0));
        assert!(!is_over(&Default::default(), w / 2, h / 2, w, h, 1.0));
    }

    #[test]
    fn pictures_are_see_through_around_the_orb() {
        let mut image = Image::new(22, 22);
        image.orb(11.0, 11.0, 5.0, Kind::Microphone);
        let p = image.pixels().to_vec();
        assert_eq!(p[0], [0; 4]);
        let middle = p[11 * 22 + 11];
        assert_eq!(middle[3], 255);
        assert!(middle[1] > middle[0] && middle[1] > middle[2], "{middle:?}");
        // Colors are never stronger than their alpha.
        assert!(p.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])));
    }

    #[test]
    fn a_long_list_is_cut() {
        assert_eq!(short("Claude, Discord"), "Claude, Discord");
        let long = short(&"An app, ".repeat(20));
        assert!(long.chars().count() <= 60 && long.ends_with('…'));
    }

    /// The real thing for 25 seconds: `cargo test zz_live -- --ignored`
    #[test]
    #[ignore]
    fn zz_live_lights() {
        set_on(true);
        std::thread::sleep(std::time::Duration::from_secs(25));
        set_on(false);
        std::thread::sleep(std::time::Duration::from_secs(2));
    }

    /// Shows each of the three for a while: `cargo test zz_lights -- --ignored`
    #[test]
    #[ignore]
    fn zz_lights_come_and_go() {
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || show(tell));
        let hwnd = told.recv().unwrap().unwrap();
        for n in [1, 2, 3, 2, 0] {
            let now = Box::into_raw(Box::new(using(&KINDS[..n])));
            unsafe { PostMessageW(hwnd as HWND, WM_FOUND, 0, now as LPARAM) };
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    }
}
