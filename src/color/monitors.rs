//! The connected monitors, and everything Windows lets us set on them: color
//! profiles, the live gamma ramp and the monitor's own controls (DDC/CI).

use super::engine::{self, Settings};
use super::icc;
use super::panel::{Source, Specs};
use crate::core::display;
use crate::ipc::wide;
use std::path::Path;
use windows_sys::core::PWSTR;
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::{GetLastError, LocalFree, LUID, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, GetMonitorInfoW, MonitorFromPoint, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::ColorSystem::*;

pub const BACKLIGHT: u8 = 0x10;
pub const CONTRAST: u8 = 0x12;
pub const RED: u8 = 0x16;
pub const GREEN: u8 = 0x18;
pub const BLUE: u8 = 0x1A;
pub const PICTURE_MODE: u8 = 0x14;
pub const CONTROLS: [u8; 5] = [BACKLIGHT, CONTRAST, RED, GREEN, BLUE];

/// A monitor that is on.
#[derive(Clone, Debug)]
pub struct Monitor {
    pub id: String,
    /// The user's name for it, or its own.
    pub name: String,
    pub model: String,
    pub device: String,
    pub adapter: (u32, i32),
    pub source: u32,
    pub hdr: bool,
    /// Its place on the desktop.
    pub origin: (i32, i32),
    pub reported: Option<[f64; 8]>,
    pub specs: Specs,
}

impl Monitor {
    fn luid(&self) -> LUID {
        LUID {
            LowPart: self.adapter.0,
            HighPart: self.adapter.1,
        }
    }

    /// Where windows can go on it, clear of the taskbar.
    pub fn work_area(&self) -> Option<RECT> {
        let at = display::source_origin(self.luid(), self.source)?;
        unsafe {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let h = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
            (GetMonitorInfoW(h, &mut info) != 0).then_some(info.rcWork)
        }
    }
}

/// The monitors that are on, from left to right.
pub fn connected(label: impl Fn(&str, &str) -> String) -> Vec<Monitor> {
    let mut list: Vec<(i32, Monitor)> = Vec::new();
    for o in display::active_outputs() {
        // A duplicated screen shares one picture, so it is corrected once.
        if o.gdi_name.is_empty() || list.iter().any(|(_, m)| m.device == o.gdi_name) {
            continue;
        }
        let model = model_of(&o.stable_id);
        let reported = reported_primaries(&model);
        let mut m = (
            o.origin.x,
            Monitor {
                name: label(&o.stable_id, &o.hardware_name),
                reported,
                specs: Specs {
                    own_bits: edid(&model).and_then(|e| bits_from_edid(&e)),
                    sent_bits: o.bits,
                    gamut: reported.map(|g| (g, Source::Monitor)),
                },
                id: o.stable_id,
                model,
                device: o.gdi_name,
                adapter: (o.adapter.LowPart, o.adapter.HighPart),
                source: o.source_id,
                hdr: o.hdr,
                origin: (o.origin.x, o.origin.y),
            },
        );
        if reported.is_none() {
            m.1.specs.gamut = windows_gamut(&m.1).map(|g| (g, Source::Windows));
        }
        list.push(m);
    }
    list.sort_by_key(|(x, _)| *x);
    let mut list: Vec<_> = list.into_iter().map(|(_, m)| m).collect();
    number_twins(&mut list);
    list
}

/// Where a monitor is among the others, in words. Empty when that wouldn't be clear.
pub fn side(id: &str, all: &[Monitor]) -> &'static str {
    let spread = |axis: fn(&Monitor) -> i32| {
        let v = || all.iter().map(axis);
        v().max().unwrap_or(0) - v().min().unwrap_or(0)
    };
    let (x, y): (fn(&Monitor) -> i32, fn(&Monitor) -> i32) = (|m| m.origin.0, |m| m.origin.1);
    let across = spread(x) >= spread(y);
    let axis = if across { x } else { y };
    let mut places: Vec<i32> = all.iter().map(axis).collect();
    places.sort();
    places.dedup();
    let Some(m) = all.iter().find(|m| m.id == id) else {
        return "";
    };
    // Two in the same place, or too many for words.
    if places.len() != all.len() {
        return "";
    }
    let at = places.iter().position(|p| *p == axis(m));
    match (all.len(), at, across) {
        (2 | 3, Some(0), true) => "Left screen",
        (2 | 3, Some(0), false) => "Top screen",
        (3, Some(1), _) => "Middle screen",
        (2, Some(1), true) | (3, Some(2), true) => "Right screen",
        (2, Some(1), false) | (3, Some(2), false) => "Bottom screen",
        _ => "",
    }
}

