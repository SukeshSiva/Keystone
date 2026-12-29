//! A big name at the bottom of a screen, to show which monitor is which. The mouse
//! goes through it. Lives on the thread of the test screens.

use crate::ipc::wide;
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone)]
pub struct Badge {
    pub name: String,
    /// Where on the screen it is, such as `Left screen`.
    pub side: String,
    pub area: RECT,
}

impl PartialEq for Badge {
    fn eq(&self, o: &Self) -> bool {
        let at = |b: &Self| (b.area.left, b.area.top, b.area.right, b.area.bottom);
        self.name == o.name && self.side == o.side && at(self) == at(o)
    }
}

thread_local!(static SHOWN: RefCell<Vec<(HWND, Badge)>> = const { RefCell::new(Vec::new()) });

/// Shows these and no others.
pub fn sync(wanted: &[Badge]) {
    let mut now = SHOWN.with(|s| std::mem::take(&mut *s.borrow_mut()));
    now.retain(|(hwnd, b)| {
        let keep = wanted.contains(b);
        if !keep {
            unsafe { DestroyWindow(*hwnd) };
        }
        keep
    });
    let mut fresh = Vec::new();
    for b in wanted {
        if !now.iter().any(|(_, n)| n == b) {
            let hwnd = create(b);
            if !hwnd.is_null() {
                now.push((hwnd, b.clone()));
                fresh.push(hwnd);
            }
        }
    }
    // Painting needs the list, so they appear after it is back.
    let all: Vec<HWND> = now.iter().map(|(h, _)| *h).collect();
    SHOWN.with(|s| *s.borrow_mut() = now);
    unsafe {
        for h in all {
            // Test screens may have come up over it.
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, flags);
        }
        for h in fresh {
            UpdateWindow(h);
        }
    }
}

fn create(b: &Badge) -> HWND {
    unsafe {
        let class = wide("KeystoneRs_Badge_v1");
        let module = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc); // Fails harmlessly after the first time.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            wide("Keystone monitor name").as_ptr(),
            WS_POPUP,
            b.area.left,
            b.area.top,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            module,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return hwnd;
        }
        SetLayeredWindowAttributes(hwnd, 0, 235, LWA_ALPHA);
        let scale = scale(hwnd);
        let dc = GetDC(hwnd);
        let wide = width(dc, &b.name, scale(30), 600).max(width(dc, &b.side, scale(15), 400));
        ReleaseDC(hwnd, dc);
        let room = b.area.right - b.area.left;
        let size = ((wide + scale(56)).min(room), scale(84));
        let left = b.area.left + (room - size.0) / 2;
        let top = b.area.bottom - size.1 - scale(48);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            left,
            top,
            size.0,
            size.1,
            SWP_NOACTIVATE,
        );
        let round = scale(20);
        // Windows owns the region from here.
        let region = CreateRoundRectRgn(0, 0, size.0 + 1, size.1 + 1, round, round);
        SetWindowRgn(hwnd, region, 0);
        hwnd
    }
}

fn scale(hwnd: HWND) -> impl Fn(i32) -> i32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    move |v| v * dpi / 96
}

unsafe fn font(height: i32, weight: i32) -> HFONT {
    let mut face = [0u16; 32];
    for (d, s) in face.iter_mut().zip("Segoe UI".encode_utf16()) {
        *d = s;
    }
    CreateFontIndirectW(&LOGFONTW {
        lfHeight: -height,
        lfWeight: weight,
        lfQuality: CLEARTYPE_QUALITY,
        lfFaceName: face,
        ..std::mem::zeroed()
    })
}

unsafe fn width(dc: HDC, text: &str, height: i32, weight: i32) -> i32 {
    let font = font(height, weight);
    let old = SelectObject(dc, font);
    let mut r: RECT = std::mem::zeroed();
    let flags = DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT;
    DrawTextW(dc, wide(text).as_mut_ptr(), -1, &mut r, flags);
    SelectObject(dc, old);
    DeleteObject(font);
    r.right
}

unsafe fn paint(hwnd: HWND, dc: HDC, b: &Badge) {
    let scale = scale(hwnd);
    let mut all: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut all);
    let back = CreateSolidBrush(0x00201E1E);
    FillRect(dc, &all, back);
    DeleteObject(back);
    SetBkMode(dc, TRANSPARENT as i32);
    let lines = [
        (&b.name, 30, 600, 0x00FFFFFF, 10, 50),
        (&b.side, 15, 400, 0x00C8C8C8, 50, 74),
    ];
    for (text, height, weight, color, top, bottom) in lines {
        let font = font(scale(height), weight);
        let old = SelectObject(dc, font);
        SetTextColor(dc, color);
        let mut r = RECT {
            left: scale(12),
            top: scale(top),
            right: all.right - scale(12),
            bottom: scale(bottom),
        };
        let flags = DT_SINGLELINE | DT_NOPREFIX | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS;
        DrawTextW(dc, wide(text).as_mut_ptr(), -1, &mut r, flags);
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            SHOWN.with(|s| {
                if let Some((_, b)) = s.borrow().iter().find(|(h, _)| *h == hwnd) {
                    paint(hwnd, dc, b);
                }
            });
            EndPaint(hwnd, &ps);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}
