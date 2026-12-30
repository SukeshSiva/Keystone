//! Turns off the screens until the mouse or a key wakes them, while the PC keeps running.
//! It has a process of its own, because Windows would put an idle PC to sleep: that is
//! held off for as long as the screens are off, and no longer.
//!
//! They wake up dim. A bump of the desk isn't someone who is back, so without more than
//! that they turn off again, like a phone. The user turns the brightness up again.

use crate::color::{levels, monitors};
use crate::config::AppConfig;
use std::ffi::c_void;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Power::{
    PowerSettingRegisterNotification, PowerSettingUnregisterNotification, SetThreadExecutionState,
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, ES_CONTINUOUS, ES_SYSTEM_REQUIRED, POWERBROADCAST_SETTING,
};
use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE,
    SC_MONITORPOWER, WM_SYSCOMMAND, WS_POPUP,
};

/// The hand is still on the mouse after the click, which would wake the screens at once.
const STILL: Duration = Duration::from_millis(700);
/// Someone who keeps going for this long has changed their mind.
const STILL_WITHIN: Duration = Duration::from_secs(30);
/// How long the screens get to turn off.
const OFF_WITHIN: Duration = Duration::from_secs(15);

/// In percent.
const DIM: u32 = 10;
const TICK: Duration = Duration::from_millis(100);
/// Someone is back once the mouse or keyboard was used in this many ticks.
const REAL_USE: u32 = 10;
const NOBODY_AFTER: Duration = Duration::from_secs(30);

const OFF: u32 = 0;

/// Returns once someone is back.
pub fn run() -> i32 {
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
    let done = off_and_wait();
    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    match done {
        Ok(()) => 0,
        Err(e) => {
            AppConfig::log(&format!("Turning off the screens failed: {e}"));
            1
        }
    }
}

fn off_and_wait() -> Result<(), &'static str> {
    // Lives until the notifications have stopped.
    let (tx, rx) = channel::<u32>();
    let to = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(display_state),
        Context: &tx as *const Sender<u32> as *mut c_void,
    };
    let mut handle = std::ptr::null_mut();
    let failed = unsafe {
        PowerSettingRegisterNotification(
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_CALLBACK,
            &to as *const _ as HANDLE,
            &mut handle,
        )
    };
    if failed != 0 {
        return Err("Windows doesn't tell when they are on");
    }
    let result = match hands_are_still() {
        true => stay_off(&rx),
        false => Err("the mouse or keyboard was in use"),
    };
    unsafe { PowerSettingUnregisterNotification(handle as _) };
    result
}

fn stay_off(states: &Receiver<u32>) -> Result<(), &'static str> {
    dim();
    loop {
        if !power_off() {
            return Err("no window to ask from");
        }
        wait_until_back(states, OFF_WITHIN)?;
        if someone_is_back(last_input, NOBODY_AFTER) {
            return Ok(());
        }
    }
}

/// Uses the remembered levels, and only asks a monitor that has none.
fn dim() {
    let known = levels::load();
    let known = &known;
    let new = std::thread::scope(|s| {
        let set = |m: monitors::Monitor| {
            let was = known.get(&m.id).copied();
            let was = was.or_else(|| monitors::read_backlight(&m))?;
            let low = levels::dimmed(was, DIM);
            monitors::write_backlight(&m, low.now).then_some((m.id, low))
        };
        let list = monitors::connected(|_, own| own.to_owned());
        let threads: Vec<_> = list.into_iter().map(|m| s.spawn(move || set(m))).collect();
        let done = threads.into_iter().filter_map(|t| t.join().ok().flatten());
        done.collect::<levels::Levels>()
    });
    if !new.is_empty() {
        levels::remember(new);
    }
}

/// Watches until it was more than a bump, or until nothing happened for `nobody_after`.
fn someone_is_back(input: impl Fn() -> u32, nobody_after: Duration) -> bool {
    let (mut last, mut since, mut used) = (input(), Instant::now(), 0);
    while since.elapsed() < nobody_after {
        std::thread::sleep(TICK);
        let now = input();
        if now != last {
            (last, since) = (now, Instant::now());
            used += 1;
            if used >= REAL_USE {
                return true;
            }
        }
    }
    false
}

unsafe extern "system" fn display_state(
    context: *const c_void,
    kind: u32,
    setting: *const c_void,
) -> u32 {
    if kind == PBT_POWERSETTINGCHANGE && !setting.is_null() && !context.is_null() {
        let data = &raw const (*(setting as *const POWERBROADCAST_SETTING)).Data;
        let state = (data as *const u32).read_unaligned();
        let _ = (*(context as *const Sender<u32>)).send(state);
    }
    0
}

/// Off first, then anything else. The state from before is told as well, so "on" alone
/// means nothing.
fn wait_until_back(states: &Receiver<u32>, off_within: Duration) -> Result<(), &'static str> {
    let until = Instant::now() + off_within;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match states.recv_timeout(left) {
            Ok(OFF) => break,
            Ok(_) => {}
            Err(_) => return Err("they stayed on"),
        }
    }
    while states.recv() == Ok(OFF) {}
    Ok(())
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

fn hands_are_still() -> bool {
    let start = Instant::now();
    let (mut last, mut since) = (last_input(), start);
    while since.elapsed() < STILL {
        if start.elapsed() > STILL_WITHIN {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
        let now = last_input();
        if now != last {
            (last, since) = (now, Instant::now());
        }
    }
    true
}

/// Asks through a hidden window of our own, so that no other program is involved.
fn power_off() -> bool {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let none = std::ptr::null_mut();
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            none,
            none,
            none,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return false;
        }
        DefWindowProcW(hwnd, WM_SYSCOMMAND, SC_MONITORPOWER as usize, 2);
        DestroyWindow(hwnd);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_millis(50);

    fn told(states: &[u32]) -> Receiver<u32> {
        let (tx, rx) = channel();
        states.iter().for_each(|s| tx.send(*s).unwrap());
        // Kept, as the real one is: a closed channel would end the wait by itself.
        std::mem::forget(tx);
        rx
    }

    #[test]
    fn waits_for_off_and_then_on() {
        let rx = told(&[1, 2, 0, 0, 1, 0]);
        assert_eq!(wait_until_back(&rx, SOON), Ok(()));
        assert_eq!(rx.try_recv(), Ok(0), "stopped at the first on after off");
    }

    #[test]
    fn a_bump_is_nobody_but_moving_on_is_someone() {
        let start = Instant::now();
        let quiet = Duration::from_millis(400);
        // The time of the last input, when it goes on for this long.
        let used_for = |ms: u64| move || start.elapsed().as_millis().min(ms as u128) as u32;
        assert!(!someone_is_back(used_for(300), quiet));
        assert!(someone_is_back(used_for(60_000), quiet));
    }

    #[test]
    fn gives_up_when_the_screens_stay_on() {
        assert!(wait_until_back(&told(&[1]), SOON).is_err());
    }
}
