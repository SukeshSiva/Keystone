//! After how long without a key or the mouse Windows puts the monitors to sleep. It is the
//! setting of Windows itself, so a video that plays still keeps them on.

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::SystemServices::{
    GUID_VIDEO_POWERDOWN_TIMEOUT, GUID_VIDEO_SUBGROUP,
};

/// In minutes.
pub const CHOICES: [u32; 7] = [1, 3, 5, 10, 15, 30, 60];
/// For monitors that never slept until now.
pub const USUAL: u32 = 5;

pub fn label(minutes: u32) -> String {
    match minutes {
        0 => "Never".into(),
        60 => "1 hour".into(),
        m if m % 60 == 0 => format!("{} hours", m / 60),
        m => format!("{m} min"),
    }
}

/// Runs with the power plan in use. A laptop has a time of its own for the battery.
fn with_plan(run: impl FnOnce(*const GUID, bool) -> u32) -> bool {
    let mut plan = std::ptr::null_mut();
    unsafe {
        if PowerGetActiveScheme(std::ptr::null_mut(), &mut plan) != 0 || plan.is_null() {
            return false;
        }
        let mut power: SYSTEM_POWER_STATUS = std::mem::zeroed();
        let battery = GetSystemPowerStatus(&mut power) != 0 && power.ACLineStatus == 0;
        let done = run(plan, battery) == 0;
        LocalFree(plan as _);
        done
    }
}

/// In minutes, 0 for never.
pub fn get() -> Option<u32> {
    let mut seconds = 0;
    let read = with_plan(|plan, battery| {
        let read = match battery {
            true => PowerReadDCValueIndex,
            false => PowerReadACValueIndex,
        };
        let (group, setting) = (&GUID_VIDEO_SUBGROUP, &GUID_VIDEO_POWERDOWN_TIMEOUT);
        unsafe { read(std::ptr::null_mut(), plan, group, setting, &mut seconds) }
    });
    read.then(|| seconds.div_ceil(60))
}

pub fn set(minutes: u32) -> bool {
    with_plan(|plan, battery| {
        let write = match battery {
            true => PowerWriteDCValueIndex,
            false => PowerWriteACValueIndex,
        };
        let (group, setting) = (&GUID_VIDEO_SUBGROUP, &GUID_VIDEO_POWERDOWN_TIMEOUT);
        let none = std::ptr::null_mut();
        unsafe {
            match write(none, plan, group, setting, minutes * 60) {
                0 => PowerSetActiveScheme(none, plan), // Or it only counts after a restart.
                failed => failed,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_well() {
        let all = [0, 1, 45, 60, 90, 120].map(label);
        assert_eq!(
            all,
            ["Never", "1 min", "45 min", "1 hour", "90 min", "2 hours"]
        );
    }

    #[test]
    fn windows_tells_the_time() {
        assert!(get().is_some());
    }

    /// Changes the setting of this PC for a moment.
    #[test]
    #[ignore]
    fn windows_takes_a_new_time() {
        let before = get().unwrap();
        let other = if before == 10 { 15 } else { 10 };
        let took = set(other);
        let now = get();
        assert!(set(before));
        assert!(took);
        assert_eq!((now, get()), (Some(other), Some(before)));
    }
}
