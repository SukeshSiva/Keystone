//! Programs without a window that can't outlive Keystone.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// A program without a window. It and what it started end when this is dropped, or when
/// this process ends in any way.
pub struct Leashed {
    pub child: Child,
    job: HANDLE,
}

// The handle works from any thread.
unsafe impl Send for Leashed {}

impl Drop for Leashed {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.job) };
    }
}

/// What it writes can be read from it.
pub fn run_leashed(command: &mut Command) -> std::io::Result<Leashed> {
    leash(command.stdout(Stdio::piped()).stderr(Stdio::piped()))
}

/// What it writes goes where the command says.
pub fn leash(command: &mut Command) -> std::io::Result<Leashed> {
    let child = command
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as _,
            std::mem::size_of_val(&info) as u32,
        );
        AssignProcessToJobObject(job, child.as_raw_handle());
        Ok(Leashed { child, job })
    }
}
