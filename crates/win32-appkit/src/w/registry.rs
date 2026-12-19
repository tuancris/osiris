//! `Win32::System::Registry`. The one value Osiris reads, `AppsUseLightTheme`, answers from the
//! macOS appearance.

use crate::core::{Param, WideArg};
use crate::w::foundation::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct HKEY(pub *mut std::ffi::c_void);
unsafe impl Send for HKEY {}
unsafe impl Sync for HKEY {}

pub const HKEY_CLASSES_ROOT: HKEY = HKEY(0x8000_0000_usize as *mut _);
pub const HKEY_CURRENT_USER: HKEY = HKEY(0x8000_0001_usize as *mut _);
pub const HKEY_LOCAL_MACHINE: HKEY = HKEY(0x8000_0002_usize as *mut _);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct REG_ROUTINE_FLAGS(pub u32);
pub const RRF_RT_REG_DWORD: REG_ROUTINE_FLAGS = REG_ROUTINE_FLAGS(0x10);
pub const RRF_RT_REG_SZ: REG_ROUTINE_FLAGS = REG_ROUTINE_FLAGS(0x2);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct REG_VALUE_TYPE(pub u32);

pub unsafe fn RegGetValueW(
    _: HKEY,
    _key: impl Param<WideArg>,
    value: impl Param<WideArg>,
    _: REG_ROUTINE_FLAGS,
    _: Option<*mut REG_VALUE_TYPE>,
    data: Option<*mut std::ffi::c_void>,
    len: Option<*mut u32>,
) -> WIN32_ERROR {
    let name = value.param().string();
    if name == "AppsUseLightTheme" || name == "SystemUsesLightTheme" {
        let light = !crate::rt::system_dark();
        if let Some(d) = data {
            unsafe { *(d as *mut u32) = light as u32 };
        }
        if let Some(l) = len {
            unsafe { *l = 4 };
        }
        return ERROR_SUCCESS;
    }
    WIN32_ERROR(2)
}
