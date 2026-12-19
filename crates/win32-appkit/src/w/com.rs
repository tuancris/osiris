//! `Win32::System::Com`: nothing to initialise on macOS.

use crate::core::{HRESULT, Result};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct COINIT(pub i32);
pub const COINIT_APARTMENTTHREADED: COINIT = COINIT(2);
pub const COINIT_MULTITHREADED: COINIT = COINIT(0);
pub const COINIT_DISABLE_OLE1DDE: COINIT = COINIT(4);

impl std::ops::BitOr for COINIT {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct CLSCTX(pub u32);
pub const CLSCTX_INPROC_SERVER: CLSCTX = CLSCTX(1);
pub const CLSCTX_ALL: CLSCTX = CLSCTX(23);

pub unsafe fn CoInitializeEx(_: Option<*const std::ffi::c_void>, _: COINIT) -> HRESULT {
    HRESULT(0)
}

pub unsafe fn CoUninitialize() {}

pub unsafe fn CoTaskMemFree(_: Option<*const std::ffi::c_void>) {}

pub fn _unused() -> Result<()> {
    Ok(())
}
