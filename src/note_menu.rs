//! The right-click menu of a note on the desktop. Windows' own menus can't look like
//! Keystone, so this is a small window of its own.

use crate::glass;
use crate::ipc::wide;
use crate::note_format::{Choice, Item, MENU};
use crate::notes::{make_font, rgb};
use std::cell::Cell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW, GetStockObject, InvalidateRect,
    MonitorFromPoint, RoundRect, SelectObject, SetBkMode, SetTextColor, BLACK_BRUSH, DT_CENTER,
    DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, NULL_PEN, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "KeystoneRs_NoteMenu_v1";
const WIDTH: i32 = 218;
const ROW: i32 = 30;
const GAP: i32 = 9;
const EDGE: i32 = 5;

/// What can't be done at the moment is dimmed.
#[derive(Clone, Copy)]
pub struct Can {
    pub copy: bool,
    pub paste: bool,
}

impl Can {
    fn choose(&self, choice: Choice) -> bool {
        match choice {
            Choice::Cut | Choice::Copy => self.copy,
            Choice::Paste => self.paste,
            Choice::Format(_) => true,
        }
    }
}

#[derive(Clone, Copy)]
struct Look {
    can: Can,
    hover: Option<usize>,
    dpi: i32,
}

thread_local! {
    /// There is never more than one menu.
    static LOOK: Cell<Option<Look>> = const { Cell::new(None) };
}

fn items() -> impl Iterator<Item = &'static Item> {
    MENU.iter().flat_map(|group| group.iter())
}

/// Where each item starts, and the height of the menu, at 100 %.
fn rows() -> (Vec<i32>, i32) {
    let (mut tops, mut y) = (Vec::new(), EDGE);
    for (i, group) in MENU.iter().enumerate() {
        y += if i > 0 { GAP } else { 0 };
        for _ in group.iter() {
            tops.push(y);
            y += ROW;
        }
    }
    (tops, y + EDGE)
}

fn px(v: i32, dpi: i32) -> i32 {
    (v * dpi + 48) / 96
}

fn item_at(x: i32, y: i32, dpi: i32) -> Option<usize> {
    let inside = |top: &i32| (px(*top, dpi)..px(*top + ROW, dpi)).contains(&y);
    let row = rows().0.iter().position(inside);
    row.filter(|_| (0..px(WIDTH, dpi)).contains(&x))
}

/// The next item that can be chosen, going around at the ends.
fn next(from: Option<usize>, down: bool, can: Can) -> Option<usize> {
    let count = items().count();
    let step = if down { 1 } else { count - 1 };
    let mut at = from.unwrap_or(if down { count - 1 } else { 0 });
    for _ in 0..count {
        at = (at + step) % count;
        if items().nth(at).is_some_and(|i| can.choose(i.choice)) {
            return Some(at);
        }
    }
    None
}

/// Shows the menu at a point of the screen until something is chosen or clicked elsewhere.
pub unsafe fn ask(owner: HWND, at: POINT, can: Can) -> Option<Choice> {
    if LOOK.get().is_some() {
        return None;
    }
    let class = wide(CLASS);
    let wc = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(menu_proc),
        hInstance: GetModuleHandleW(std::ptr::null()),
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);
    let dpi = GetDpiForWindow(owner).max(96) as i32;
    let (w, h) = (px(WIDTH, dpi), px(rows().1, dpi));
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info);
    let area = info.rcWork;
    let x = at.x.min(area.right - w).max(area.left);
    let y = at.y.min(area.bottom - h).max(area.top);
    LOOK.set(Some(Look {
        can,
        hover: None,
        dpi,
    }));
    let menu = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        class.as_ptr(),
        wide("Keystone note menu").as_ptr(),
        WS_POPUP,
        x,
        y,
        w,
        h,
        owner,
        std::ptr::null_mut(),
        wc.hInstance,
        std::ptr::null(),
    );
    if menu.is_null() {
        LOOK.set(None);
        return None;
    }
    glass::frost(menu, [28, 28, 31], 225);
    ShowWindow(menu, SW_SHOWNOACTIVATE);
    let chosen = wait(menu, owner, can, dpi);
    if GetCapture() == menu {
        ReleaseCapture();
    }
    DestroyWindow(menu);
    LOOK.set(None);
    chosen.and_then(|i| items().nth(i)).map(|i| i.choice)
}