/// Two of the same model would be impossible to tell apart.
fn number_twins(list: &mut [Monitor]) {
    let names: Vec<_> = list.iter().map(|m| m.name.clone()).collect();
    for (i, m) in list.iter_mut().enumerate() {
        if names.iter().filter(|n| **n == names[i]).count() > 1 {
            let n = names[..=i].iter().filter(|n| **n == names[i]).count();
            m.name = format!("{} ({n})", names[i]);
        }
    }
}

/// `MSI30C3` out of `\\?\DISPLAY#MSI30C3#5&...`.
fn model_of(stable_id: &str) -> String {
    let mut parts = stable_id.split('#');
    match (parts.next(), parts.next()) {
        (Some(_), Some(model)) => model.to_owned(),
        _ => stable_id.to_owned(),
    }
}

/// The monitor's own description.
fn edid(model: &str) -> Option<Vec<u8>> {
    let root = format!("SYSTEM\\CurrentControlSet\\Enum\\DISPLAY\\{model}");
    let read = |i: String| read_binary(&format!("{root}\\{i}\\Device Parameters"), "EDID");
    let mut all = subkeys(&root).into_iter().filter_map(read);
    all.find(|e| e.len() >= 128)
}

/// The primaries in the monitor's own description (EDID), if they are plausible.
pub fn reported_primaries(model: &str) -> Option<[f64; 8]> {
    primaries_from_edid(&edid(model)?)
}

/// Bits per color. Only descriptions from version 1.4 on can have it.
fn bits_from_edid(e: &[u8]) -> Option<u32> {
    let (version, input) = (*e.get(19)?, *e.get(20)?);
    let code = u32::from(input >> 4 & 7);
    (version >= 4 && input & 0x80 != 0 && (1..=6).contains(&code)).then_some(4 + 2 * code)
}

/// The primaries in the color profile that Windows has for it, such as from its driver.
fn windows_gamut(m: &Monitor) -> Option<[f64; 8]> {
    let name = current_profile(m).filter(|n| !super::store::is_ours(n))?;
    let root = std::env::var_os("WINDIR")?;
    let folder = std::path::Path::new(&root).join("System32\\spool\\drivers\\color");
    icc::primaries(&std::fs::read(folder.join(name)).ok()?)
}

fn primaries_from_edid(e: &[u8]) -> Option<[f64; 8]> {
    if e.len() < 128 {
        return None;
    }
    let mut v: [f64; 8] = std::array::from_fn(|i| {
        let low = (e[25 + i / 4] >> (6 - 2 * (i % 4))) & 3;
        ((e[27 + i] as u32) << 2 | low as u32) as f64 / 1024.0
    });
    v[6..].copy_from_slice(&engine::SRGB[6..]);
    (v[0] > 0.5 && v[3] > 0.45 && v[5] > 0.01 && v[5] < 0.2).then_some(v)
}

fn subkeys(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut key = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            wide(path).as_ptr(),
            0,
            KEY_READ,
            &mut key,
        ) != 0
        {
            return out;
        }
        loop {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let null = std::ptr::null_mut();
            let i = out.len() as u32;
            let r = RegEnumKeyExW(
                key,
                i,
                name.as_mut_ptr(),
                &mut len,
                null as _,
                null as _,
                null as _,
                null as _,
            );
            if r != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        RegCloseKey(key);
    }
    out
}

fn read_binary(path: &str, value: &str) -> Option<Vec<u8>> {
    let mut data = vec![0u8; 1024];
    let mut len = data.len() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(path).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            data.as_mut_ptr() as _,
            &mut len,
        )
    };
    data.truncate(len as usize);
    (r == 0).then_some(data)
}

// ---- live gamma ramp ----

pub type Ramp = [u16; 768];

