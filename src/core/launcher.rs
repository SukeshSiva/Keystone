use crate::config::AppShortcut;
use crate::ipc::{force_foreground, wide};
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows_sys::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, ShowWindow, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL,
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

    let current = current_package_path(target);
    let target = current.as_deref().unwrap_or(target);
    let target = &with_scheme(target);
    // Programs expect to start in their own folder, not in Keystone's.
    let dir = Path::new(target)
        .parent()
        .filter(|p| p.is_absolute())
        .map(|p| wide(&p.to_string_lossy()));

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
            dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    if (res as isize) > 32 {
        Ok(format!("Launched {}", item.name))
    } else {
        Err(format!(
            "Couldn't open {}. Check its path under App shortcuts.",
            item.name
        ))
    }
}

pub fn open_folder(path: &Path) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

/// Opens a page in the browser.
pub fn open_link(address: &str) {
    let to = crate::ipc::wide(address);
    let none = std::ptr::null();
    unsafe {
        let window = std::ptr::null_mut();
        let open = crate::ipc::wide("open");
        ShellExecuteW(
            window,
            open.as_ptr(),
            to.as_ptr(),
            none,
            none,
            SW_SHOWNORMAL,
        );
    }
}

/// Puts a folder in the Recycle Bin. Returns whether it is gone.
pub fn recycle(path: &Path) -> bool {
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
    };
    // A list, which ends with an empty name.
    let mut from = crate::ipc::wide(&path.to_string_lossy());
    from.push(0);
    unsafe {
        let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT) as u16;
        SHFileOperationW(&mut op) == 0 && !path.exists()
    }
}

/// Adds https:// to addresses typed without it, like github.com/me.
fn with_scheme(target: &str) -> String {
    let host = target.split('/').next().unwrap_or("");
    let file = host.to_lowercase();
    let is_file = [".exe", ".lnk", ".bat", ".cmd", ".msc", ".cpl"]
        .iter()
        .any(|e| file.ends_with(e));
    let is_host = host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || ".-".contains(c));
    if is_host && !is_file && !Path::new(target).exists() {
        format!("https://{target}")
    } else {
        target.to_owned()
    }
}

/// Store apps live in a folder named after their version, which an update replaces.
/// Finds the current one for a path that is gone.
fn current_package_path(target: &str) -> Option<String> {
    if Path::new(target).exists() {
        return None;
    }
    let at = target.to_lowercase().find("\\windowsapps\\")?;
    let (package, inside) = target.get(at + 13..)?.split_once('\\')?;
    // Name_Version_Architecture_Resource_PublisherId
    let family = format!(
        "{}_{}",
        package.split('_').next()?,
        package.rsplit('_').next()?
    );
    unsafe {
        let family = wide(&family);
        let (mut count, mut len) = (0u32, 0u32);
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
        );
        if count == 0 {
            return None;
        }
        let mut names = vec![std::ptr::null_mut(); count as usize];
        let mut buf = vec![0u16; len as usize];
        let rc = GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut len,
            buf.as_mut_ptr(),
        );
        if rc != 0 {
            return None;
        }
        names.iter().find_map(|&name| {
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            if GetPackagePathByFullName(name, &mut len, path.as_mut_ptr()) != 0 || len == 0 {
                return None;
            }
            let root = String::from_utf16_lossy(&path[..len as usize - 1]);
            let full = format!("{root}\\{inside}");
            Path::new(&full).exists().then_some(full)
        })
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
            force_foreground(hwnd);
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

pub unsafe fn query_process_path(pid: u32) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_get_a_scheme() {
        assert_eq!(with_scheme("github.com/me"), "https://github.com/me");
        for same in [
            "notepad.exe",
            "https://a.b",
            "C:\\a.b\\c",
            "ms-settings:",
            "calc",
        ] {
            assert_eq!(with_scheme(same), same);
        }
    }
}