/// Handles the messages of the thread while the menu is open, as Windows' menus do.
unsafe fn wait(menu: HWND, owner: HWND, can: Can, dpi: i32) -> Option<usize> {
    const TIMER: usize = 1;
    let front = GetForegroundWindow();
    SetCapture(menu);
    // Clicks in other apps don't arrive here, but they put another window in front.
    SetTimer(menu, TIMER, 60, None);
    let hover = |to: Option<usize>| {
        if let Some(look) = LOOK.get().filter(|l| l.hover != to) {
            LOOK.set(Some(Look { hover: to, ..look }));
            InvalidateRect(menu, std::ptr::null(), 0);
        }
    };
    let mut msg: MSG = std::mem::zeroed();
    loop {
        match GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) {
            0 => {
                PostQuitMessage(msg.wParam as i32);
                return None;
            }
            -1 => return None,
            _ => {}
        }
        if IsWindow(menu) == 0 || IsWindow(owner) == 0 {
            return None;
        }
        let under = || {
            let (x, y) = (msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32);
            let usable = |i: &usize| items().nth(*i).is_some_and(|i| can.choose(i.choice));
            item_at(x, y, dpi).filter(usable)
        };
        let is_menu = msg.hwnd == menu;
        match msg.message {
            WM_MOUSEMOVE if is_menu => hover(under()),
            WM_LBUTTONUP | WM_RBUTTONUP if is_menu => {
                if let Some(i) = under() {
                    return Some(i);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if is_menu => {
                let (x, y) = (msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32);
                let (w, h) = (px(WIDTH, dpi), px(rows().1, dpi));
                if !(0..w).contains(&x) || !(0..h).contains(&y) {
                    return None;
                }
            }
            WM_MOUSEWHEEL => {}
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let at = LOOK.get().and_then(|l| l.hover);
                match msg.wParam as u16 {
                    VK_DOWN => hover(next(at, true, can)),
                    VK_UP => hover(next(at, false, can)),
                    VK_RETURN | VK_SPACE if at.is_some() => return at,
                    VK_RETURN | VK_SPACE => {}
                    VK_ESCAPE => return None,
                    // Any other key is for the note again. Its text comes with it.
                    0x10..=0x12 | 0x5B | 0x5C => {}
                    _ => {
                        PostMessageW(msg.hwnd, msg.message, msg.wParam, msg.lParam);
                        return None;
                    }
                }
            }
            WM_TIMER if is_menu => {
                if GetForegroundWindow() != front || GetCapture() != menu {
                    return None;
                }
            }
            _ => {
                DispatchMessageW(&msg);
            }
        }
    }
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            // Drawn in the background first, so it doesn't flicker.
            let back = CreateCompatibleDC(dc);
            let bitmap = CreateCompatibleBitmap(dc, rc.right, rc.bottom);
            let old = SelectObject(back, bitmap as _);
            if let Some(look) = LOOK.get() {
                draw(back, rc, look);
            }
            BitBlt(dc, 0, 0, rc.right, rc.bottom, back, 0, 0, SRCCOPY);
            SelectObject(back, old);
            DeleteObject(bitmap as _);
            DeleteDC(back);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Black is clear on the glass, and other colors are added to it.
unsafe fn draw(dc: HDC, rc: RECT, look: Look) {
    let dp = |v: i32| px(v, look.dpi);
    let fill = |r: RECT, c: [u8; 3]| {
        let brush = CreateSolidBrush(rgb(c));
        FillRect(dc, &r, brush);
        DeleteObject(brush as _);
    };
    let text = |r: RECT, text: &str, c: [u8; 3], how: u32| {
        SetTextColor(dc, rgb(c));
        let (text, mut r) = (wide(text), r);
        let how = how | DT_VCENTER | DT_SINGLELINE;
        DrawTextW(dc, text.as_ptr(), -1, &mut r, how);
    };
    FillRect(dc, &rc, GetStockObject(BLACK_BRUSH) as HBRUSH);
    SetBkMode(dc, TRANSPARENT as i32);
    let label = make_font("Segoe UI", dp(14));
    let small = make_font("Segoe UI", dp(12));
    let icons = make_font("Segoe Fluent Icons", dp(15));
    let old = SelectObject(dc, label as _);
    let (tops, _) = rows();
    let mut i = 0;
    for (n, group) in MENU.iter().enumerate() {
        if n > 0 {
            let y = dp(tops[i] - GAP / 2 - 1);
            let line = RECT {
                left: dp(12),
                top: y,
                right: rc.right - dp(12),
                bottom: y + 1,
            };
            fill(line, [48, 48, 52]);
        }
        for item in group.iter() {
            let row = RECT {
                left: dp(EDGE),
                top: dp(tops[i]),
                right: rc.right - dp(EDGE),
                bottom: dp(tops[i] + ROW),
            };
            if look.hover == Some(i) {
                let brush = CreateSolidBrush(rgb([46, 46, 50]));
                let before = SelectObject(dc, brush as _);
                let pen = SelectObject(dc, GetStockObject(NULL_PEN));
                let round = dp(10);
                RoundRect(dc, row.left, row.top, row.right, row.bottom, round, round);
                SelectObject(dc, pen);
                SelectObject(dc, before);
                DeleteObject(brush as _);
            }
            let (strong, weak) = match look.can.choose(item.choice) {
                true => ([240, 240, 242], [164, 164, 172]),
                false => ([92, 92, 98], [70, 70, 75]),
            };
            let is_icon = item.icon.chars().all(|c| c > '\u{E000}');
            SelectObject(dc, if is_icon { icons } else { small } as _);
            let icon = RECT {
                right: dp(38),
                ..row
            };
            text(icon, item.icon, weak, DT_CENTER);
            SelectObject(dc, label as _);
            let name = RECT {
                left: dp(44),
                ..row
            };
            text(name, item.label, strong, DT_LEFT);
            SelectObject(dc, small as _);
            let keys = RECT {
                right: rc.right - dp(14),
                ..row
            };
            text(keys, item.keys, weak, DT_RIGHT);
            i += 1;
        }
    }
    SelectObject(dc, old);
    for font in [label, small, icons] {
        DeleteObject(font as _);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::note_format::Format;

    const ALL: Can = Can {
        copy: true,
        paste: true,
    };

    #[test]
    fn keys_skip_what_cannot_be_chosen() {
        let none = Can {
            copy: false,
            paste: false,
        };
        assert_eq!(next(None, true, ALL), Some(0));
        assert_eq!(next(None, true, none), Some(3));
        assert_eq!(next(Some(3), false, none), Some(12));
        assert_eq!(next(Some(12), true, ALL), Some(0));
    }

    #[test]
    fn the_mouse_finds_each_item() {
        for dpi in [96, 120, 192] {
            for (i, top) in rows().0.iter().enumerate() {
                assert_eq!(item_at(px(50, dpi), px(top + ROW / 2, dpi), dpi), Some(i));
            }
            assert_eq!(item_at(px(50, dpi), px(EDGE + 3 * ROW + 4, dpi), dpi), None);
            assert_eq!(item_at(px(WIDTH, dpi) + 1, px(20, dpi), dpi), None);
        }
    }

    /// Sends these messages to the menu that this thread is about to open.
    pub unsafe fn send(messages: &'static [(u32, usize, i32, i32)]) -> std::thread::JoinHandle<()> {
        let thread = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        std::thread::spawn(move || {
            unsafe extern "system" fn find(hwnd: HWND, out: LPARAM) -> i32 {
                let mut name = [0u16; 64];
                let len = GetClassNameW(hwnd, name.as_mut_ptr(), 64) as usize;
                if String::from_utf16_lossy(&name[..len]) == CLASS {
                    *(out as *mut usize) = hwnd as usize;
                }
                1
            }
            let mut menu = 0usize;
            while menu == 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                EnumThreadWindows(thread, Some(find), &mut menu as *mut _ as LPARAM);
            }
            for (msg, wp, x, y) in messages {
                let at = (y << 16 | (x & 0xFFFF)) as LPARAM;
                PostMessageW(menu as HWND, *msg, *wp, at);
            }
        })
    }

    /// Opens it, sends these messages to it, and tells what was chosen.
    unsafe fn answer(messages: &'static [(u32, usize, i32, i32)]) -> Option<Choice> {
        let owner = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            10,
            10,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        let sender = send(messages);
        let chosen = ask(owner, POINT { x: 300, y: 300 }, ALL);
        sender.join().unwrap();
        DestroyWindow(owner);
        chosen
    }

    #[test]
    fn it_answers_to_keys_and_clicks() {
        const DOWN: (u32, usize, i32, i32) = (WM_KEYDOWN, VK_DOWN as usize, 0, 0);
        const ENTER: (u32, usize, i32, i32) = (WM_KEYDOWN, VK_RETURN as usize, 0, 0);
        const ESCAPE: (u32, usize, i32, i32) = (WM_KEYDOWN, VK_ESCAPE as usize, 0, 0);
        unsafe {
            assert_eq!(answer(&[DOWN, DOWN, ENTER]), Some(Choice::Copy));
            assert_eq!(answer(&[ENTER, ESCAPE]), None);
            // The first item is at the top at any scale.
            assert_eq!(answer(&[(WM_LBUTTONUP, 0, 40, 20)]), Some(Choice::Cut));
            assert_eq!(answer(&[(WM_LBUTTONDOWN, 0, -5, 20)]), None);
            let up = answer(&[(WM_KEYDOWN, VK_UP as usize, 0, 0), ENTER]);
            assert_eq!(up, Some(Choice::Format(Format::Highlight)));
        }
    }

    /// Draws it to a file, also while the screens are off:
    /// `KEYSTONE_LOOK=file.bmp cargo test zz_menu_look -- --ignored`
    #[test]
    #[ignore]
    fn zz_menu_look() {
        use windows_sys::Win32::Graphics::Gdi::*;
        unsafe {
            let dpi = 192;
            let (w, h) = (px(WIDTH, dpi), px(rows().1, dpi));
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: 40,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let no = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, no, 0);
            SelectObject(dc, bitmap as _);
            let rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let can = Can {
                copy: true,
                paste: false,
            };
            draw(
                dc,
                rc,
                Look {
                    can,
                    hover: Some(3),
                    dpi,
                },
            );
            GdiFlush();
            // On the color of the glass.
            let bits = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            let shown = bits.iter().map(|b| b.saturating_add(30));
            let mut file = b"BM".to_vec();
            for n in [54 + bits.len() as i32, 0, 54, 40, w, -h, 1 | 32 << 16] {
                file.extend(n.to_le_bytes());
            }
            file.extend([0; 24]);
            file.extend(shown);
            std::fs::write(std::env::var("KEYSTONE_LOOK").unwrap(), file).unwrap();
        }
    }
}
