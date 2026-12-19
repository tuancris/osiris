//! Small macOS services behind the Win32 names the workbench uses: the pasteboard, open and
//! save panels, alerts and Dock attention.

use std::path::PathBuf;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{HICON, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MessageBoxW};
use windows::core::HSTRING;

#[cfg(test)]
thread_local! { static TEST_CLIPBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) }; }
#[cfg(test)]
pub fn clipboard_get(_: HWND) -> Option<String> {
    TEST_CLIPBOARD.with(|c| c.borrow().clone())
}
#[cfg(test)]
pub fn clipboard_set(_: HWND, text: &str) {
    TEST_CLIPBOARD.with(|c| *c.borrow_mut() = Some(text.to_owned()));
}

#[cfg(not(test))]
pub fn clipboard_get(_: HWND) -> Option<String> {
    windows::mac::pasteboard_text().map(|t| t.replace("\r\n", "\n"))
}

#[cfg(not(test))]
pub fn clipboard_set(_: HWND, text: &str) {
    windows::mac::set_pasteboard_text(text);
}

pub fn pick(_: HWND, folder: bool) -> Option<PathBuf> {
    windows::mac::pick_path(folder, if folder { "Open Project" } else { "Open File" })
}

pub fn save_path(_: HWND, title: &str, name: &str) -> Option<PathBuf> {
    windows::mac::save_path(title, name)
}

pub fn new_duckdb(_: HWND) -> Option<PathBuf> {
    let p = windows::mac::save_path("New DuckDB Database File", "database.duckdb")?;
    Some(if p.extension().is_none() { p.with_extension("duckdb") } else { p })
}

pub fn info(hwnd: HWND, title: &str, text: &str) {
    unsafe { MessageBoxW(Some(hwnd), &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONINFORMATION) };
}

pub fn warn(hwnd: HWND, title: &str, text: &str) {
    unsafe { MessageBoxW(Some(hwnd), &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONWARNING) };
}

/// The bundle's icns is the Dock and window icon; nothing to build.
pub fn icon_from_ico(_ico: &[u8], _size: i32) -> Option<HICON> {
    Some(HICON(1 as *mut _))
}

/// Bounces the Dock icon while Osiris is in the background (the toast on Windows).
pub fn os_notify(_hwnd: HWND, title: &str, body: &str) {
    if cfg!(test) {
        return;
    }
    windows::mac::os_notify(title, body);
}
