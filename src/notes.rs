//! Sticky notes. Each open note is a small native window owned by the tray
//! process, which is the only writer of `notes.json`. The widget panel only reads
//! the file and asks the tray process for changes.
//!
//! `STORE` is never borrowed across a Win32 call that can send messages back to
//! `note_proc`, since that would re-enter the borrow.

use crate::config::AppConfig;
use crate::glass;
use crate::ipc::wide;
use crate::note_files;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW,
    GetStockObject, InvalidateRect, MonitorFromPoint, MonitorFromRect, ScreenToClient,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, ANTIALIASED_QUALITY, BLACK_BRUSH, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::EM_SETSEL;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: u32,
    pub text: String,
    pub color: usize,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub open: bool,
    pub pinned: bool,
    pub archived: bool,
    pub updated: u64,
    /// Its Markdown file, relative to the notes folder.
    pub file: String,
    /// Hash of the text that file had when it was last read or written.
    pub synced: u64,
}

/// Glass tint, text and button colours, as RGB. GDI doesn't write alpha, so on glass
/// black is clear and other colours are added to the blur: light text on a dark
/// tint is what stays readable.
pub const PALETTE: [([u8; 3], [u8; 3], [u8; 3]); 6] = [
    ([66, 53, 14], [255, 246, 214], [196, 178, 122]),
    ([70, 30, 46], [255, 232, 240], [206, 156, 176]),
    ([20, 46, 74], [228, 242, 255], [140, 174, 208]),
    ([22, 56, 36], [226, 250, 232], [136, 188, 152]),
    ([50, 38, 82], [240, 234, 255], [172, 158, 212]),
    ([30, 30, 33], [244, 244, 246], [166, 166, 174]),
];

/// New notes are gray.
const DEFAULT_COLOR: usize = 5;

/// How much of the tint covers the blur. High enough to read over a white window.
const TINT: u8 = 196;

pub fn path() -> PathBuf {
    AppConfig::config_dir().join("notes.json")
}

/// Notes as last saved. `None` means that the file exists but can't be used.
pub fn read() -> Option<Vec<Note>> {
    match std::fs::read_to_string(path()) {
        Ok(raw) => serde_json::from_str(&raw).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

struct Win {
    hwnd: usize,
    edit: usize,
    font: usize,
    icons: usize,
}

#[derive(Default)]
struct Store {
    notes: Vec<Note>,
    wins: HashMap<u32, Win>,
    confirm_delete: Option<u32>,
    dirty: bool,
    folder: Option<PathBuf>,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store::default());
}

const CLASS: &str = "KeystoneRs_Note_v1";
const TIMER_SAVE: usize = 1;
const TIMER_CONFIRM: usize = 2;
const TIMER_FILE: usize = 3;
const HEADER: i32 = 34;
const BUTTON: i32 = 32;

/// What the panel can ask for with `Messages::note_cmd`.
pub const CMD_DELETE: isize = 1;
pub const CMD_ARCHIVE: isize = 2;
pub const CMD_RESTORE: isize = 3;
/// Take it off the desktop, but keep it.
pub const CMD_PUT_AWAY: isize = 4;
/// The notes folder was changed.
pub const CMD_FOLDER: isize = 5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    New,
    Color,
    Pin,
    Archive,
    Delete,
    Close,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn rgb(c: [u8; 3]) -> u32 {
    c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16
}

fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    STORE.with(|s| f(&mut s.borrow_mut()))
}

fn with_note<R>(id: u32, f: impl FnOnce(&mut Note) -> R) -> Option<R> {
    with(|s| s.notes.iter_mut().find(|n| n.id == id).map(f))
}

fn dp(hwnd: HWND, v: i32) -> i32 {
    v * unsafe { GetDpiForWindow(hwnd) }.max(96) as i32 / 96
}

