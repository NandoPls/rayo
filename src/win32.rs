//! Lo minimo de Win32 que winit no expone: esquinas redondeadas y color del borde (Windows 11).

use std::ffi::c_void;

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[link(name = "dwmapi", kind = "raw-dylib")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const c_void, size: u32) -> i32;
}

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWCP_ROUND: u32 = 2;

fn set(hwnd: isize, attr: u32, v: u32) {
    // En Windows 10 los atributos nuevos fallan sin efecto: se ignora el error.
    unsafe { DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as *const c_void, 4) };
}

/// `border` en 0xRRGGBB.
pub fn style(window: &Window, border: u32) {
    let Ok(h) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(h) = h.as_raw() else {
        return;
    };
    let hwnd = h.hwnd.get();
    set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    // COLORREF es 0x00BBGGRR.
    let bgr = (border & 0xff) << 16 | (border & 0xff00) | (border >> 16 & 0xff);
    set(hwnd, DWMWA_BORDER_COLOR, bgr);
}