/// The sliders' curves as a ramp, blended toward neutral by `strength`.
pub fn ramp(s: &Settings, strength: f64) -> Ramp {
    std::array::from_fn(|i| {
        let x = (i % 256) as f64 / 255.0;
        let v = x + (engine::curve(s, i / 256, x) - x) * strength;
        (v * 65535.0).round_ties_even() as u16
    })
}

fn with_dc<T>(device: &str, f: impl FnOnce(HDC) -> T) -> Option<T> {
    unsafe {
        let null = std::ptr::null();
        let dc = CreateDCW(null, wide(device).as_ptr(), null, null as _);
        if dc.is_null() {
            return None;
        }
        let r = f(dc);
        DeleteDC(dc);
        Some(r)
    }
}

pub fn write_ramp(device: &str, r: &Ramp) -> bool {
    with_dc(device, |dc| unsafe {
        SetDeviceGammaRamp(dc, r.as_ptr() as _) != 0
    }) == Some(true)
}

pub fn read_ramp(device: &str) -> Option<Ramp> {
    let mut r = [0u16; 768];
    let ok = with_dc(device, |dc| unsafe {
        GetDeviceGammaRamp(dc, r.as_mut_ptr() as _) != 0
    });
    (ok == Some(true)).then_some(r)
}

/// Windows refuses ramps far from neutral. Applies as much as it takes and returns that
/// share, or `None` if it takes nothing at all.
pub fn write_live(device: &str, s: &Settings) -> Option<f64> {
    let accepted = |i: u32| write_ramp(device, &ramp(s, i as f64 / 20.0));
    if accepted(20) {
        return Some(1.0);
    }
    // The most that Windows takes, in few tries, because each one takes time.
    let (mut good, mut bad) = (None, 20);
    while bad > good.map_or(0, |g| g + 1) {
        let middle = (good.map_or(0, |g| g + 1) + bad) / 2;
        match accepted(middle) {
            true => good = Some(middle),
            false => bad = middle,
        }
    }
    good.map(|g| g as f64 / 20.0)
}

// ---- Windows color profiles ----

const USER: WCS_PROFILE_MANAGEMENT_SCOPE = WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER;

/// The file name of the profile in use on this monitor.
pub fn current_profile(m: &Monitor) -> Option<String> {
    unsafe {
        let mut name: PWSTR = std::ptr::null_mut();
        let hr = ColorProfileGetDisplayDefault(
            USER,
            m.luid(),
            m.source,
            CPT_ICC,
            CPST_STANDARD_DISPLAY_COLOR_MODE,
            &mut name,
        );
        if hr != 0 || name.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *name.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        LocalFree(name as _);
        s.rsplit('\\').next().map(str::to_owned)
    }
}

/// Copies a profile to where Windows keeps them.
pub fn install_profile(path: &Path) -> Result<(), String> {
    let path = wide(&path.to_string_lossy());
    if unsafe { InstallColorProfileW(std::ptr::null(), path.as_ptr()) } != 0 {
        return Ok(());
    }
    let code = unsafe { GetLastError() };
    Err(format!(
        "Windows didn't take the color profile (error {code})"
    ))
}

pub fn uninstall_profile(name: &str) {
    unsafe { UninstallColorProfileW(std::ptr::null(), wide(name).as_ptr(), 1) };
}

/// Makes an installed profile the one in use on this monitor.
pub fn use_profile(m: &Monitor, name: &str) -> Result<(), String> {
    let hr = unsafe {
        ColorProfileAddDisplayAssociation(USER, wide(name).as_ptr(), m.luid(), m.source, 1, 0)
    };
    if hr == 0 && current_profile(m).as_deref() == Some(name) {
        return Ok(());
    }
    // Adding one that is on the monitor's list already doesn't switch to it.
    let hr = unsafe {
        ColorProfileSetDisplayDefaultAssociation(
            USER,
            wide(name).as_ptr(),
            CPT_ICC,
            CPST_STANDARD_DISPLAY_COLOR_MODE,
            m.luid(),
            m.source,
        )
    };
    if hr == 0 {
        return Ok(());
    }
    Err(format!(
        "Windows couldn't use the profile on {} (code {hr:08X})",
        m.name
    ))
}

