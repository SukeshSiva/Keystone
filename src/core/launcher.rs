use crate::config::AppShortcut;
use crate::ipc::wide;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL,
};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct RunningProcess {
    pub exe_name: String,
    pub title: String,
    pub full_path: String,
    pub pid: u32,
}

pub fn execute_shortcut(item: &AppShortcut) -> Result<String, String> {
    let target = item.target.trim();
    if target.is_empty() {
        return Err("Target path or URL is empty.".to_string());
    }

    if item.focus_if_running && !target.contains("://") && !target.ends_with(':') {
        let target_exe = Path::new(target)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !target_exe.is_empty() && try_focus_window_by_exe(&target_exe) {
            return Ok(format!("Focused {}", item.name));
        }
    }

    let op = wide("open");
    let file = wide(target);
    let args = if item.arguments.trim().is_empty() {
        None
    } else {
        Some(wide(item.arguments.trim()))
    };
    let res = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            args.as_ref()
                .map(|a| a.as_ptr())
                .unwrap_or(std::ptr::null()),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res as isize) > 32 {
        Ok(format!("Launched {}", item.name))
    } else {
        Err(format!(
            "Failed to launch '{}' (code {})",
            item.name, res as isize
        ))
    }
}

struct FocusCtx {
    target_exe: String,
    found: bool,
}

fn try_focus_window_by_exe(target_exe: &str) -> bool {
    let mut ctx = FocusCtx {
        target_exe: target_exe.to_lowercase(),
        found: false,
    };
    unsafe {
        EnumWindows(Some(focus_enum_cb), (&mut ctx as *mut FocusCtx) as LPARAM);
    }
    ctx.found
}

unsafe extern "system" fn focus_enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut FocusCtx);
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    if GetWindowTextLengthW(hwnd) == 0 {
        return 1;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return 1;
    }
    if let Some(path) = query_process_path(pid) {
        let exe = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if exe == ctx.target_exe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
            ctx.found = true;
            return 0;
        }
    }
    1
}

pub fn list_running_apps() -> Vec<RunningProcess> {
    let seen: HashSet<String> = HashSet::new();
    let own_pid = unsafe { GetCurrentProcessId() };

    struct EnumCtx {
        own_pid: u32,
        seen: HashSet<String>,
        rows: Vec<RunningProcess>,
    }

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut EnumCtx);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len <= 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.own_pid {
            return 1;
        }
        let Some(full_path) = query_process_path(pid) else {
            return 1;
        };
        let exe_name = Path::new(&full_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if exe_name.is_empty() {
            return 1;
        }
        let key = exe_name.to_lowercase();
        if !ctx.seen.insert(key) {
            return 1;
        }
        let mut buf = vec![0u16; (title_len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..copied.max(0) as usize]);
        ctx.rows.push(RunningProcess {
            exe_name,
            title,
            full_path,
            pid,
        });
        1
    }

    let mut ctx = EnumCtx {
        own_pid,
        seen,
        rows: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(cb), (&mut ctx as *mut EnumCtx) as LPARAM);
    }
    let mut results = ctx.rows;
    results.sort_by(|a, b| a.exe_name.to_lowercase().cmp(&b.exe_name.to_lowercase()));
    results
}

unsafe fn query_process_path(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h.is_null() {
        return None;
    }
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(h);
    if ok == 0 || len == 0 {
        return None;
    }
    Some(
        OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .to_string(),
    )
}
