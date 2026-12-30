//! The text box of a note on the desktop. Windows' rich text box shows the formatting, but
//! the text in it is always the plain Markdown.
//!
//! Positions are in UTF-16 units, with one `\r` for each line break.

use crate::core::com::Com;
use crate::ipc::wide;
use crate::markdown::{self, Style};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::UI::Controls::EM_SETSEL;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// `windows-sys` leaves out the rich text box.
pub const EM_POSFROMCHAR: u32 = 0xD6;
const EM_CHARFROMPOS: u32 = 0xD7;
const EM_EXGETSEL: u32 = WM_USER + 52;
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const EM_GETOLEINTERFACE: u32 = WM_USER + 60;
const EM_PASTESPECIAL: u32 = WM_USER + 64;
const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;
const EM_SETEVENTMASK: u32 = WM_USER + 69;
const EM_GETTEXTEX: u32 = WM_USER + 94;
const EM_GETTEXTLENGTHEX: u32 = WM_USER + 95;
const EM_GETSCROLLPOS: u32 = WM_USER + 221;
const EM_SETSCROLLPOS: u32 = WM_USER + 222;
const EVENTS: isize = 0x1 | 0x0008_0000; // Changes of the text and of the selection
const ES_NO_DRAG_DROP: i32 = 8;
pub const EN_SELCHANGE: u32 = 0x702;

const I_TEXT_DOCUMENT: GUID = GUID::from_u128(0x8cc497c0_a1df_11ce_8098_00aa0047be5d);
const SUSPEND: i32 = -9_999_995;
const RESUME: i32 = -9_999_994;
const AUTO_COLOR: i32 = -9_999_997;

#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    /// The height of normal text in pixels.
    pub size: i32,
    pub text: [u8; 3],
    pub dim: [u8; 3],
}

/// How a line was formatted: its text, whether its marks are shown, and the parts.
#[derive(PartialEq)]
struct Shown {
    text: String,
    marks: bool,
    parts: Vec<(usize, Style)>,
}

struct Edit {
    document: Com,
    look: Look,
    lines: Vec<Shown>,
}

thread_local! {
    /// Taken out while in use, since formatting can send messages back.
    static EDITS: RefCell<HashMap<usize, Edit>> = RefCell::new(HashMap::new());
}

fn take(edit: HWND) -> Option<Edit> {
    EDITS.with(|e| e.borrow_mut().remove(&(edit as usize)))
}

fn give_back(edit: HWND, state: Edit) {
    EDITS.with(|e| e.borrow_mut().insert(edit as usize, state));
}

