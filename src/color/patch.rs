//! The windows that show a test screen on each monitor. They live on their own thread,
//! so drawing a big picture never holds up the sliders.

use super::badge::{self, Badge};
use super::engine::{self, M3, V3};
use super::screens::{self, Screen};
use crate::ipc::wide;
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub area: RECT,
    /// The part of the correction that the live curves can't do.
    pub mix: M3,
}

#[derive(Clone, Default)]
pub struct Show {
    pub screen: Option<Screen>,
    pub targets: Vec<Target>,
    /// Off while the user takes an undisturbed look.
    /// What the keys and the mouse do, or nothing for an undisturbed look.
    pub caption: Option<&'static str>,
    /// Goes up when the user picks a screen, which brings it to the front again.
    pub picked: u32,
    /// The names to show on the monitors.
    pub badges: Vec<Badge>,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Close,
    Step(i32),
    /// The uncorrected color of the spot that was clicked.
    Pick(V3),
}

struct Window {
    hwnd: HWND,
    target: Target,
    screen: String,
    /// The picture before correction, and as shown.
    base: Vec<u32>,
    shown: Vec<u32>,
    size: (usize, usize),
    caption: Option<String>,
    /// Whether it has to come to the front.
    raise: bool,
}

struct State {
    windows: Vec<Window>,
    picked: u32,
    send: Sender<Event>,
    wake: Box<dyn Fn()>,
}

thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

const SYNC: u32 = WM_APP + 1;

pub struct Patches {
    wanted: Arc<Mutex<Show>>,
    thread: u32,
    pub events: Receiver<Event>,
}

impl Patches {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let wanted = Arc::new(Mutex::new(Show::default()));
        let (send, events) = std::sync::mpsc::channel();
        let (ready, started) = std::sync::mpsc::channel();
        let theirs = wanted.clone();
        std::thread::spawn(move || unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Makes the message queue, so that nothing posted to it is lost.
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            STATE.with(|s| {
                *s.borrow_mut() = Some(State {
                    windows: Vec::new(),
                    picked: 0,
                    send,
                    wake: Box::new(wake),
                })
            });
            let _ = ready.send(GetCurrentThreadId());
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.hwnd.is_null() && msg.message == SYNC {
                    // Only the newest wish is worth drawing.
                    while PeekMessageW(&mut msg, -1isize as HWND, SYNC, SYNC, PM_REMOVE) != 0 {}
                    let show = theirs.lock().unwrap().clone();
                    sync(&show);
                    badge::sync(&show.badges);
                } else {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
        Self {
            wanted,
            thread: started.recv().unwrap_or(0),
            events,
        }
    }

    pub fn show(&self, show: Show) {
        *self.wanted.lock().unwrap() = show;
        unsafe { PostThreadMessageW(self.thread, SYNC, 0, 0) };
    }
}

impl Drop for Patches {
    fn drop(&mut self) {
        self.show(Show::default());
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
    }
}

fn same_area(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

fn sync(show: &Show) {
    let Some(mut st) = STATE.with(|s| s.borrow_mut().take()) else {
        return;
    };
    let wanted: &[Target] = match &show.screen {
        Some(_) => &show.targets,
        None => &[],
    };
    let again = std::mem::replace(&mut st.picked, show.picked) != show.picked;
    let mut gone = Vec::new();
    st.windows.retain(|w| {
        let keep = wanted
            .iter()
            .any(|t| t.id == w.target.id && same_area(&t.area, &w.target.area));
        if !keep {
            gone.push(w.hwnd);
        }
        keep
    });
    if let Some(screen) = &show.screen {
        for t in wanted {
            let i = match st.windows.iter().position(|w| w.target.id == t.id) {
                Some(i) => i,
                None => {
                    let hwnd = create(&t.area);
                    if hwnd.is_null() {
                        continue;
                    }
                    st.windows.push(Window {
                        hwnd,
                        target: t.clone(),
                        screen: String::new(),
                        base: Vec::new(),
                        shown: Vec::new(),
                        size: (0, 0),
                        caption: None,
                        raise: true,
                    });
                    st.windows.len() - 1
                }
            };
            let w = &mut st.windows[i];
            w.raise |= again || w.screen != screen.name;
            draw(w, screen, t, show.caption);
        }
    }
    // Windows send messages while they appear or go, which need the state back.
    let shown: Vec<(HWND, bool)> = st
        .windows
        .iter_mut()
        .map(|w| (w.hwnd, std::mem::take(&mut w.raise)))
        .collect();
    STATE.with(|s| *s.borrow_mut() = Some(st));
    unsafe {
        gone.into_iter().for_each(|h| {
            DestroyWindow(h);
        });
        for (h, raise) in shown {
            if raise {
                // Other windows may have come over it on one of the monitors. Windows
                // refuses a plain move to the top while another app is in use.
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, flags);
                SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
            }
            InvalidateRect(h, std::ptr::null(), 0);
            UpdateWindow(h);
        }
    }
}

/// Brings the pixels up to date, doing as little as possible.
fn draw(w: &mut Window, screen: &Screen, t: &Target, caption: Option<&str>) {
    let size = (
        (t.area.right - t.area.left).max(1) as usize,
        (t.area.bottom - t.area.top).max(1) as usize,
    );
    let fresh = w.screen != screen.name || w.size != size;
    if fresh {
        w.base = screen
            .pixels(size.0, size.1)
            .unwrap_or_else(|| vec![0x404040; size.0 * size.1]);
        w.size = size;
        w.screen = screen.name.clone();
    }
    if fresh || w.target.mix != t.mix {
        w.shown = corrected(&w.base, size.0, &t.mix);
    }
    w.target = t.clone();
    w.caption = caption.map(|c| format!("{}   ·   {}   ·   {c}", t.name, screen.name));
}

fn corrected(base: &[u32], width: usize, m: &M3) -> Vec<u32> {
    static DECODE: OnceLock<Vec<f32>> = OnceLock::new();
    static ENCODE: OnceLock<Vec<u8>> = OnceLock::new();
    let mut out = base.to_vec();
    if *m == engine::IDENTITY {
        return out;
    }
    let decode = DECODE.get_or_init(|| {
        (0..256)
            .map(|i| engine::decode(i as f64 / 255.0) as f32)
            .collect()
    });
    let encode = ENCODE.get_or_init(|| {
        (0..=65535)
            .map(|i| (engine::encode(i as f64 / 65535.0) * 255.0).round() as u8)
            .collect()
    });
    let m = m.map(|r| r.map(|v| v as f32));
    screens::rows(&mut out, width, |_, row| {
        // Neighbors are often the same color.
        let (mut last, mut result) = (u32::MAX, 0);
        for p in row {
            if *p != last {
                last = *p;
                let c = [16, 8, 0].map(|s| decode[(last >> s & 255) as usize]);
                result = m.iter().fold(0, |o, r| {
                    let v = r[0] * c[0] + r[1] * c[1] + r[2] * c[2];
                    let i = (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as usize;
                    o << 8 | encode[i] as u32
                });
            }
            *p = result;
        }
    });
    out
}

fn create(area: &RECT) -> HWND {
    unsafe {
        let class = wide("KeystoneRs_TestScreen_v1");
        let module = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc); // Fails harmlessly after the first time.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("Keystone test screen").as_ptr(),
            WS_POPUP,
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            module,
            std::ptr::null(),
        )
    }
}