/// Loads the notes and reopens those that were on the desktop.
pub fn init() {
    unsafe {
        let class = wide(CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(note_proc),
            hInstance: GetModuleHandleW(std::ptr::null()),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
    }
    let notes = read().unwrap_or_else(|| {
        // Keep an unreadable file rather than overwrite it on the next save.
        let bad = path().with_file_name(format!("notes.unreadable-{}.json", now()));
        let _ = std::fs::rename(path(), &bad);
        AppConfig::log(&format!(
            "notes.json couldn't be read, kept as {}",
            bad.display()
        ));
        Vec::new()
    });
    let open: Vec<u32> = notes.iter().filter(|n| n.open).map(|n| n.id).collect();
    with(|s| {
        s.notes = notes;
        s.folder = note_files::folder();
    });
    sync_all();
    for id in open {
        show(id, false);
    }
}

pub fn flush() {
    let data = with(|s| {
        if !std::mem::take(&mut s.dirty) {
            return None;
        }
        serde_json::to_string_pretty(&s.notes).ok()
    });
    let Some(data) = data else { return };
    let tmp = path().with_extension("json.tmp");
    let saved = std::fs::create_dir_all(AppConfig::config_dir())
        .and_then(|_| std::fs::write(&tmp, data))
        .and_then(|_| std::fs::rename(&tmp, path()));
    if let Err(e) = saved {
        with(|s| s.dirty = true);
        AppConfig::log(&format!("Saving notes failed: {e}"));
    }
}

/// Brings one note's file up to date.
fn sync(id: u32) {
    let synced = with(|s| {
        let folder = s.folder.clone()?;
        let n = s.notes.iter_mut().find(|n| n.id == id)?;
        let before = (n.file.clone(), n.synced);
        let result = note_files::sync(n, &folder);
        s.dirty |= before != (n.file.clone(), n.synced);
        let edit = s.wins.get(&id).map(|w| w.edit);
        Some((result, n.text.clone(), edit))
    });
    match synced {
        Some((Ok(true), text, Some(edit))) => unsafe {
            // Edited elsewhere while it is on the desktop.
            SetWindowTextW(edit as HWND, wide(&text.replace('\n', "\r\n")).as_ptr());
        },
        Some((Err(e), ..)) => AppConfig::log(&format!("Saving a note file failed: {e}")),
        _ => {}
    }
    flush();
}

pub fn sync_all() {
    let ids: Vec<u32> = with(|s| s.notes.iter().map(|n| n.id).collect());
    for id in ids {
        sync(id);
    }
    flush();
}

pub fn command(id: u32, cmd: isize) {
    match cmd {
        CMD_DELETE => remove(id),
        CMD_ARCHIVE => archive(id, true),
        CMD_RESTORE => archive(id, false),
        CMD_PUT_AWAY => put_away(id),
        CMD_FOLDER => {
            let new = note_files::folder();
            with(|s| {
                if let (Some(from), Some(to)) = (&s.folder, &new) {
                    if from != to {
                        for n in &mut s.notes {
                            note_files::relocate(n, from, to);
                        }
                        s.dirty = true;
                    }
                }
                s.folder = new;
            });
            sync_all();
        }
        _ => {}
    }
}

fn close_window(id: u32) {
    if let Some(hwnd) = with(|s| s.wins.get(&id).map(|w| w.hwnd as HWND)) {
        unsafe { DestroyWindow(hwnd) };
    }
}

/// Deletes a note for good; its file goes to the Recycle Bin.
fn remove(id: u32) {
    let file = with(|s| {
        s.confirm_delete = s.confirm_delete.filter(|&c| c != id);
        let i = s.notes.iter().position(|n| n.id == id)?;
        let n = s.notes.remove(i);
        s.dirty = true;
        let folder = s.folder.as_ref()?;
        (!n.file.is_empty()).then(|| folder.join(&n.file))
    });
    close_window(id);
    flush();
    if let Some(file) = file {
        note_files::recycle(&file);
    }
}

fn archive(id: u32, archived: bool) {
    with_note(id, |n| {
        n.archived = archived;
        n.open &= !archived;
    });
    mark_dirty();
    if archived {
        close_window(id);
    }
    sync(id);
}

fn put_away(id: u32) {
    // An empty note has nothing worth keeping.
    if with_note(id, |n| n.text.trim().is_empty()) == Some(true) {
        return remove(id);
    }
    with_note(id, |n| n.open = false);
    mark_dirty();
    close_window(id);
    sync(id);
}

fn mark_dirty() {
    with(|s| s.dirty = true);
}

pub fn create() {
    let id = with(|s| {
        let id = s.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        s.notes.push(Note {
            id,
            color: DEFAULT_COLOR,
            updated: now(),
            ..Default::default()
        });
        s.dirty = true;
        id
    });
    show(id, true);
    flush();
}

/// Shows one note, or all of them for id 0.
pub fn open(id: u32) {
    if id == 0 {
        return open_all();
    }
    show(id, true);
    flush();
}

fn open_all() {
    let ids: Vec<u32> = with(|s| {
        let shown = s.notes.iter().filter(|n| !n.archived);
        shown.map(|n| n.id).collect()
    });
    for id in ids {
        show(id, true);
    }
    flush();
}

fn show(id: u32, activate: bool) {
    unsafe {
        if let Some(hwnd) = with(|s| s.wins.get(&id).map(|w| w.hwnd as HWND)) {
            if activate {
                SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                SetForegroundWindow(hwnd);
            }
            return;
        }
        let Some(mut note) = with_note(id, |n| n.clone()) else {
            return;
        };

        let rect = RECT {
            left: note.x,
            top: note.y,
            right: note.x + note.w,
            bottom: note.y + note.h,
        };
        let placed = note.w > 0 && !MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_null();
        if !placed {
            // First time, or its monitor is gone: cascade from the top right.
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
                &mut mi,
            );
            let scale = windows_sys::Win32::UI::HiDpi::GetDpiForSystem().max(96) as i32;
            let step = with(|s| s.wins.len() as i32 % 8) * 30 * scale / 96;
            if note.w <= 0 || note.h <= 0 {
                note.w = 260 * scale / 96;
                note.h = 240 * scale / 96;
            }
            note.x = mi.rcWork.right - note.w - 32 * scale / 96 - step;
            note.y = mi.rcWork.top + 48 * scale / 96 + step;
        }

        let class = wide(CLASS);
        let title = wide("Sticky note");
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | if note.pinned { WS_EX_TOPMOST } else { 0 },
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN,
            note.x,
            note.y,
            note.w,
            note.h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            id as usize as *const _,
        );
        if hwnd.is_null() {
            AppConfig::log("Creating a note window failed");
            return;
        }
        glass::frost(hwnd, palette(note.color).0, TINT);

        let edit_class = wide("EDIT");
        let text = wide(&note.text.replace('\n', "\r\n"));
        let edit = CreateWindowExW(
            0,
            edit_class.as_ptr(),
            text.as_ptr(),
            WS_CHILD
                | WS_VISIBLE
                | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL) as u32,
            0,
            0,
            0,
            0,
            hwnd,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_LIMITTEXT, 0, 0);

        let win = Win {
            hwnd: hwnd as usize,
            edit: edit as usize,
            font: 0,
            icons: 0,
        };
        with(|s| {
            s.wins.insert(id, win);
            s.dirty = true;
        });
        with_note(id, |n| {
            (n.x, n.y, n.w, n.h) = (note.x, note.y, note.w, note.h);
            n.open = true;
        });
        apply_fonts(id, hwnd);
        layout(id, hwnd);
        let end = GetWindowTextLengthW(edit) as usize;
        SendMessageW(edit, EM_SETSEL, end, end as isize);
        ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        if activate {
            SetForegroundWindow(hwnd);
            SetFocus(edit);
        }
    }
}

