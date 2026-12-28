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
    set_test_media(None);
}

#[cfg(not(test))]
pub fn clipboard_get(_: HWND) -> Option<String> {
    windows::mac::pasteboard_text().map(|t| t.replace("\r\n", "\n"))
}

/// What a paste into an agent composer brings besides plain text.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    /// Files copied in Finder.
    Files(Vec<PathBuf>),
    /// A picture (screenshot, browser "Copy Image"…) as PNG bytes.
    Png(Vec<u8>),
}

#[cfg(test)]
thread_local! { static TEST_MEDIA: std::cell::RefCell<Option<Clip>> = const { std::cell::RefCell::new(None) }; }
#[cfg(test)]
pub fn set_test_media(clip: Option<Clip>) {
    TEST_MEDIA.with(|c| *c.borrow_mut() = clip);
}
#[cfg(test)]
pub fn clipboard_media(_: HWND) -> Option<Clip> {
    TEST_MEDIA.with(|c| c.borrow().clone())
}

/// Files or a picture on the pasteboard, when a paste should take them rather than its text
/// (same rules as on Windows: files win; a picture wins unless there is real text too).
#[cfg(not(test))]
pub fn clipboard_media(_: HWND) -> Option<Clip> {
    let files = windows::mac::pasteboard_files();
    if !files.is_empty() {
        return Some(Clip::Files(files));
    }
    if !windows::mac::pasteboard_has_image() {
        return None;
    }
    if let Some(text) = windows::mac::pasteboard_text() {
        let t = text.trim();
        let url_only = !t.contains(char::is_whitespace) && (t.starts_with("http://") || t.starts_with("https://"));
        if !t.is_empty() && !url_only {
            return None;
        }
    }
    windows::mac::pasteboard_png().map(Clip::Png)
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

/// A Notification Center banner while Osiris is in the background (the toast on Windows).
pub fn os_notify(_hwnd: HWND, title: &str, body: &str) {
    if cfg!(test) {
        return;
    }
    windows::mac::os_notify(title, body);
}

/// Adds the same text with its colours to what was just copied.
pub fn clipboard_add_html(_: HWND, html: &str) {
    if !cfg!(test) {
        windows::mac::add_pasteboard_html(html);
    }
}

/// Files on the pasteboard for Finder and other apps, and their paths as text.
#[cfg(test)]
pub fn clipboard_set_files(h: HWND, paths: &[PathBuf], text: &str) {
    clipboard_set(h, text);
    set_test_media(Some(Clip::Files(paths.to_vec())));
}
#[cfg(not(test))]
pub fn clipboard_set_files(_: HWND, paths: &[PathBuf], text: &str) {
    windows::mac::set_pasteboard_files(paths, text);
}
