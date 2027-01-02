//! Writes down why Keystone ended when it wasn't asked to. Windows often doesn't keep that.

use crate::config::AppConfig;
use windows_sys::Win32::System::Diagnostics::Debug::{
    SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

/// Which of its windows this process is, such as "--panel".
fn part() -> String {
    std::env::args().nth(1).unwrap_or_else(|| "start".into())
}

pub fn watch() {
    std::panic::set_hook(Box::new(|info| {
        let text = info.to_string().replace('\n', " ");
        AppConfig::log(&format!("Crash in {}: {text}", part()));
    }));
    unsafe { SetUnhandledExceptionFilter(Some(fault)) };
}

unsafe extern "system" fn fault(at: *const EXCEPTION_POINTERS) -> i32 {
    const LET_WINDOWS_GO_ON: i32 = 0;
    if let Some(r) = at.as_ref().and_then(|p| p.ExceptionRecord.as_ref()) {
        // From the start of the program, so that it means the same each time.
        let place = (r.ExceptionAddress as isize) - GetModuleHandleW(std::ptr::null()) as isize;
        let code = r.ExceptionCode as u32;
        let text = format!("Crash in {}: {code:#010x} at {place:#x}", part());
        AppConfig::log(&text);
    }
    LET_WINDOWS_GO_ON
}