fn palette(color: usize) -> ([u8; 3], [u8; 3], [u8; 3]) {
    PALETTE[color % PALETTE.len()]
}

unsafe fn make_font(face: &str, px: i32) -> HFONT {
    CreateFontW(
        -px,
        0,
        0,
        0,
        500,
        0,
        0,
        0,
        1,
        0,
        0,
        ANTIALIASED_QUALITY as u32,
        0,
        wide(face).as_ptr(),
    )
}

unsafe fn apply_fonts(id: u32, hwnd: HWND) {
    let font = make_font("Segoe UI", dp(hwnd, 15));
    let icons = make_font("Segoe Fluent Icons", dp(hwnd, 13));
    let old = with(|s| {
        s.wins.get_mut(&id).map(|w| {
            let old = (w.font, w.icons, w.edit);
            w.font = font as usize;
            w.icons = icons as usize;
            old
        })
    });
    if let Some((old_font, old_icons, edit)) = old {
        SendMessageW(edit as HWND, WM_SETFONT, font as usize, 1);
        DeleteObject(old_font as _);
        DeleteObject(old_icons as _);
    }
}

unsafe fn layout(id: u32, hwnd: HWND) {
    let Some(edit) = with(|s| s.wins.get(&id).map(|w| w.edit as HWND)) else {
        return;
    };
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let (pad, top) = (dp(hwnd, 14), dp(hwnd, HEADER + 2));
    MoveWindow(
        edit,
        pad,
        top,
        (rc.right - pad * 2).max(0),
        (rc.bottom - top - dp(hwnd, 12)).max(0),
        1,
    );
}

