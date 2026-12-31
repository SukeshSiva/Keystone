//! Privacy lights: a dot under the tray icon while an app uses the microphone, the camera or
//! the screen, with a place and a color for each. Its tooltip tells which app it is.

use crate::core::in_use::{InUse, Kind, Watcher, PAUSE};
use crate::icon::Lights;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

static ON: AtomicBool = AtomicBool::new(false);
static WATCHER: OnceLock<Thread> = OnceLock::new();
static FOUND: Mutex<Vec<InUse>> = Mutex::new(Vec::new());

/// Turns the lights on or off. Nothing runs before they are turned on for the first time.
/// The window gets `message` whenever `found` changed.
pub fn set_on(on: bool, window: HWND, message: u32) {
    if ON.swap(on, Ordering::SeqCst) == on {
        return;
    }
    if on {
        let window = window as usize;
        let start = || std::thread::spawn(move || watch(window, message));
        WATCHER.get_or_init(|| start().thread().clone()).unpark();
    }
}

/// What is in use now.
pub fn found() -> Vec<InUse> {
    FOUND.lock().map(|f| f.clone()).unwrap_or_default()
}

fn watch(window: usize, message: u32) {
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let tell = |now: Vec<InUse>| {
        let Ok(mut last) = FOUND.lock() else { return };
        if *last != now {
            *last = now;
            unsafe { PostMessageW(window as HWND, message, 0, 0) };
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

/// The color of each kind that is in use, in its place.
pub fn colors(found: &[InUse]) -> Lights {
    [Kind::Microphone, Kind::Camera, Kind::Screen]
        .map(|kind| found.iter().any(|f| f.kind == kind).then(|| color(kind)))
}

pub fn color(kind: Kind) -> [u8; 3] {
    match kind {
        Kind::Microphone => [48, 209, 88],
        Kind::Camera => [255, 149, 0],
        Kind::Screen => [50, 155, 255],
    }
}

pub fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Microphone => "Microphone",
        Kind::Camera => "Camera",
        Kind::Screen => "Screen",
    }
}

/// A line for each kind, short enough that all three fit in a tooltip.
pub fn lines(found: &[InUse]) -> String {
    let line = |f: &InUse| format!("\n{}: {}", label(f.kind), short(&f.apps.join(", ")));
    found.iter().map(line).collect()
}

fn short(text: &str) -> String {
    const MOST: usize = 26;
    let mut out = String::new();
    let mut units = 0;
    for c in text.chars() {
        units += c.len_utf16();
        if units > MOST {
            out.pop();
            return format!("{}…", out.trim_end_matches([' ', ',']));
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn using(kind: Kind, app: &str) -> InUse {
        InUse {
            kind,
            apps: vec![app.into()],
        }
    }

    #[test]
    fn each_kind_has_its_color() {
        assert_eq!(colors(&[]), [None; 3]);
        let two = [using(Kind::Screen, "a"), using(Kind::Microphone, "b")];
        assert_eq!(
            colors(&two),
            [Some([48, 209, 88]), None, Some([50, 155, 255])]
        );
    }

    #[test]
    fn all_three_fit_in_a_tooltip() {
        assert_eq!(lines(&[using(Kind::Camera, "Zoom")]), "\nCamera: Zoom");
        let long = "Some app with a long name 😀😀😀, another";
        let all = [Kind::Microphone, Kind::Camera, Kind::Screen].map(|k| using(k, long));
        let tip = format!("Keystone{}", lines(&all));
        assert!(tip.encode_utf16().count() <= 127, "{tip}");
        assert_eq!(tip.matches('…').count(), 3);
    }
}