fn emit(e: Event) {
    STATE.with(|s| {
        if let Some(st) = &*s.borrow() {
            let _ = st.send.send(e);
            (st.wake)();
        }
    });
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            STATE.with(|s| {
                if let Some(st) = &*s.borrow() {
                    if let Some(win) = st.windows.iter().find(|w| w.hwnd == hwnd) {
                        paint(dc, win);
                    }
                }
            });
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_KEYDOWN => match w as u16 {
            VK_ESCAPE => emit(Event::Close),
            VK_NEXT | VK_RIGHT => emit(Event::Step(1)),
            VK_PRIOR | VK_LEFT => emit(Event::Step(-1)),
            _ => {}
        },
        WM_RBUTTONUP | WM_CLOSE => {
            emit(Event::Close);
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = ((l & 0xFFFF) as usize, (l >> 16 & 0xFFFF) as usize);
            let color = STATE.with(|s| {
                let s = s.borrow();
                let win = s.as_ref()?.windows.iter().find(|w| w.hwnd == hwnd)?;
                let i = y.checked_mul(win.size.0)?.checked_add(x)?;
                win.base.get(i).copied()
            });
            if let Some(c) = color {
                emit(Event::Pick(screens::unpack(c)));
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}

unsafe fn paint(dc: HDC, w: &Window) {
    let (width, height) = (w.size.0 as i32, w.size.1 as i32);
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        ..std::mem::zeroed()
    };
    SetDIBitsToDevice(
        dc,
        0,
        0,
        width as u32,
        height as u32,
        0,
        0,
        0,
        height as u32,
        w.shown.as_ptr() as _,
        &info,
        DIB_RGB_COLORS,
    );
    let Some(text) = &w.caption else {
        return;
    };
    let scale = |v: i32| v * GetDpiForWindow(w.hwnd).max(96) as i32 / 96;
    let mut face = [0u16; 32];
    for (d, s) in face.iter_mut().zip("Segoe UI".encode_utf16()) {
        *d = s;
    }
    let font = CreateFontIndirectW(&LOGFONTW {
        lfHeight: -scale(13),
        lfWeight: 400,
        lfQuality: CLEARTYPE_QUALITY,
        lfFaceName: face,
        ..std::mem::zeroed()
    });
    let old = SelectObject(dc, font);
    let mut text = wide(text);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: width - scale(56),
        bottom: 0,
    };
    let flags = DT_WORDBREAK | DT_NOPREFIX;
    DrawTextW(dc, text.as_mut_ptr(), -1, &mut r, flags | DT_CALCRECT);
    let (left, bottom) = (scale(16), height - scale(16));
    let back = RECT {
        left,
        top: bottom - r.bottom - scale(12),
        right: left + r.right + scale(24),
        bottom,
    };
    FillRect(dc, &back, GetStockObject(BLACK_BRUSH));
    let mut inner = RECT {
        left: back.left + scale(12),
        top: back.top + scale(6),
        right: back.right - scale(8),
        bottom: back.bottom,
    };
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, 0x00C8C8C8);
    DrawTextW(dc, text.as_mut_ptr(), -1, &mut inner, flags);
    SelectObject(dc, old);
    DeleteObject(font);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correction_matches_the_engine() {
        let s = engine::set_all(&[(engine::SATURATION, 60.0), (engine::BAND, 40.0)]);
        let m = engine::matrix(&s, None);
        let base = [0xFF8020, 0xFF8020, 0x204060, 0xFFFFFF, 0x000000, 0x808080];
        let out = corrected(&base, 3, &m);
        for (b, o) in base.iter().zip(&out) {
            let exact = engine::apply(&m, screens::unpack(*b).map(engine::decode));
            for (got, want) in screens::unpack(*o).into_iter().zip(exact) {
                assert!(
                    (got - engine::encode(want)).abs() < 0.004,
                    "{b:06X} {o:06X}"
                );
            }
        }
        assert_eq!(out[3..], base[3..], "grays must not move");
        assert_eq!(corrected(&base, 3, &engine::IDENTITY), base);
    }
}
