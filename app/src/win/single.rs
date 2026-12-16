//! One Osiris window per desktop, as in IntelliJ: launching again brings the open window
//! forward (and hands it a file argument) instead of starting a second workbench.
//!
//! Every click on the shortcut starts a process. When Windows Defender is still scanning a
//! freshly installed `osiris.exe` (several seconds for a large binary) nothing appears, people
//! click again, and all queued processes start together once the scan ends. The named mutex
//! makes exactly one of them the workbench; the rest forward to it and exit.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_NAME};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

/// `COPYDATASTRUCT::dwData` tag for "open these paths" (UTF-16, NUL-separated).
pub const OPEN_PATHS: usize = 0x4F53_4952; // "OSIR"

/// How long a second launch waits for the first one's window before opening its own.
const WAIT_MS: u32 = 15_000;

/// The mutex is per desktop: test runs on a private desktop never forward to the user's window.
fn mutex_name() -> HSTRING {
    let mut desk = [0u16; 128];
    let mut used = 0u32;
    let name = unsafe {
        match GetThreadDesktop(GetCurrentThreadId()) {
            Ok(d) if GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, Some(desk.as_mut_ptr().cast()), size_of_val(&desk) as u32, Some(&mut used)).is_ok() => {
                let n = desk.iter().position(|&c| c == 0).unwrap_or(desk.len());
                String::from_utf16_lossy(&desk[..n])
            }
            _ => "Default".into(),
        }
    };
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    HSTRING::from(format!("Local\\OsirisWorkbench.{safe}"))
}

/// Returns `true` when this process should create the workbench. Otherwise an existing window
/// was brought forward (with `paths` opened in it) and the caller exits.
pub fn claim(paths: &[PathBuf]) -> bool {
    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, &mutex_name()) else { return true };
        let mut waited = 0;
        loop {
            // Owner gone (closed, or exited for an update) or never existed: take over.
            let r = WaitForSingleObject(mutex, 0);
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                // Ownership (and the handle) last for the life of the process.
                return true;
            }
            if let Some(hwnd) = visible_workbench() {
                if forward(hwnd, paths) {
                    return false;
                }
            }
            if waited >= WAIT_MS {
                // The first instance never showed a window: don't leave the user with nothing.
                let _ = CloseHandle(mutex);
                return true;
            }
            let step = 50;
            let r = WaitForSingleObject(mutex, step);
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                return true;
            }
            waited += step;
        }
    }
}

fn visible_workbench() -> Option<HWND> {
    unsafe {
        let h = FindWindowW(w!("OsirisWorkbench"), None).ok()?;
        IsWindowVisible(h).as_bool().then_some(h)
    }
}

fn forward(hwnd: HWND, paths: &[PathBuf]) -> bool {
    unsafe {
        if !paths.is_empty() {
            let data = encode(paths);
            let cds = COPYDATASTRUCT { dwData: OPEN_PATHS, cbData: (data.len() * 2) as u32, lpData: data.as_ptr() as *mut _ };
            let mut res = 0usize;
            let ok = SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut res));
            if ok.0 == 0 {
                return false;
            }
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        // A process started by the shell may take the foreground and hand it on.
        let _ = SetForegroundWindow(hwnd);
        true
    }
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

/// Whether this launch should go through `claim`: a dragged-out tab (`osiris <file> <project>`)
/// asks for its own window on purpose.
pub fn applies(args: &[std::ffi::OsString]) -> bool {
    args.len() < 2
}

/// A file argument goes to the open window; a folder argument still opens its own window,
/// since replacing the open project would be a surprise.
pub fn forwardable(arg: Option<&Path>) -> bool {
    arg.is_none_or(|p| !p.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_round_trip_with_unicode() {
        let ps = vec![PathBuf::from(r"C:\dự án\a.py"), PathBuf::from(r"D:\x y\b.xml")];
        assert_eq!(decode(&encode(&ps)), ps);
        assert!(decode(&[]).is_empty());
    }

    #[test]
    fn drag_out_and_folders_keep_their_own_window() {
        use std::ffi::OsString;
        assert!(applies(&[]));
        assert!(applies(&[OsString::from("a.py")]));
        assert!(!applies(&[OsString::from("a.py"), OsString::from(r"C:\p")]));
        assert!(forwardable(None));
        assert!(!forwardable(Some(&std::env::temp_dir())));
    }
}