/// Makes an empty one. `forget` has to be called when it goes away.
pub unsafe fn create(parent: HWND) -> HWND {
    LoadLibraryExW(
        wide("msftedit.dll").as_ptr(),
        std::ptr::null_mut(),
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    );
    let kind = ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL | ES_NO_DRAG_DROP;
    let edit = CreateWindowExW(
        0,
        wide("RICHEDIT50W").as_ptr(),
        std::ptr::null(),
        WS_CHILD | WS_VISIBLE | kind as u32,
        0,
        0,
        0,
        0,
        parent,
        std::ptr::null_mut(),
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    SendMessageW(edit, EM_EXLIMITTEXT, 0, i32::MAX as LPARAM);
    // Black is clear on the glass.
    SendMessageW(edit, EM_SETBKGNDCOLOR, 0, 0);
    SendMessageW(edit, EM_SETEVENTMASK, 0, EVENTS);
    let document = Com::from(|out| {
        SendMessageW(edit, EM_GETOLEINTERFACE, 0, out as LPARAM);
        0
    })
    .and_then(|ole| ole.query(&I_TEXT_DOCUMENT));
    if let Some(document) = document {
        let look = Look {
            size: 15,
            text: [255; 3],
            dim: [160; 3],
        };
        let state = Edit {
            document,
            look,
            lines: Vec::new(),
        };
        give_back(edit, state);
    }
    edit
}

pub fn forget(edit: HWND) {
    drop(take(edit));
}

/// The text as the box counts it.
pub unsafe fn units(edit: HWND) -> Vec<u16> {
    #[repr(C)]
    struct Length {
        flags: u32,
        page: u32,
    }
    #[repr(C)]
    struct Get {
        bytes: u32,
        flags: u32,
        page: u32,
        default: *const u8,
        used: *mut i32,
    }
    const UNICODE: u32 = 1200;
    const PRECISE_CHARACTERS: u32 = 2 | 8;
    let ask = Length {
        flags: PRECISE_CHARACTERS,
        page: UNICODE,
    };
    let len = SendMessageW(edit, EM_GETTEXTLENGTHEX, &ask as *const _ as usize, 0);
    let mut out = vec![0u16; len.max(0) as usize + 1];
    let ask = Get {
        bytes: out.len() as u32 * 2,
        flags: 0,
        page: UNICODE,
        default: std::ptr::null(),
        used: std::ptr::null_mut(),
    };
    let (ask, to) = (&ask as *const _ as usize, out.as_mut_ptr() as LPARAM);
    let got = SendMessageW(edit, EM_GETTEXTEX, ask, to);
    out.truncate(got.max(0) as usize);
    out
}

/// The text with normal line breaks. Shift+Enter makes a special one.
fn plain(units: &[u16]) -> String {
    String::from_utf16_lossy(units).replace(['\r', '\u{b}'], "\n")
}

pub unsafe fn text(edit: HWND) -> String {
    plain(&units(edit))
}

pub unsafe fn set_text(edit: HWND, text: &str) {
    if self::text(edit) == text {
        return restyle(edit);
    }
    let end = units(edit).len();
    let mut caret = [0i32; 2];
    SendMessageW(edit, EM_EXGETSEL, 0, caret.as_mut_ptr() as LPARAM);
    let new = replace(edit, 0, end, text) as i32;
    let [from, to] = caret.map(|c| c.clamp(0, new));
    SendMessageW(edit, EM_SETSEL, from as usize, to as isize);
    restyle(edit);
}

/// Replaces a part of the text so that Ctrl+Z can undo it. Returns the new part's length.
pub unsafe fn replace(edit: HWND, from: usize, to: usize, text: &str) -> usize {
    let new: Vec<u16> = text.replace('\n', "\r").encode_utf16().collect();
    // Not held while the text changes, which tells the note about it.
    let range = EDITS.with(|e| {
        let edits = e.borrow();
        range(&edits.get(&(edit as usize))?.document, from, to)
    });
    let Some(range) = range else { return 0 };
    set_string(&range, 8, &new);
    new.len()
}

/// Only the text, without the formatting it had elsewhere.
pub unsafe fn paste(edit: HWND) -> LRESULT {
    const UNICODE_TEXT: usize = 13;
    SendMessageW(edit, EM_PASTESPECIAL, UNICODE_TEXT, 0);
    0
}

/// Scrolls, which the box only does by itself if it has a scroll bar.
pub unsafe fn wheel(edit: HWND, turned: i32) {
    let Some(size) = EDITS.with(|e| Some(e.borrow().get(&(edit as usize))?.look.size)) else {
        return;
    };
    let mut at = POINT { x: 0, y: 0 };
    SendMessageW(edit, EM_GETSCROLLPOS, 0, &mut at as *mut _ as LPARAM);
    // Three lines for one notch.
    at.y = (at.y - turned * size * 4 / 120).max(0);
    SendMessageW(edit, EM_SETSCROLLPOS, 0, &at as *const _ as LPARAM);
}

/// The gap between two characters that is nearest to this point.
pub unsafe fn nearest(edit: HWND, x: i32, y: i32) -> usize {
    let point = POINT { x, y };
    SendMessageW(edit, EM_CHARFROMPOS, 0, &point as *const _ as LPARAM).max(0) as usize
}

/// Just below the caret.
pub unsafe fn caret_point(edit: HWND) -> POINT {
    let mut caret = [0i32; 2];
    SendMessageW(edit, EM_EXGETSEL, 0, caret.as_mut_ptr() as LPARAM);
    let mut at = POINT { x: 0, y: 0 };
    let to = &mut at as *mut _ as usize;
    SendMessageW(edit, EM_POSFROMCHAR, to, caret[1] as isize);
    let size = EDITS.with(|e| e.borrow().get(&(edit as usize)).map_or(0, |e| e.look.size));
    at.y += size * 3 / 2;
    at
}

/// The character under this point of the box, if there is one.
pub unsafe fn unit_at(edit: HWND, x: i32, y: i32) -> Option<usize> {
    let point = POINT { x, y };
    let near = SendMessageW(edit, EM_CHARFROMPOS, 0, &point as *const _ as LPARAM);
    let place = |unit: isize| {
        let mut p = POINT { x: 0, y: 0 };
        SendMessageW(edit, EM_POSFROMCHAR, &mut p as *mut _ as usize, unit);
        p
    };
    // It answers with the nearest gap between two characters.
    let size = EDITS.with(|e| Some(e.borrow().get(&(edit as usize))?.look.size))?;
    (near - 1..=near).filter(|u| *u >= 0).find_map(|unit| {
        let (from, to) = (place(unit), place(unit + 1));
        let inside = (from.x..to.x).contains(&x) && (from.y..from.y + size * 2).contains(&y);
        (inside && from.y == to.y).then_some(unit as usize)
    })
}

pub unsafe fn set_look(edit: HWND, look: Look) {
    if let Some(mut state) = take(edit) {
        if state.look != look {
            state.look = look;
            state.lines.clear();
        }
        give_back(edit, state);
        restyle(edit);
    }
}

/// Shows the formatting of the text. Only touches the lines that look different now.
pub unsafe fn restyle(edit: HWND) {
    let Some(mut state) = take(edit) else { return };
    let mut caret = [0i32; 2];
    SendMessageW(edit, EM_EXGETSEL, 0, caret.as_mut_ptr() as LPARAM);
    let caret = (GetFocus() == edit).then(|| caret.map(|c| c.max(0) as usize));
    let new = lines(&plain(&units(edit)), caret);
    let (start, end) = changed(&state.lines, &new);
    if start < end {
        SendMessageW(edit, EM_SETEVENTMASK, 0, 0);
        let mut count = 0;
        let undo: unsafe extern "system" fn(*mut c_void, i32, *mut i32) -> i32 =
            state.document.method(22);
        let freeze: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
            state.document.method(18);
        let unfreeze: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
            state.document.method(19);
        freeze(state.document.0, &mut count);
        // Ctrl+Z is for the text.
        undo(state.document.0, SUSPEND, &mut count);
        let scale = 72.0 / GetDpiForWindow(edit).max(96) as f32;
        let mut at: usize = new[..start].iter().map(length).sum();
        for line in &new[start..end] {
            let first = line.parts.first().map(|p| p.1).unwrap_or_default();
            let line_break = Style {
                heading: first.heading,
                code: first.code,
                ..Default::default()
            };
            for (len, style) in line.parts.iter().copied().chain([(1, line_break)]) {
                if let Some(range) = range(&state.document, at, at + len) {
                    format(&range, &state.look, style, line.marks, scale);
                }
                at += len;
            }
        }
        undo(state.document.0, RESUME, &mut count);
        unfreeze(state.document.0, &mut count);
        SendMessageW(edit, EM_SETEVENTMASK, 0, EVENTS);
    }
    state.lines = new;
    give_back(edit, state);
}

/// In units, with its line break.
fn length(line: &Shown) -> usize {
    line.parts.iter().map(|p| p.0).sum::<usize>() + 1
}

fn lines(text: &str, caret: Option<[usize; 2]>) -> Vec<Shown> {
    let mut at = 0;
    let lines = markdown::read(text).into_iter().map(|line| {
        let count = |s: &str| s.encode_utf16().count();
        let own = &text[line.range];
        let end = at + count(own);
        let marks = caret.is_some_and(|[from, to]| from <= end && to >= at);
        at = end + 1;
        Shown {
            text: own.to_owned(),
            marks,
            parts: line
                .parts
                .into_iter()
                .map(|(range, style)| (count(&text[range]), style))
                .collect(),
        }
    });
    lines.collect()
}

/// The lines of `new` that aren't in `old`, which has the same start and end.
fn changed(old: &[Shown], new: &[Shown]) -> (usize, usize) {
    // The marks only matter for how a line looks if it has some.
    let same = |(a, b): &(&Shown, &Shown)| {
        let has_marks = b.parts.iter().any(|p| p.1.mark);
        a.text == b.text && a.parts == b.parts && (a.marks == b.marks || !has_marks)
    };
    let start = old.iter().zip(new).take_while(same).count();
    let (old, rest) = (&old[start..], &new[start..]);
    let end = old.iter().rev().zip(rest.iter().rev()).take_while(same);
    (start, new.len() - end.count())
}

unsafe fn range(document: &Com, from: usize, to: usize) -> Option<Com> {
    let get: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32 =
        document.method(24);
    Com::from(|out| get(document.0, from as i32, to as i32, out))
}

unsafe fn format(range: &Com, look: &Look, s: Style, marks: bool, scale: f32) {
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = range.method(18);
    let Some(font) = Com::from(|out| get(range.0, out)) else {
        return;
    };
    let set = |index: usize, value: i32| {
        let set: unsafe extern "system" fn(*mut c_void, i32) -> i32 = font.method(index);
        set(font.0, value);
    };
    let flag = |on: bool| if on { -1 } else { 0 };
    let color = |[r, g, b]: [u8; 3]| i32::from_le_bytes([r, g, b, 0]);

    let larger = [1.0, 1.6, 1.4, 1.25, 1.15, 1.05, 1.0][s.heading.min(6) as usize];
    let smaller = if s.code { 0.92 } else { 1.0 };
    let size = look.size as f32 * larger * smaller * scale;
    let set_size: unsafe extern "system" fn(*mut c_void, f32) -> i32 = font.method(47);
    // Windows only knows half points.
    set_size(font.0, (size * 2.0).round() / 2.0);
    let name = wide(if s.code { "Consolas" } else { "Segoe UI" });
    set_string(&font, 37, &name[..name.len() - 1]);

    set(61, if s.bold || s.heading > 0 { 700 } else { 500 });
    set(31, flag(s.italic));
    set(53, flag(s.strike));
    set(59, if s.link && !s.mark { 1 } else { 0 });
    set(27, flag(s.mark && !marks));
    let text = match s {
        _ if s.mark || s.dim => look.dim,
        _ if s.bullet || s.tag => [255, 184, 108],
        _ if s.link => [130, 190, 255],
        _ => look.text,
    };
    set(25, color(text));
    // Added to the glass, which is dark.
    let back = match s {
        _ if s.highlight => color([112, 92, 0]),
        _ if s.code => color([38, 38, 42]),
        _ => AUTO_COLOR,
    };
    set(19, back);
}

/// Calls one of the functions that take a text.
unsafe fn set_string(object: &Com, index: usize, text: &[u16]) {
    #[link(name = "oleaut32")]
    extern "system" {
        fn SysAllocStringLen(text: *const u16, len: u32) -> *mut u16;
        fn SysFreeString(text: *mut u16);
    }
    let raw = SysAllocStringLen(text.as_ptr(), text.len() as u32);
    let set: unsafe extern "system" fn(*mut c_void, *mut u16) -> i32 = object.method(index);
    set(object.0, raw);
    SysFreeString(raw);
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const NOTE: &str = "# Shopping list\nSome **bold**, *italic*, ~~old~~ and ==marked== text\n- [ ] Milk\n- [x] Bread\n- Bullet with `code` 😀 日本\n> A quote\n[Site](https://a.b) #tag\n{\\rtf1 no}\n\nEnd";

    /// All notes are on one thread, and Windows measures text wrongly at times if two
    /// threads have such boxes.
    pub static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub unsafe fn window(show: bool) -> (HWND, HWND) {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        let parent = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP | WS_CLIPCHILDREN,
            100,
            100,
            420,
            420,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        let edit = create(parent);
        assert!(!edit.is_null());
        MoveWindow(edit, 14, 14, 392, 392, 1);
        if show {
            crate::glass::frost(parent, [30, 30, 33], 196);
            ShowWindow(parent, SW_SHOWNOACTIVATE);
        }
        (parent, edit)
    }

    #[test]
    fn the_text_stays_as_it_is() {
        unsafe {
            let _one = ONE_AT_A_TIME.lock();
            let (parent, edit) = window(false);
            for text in [NOTE, "", "a", "\n", "\n\na\n", "{\\rtf1\\ansi x}"] {
                set_text(edit, text);
                assert_eq!(self::text(edit), text);
            }
            set_text(edit, NOTE);
            // Formatting is not something to undo, but typing is.
            let at = "# Shopping".len();
            assert_eq!(replace(edit, at, at, " **big**"), 8);
            restyle(edit);
            assert!(self::text(edit).starts_with("# Shopping **big** list"));
            SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_UNDO, 0, 0);
            restyle(edit);
            assert_eq!(self::text(edit), NOTE);
            forget(edit);
            DestroyWindow(parent);
        }
    }

    #[test]
    fn marks_take_no_room_unless_the_caret_is_there() {
        unsafe {
            let _one = ONE_AT_A_TIME.lock();
            let (parent, edit) = window(false);
            set_text(edit, "**ab**\n\nx");
            let x = |unit: isize| {
                let mut p = POINT { x: 0, y: 0 };
                SendMessageW(edit, EM_POSFROMCHAR, &mut p as *mut _ as usize, unit);
                p.x
            };
            assert!((x(2) - x(0)).abs() <= 1);
            assert!(x(3) > x(2) + 3);
            forget(edit);
            DestroyWindow(parent);
        }
    }

    #[test]
    fn only_changed_lines_are_formatted() {
        let old = lines("# a\nb\nc", None);
        assert_eq!(changed(&old, &lines("# a\nb!\nc", None)), (1, 2));
        assert_eq!(changed(&old, &lines("# a\nb\nc", None)), (3, 3));
        // The caret shows the marks of a line, if it has any.
        assert_eq!(changed(&old, &lines("# a\nb\nc", Some([1, 1]))), (0, 1));
        assert_eq!(changed(&old, &lines("# a\nb\nc", Some([5, 5]))), (3, 3));
        assert_eq!(changed(&old, &lines("```\n# a\nb\nc", None)), (0, 4));
        assert_eq!(changed(&[], &lines("", None)), (0, 1));
    }

    /// Shows a note for 6 seconds: `cargo test zz_note -- --ignored`
    #[test]
    #[ignore]
    fn zz_note_to_look_at() {
        unsafe {
            let (parent, edit) = window(true);
            let look = Look {
                size: 19,
                text: [244, 244, 246],
                dim: [166, 166, 174],
            };
            set_look(edit, look);
            let at = std::time::Instant::now();
            set_text(edit, NOTE);
            println!("formatted in {:?}", at.elapsed());
            for unit in [0, 16, 60] {
                let mut p = POINT { x: 0, y: 0 };
                SendMessageW(edit, EM_POSFROMCHAR, &mut p as *mut _ as usize, unit);
                println!("{unit} at {},{}", p.x, p.y);
            }
            let long = NOTE.repeat(100);
            let start = std::time::Instant::now();
            while start.elapsed().as_secs() < 6 {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let at = std::time::Instant::now();
            set_text(edit, &long);
            println!("a very long one in {:?}", at.elapsed());
            replace(edit, 5000, 5000, "x");
            let at = std::time::Instant::now();
            restyle(edit);
            println!("one key in it: {:?}", at.elapsed());
            let mut p = POINT { x: 0, y: 0 };
            SendMessageW(edit, EM_SETSEL, 0, 0);
            wheel(edit, -360);
            SendMessageW(edit, EM_GETSCROLLPOS, 0, &mut p as *mut _ as LPARAM);
            println!("wheel scrolled to {}", p.y);
            forget(edit);
            DestroyWindow(parent);
        }
    }
}
