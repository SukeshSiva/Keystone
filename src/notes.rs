//! Sticky notes. Each open note is a small native window owned by the tray
//! process, which is the only writer of `notes.json`. The panel reads the file and
//! sends its changes to the tray process.
//!
//! `STORE` is never borrowed across a Win32 call that can send messages back to
//! `note_proc`, since that would re-enter the borrow.

use crate::config::AppConfig;
use crate::glass;
use crate::ipc::{force_foreground, wide};
use crate::markdown;
use crate::note_edit;
use crate::note_files;
use crate::note_format::{self, Choice, Format};
use crate::note_menu;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromPoint, MonitorFromRect,
    ScreenToClient, SelectObject, SetBkMode, SetTextColor, ANTIALIASED_QUALITY, BLACK_BRUSH,
    DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBRUSH, HFONT, MONITORINFO, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControls, SetWindowTheme, EM_GETSEL, EM_SCROLLCARET, EM_SETSEL, NMHDR, TTF_SUBCLASS,
    TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTM_SETTIPBKCOLOR, TTM_SETTIPTEXTCOLOR, TTS_ALWAYSTIP,
    TTS_NOPREFIX, TTTOOLINFOW,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_MENU};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW};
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
    /// Steps above or below the normal text size.
    pub zoom: i32,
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
    icons: usize,
    tips: usize,
}

#[derive(Default)]
struct Store {
    notes: Vec<Note>,
    wins: HashMap<u32, Win>,
    confirm_delete: Option<u32>,
    /// The note deleted last, to undo it.
    deleted: Option<Note>,
    dirty: bool,
    folder: Option<PathBuf>,
    /// Turned off in the settings: nothing is on the desktop.
    off: bool,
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
const TEXT: i32 = 15;

/// What the panel can ask for with `Messages::note_cmd`.
pub const CMD_DELETE: isize = 1;
pub const CMD_ARCHIVE: isize = 2;
pub const CMD_RESTORE: isize = 3;
/// Take it off the desktop, but keep it.
pub const CMD_PUT_AWAY: isize = 4;
/// The notes folder was changed.
pub const CMD_FOLDER: isize = 5;
/// Bring back the note that was deleted last.
pub const CMD_UNDELETE: isize = 6;
/// Plus an index in `PALETTE`.
pub const CMD_COLOR: isize = 100;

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

pub fn rgb(c: [u8; 3]) -> u32 {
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
pub fn init(on: bool) {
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
        s.off = !on;
    });
    sync_all();
    for id in open {
        show(id, false);
    }
}

/// Takes all notes off the desktop, or puts those back that were there.
pub fn set_on(on: bool) {
    if with(|s| std::mem::replace(&mut s.off, !on)) != on {
        return;
    }
    if on {
        let open = |s: &mut Store| -> Vec<u32> {
            let open = s.notes.iter().filter(|n| n.open);
            open.map(|n| n.id).collect()
        };
        with(open).into_iter().for_each(|id| show(id, false));
    } else {
        sync_all();
        let shown: Vec<u32> = with(|s| s.wins.keys().copied().collect());
        shown.into_iter().for_each(close_window);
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
            note_edit::set_text(edit as HWND, &text);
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
        CMD_UNDELETE => undelete(),
        c if (CMD_COLOR..CMD_COLOR + PALETTE.len() as isize).contains(&c) => {
            set_color(id, (c - CMD_COLOR) as usize)
        }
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
        let file = s.folder.as_ref().map(|f| f.join(&n.file));
        let has_file = !n.file.is_empty();
        if !n.text.trim().is_empty() {
            s.deleted = Some(n);
        }
        file.filter(|_| has_file)
    });
    close_window(id);
    flush();
    if let Some(file) = file {
        note_files::recycle(&file);
    }
}

fn undelete() {
    let note = with(|s| {
        let mut n = s.deleted.take()?;
        n.file.clear(); // The old file stays in the Recycle Bin.
        if s.notes.iter().any(|o| o.id == n.id) {
            n.id = next_id(&s.notes);
        }
        let shown = (n.id, n.open);
        s.notes.push(n);
        s.dirty = true;
        Some(shown)
    });
    if let Some((id, open)) = note {
        if open {
            show(id, false);
        }
        sync(id);
    }
}

