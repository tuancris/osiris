//! One Osiris per user. LaunchServices already keeps one instance of the app bundle and sends
//! it files opened from Finder or the Dock (`application:openURLs:` → `WM_DROPFILES`), so this
//! keeps only the path encoding shared with Windows.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::LPARAM;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;

const OPEN_PATHS: usize = 0x05_1215;

/// Always the first instance on macOS.
pub fn claim(_paths: &[PathBuf]) -> bool {
    true
}

pub fn encode(paths: &[PathBuf]) -> Vec<u16> {
    let mut v = Vec::new();
    for p in paths {
        v.extend(p.as_os_str().to_string_lossy().encode_utf16());
        v.push(0);
    }
    v
}

pub fn decode(units: &[u16]) -> Vec<PathBuf> {
    units.split(|&c| c == 0).filter(|s| !s.is_empty()).map(|s| PathBuf::from(String::from_utf16_lossy(s))).collect()
}

/// Reads an `OPEN_PATHS` message; `None` for any other WM_COPYDATA.
pub unsafe fn received(lp: LPARAM) -> Option<Vec<PathBuf>> {
    let cds = unsafe { (lp.0 as *const COPYDATASTRUCT).as_ref()? };
    if cds.dwData != OPEN_PATHS || cds.lpData.is_null() || cds.cbData % 2 != 0 {
        return None;
    }
    let units = unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) };
    Some(decode(units))
}

pub fn applies(args: &[std::ffi::OsString]) -> bool {
    args.len() < 2
}

pub fn forwardable(arg: Option<&Path>) -> bool {
    arg.is_none_or(|p| !p.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_round_trip_with_unicode() {
        let ps = vec![PathBuf::from("/Users/a/dự án/a.py"), PathBuf::from("/tmp/x y/b.xml")];
        assert_eq!(decode(&encode(&ps)), ps);
    }
}
