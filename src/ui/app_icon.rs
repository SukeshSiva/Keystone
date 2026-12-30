//! The icon that Windows shows for a program, as a picture for the page.

use crate::ipc::wide;
use eframe::egui::{Color32, ColorImage};
use std::path::Path;
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    HBITMAP,
};
use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

const SIZE: usize = 32;

pub fn load(file: &Path) -> Option<ColorImage> {
    if !file.is_file() {
        return None;
    }
    let path = wide(&file.to_string_lossy());
    unsafe {
        let mut info: SHFILEINFOW = std::mem::zeroed();
        let size = std::mem::size_of::<SHFILEINFOW>() as u32;
        let what = SHGFI_ICON | SHGFI_LARGEICON;
        if SHGetFileInfoW(path.as_ptr(), 0, &mut info, size, what) == 0 || info.hIcon.is_null() {
            return None;
        }
        let picture = pixels(info.hIcon);
        DestroyIcon(info.hIcon);
        picture
    }
}

unsafe fn pixels(icon: HICON) -> Option<ColorImage> {
    let mut parts: ICONINFO = std::mem::zeroed();
    if GetIconInfo(icon, &mut parts) == 0 {
        return None;
    }
    let color = read(parts.hbmColor);
    let mask = read(parts.hbmMask);
    DeleteObject(parts.hbmColor);
    DeleteObject(parts.hbmMask);
    let (mut color, mask) = (color?, mask?);
    // Old icons have no transparency of their own, only the mask.
    if color.iter().all(|c| c[3] == 0) {
        for (c, m) in color.iter_mut().zip(&mask) {
            c[3] = if m[0] == 0 { 255 } else { 0 };
        }
    }
    let pixels = color
        .iter()
        .map(|c| Color32::from_rgba_unmultiplied(c[2], c[1], c[0], c[3]))
        .collect();
    Some(ColorImage {
        size: [SIZE, SIZE],
        pixels,
    })
}

/// Blue, green, red and transparency, top row first.
unsafe fn read(bitmap: HBITMAP) -> Option<Vec<[u8; 4]>> {
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: SIZE as i32,
        biHeight: -(SIZE as i32),
        biPlanes: 1,
        biBitCount: 32,
        ..std::mem::zeroed()
    };
    let mut out = vec![[0u8; 4]; SIZE * SIZE];
    let dc = GetDC(std::ptr::null_mut());
    let rows = GetDIBits(
        dc,
        bitmap,
        0,
        SIZE as u32,
        out.as_mut_ptr() as _,
        &mut info,
        DIB_RGB_COLORS,
    );
    ReleaseDC(std::ptr::null_mut(), dc);
    (rows as usize == SIZE).then_some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_of_windows_has_an_icon() {
        let root = std::env::var("WINDIR").unwrap();
        let load = |f: &str| super::load(&std::path::Path::new(&root).join(f));
        let icon = load("explorer.exe").unwrap();
        assert!(icon.pixels.iter().any(|p| p.a() == 255));
        assert!(load("not there.exe").is_none());
    }
}