pub fn stop_profile(m: &Monitor, name: &str) -> bool {
    let name = wide(name);
    unsafe { ColorProfileRemoveDisplayAssociation(USER, name.as_ptr(), m.luid(), m.source, 0) == 0 }
}

#[cfg(test)]
pub fn is_valid_profile(icc: &[u8]) -> bool {
    unsafe {
        let p = PROFILE {
            dwType: PROFILE_MEMBUFFER,
            pProfileData: icc.as_ptr() as _,
            cbDataSize: icc.len() as u32,
        };
        let h = OpenColorProfileW(&p, 1, 1, 3);
        if h == 0 {
            return false;
        }
        let mut valid = 0;
        let ok = IsColorProfileValid(h, &mut valid) != 0 && valid != 0;
        CloseColorProfile(h);
        ok
    }
}

// ---- the monitor's own controls ----

/// A control's value and its highest value.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Control {
    pub now: u32,
    pub max: u32,
}

/// Opens a monitor's own controls for `f`. Every call takes tens of milliseconds.
fn with_controls<T>(m: &Monitor, f: impl FnOnce(*mut core::ffi::c_void) -> T) -> Option<T> {
    let area = m.work_area()?;
    let at = POINT {
        x: (area.left + area.right) / 2,
        y: (area.top + area.bottom) / 2,
    };
    unsafe {
        let h = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let mut n = 0;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n) == 0 || n == 0 {
            return None;
        }
        let mut list = vec![std::mem::zeroed::<PHYSICAL_MONITOR>(); n as usize];
        if GetPhysicalMonitorsFromHMONITOR(h, n, list.as_mut_ptr()) == 0 {
            return None;
        }
        let first = std::ptr::addr_of!(list[0].hPhysicalMonitor).read_unaligned();
        let r = f(first);
        DestroyPhysicalMonitors(n, list.as_ptr());
        Some(r)
    }
}

/// Monitors now and then miss a question, so it is asked again.
fn read_surely(h: *mut core::ffi::c_void, code: u8) -> Option<Control> {
    read(h, code).or_else(|| {
        std::thread::sleep(std::time::Duration::from_millis(60));
        read(h, code)
    })
}

fn read(h: *mut core::ffi::c_void, code: u8) -> Option<Control> {
    let (mut now, mut max) = (0, 0);
    let null = std::ptr::null_mut();
    let ok = unsafe { GetVCPFeatureAndVCPFeatureReply(h, code, null, &mut now, &mut max) };
    (ok != 0).then_some(Control {
        now,
        max: max.clamp(1, 255),
    })
}

/// Gives up with nothing when `busy` says that it would be in the way.
pub fn read_controls(m: &Monitor, busy: impl Fn() -> bool) -> Option<Vec<(u8, Control)>> {
    let list = with_controls(m, |h| {
        let mut out = Vec::new();
        let codes = CONTROLS.into_iter().chain([PICTURE_MODE]);
        for (i, code) in codes.filter(|&c| !ignores(&m.model, c)).enumerate() {
            // Silence takes long, so don't go through all of them for it.
            if i == 2 && out.is_empty() {
                break;
            }
            if busy() {
                return None;
            }
            out.extend(read_surely(h, code).map(|c| (code, c)));
        }
        Some(out)
    });
    list.unwrap_or(Some(Vec::new()))
}

/// Whether these are all the controls that Keystone has sliders for.
pub fn complete(m: &Monitor, known: impl Fn(u8) -> bool) -> bool {
    CONTROLS
        .into_iter()
        .all(|c| known(c) || ignores(&m.model, c))
}

/// Sets one control and returns what the monitor made of it. `None` if it didn't say.
pub fn write_control(
    m: &Monitor,
    code: u8,
    value: u32,
    enough: impl Fn() -> bool,
) -> Option<Control> {
    with_controls(m, |h| {
        let _ = unsafe { SetVCPFeature(h, code, value) };
        // Many take a moment before they answer again, or before they show the new value.
        let mut now = None;
        for _ in 0..6 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if enough() {
                return None;
            }
            now = read(h, code).or(now);
            if now.is_some_and(|n| n.now == value) {
                break;
            }
        }
        now
    })?
}

