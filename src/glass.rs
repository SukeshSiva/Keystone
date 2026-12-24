//! Frosted glass window backgrounds.

use crate::ipc::wide;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Controls::MARGINS;

#[repr(C)]
struct AccentPolicy {
    state: i32,
    flags: i32,
    color: u32, // AABBGGRR
    animation: i32,
}

#[repr(C)]
struct CompositionData {
    attribute: u32,
    data: *mut AccentPolicy,
    size: usize,
}

unsafe fn dwm_set(hwnd: HWND, attribute: u32, value: i32) {
    DwmSetWindowAttribute(hwnd, attribute, &value as *const _ as *const _, 4);
}

/// Blurs what is behind a borderless window, tinted by `rgb` at `alpha`. Unlike
/// the system backdrop it stays while the window is inactive.
pub fn frost(hwnd: HWND, rgb: [u8; 3], alpha: u8) {
    type SetAttribute = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;
    unsafe {
        dwm_set(hwnd, 33, 2); // Rounded corners
        let user32 = GetModuleHandleW(wide("user32.dll").as_ptr());
        let Some(f) = GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr() as _) else {
            return;
        };
        let f: SetAttribute = std::mem::transmute(f);
        let mut policy = AccentPolicy {
            state: 4, // Acrylic
            flags: 0,
            color: u32::from_le_bytes([rgb[0], rgb[1], rgb[2], alpha]),
            animation: 0,
        };
        let mut data = CompositionData {
            attribute: 19, // Accent policy
            data: &mut policy,
            size: std::mem::size_of::<AccentPolicy>(),
        };
        f(hwnd, &mut data);
    }
}

/// The system's own backdrop, for a normal window with a title bar.
pub fn backdrop(hwnd: HWND) {
    unsafe {
        dwm_set(hwnd, 20, 1); // Dark title bar
        dwm_set(hwnd, 38, 3); // Acrylic
        let all = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        DwmExtendFrameIntoClientArea(hwnd, &all);
    }
}