unsafe fn buttons(hwnd: HWND) -> [(Button, RECT); 6] {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let (b, h, m) = (dp(hwnd, BUTTON), dp(hwnd, HEADER), dp(hwnd, 4));
    let at = |left: i32| RECT {
        left,
        top: 0,
        right: left + b,
        bottom: h,
    };
    [
        (Button::New, at(m)),
        (Button::Color, at(rc.right - m - b * 5)),
        (Button::Pin, at(rc.right - m - b * 4)),
        (Button::Archive, at(rc.right - m - b * 3)),
        (Button::Delete, at(rc.right - m - b * 2)),
        (Button::Close, at(rc.right - m - b)),
    ]
}

unsafe fn button_at(hwnd: HWND, x: i32, y: i32) -> Option<Button> {
    buttons(hwnd)
        .into_iter()
        .find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        .map(|(b, _)| b)
}

unsafe fn paint(id: u32, hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let data = with(|s| {
        let note = s.notes.iter().find(|n| n.id == id)?;
        let win = s.wins.get(&id)?;
        let confirm = s.confirm_delete == Some(id);
        Some((note.color, note.pinned, confirm, win.icons))
    });
    if let Some((color, pinned, confirm, icons)) = data {
        let (_, text, dim) = palette(color);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        FillRect(dc, &rc, GetStockObject(BLACK_BRUSH) as HBRUSH);
        SetBkMode(dc, TRANSPARENT as i32);
        let old = SelectObject(dc, icons as _);
        for (button, mut r) in buttons(hwnd) {
            let (glyph, c) = match button {
                Button::New => ("\u{E710}", dim),
                Button::Color => ("\u{E790}", dim),
                Button::Pin if pinned => ("\u{E842}", text),
                Button::Pin => ("\u{E718}", dim),
                Button::Archive => ("\u{E7B8}", dim),
                Button::Delete if confirm => ("\u{E74D}", [255, 104, 98]),
                Button::Delete => ("\u{E74D}", dim),
                Button::Close => ("\u{E711}", dim),
            };
            SetTextColor(dc, rgb(c));
            let g = wide(glyph);
            DrawTextW(
                dc,
                g.as_ptr(),
                -1,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        SelectObject(dc, old);
    }
    EndPaint(hwnd, &ps);
}

unsafe fn click(id: u32, hwnd: HWND, button: Button) {
    match button {
        Button::New => create(),
        Button::Close => put_away(id),
        Button::Archive => {
            let empty = with_note(id, |n| n.text.trim().is_empty()).unwrap_or(true);
            if empty {
                put_away(id);
            } else {
                archive(id, true);
            }
        }
        Button::Color => {
            let color = with_note(id, |n| {
                n.color = (n.color + 1) % PALETTE.len();
                n.color
            })
            .unwrap_or(0);
            glass::frost(hwnd, palette(color).0, TINT);
            mark_dirty();
            if let Some(edit) = with(|s| s.wins.get(&id).map(|w| w.edit)) {
                InvalidateRect(edit as HWND, std::ptr::null(), 1);
            }
            InvalidateRect(hwnd, std::ptr::null(), 1);
            flush();
        }
        Button::Pin => {
            let pinned = with_note(id, |n| {
                n.pinned = !n.pinned;
                n.pinned
            })
            .unwrap_or(false);
            mark_dirty();
            let after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
            SetWindowPos(
                hwnd,
                after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            InvalidateRect(hwnd, std::ptr::null(), 1);
            flush();
        }
        Button::Delete => {
            let empty = with_note(id, |n| n.text.trim().is_empty()).unwrap_or(true);
            let confirmed = with(|s| s.confirm_delete == Some(id));
            if !empty && !confirmed {
                // The first click arms it (red bin), the second one deletes.
                with(|s| s.confirm_delete = Some(id));
                SetTimer(hwnd, TIMER_CONFIRM, 3000, None);
                InvalidateRect(hwnd, std::ptr::null(), 1);
                return;
            }
            remove(id);
        }
    }
}

unsafe fn store_rect(id: u32, hwnd: HWND) {
    let mut rc: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut rc) != 0 {
        with_note(id, |n| {
            (n.x, n.y) = (rc.left, rc.top);
            (n.w, n.h) = (rc.right - rc.left, rc.bottom - rc.top);
        });
        mark_dirty();
        flush();
    }
}

unsafe fn hit_test(hwnd: HWND, lparam: LPARAM) -> u32 {
    let mut pt = POINT {
        x: lparam as i16 as i32,
        y: (lparam >> 16) as i16 as i32,
    };
    ScreenToClient(hwnd, &mut pt);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let e = dp(hwnd, 6);
    let (l, r) = (pt.x < e, pt.x >= rc.right - e);
    let (t, b) = (pt.y < e, pt.y >= rc.bottom - e);
    match (l, r, t, b) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (.., true) => HTBOTTOM,
        _ if pt.y < dp(hwnd, HEADER) && button_at(hwnd, pt.x, pt.y).is_none() => HTCAPTION,
        _ => HTCLIENT,
    }
}

unsafe extern "system" fn note_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lp as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
    }
    if msg == WM_NCCALCSIZE && wp != 0 {
        return 0; // No system frame: the whole window is the note.
    }
    let id = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32;
    match msg {
        WM_NCHITTEST => return hit_test(hwnd, lp) as LRESULT,
        WM_NCACTIVATE => return 1, // Don't let Windows draw its own border.
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            paint(id, hwnd);
            return 0;
        }
        WM_SIZE => {
            layout(id, hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 1);
            return 0;
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lp as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: dp(hwnd, 215),
                y: dp(hwnd, 120),
            };
            return 0;
        }
        WM_EXITSIZEMOVE => {
            store_rect(id, hwnd);
            return 0;
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            apply_fonts(id, hwnd);
            layout(id, hwnd);
            return 0;
        }
        WM_SETFOCUS => {
            if let Some(edit) = with(|s| s.wins.get(&id).map(|w| w.edit as HWND)) {
                SetFocus(edit);
            }
            return 0;
        }
        WM_LBUTTONUP => {
            if let Some(b) = button_at(hwnd, lp as i16 as i32, (lp >> 16) as i16 as i32) {
                click(id, hwnd, b);
            }
            return 0;
        }
        WM_CTLCOLOREDIT => {
            if let Some(color) = with_note(id, |n| n.color) {
                SetTextColor(wp as HDC, rgb(palette(color).1));
                SetBkColor(wp as HDC, 0);
                return GetStockObject(BLACK_BRUSH) as LRESULT;
            }
        }
        WM_COMMAND if (wp >> 16) as u32 == EN_CHANGE => {
            let edit = lp as HWND;
            let len = GetWindowTextLengthW(edit);
            let mut buf = vec![0u16; len as usize + 1];
            let got = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
            let text = String::from_utf16_lossy(&buf[..got.max(0) as usize]).replace("\r\n", "\n");
            // Also sent for text set by the window itself, which is no change.
            let changed = with_note(id, |n| {
                let changed = n.text != text;
                if changed {
                    n.text = text;
                    n.updated = now();
                }
                changed
            });
            if changed == Some(true) {
                mark_dirty();
                SetTimer(hwnd, TIMER_SAVE, 400, None);
                SetTimer(hwnd, TIMER_FILE, 2000, None);
            }
            return 0;
        }
        WM_TIMER => {
            KillTimer(hwnd, wp);
            if wp == TIMER_SAVE {
                flush();
            } else if wp == TIMER_FILE {
                sync(id);
            } else if wp == TIMER_CONFIRM {
                with(|s| s.confirm_delete = s.confirm_delete.filter(|&c| c != id));
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            return 0;
        }
        WM_ACTIVATE if wp & 0xFFFF == 0 => sync(id), // Clicked away.
        WM_NCDESTROY => {
            if let Some(w) = with(|s| s.wins.remove(&id)) {
                DeleteObject(w.font as _);
                DeleteObject(w.icons as _);
            }
        }
        // Alt+F4 puts the note away, like its close button.
        WM_CLOSE => {
            click(id, hwnd, Button::Close);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_KEYDOWN && GetKeyState(VK_CONTROL as i32) < 0 {
        match wp as u8 {
            b'A' => {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
                return 0;
            }
            b'N' => {
                create();
                return 0;
            }
            _ => {}
        }
    }
    // Swallow the control characters of the shortcuts above, which would beep.
    if msg == WM_CHAR && (wp == 1 || wp == 14) {
        return 0;
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}