fn next_id(notes: &[Note]) -> u32 {
    notes.iter().map(|n| n.id).max().unwrap_or(0) + 1
}

fn set_color(id: u32, color: usize) {
    with_note(id, |n| n.color = color);
    mark_dirty();
    if let Some((hwnd, edit)) = with(|s| s.wins.get(&id).map(|w| (w.hwnd, w.edit))) {
        unsafe {
            glass::frost(hwnd as HWND, palette(color).0, TINT);
            note_edit::set_look(edit as HWND, look(id, hwnd as HWND));
            InvalidateRect(hwnd as HWND, std::ptr::null(), 1);
        }
    }
    flush();
}

/// Takes over text typed in the panel. Its file follows when the panel closes.
pub fn set_text(id: u32, text: String) -> bool {
    let found = with_note(id, |n| {
        n.text.clone_from(&text);
        n.updated = now();
    });
    if found.is_none() {
        return false;
    }
    mark_dirty();
    if let Some(edit) = with(|s| s.wins.get(&id).map(|w| w.edit)) {
        unsafe { note_edit::set_text(edit as HWND, &text) };
    }
    flush();
    true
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
    if with(|s| s.off) {
        return;
    }
    let id = with(|s| {
        let id = next_id(&s.notes);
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

/// Hides the notes on the desktop, or brings them back.
pub fn toggle_all() {
    let wins: Vec<HWND> = with(|s| s.wins.values().map(|w| w.hwnd as HWND).collect());
    if wins.is_empty() {
        return open_all();
    }
    unsafe {
        let hide = wins.iter().any(|&w| IsWindowVisible(w) != 0);
        for &w in &wins {
            if hide {
                ShowWindow(w, SW_HIDE);
            } else {
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                SetWindowPos(w, HWND_TOP, 0, 0, 0, 0, flags);
            }
        }
        if !hide {
            force_foreground(wins[0]);
        }
    }
}

fn show(id: u32, activate: bool) {
    if with(|s| s.off) {
        return;
    }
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
                force_foreground(hwnd);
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

        let edit = note_edit::create(hwnd);
        SetWindowSubclass(edit, Some(edit_proc), 1, 0);

        let win = Win {
            hwnd: hwnd as usize,
            edit: edit as usize,
            icons: 0,
            tips: create_tips(hwnd) as usize,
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
        note_edit::set_text(edit, &note.text);
        let end = note_edit::units(edit).len();
        SendMessageW(edit, EM_SETSEL, end, end as isize);
        ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        if activate {
            force_foreground(hwnd);
            SetFocus(edit);
        }
    }
}

fn palette(color: usize) -> ([u8; 3], [u8; 3], [u8; 3]) {
    PALETTE[color % PALETTE.len()]
}

pub unsafe fn make_font(face: &str, px: i32) -> HFONT {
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
    let icons = make_font("Segoe Fluent Icons", dp(hwnd, 13));
    let old = with(|s| {
        let w = s.wins.get_mut(&id)?;
        Some((std::mem::replace(&mut w.icons, icons as usize), w.edit))
    });
    if let Some((old, edit)) = old {
        DeleteObject(old as _);
        note_edit::set_look(edit as HWND, look(id, hwnd));
    }
}

/// The size and the colors of a note's text.
fn look(id: u32, hwnd: HWND) -> note_edit::Look {
    let (zoom, color) = with_note(id, |n| (n.zoom, n.color)).unwrap_or_default();
    let (_, text, dim) = palette(color);
    note_edit::Look {
        size: dp(hwnd, TEXT + zoom),
        text,
        dim,
    }
}

/// Tooltips that name the buttons.
unsafe fn create_tips(hwnd: HWND) -> HWND {
    InitCommonControls();
    let class = wide("tooltips_class32");
    let tips = CreateWindowExW(
        WS_EX_TOPMOST,
        class.as_ptr(),
        std::ptr::null(),
        WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
        0,
        0,
        0,
        0,
        hwnd,
        std::ptr::null_mut(),
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    // Unthemed, so that it takes dark colors.
    SetWindowTheme(tips, wide("").as_ptr(), wide("").as_ptr());
    SendMessageW(tips, TTM_SETTIPBKCOLOR, rgb([44, 44, 48]) as usize, 0);
    SendMessageW(tips, TTM_SETTIPTEXTCOLOR, rgb([240, 240, 242]) as usize, 0);
    for (button, rect) in buttons(hwnd) {
        let mut text = wide(match button {
            Button::New => "New note (Ctrl+N)",
            Button::Color => "Change color",
            Button::Pin => "Keep on top",
            Button::Archive => "Archive",
            Button::Delete => "Delete (click twice)",
            Button::Close => "Take off desktop (Ctrl+W)",
        });
        let info = tip_info(hwnd, button, rect, text.as_mut_ptr());
        SendMessageW(tips, TTM_ADDTOOLW, 0, &info as *const _ as LPARAM);
    }
    tips
}

unsafe fn tip_info(hwnd: HWND, button: Button, rect: RECT, text: *mut u16) -> TTTOOLINFOW {
    let mut info: TTTOOLINFOW = std::mem::zeroed();
    // Without its last field, which only the newer common controls know.
    info.cbSize = std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32;
    info.uFlags = TTF_SUBCLASS;
    info.hwnd = hwnd;
    info.uId = button as usize;
    info.rect = rect;
    info.lpszText = text;
    info
}

unsafe fn layout(id: u32, hwnd: HWND) {
    let Some((edit, tips)) = with(|s| {
        let w = s.wins.get(&id)?;
        Some((w.edit as HWND, w.tips as HWND))
    }) else {
        return;
    };
    for (button, rect) in buttons(hwnd) {
        let info = tip_info(hwnd, button, rect, std::ptr::null_mut());
        SendMessageW(tips, TTM_NEWTOOLRECTW, 0, &info as *const _ as LPARAM);
    }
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
            // The filled pin comes without its needle, which the outline has.
            let needle = (button == Button::Pin && pinned).then_some("\u{E718}");
            for glyph in needle.into_iter().chain([glyph]) {
                let g = wide(glyph);
                DrawTextW(
                    dc,
                    g.as_ptr(),
                    -1,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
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
            let color = with_note(id, |n| n.color).unwrap_or(0);
            set_color(id, (color + 1) % PALETTE.len());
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
        // The marks of the Markdown show in the line with the caret.
        WM_COMMAND if matches!((wp >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) => {
            note_edit::restyle(lp as HWND);
            return 0;
        }
        WM_NOTIFY if (*(lp as *const NMHDR)).code == note_edit::EN_SELCHANGE => {
            note_edit::restyle((*(lp as *const NMHDR)).hwndFrom);
            return 0;
        }
        WM_COMMAND if (wp >> 16) as u32 == EN_CHANGE => {
            let edit = lp as HWND;
            let text = note_edit::text(edit);
            // Also sent for text set by the window itself, which is no change.
            let changed = with_note(id, |n| {
                let changed = n.text != text;
                if changed {
                    n.text = text;
                    n.updated = now();
                }
                changed
            });
            note_edit::restyle(edit);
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
    if msg == WM_NCDESTROY {
        note_edit::forget(hwnd);
    }
    let parent = GetParent(hwnd);
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0;
    if msg == WM_KEYDOWN && ctrl {
        match wp as u32 {
            0x41 => {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
                return 0;
            }
            0x4E => {
                create();
                return 0;
            }
            // Posted, as closing destroys this window.
            0x57 => {
                PostMessageW(parent, WM_CLOSE, 0, 0);
                return 0;
            }
            0x4C => {
                edit_lines(hwnd, toggle_task);
                return 0;
            }
            0x42 => return format(hwnd, Format::Bold),
            0x49 => return format(hwnd, Format::Italic),
            0x43 | 0x2D => return copy(hwnd, false),
            0x58 => return copy(hwnd, true),
            0x56 => return note_edit::paste(hwnd),
            // Ctrl+Backspace
            0x08 => {
                delete_word(hwnd);
                return 0;
            }
            // = and - on the main keys and the number pad, and 0.
            0xBB | 0x6B => return zoom(parent, Some(1)),
            0xBD | 0x6D => return zoom(parent, Some(-1)),
            0x30 | 0x60 => return zoom(parent, None),
            // Undo, redo, and moving the caret. The others would format the
            // text in ways that a Markdown file can't keep.
            0x59 | 0x5A | 0x10..=0x12 | 0x21..=0x28 | 0x2E => {}
            _ => return 0,
        }
    }
    if msg == WM_MOUSEWHEEL && ctrl {
        let up = (wp >> 16) as i16 > 0;
        return zoom(parent, Some(if up { 1 } else { -1 }));
    }
    if msg == WM_MOUSEWHEEL {
        note_edit::wheel(hwnd, (wp >> 16) as i16 as i32);
        return 0;
    }
    if msg == WM_PASTE || (msg == WM_KEYDOWN && wp == 0x2D && GetKeyState(0x10) < 0) {
        return note_edit::paste(hwnd);
    }
    // The text box takes Enter when the key goes down, not as a character.
    if msg == WM_KEYDOWN && wp == 13 && continue_list(hwnd) {
        return 0;
    }
    if msg == WM_COPY || msg == WM_CUT {
        return copy(hwnd, msg == WM_CUT);
    }
    // Shift+Delete
    if msg == WM_KEYDOWN && wp == 0x2E && GetKeyState(0x10) < 0 && !ctrl {
        return copy(hwnd, true);
    }
    match msg {
        WM_RBUTTONDOWN => {
            SetFocus(hwnd);
            let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
            // A click on the selection is for the selection.
            let (from, to) = selection(hwnd);
            let at = note_edit::nearest(hwnd, x, y);
            if !(from..=to).contains(&at) || from == to {
                SendMessageW(hwnd, EM_SETSEL, at, at as isize);
            }
            return 0;
        }
        WM_RBUTTONUP => {
            let mut at = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            ClientToScreen(hwnd, &mut at);
            return menu(hwnd, at);
        }
        // From the menu key or Shift+F10.
        WM_CONTEXTMENU => {
            let mut at = note_edit::caret_point(hwnd);
            ClientToScreen(hwnd, &mut at);
            return menu(hwnd, at);
        }
        _ => {}
    }
    if msg == WM_LBUTTONDOWN && click_text(hwnd, lp, ctrl) {
        return 0;
    }
    if msg == WM_CHAR {
        match wp {
            // The characters of the shortcuts above.
            0..=0x1F | 0x7F if ctrl => return 0,
            _ => {}
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

/// Changes the text size of a note, or resets it.
unsafe fn zoom(hwnd: HWND, step: Option<i32>) -> LRESULT {
    let id = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32;
    with_note(id, |n| {
        n.zoom = step.map_or(0, |s| (n.zoom + s).clamp(-4, 21));
    });
    mark_dirty();
    apply_fonts(id, hwnd);
    SetTimer(hwnd, TIMER_SAVE, 400, None);
    0
}

unsafe fn selection(edit: HWND) -> (usize, usize) {
    let (mut from, mut to) = (0u32, 0u32);
    let (a, b) = (&mut from as *mut u32, &mut to as *mut u32);
    SendMessageW(edit, EM_GETSEL, a as usize, b as isize);
    (from as usize, to as usize)
}

/// Replaces a part of the text so that Ctrl+Z can undo it.
unsafe fn replace(edit: HWND, from: usize, to: usize, text: &str) {
    let end = from + note_edit::replace(edit, from, to, text);
    SendMessageW(edit, EM_SETSEL, end, end as isize);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
}

/// The start and end of the lines that a selection touches.
fn line_bounds(text: &[u16], from: usize, to: usize) -> (usize, usize) {
    let newline = |c: &u16| *c == 13;
    let start = text[..from].iter().rposition(newline).map_or(0, |i| i + 1);
    let end = text[to..].iter().position(|c| *c == 13);
    (start, end.map_or(text.len(), |i| to + i))
}

unsafe fn edit_lines(edit: HWND, change: impl Fn(&str) -> String) {
    let text = note_edit::units(edit);
    let (from, to) = selection(edit);
    let (start, end) = line_bounds(&text, from, to);
    let old = String::from_utf16_lossy(&text[start..end]);
    let new: Vec<String> = old.split('\r').map(change).collect();
    replace(edit, start, end, &new.join("\r"));
}

/// Formats what is selected, or the line or word with the caret.
unsafe fn format(edit: HWND, format: Format) -> LRESULT {
    let units = note_edit::units(edit);
    let (from, to) = selection(edit);
    // A line break is one character in both, so only the way to count differs.
    let text = String::from_utf16_lossy(&units).replace(['\r', '\u{b}'], "\n");
    let bytes = |unit: usize| String::from_utf16_lossy(&units[..unit]).len();
    let change = note_format::apply(&text, bytes(from)..bytes(to), format);
    let count = |s: &str| s.encode_utf16().count();
    let start = count(&text[..change.range.start]);
    let end = start + count(&text[change.range.clone()]);
    let mut new = text.clone();
    new.replace_range(change.range, &change.text);
    note_edit::replace(edit, start, end, &change.text);
    let select = (
        count(&new[..change.select.start]),
        count(&new[..change.select.end]),
    );
    SendMessageW(edit, EM_SETSEL, select.0, select.1 as isize);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    0
}

/// Copies or cuts the selection as plain text. The text box itself would add its colors,
/// and white text can't be read elsewhere.
unsafe fn copy(edit: HWND, cut: bool) -> LRESULT {
    let (from, to) = selection(edit);
    let units = note_edit::units(edit);
    let text = String::from_utf16_lossy(&units[from..to]).replace(['\r', '\u{b}'], "\r\n");
    if from < to && crate::ipc::copy_text(edit, &text) && cut {
        replace(edit, from, to, "");
    }
    0
}

unsafe fn menu(edit: HWND, at: POINT) -> LRESULT {
    let (from, to) = selection(edit);
    let can = note_menu::Can {
        copy: from < to,
        paste: crate::ipc::has_text(),
    };
    match note_menu::ask(GetParent(edit), at, can) {
        // The note may be gone by now.
        Some(_) if IsWindow(edit) == 0 => 0,
        Some(Choice::Cut) => copy(edit, true),
        Some(Choice::Copy) => copy(edit, false),
        Some(Choice::Paste) => note_edit::paste(edit),
        Some(Choice::Format(f)) => format(edit, f),
        None => 0,
    }
}

/// Ticks a task whose box was clicked, or opens a web address with Ctrl.
unsafe fn click_text(edit: HWND, lp: LPARAM, ctrl: bool) -> bool {
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    let Some(at) = note_edit::unit_at(edit, x, y) else {
        return false;
    };
    let text = note_edit::units(edit);
    let (start, end) = line_bounds(&text, at, at);
    let line = String::from_utf16_lossy(&text[start..end]);
    let before = String::from_utf16_lossy(&text[start..at]).len();
    if ctrl {
        let Some(url) = markdown::web_link(&line, before) else {
            return false;
        };
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(&url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        return true;
    }
    let Some(task) = markdown::task_box(&line).filter(|b| b.contains(&before)) else {
        return false;
    };
    // Only spaces, digits and marks come before it, which are as long in both.
    let at = start + task.start + 1;
    let (from, to) = selection(edit);
    let open = text[at] == b' ' as u16;
    note_edit::replace(edit, at, at + 1, if open { "x" } else { " " });
    SendMessageW(edit, EM_SETSEL, from, to as isize);
    true
}

/// Goes from a plain line to an open task, a done one and back.
fn toggle_task(line: &str) -> String {
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    if let Some(rest) = body.strip_prefix("- [ ] ") {
        format!("{indent}- [x] {rest}")
    } else if let Some(rest) = body.strip_prefix("- [x] ") {
        format!("{indent}{rest}")
    } else {
        let rest = body.strip_prefix("- ").unwrap_or(body);
        format!("{indent}- [ ] {rest}")
    }
}

/// The list marker a line starts with, and the one for the line after it.
fn list_marker(line: &str) -> Option<(usize, String)> {
    let body = line.trim_start();
    let indent = line.len() - body.len();
    let next =
        |len: usize, marker: &str| Some((indent + len, format!("{}{marker}", &line[..indent])));
    if body.starts_with("- [ ] ") || body.starts_with("- [x] ") {
        return next(6, "- [ ] ");
    }
    for marker in ["- ", "* "] {
        if body.starts_with(marker) {
            return next(2, marker);
        }
    }
    let (number, _) = body.split_once(". ")?;
    let n: u32 = number.parse().ok()?;
    next(number.len() + 2, &format!("{}. ", n.checked_add(1)?))
}

/// Enter in a list starts the next item, or ends the list on an empty one.
unsafe fn continue_list(edit: HWND) -> bool {
    let (from, to) = selection(edit);
    if from != to {
        return false;
    }
    let text = note_edit::units(edit);
    let (start, end) = line_bounds(&text, from, to);
    let line = String::from_utf16_lossy(&text[start..end]);
    let Some((len, next)) = list_marker(&line) else {
        return false;
    };
    if from < start + len {
        return false;
    }
    if line.len() == len {
        replace(edit, start, end, "");
    } else {
        replace(edit, from, from, &format!("\r{next}"));
    }
    true
}

unsafe fn delete_word(edit: HWND) {
    let (from, to) = selection(edit);
    let start = if from == to {
        word_start(&note_edit::units(edit), from)
    } else {
        from
    };
    replace(edit, start, to, "");
}

/// Where the word before the caret starts. Stops at line ends.
fn word_start(text: &[u16], caret: usize) -> usize {
    let at = |i: usize| text[i - 1];
    let mut i = caret;
    if i >= 1 && at(i) == 13 {
        return i - 1;
    }
    while i > 0 && matches!(at(i), 32 | 9) {
        i -= 1;
    }
    while i > 0 && !matches!(at(i), 32 | 9 | 13) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_go_around() {
        let mut line = "  milk".to_owned();
        for want in ["  - [ ] milk", "  - [x] milk", "  milk"] {
            line = toggle_task(&line);
            assert_eq!(line, want);
        }
        assert_eq!(toggle_task("- milk"), "- [ ] milk");
    }

    #[test]
    fn a_click_ticks_the_box() {
        unsafe {
            let _one = note_edit::tests::ONE_AT_A_TIME.lock();
            let (parent, edit) = note_edit::tests::window(false);
            note_edit::set_text(edit, "one\n- [ ] two\n[x] no");
            let click = |unit: isize| {
                let mut p = POINT { x: 0, y: 0 };
                let to = &mut p as *mut _ as usize;
                SendMessageW(edit, note_edit::EM_POSFROMCHAR, to, unit);
                click_text(edit, ((p.y + 5) << 16 | (p.x + 2)) as LPARAM, false)
            };
            assert!(!click(0) && !click(10) && !click(15));
            assert!(click(6));
            note_edit::restyle(edit);
            assert_eq!(note_edit::text(edit), "one\n- [x] two\n[x] no");
            assert!(click(6));
            assert_eq!(note_edit::text(edit), "one\n- [ ] two\n[x] no");
            note_edit::forget(edit);
            DestroyWindow(parent);
        }
    }

    /// Types into a real note with real keys. APPDATA has to be a folder made for this:
    /// `APPDATA=dir KEYSTONE_SANDBOX=dir cargo test zz_a_real_note -- --ignored`
    #[test]
    #[ignore]
    fn zz_a_real_note() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let sandbox = std::env::var("KEYSTONE_SANDBOX").unwrap();
        assert_eq!(std::env::var("APPDATA").unwrap(), sandbox);
        assert!(path().starts_with(&sandbox));
        fn pump(ms: u64) {
            let start = std::time::Instant::now();
            while start.elapsed().as_millis() < ms as u128 {
                unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        unsafe {
            windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
                windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            );
            init(true);
            create();
            pump(300);
            let (id, edit) = with(|s| {
                let (id, w) = s.wins.iter().max_by_key(|w| w.0).unwrap();
                (*id, w.edit as HWND)
            });
            let send = |vk: u16, unicode: u16, up: bool| {
                assert_eq!(GetFocus(), edit, "the note lost the focus");
                let mut i: INPUT = std::mem::zeroed();
                i.r#type = INPUT_KEYBOARD;
                i.Anonymous.ki.wVk = vk;
                i.Anonymous.ki.wScan = unicode;
                let kind = if unicode != 0 { KEYEVENTF_UNICODE } else { 0 };
                i.Anonymous.ki.dwFlags = kind | if up { KEYEVENTF_KEYUP } else { 0 };
                SendInput(1, &i, std::mem::size_of::<INPUT>() as i32);
                pump(12);
            };
            let text = |t: &str| {
                for c in t.encode_utf16() {
                    let (vk, c) = if c == 10 { (VK_RETURN, 0) } else { (0, c) };
                    send(vk, c, false);
                    send(vk, c, true);
                }
            };
            let ctrl = |key: u16| {
                send(VK_CONTROL, 0, false);
                send(key, 0, false);
                send(key, 0, true);
                send(VK_CONTROL, 0, true);
            };
            text("# Plan\nSome ");
            ctrl(VK_B);
            text("bold");
            assert_eq!(note_edit::text(edit), "# Plan\nSome **bold**");
            send(VK_END, 0, false);
            send(VK_END, 0, true);
            text(" and ");
            ctrl(VK_I);
            text("italic");
            send(VK_END, 0, false);
            send(VK_END, 0, true);
            text("\n- [ ] Milk\nBread\n\nEnd {\\rtf1 x}");
            let typed =
                "# Plan\nSome **bold** and *italic*\n- [ ] Milk\n- [ ] Bread\nEnd {\\rtf1 x}";
            assert_eq!(note_edit::text(edit), typed);
            text("Z");
            ctrl(VK_Z);
            assert!(note_edit::text(edit).starts_with("# Plan\nSome **bold** and *italic*"));
            println!("after undo: {:?}", note_edit::text(edit));
            SetWindowPos(GetParent(edit), HWND_TOPMOST, 900, 500, 0, 0, SWP_NOSIZE);
            pump(1500);
            flush();
            let saved = read().unwrap();
            let saved = &saved.iter().find(|n| n.id == id).unwrap().text;
            assert_eq!(*saved, note_edit::text(edit));
            pump(3000);
        }
    }

    #[test]
    fn enter_goes_on_with_a_list() {
        unsafe {
            let _one = note_edit::tests::ONE_AT_A_TIME.lock();
            let (parent, edit) = note_edit::tests::window(false);
            SetWindowSubclass(edit, Some(edit_proc), 1, 0);
            // As Windows sends it for one press.
            let enter = || {
                SendMessageW(edit, WM_KEYDOWN, 13, 0);
                SendMessageW(edit, WM_CHAR, 13, 0);
            };
            for (text, once, twice) in [
                ("- [x] a", "- [x] a\n- [ ] ", "- [x] a\n"),
                ("1. a", "1. a\n2. ", "1. a\n"),
                ("a", "a\n", "a\n\n"),
            ] {
                note_edit::set_text(edit, text);
                SendMessageW(edit, EM_SETSEL, text.len(), text.len() as isize);
                enter();
                assert_eq!(note_edit::text(edit), once);
                enter();
                assert_eq!(note_edit::text(edit), twice);
            }
            DestroyWindow(parent);
        }
    }

    #[test]
    fn a_right_click_formats_the_selection() {
        const LAST: &[(u32, usize, i32, i32)] = &[(WM_KEYDOWN, 0x26, 0, 0), (WM_KEYDOWN, 13, 0, 0)];
        unsafe {
            let _one = note_edit::tests::ONE_AT_A_TIME.lock();
            let (parent, edit) = note_edit::tests::window(false);
            SetWindowSubclass(edit, Some(edit_proc), 1, 0);
            note_edit::set_text(edit, "one two\nthree");
            SendMessageW(edit, EM_SETSEL, 0, 7);
            let click = |x: i32, y: i32| {
                let sender = note_menu::tests::send(LAST);
                let at = (y << 16 | x) as LPARAM;
                SendMessageW(edit, WM_RBUTTONDOWN, 0, at);
                SendMessageW(edit, WM_RBUTTONUP, 0, at);
                sender.join().unwrap();
            };
            click(8, 8);
            assert_eq!(note_edit::text(edit), "==one two==\nthree");
            // A click elsewhere means the word that is there.
            click(12, 32);
            assert_eq!(note_edit::text(edit), "==one two==\n==three==");
            DestroyWindow(parent);
        }
    }

    /// Runs alone, on a clipboard of its own, so the real one stays as it is.
    #[test]
    #[ignore]
    fn zz_copies_plain_text() {
        #[link(name = "user32")]
        extern "system" {
            fn CreateWindowStationW(n: *const u16, f: u32, a: u32, s: *const u8) -> isize;
            fn SetProcessWindowStation(s: isize) -> i32;
            fn CreateDesktopW(
                n: *const u16,
                d: *const u16,
                m: *const u8,
                f: u32,
                a: u32,
                s: *const u8,
            ) -> isize;
            fn SetThreadDesktop(d: isize) -> i32;
            fn CountClipboardFormats() -> i32;
        }
        unsafe {
            let no = std::ptr::null();
            let station = CreateWindowStationW(no, 0, 0x37F, std::ptr::null());
            assert!(station != 0 && SetProcessWindowStation(station) != 0);
            let name = wide("KeystoneTest");
            let desk = CreateDesktopW(
                name.as_ptr(),
                no,
                std::ptr::null(),
                0,
                0x1FF,
                std::ptr::null(),
            );
            assert!(desk != 0 && SetThreadDesktop(desk) != 0);
            assert!(!crate::ipc::has_text(), "a clipboard of its own is empty");

            let (parent, edit) = note_edit::tests::window(false);
            SetWindowSubclass(edit, Some(edit_proc), 1, 0);
            note_edit::set_text(edit, "# A 😀\n**b**\nend");
            SendMessageW(edit, EM_SETSEL, 0, 12);
            SendMessageW(edit, WM_CUT, 0, 0);
            assert_eq!(note_edit::text(edit), "\nend");
            assert!(crate::ipc::has_text());
            // Text only, with the kinds of it that Windows adds by itself.
            assert!(CountClipboardFormats() <= 4);
            SendMessageW(edit, EM_SETSEL, 4, 4);
            SendMessageW(edit, WM_PASTE, 0, 0);
            assert_eq!(note_edit::text(edit), "\nend# A 😀\n**b**");
            DestroyWindow(parent);
        }
    }

    #[test]
    fn the_menu_formats_the_note() {
        unsafe {
            let _one = note_edit::tests::ONE_AT_A_TIME.lock();
            let (parent, edit) = note_edit::tests::window(false);
            note_edit::set_text(edit, "😀 one two\nthree\nfour");
            let select = |from: usize, to: isize| SendMessageW(edit, EM_SETSEL, from, to);
            select(3, 6);
            format(edit, Format::Bold);
            assert_eq!(note_edit::text(edit), "😀 **one** two\nthree\nfour");
            assert_eq!(selection(edit), (5, 8));
            format(edit, Format::Bold);
            select(12, 20);
            format(edit, Format::Tasks);
            let text = "😀 one two\n- [ ] three\n- [ ] four";
            assert_eq!(note_edit::text(edit), text);
            select(0, 0);
            format(edit, Format::Heading);
            assert!(note_edit::text(edit).starts_with("# 😀 one"));
            // One step back for each of them.
            SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_UNDO, 0, 0);
            assert_eq!(note_edit::text(edit), text);
            note_edit::forget(edit);
            DestroyWindow(parent);
        }
    }

    #[test]
    fn lists_continue() {
        assert_eq!(list_marker("- [x] a"), Some((6, "- [ ] ".into())));
        assert_eq!(list_marker(" * a"), Some((3, " * ".into())));
        assert_eq!(list_marker("9. a"), Some((3, "10. ".into())));
        assert_eq!(list_marker("e.g. a"), None);
        assert_eq!(list_marker("-a"), None);
    }

    #[test]
    fn words_and_lines() {
        let t: Vec<u16> = "one two \rend".encode_utf16().collect();
        assert_eq!(word_start(&t, 8), 4);
        assert_eq!(word_start(&t, 9), 8);
        assert_eq!(word_start(&t, 12), 9);
        assert_eq!(line_bounds(&t, 2, 2), (0, 8));
        assert_eq!(line_bounds(&t, 2, 10), (0, 12));
    }
}
