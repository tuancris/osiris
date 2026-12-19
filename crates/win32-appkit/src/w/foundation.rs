//! `Win32::Foundation`: handles, message parameters and geometry.

use std::ffi::c_void;

pub use crate::core::BOOL;

macro_rules! handle {
    ($($name:ident),*) => {$(
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(transparent)]
        pub struct $name(pub *mut c_void);
        impl Default for $name {
            fn default() -> Self { Self(std::ptr::null_mut()) }
        }
        impl $name {
            pub fn is_invalid(&self) -> bool { self.0.is_null() || self.0 as isize == -1 }
        }
        // Handles are plain identifiers here; Win32 lets any thread pass them around too.
        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}
    )*};
}

handle!(HWND, HANDLE, HGLOBAL, HINSTANCE, HMODULE, HLOCAL);

impl From<HMODULE> for HINSTANCE {
    fn from(h: HMODULE) -> Self {
        HINSTANCE(h.0)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct WPARAM(pub usize);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct LPARAM(pub isize);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct LRESULT(pub isize);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct FILETIME {
    pub dwLowDateTime: u32,
    pub dwHighDateTime: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct SYSTEMTIME {
    pub wYear: u16,
    pub wMonth: u16,
    pub wDayOfWeek: u16,
    pub wDay: u16,
    pub wHour: u16,
    pub wMinute: u16,
    pub wSecond: u16,
    pub wMilliseconds: u16,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct WIN32_ERROR(pub u32);

impl WIN32_ERROR {
    pub fn is_ok(self) -> bool {
        self == ERROR_SUCCESS
    }

    pub fn to_hresult(self) -> crate::core::HRESULT {
        crate::core::HRESULT((self.0 & 0xffff | 0x8007_0000) as i32)
    }
}

pub const ERROR_SUCCESS: WIN32_ERROR = WIN32_ERROR(0);
pub const ERROR_ALREADY_EXISTS: WIN32_ERROR = WIN32_ERROR(183);
pub const ERROR_INSUFFICIENT_BUFFER: WIN32_ERROR = WIN32_ERROR(122);

pub const GENERIC_READ: GENERIC_ACCESS_RIGHTS = GENERIC_ACCESS_RIGHTS(0x8000_0000);
pub const GENERIC_WRITE: GENERIC_ACCESS_RIGHTS = GENERIC_ACCESS_RIGHTS(0x4000_0000);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct GENERIC_ACCESS_RIGHTS(pub u32);

pub unsafe fn GetLastError() -> WIN32_ERROR {
    WIN32_ERROR(std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32)
}

pub unsafe fn CloseHandle(h: HANDLE) -> crate::core::Result<()> {
    crate::w::threading::close(h);
    Ok(())
}

pub const fn MAKELPARAM(lo: u16, hi: u16) -> LPARAM {
    LPARAM(((hi as u32) << 16 | lo as u32) as i32 as isize)
}
