//! Small Win32 services: clipboard, folder/file pickers, message boxes,
//! the OS theme and the window icon.

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::{FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, HICON, LR_DEFAULTCOLOR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};
use std::path::PathBuf;

const CF_UNICODETEXT: u32 = 13;

#[cfg(test)]
thread_local! { static TEST_CLIPBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) }; }
#[cfg(test)]
pub fn clipboard_get(_: HWND) -> Option<String> { TEST_CLIPBOARD.with(|c| c.borrow().clone()) }
#[cfg(test)]
pub fn clipboard_set(_: HWND, text: &str) { TEST_CLIPBOARD.with(|c| *c.borrow_mut()=Some(text.to_owned())); }

#[cfg(not(test))]
pub fn clipboard_get(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)).replace("\r\n", "\n"));
                let _ = GlobalUnlock(HGLOBAL(h.0));
            }
        }
        let _ = CloseClipboard();
        out
    }
}

#[cfg(not(test))]
pub fn clipboard_set(hwnd: HWND, text: &str) {
    let wide: Vec<u16> = text.replace('\n', "\r\n").encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(h.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

pub fn pick(hwnd: HWND, folder: bool) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if folder {
            let opts = dlg.GetOptions().ok()?;
            dlg.SetOptions(opts | FOS_PICKFOLDERS).ok()?;
            let _ = dlg.SetTitle(w!("Open Project"));
        } else {
            let _ = dlg.SetTitle(w!("Open File"));
        }
        dlg.Show(Some(hwnd)).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

pub fn save_path(hwnd:HWND,title:&str,name:&str)->Option<PathBuf>{
    use windows::Win32::UI::Shell::{FileSaveDialog,IFileSaveDialog,FOS_OVERWRITEPROMPT};
    unsafe {
        let dlg:IFileSaveDialog=CoCreateInstance(&FileSaveDialog,None,CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetTitle(&HSTRING::from(title)).ok()?;
        dlg.SetFileName(&HSTRING::from(name)).ok()?;
        dlg.SetOptions(dlg.GetOptions().ok()?|FOS_OVERWRITEPROMPT).ok()?;
        dlg.Show(Some(hwnd)).ok()?;
        let p=dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path=p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        path.map(PathBuf::from)
    }
}

pub fn new_duckdb(hwnd: HWND) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog};
    unsafe {
        let dlg: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetTitle(w!("New DuckDB Database File")).ok()?;
        dlg.SetDefaultExtension(w!("duckdb")).ok()?;
        dlg.SetFileName(w!("database.duckdb")).ok()?;
        dlg.Show(Some(hwnd)).ok()?;
        let p = dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        path.map(PathBuf::from)
    }
}

pub fn info(hwnd: HWND, title: &str, text: &str) {
    unsafe { MessageBoxW(Some(hwnd), &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONINFORMATION) };
}

pub fn warn(hwnd: HWND, title: &str, text: &str) {
    unsafe { MessageBoxW(Some(hwnd), &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONWARNING) };
}

/// Builds an HICON of `size` from the embedded .ico (PNG or DIB entries).
pub fn icon_from_ico(ico: &[u8], size: i32) -> Option<HICON> {
    if ico.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut best: Option<(i32, usize, usize)> = None;
    for i in 0..count {
        let e = 6 + i * 16;
        if e + 16 > ico.len() {
            break;
        }
        let w = if ico[e] == 0 { 256 } else { ico[e] as i32 };
        let len = u32::from_le_bytes(ico[e + 8..e + 12].try_into().ok()?) as usize;
        let off = u32::from_le_bytes(ico[e + 12..e + 16].try_into().ok()?) as usize;
        let score = if w >= size { w - size } else { 1000 + size - w };
        if best.is_none_or(|b| score < b.0) {
            best = Some((score, off, len));
        }
    }
    let (_, off, len) = best?;
    let data = ico.get(off..off + len)?;
    unsafe { CreateIconFromResourceEx(data, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR).ok() }
}

/// Shows a Windows notification (a toast from a notification-area icon that exists only while
/// one is shown) and flashes the taskbar button. Nothing when Osiris is the foreground window:
/// the in-app balloon covers that.
pub fn os_notify(hwnd: HWND, title: &str, body: &str) {
    use windows::Win32::UI::Shell::{NIF_ICON, NIF_INFO, NIF_TIP, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
    use windows::Win32::UI::WindowsAndMessaging::{FLASHW_TRAY, FLASHW_TIMERNOFG, FLASHWINFO, FlashWindowEx, GetForegroundWindow};
    if cfg!(test) || unsafe { GetForegroundWindow() } == hwnd {
        return;
    }
    fn put(dst: &mut [u16], s: &str) {
        let n = dst.len() - 1;
        for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n).chain(std::iter::once(0))) {
            *d = c;
        }
    }
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 0x05_1215,
            uFlags: NIF_ICON | NIF_TIP | NIF_INFO,
            hIcon: icon_from_ico(super::ICO, 32).unwrap_or_default(),
            dwInfoFlags: NIIF_USER,
            ..Default::default()
        };
        nid.hBalloonIcon = nid.hIcon;
        put(&mut nid.szTip, "Osiris");
        put(&mut nid.szInfoTitle, title);
        put(&mut nid.szInfo, body);
        if !Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        let _ = FlashWindowEx(&FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 3,
            dwTimeout: 0,
        });
        // The icon leaves the notification area once the toast had its time.
        let raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(12));
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: HWND(raw as *mut _),
                uID: 0x05_1215,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        });
    }
}
