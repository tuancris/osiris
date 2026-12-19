//! `Win32::Graphics::Dwm`: the dark title bar attribute sets the window's AppKit appearance.

use crate::core::Result;
use crate::rt;
use crate::w::controls::MARGINS;
use crate::w::foundation::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct DWMWINDOWATTRIBUTE(pub i32);

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
pub const DWMWA_WINDOW_CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
pub const DWMWA_BORDER_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
pub const DWMWA_CAPTION_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(35);

pub unsafe fn DwmSetWindowAttribute(hwnd: HWND, attr: DWMWINDOWATTRIBUTE, value: *const std::ffi::c_void, _: u32) -> Result<()> {
    if attr == DWMWA_USE_IMMERSIVE_DARK_MODE && !value.is_null() {
        rt::set_dark(hwnd, unsafe { *(value as *const i32) } != 0);
    }
    Ok(())
}

pub unsafe fn DwmExtendFrameIntoClientArea(_: HWND, _: *const MARGINS) -> Result<()> {
    Ok(())
}