/// The brightness alone, which is much quicker than all the controls.
pub fn read_backlight(m: &Monitor) -> Option<Control> {
    with_controls(m, |h| read_surely(h, BACKLIGHT))?
}

/// Sets the brightness without asking for it back, because answers are what is slow.
pub fn write_backlight(m: &Monitor, value: u32) -> bool {
    let set = |h| unsafe { SetVCPFeature(h, BACKLIGHT, value) != 0 };
    let twice = |h| {
        set(h) || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            set(h)
        }
    };
    with_controls(m, twice).unwrap_or(false)
}

/// Controls a monitor accepts but does nothing with, found by testing.
fn ignores(model: &str, code: u8) -> bool {
    model == "BNQ812D" && matches!(code, RED | GREEN | BLUE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_comes_from_the_device_path() {
        let id = r"\\?\DISPLAY#MSI30C3#5&2bc3&0&UID1#{e6f0}";
        assert_eq!(model_of(id), "MSI30C3");
        assert_eq!(model_of("TGT_4_HDMI"), "TGT_4_HDMI");
    }

    #[test]
    fn twins_get_numbers() {
        let m = |name: &str| Monitor {
            id: String::new(),
            name: name.into(),
            model: String::new(),
            device: String::new(),
            adapter: (0, 0),
            source: 0,
            hdr: false,
            origin: (0, 0),
            reported: None,
            specs: Specs::default(),
        };
        let mut l = [m("Dell"), m("BenQ"), m("Dell")];
        number_twins(&mut l);
        assert_eq!(l.map(|m| m.name), ["Dell (1)", "BenQ", "Dell (2)"]);
    }

    #[test]
    fn sides_are_named_only_when_clear() {
        let all = |at: &[(i32, i32)]| -> Vec<Monitor> {
            let one = |(i, o): (usize, &(i32, i32))| Monitor {
                id: i.to_string(),
                name: String::new(),
                model: String::new(),
                device: String::new(),
                adapter: (0, 0),
                source: 0,
                hdr: false,
                origin: *o,
                reported: None,
                specs: Specs::default(),
            };
            at.iter().enumerate().map(one).collect()
        };
        let sides = |at: &[(i32, i32)]| -> Vec<&str> {
            let all = all(at);
            all.iter().map(|m| side(&m.id, &all)).collect()
        };
        assert_eq!(
            sides(&[(0, 0), (-2560, 40)]),
            ["Right screen", "Left screen"]
        );
        assert_eq!(
            sides(&[(100, 0), (0, 1440)]),
            ["Top screen", "Bottom screen"]
        );
        let three = sides(&[(-9, 0), (0, 0), (9, 3)]);
        assert_eq!(three, ["Left screen", "Middle screen", "Right screen"]);
        assert_eq!(sides(&[(0, 0)]), [""]);
        assert_eq!(sides(&[(0, 0), (9, 0), (9, 5)]), ["", "", ""]);
    }

    #[test]
    fn a_neutral_ramp_is_a_straight_line() {
        let r = ramp(&Settings::default(), 1.0);
        for i in 0..768 {
            assert_eq!(r[i], (i % 256) as u16 * 257);
        }
    }

    #[test]
    fn nonsense_descriptions_are_ignored() {
        assert_eq!(primaries_from_edid(&[0; 128]), None);
        assert_eq!(primaries_from_edid(&[0; 20]), None);
    }

    #[test]
    fn color_depth_comes_from_newer_descriptions_only() {
        let mut e = [0; 128];
        // As the BenQ EW270Q and the MSI MP275 have it.
        (e[19], e[20]) = (4, 0xB5);
        assert_eq!(bits_from_edid(&e), Some(10));
        (e[19], e[20]) = (3, 0x80);
        assert_eq!(bits_from_edid(&e), None);
        (e[19], e[20]) = (4, 0x80);
        assert_eq!(bits_from_edid(&e), None);
    }

    #[test]
    #[ignore]
    fn zz_specs() {
        for m in connected(|_, n| n.to_owned()) {
            println!("SPECS {}: {} {:?}", m.name, m.specs.words(), m.specs);
        }
    }
}
