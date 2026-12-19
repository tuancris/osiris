//! `Win32::UI::HiDpi`. Everything is in points, so every window is "96 DPI".

use crate::w::foundation::*;
use crate::w::wam::SYSTEM_METRICS_INDEX;

pub unsafe fn GetDpiForWindow(_: HWND) -> u32 {
    96
}

pub unsafe fn GetDpiForSystem() -> u32 {
    96
}

pub unsafe fn GetSystemMetricsForDpi(i: SYSTEM_METRICS_INDEX, _: u32) -> i32 {
    crate::w::wam::system_metric(i)
}
