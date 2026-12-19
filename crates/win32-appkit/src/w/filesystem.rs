//! `Win32::Storage::FileSystem`. Paths have no short (8.3) form on macOS.

use crate::core::{Param, WideArg};

pub unsafe fn GetShortPathNameW(long: impl Param<WideArg>, out: Option<&mut [u16]>) -> u32 {
    let s: Vec<u16> = long.param().string().encode_utf16().collect();
    match out {
        Some(b) if b.len() > s.len() => {
            b[..s.len()].copy_from_slice(&s);
            b[s.len()] = 0;
            s.len() as u32
        }
        _ => s.len() as u32 + 1,
    }
}

pub const FILE_ATTRIBUTE_HIDDEN: u32 = 2;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 4;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
