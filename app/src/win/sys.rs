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
pub fn clipboard_set(_: HWND, text: &str) { TEST_CLIPBOARD.with(|c| *c.borrow_mut()=Some(text.to_owned())); set_test_media(None); }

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

/// What a paste into an agent composer brings besides plain text.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    /// Files copied in Explorer (`CF_HDROP`).
    Files(Vec<PathBuf>),
    /// A picture (screenshot, browser "Copy image"…) as PNG bytes.
    Png(Vec<u8>),
}

#[cfg(test)]
thread_local! { static TEST_MEDIA: std::cell::RefCell<Option<Clip>> = const { std::cell::RefCell::new(None) }; }
/// Puts files or a picture on the test clipboard (the real clipboard is never touched in tests).
#[cfg(test)]
pub fn set_test_media(clip: Option<Clip>) { TEST_MEDIA.with(|c| *c.borrow_mut() = clip); }
#[cfg(test)]
pub fn clipboard_media(_: HWND) -> Option<Clip> { TEST_MEDIA.with(|c| c.borrow().clone()) }

/// Files or a picture on the clipboard, when a paste should take them rather than its text:
/// copied files always win; a picture wins unless there is also real text (Excel and Word put
/// both; a lone URL next to a picture is a browser's "Copy image").
#[cfg(not(test))]
pub fn clipboard_media(hwnd: HWND) -> Option<Clip> {
    use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
    use windows::Win32::System::Memory::GlobalSize;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;
    const CF_DIBV5: u32 = 17;
    unsafe {
        let has = |f: u32| IsClipboardFormatAvailable(f).is_ok();
        let png_format = RegisterClipboardFormatW(w!("PNG"));
        let picture = (png_format != 0 && has(png_format)) || has(CF_DIB) || has(CF_DIBV5);
        if !has(CF_HDROP) && !picture {
            return None;
        }
        if !has(CF_HDROP) && has(CF_UNICODETEXT) {
            let text = clipboard_get(hwnd).unwrap_or_default();
            let t = text.trim();
            let url_only = !t.contains(char::is_whitespace) && (t.starts_with("http://") || t.starts_with("https://") || t.starts_with("data:image/"));
            if !t.is_empty() && !url_only {
                return None;
            }
        }
        OpenClipboard(Some(hwnd)).ok()?;
        // Copies a clipboard global; the clipboard owns the handle.
        let bytes = |format: u32| -> Option<Vec<u8>> {
            let h = GetClipboardData(format).ok()?;
            let g = HGLOBAL(h.0);
            let n = GlobalSize(g);
            let p = GlobalLock(g) as *const u8;
            if p.is_null() || n == 0 {
                return None;
            }
            let v = std::slice::from_raw_parts(p, n).to_vec();
            let _ = GlobalUnlock(g);
            Some(v)
        };
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_HDROP) {
            let drop = HDROP(h.0);
            let n = DragQueryFileW(drop, u32::MAX, None);
            let mut paths = Vec::new();
            for i in 0..n {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..got])));
            }
            if !paths.is_empty() {
                out = Some(Clip::Files(paths));
            }
        }
        if out.is_none() {
            // Browsers and Snipping Tool also offer PNG (with transparency); the DIB is the fallback.
            out = (png_format != 0)
                .then(|| bytes(png_format))
                .flatten()
                .filter(|b| b.starts_with(b"\x89PNG"))
                .or_else(|| bytes(CF_DIB).and_then(|d| dib_to_png(&d)))
                .or_else(|| bytes(CF_DIBV5).and_then(|d| dib_to_png(&d)))
                .map(Clip::Png);
        }
        let _ = CloseClipboard();
        out
    }
}

/// A clipboard DIB (`CF_DIB`/`CF_DIBV5`: a BITMAPINFOHEADER or later, colour masks or palette,
/// then the pixels) as PNG bytes, through WIC's BMP decoder and PNG encoder.
pub fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET, STATFLAG_NONAME, STATSTG};
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use windows::core::Interface;
    let u32_at = |i: usize| dib.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let header = u32_at(0)? as usize;
    if !(40..=124).contains(&header) || dib.len() <= header {
        return None;
    }
    let bits = u16::from_le_bytes(dib[14..16].try_into().ok()?) as u32;
    let compression = u32_at(16)?;
    let used = u32_at(32)?;
    // BI_BITFIELDS / BI_ALPHABITFIELDS masks follow a plain 40-byte header.
    let masks = match (header, compression) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let palette = if used > 0 { used } else if bits <= 8 { 1 << bits } else { 0 } as usize;
    let offset = 14 + header + masks + palette * 4;
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(&(offset as u32).to_le_bytes());
    file.extend_from_slice(dib);
    unsafe {
        let wic = super::gfx::wic_factory()?;
        let input = wic.CreateStream().ok()?;
        input.InitializeFromMemory(&file).ok()?;
        let decoder = wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        let format = frame.GetPixelFormat().ok()?;
        let alpha = [GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA, GUID_WICPixelFormat32bppRGBA].contains(&format);
        let target = if alpha { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &target, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        let out: IStream = SHCreateMemStream(None)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        enc.Initialize(&out, WICBitmapEncoderNoCache).ok()?;
        let mut fr = None;
        enc.CreateNewFrame(&mut fr, std::ptr::null_mut()).ok()?;
        let fr = fr?;
        fr.Initialize(None).ok()?;
        fr.SetSize(w, h).ok()?;
        let mut pf = target;
        fr.SetPixelFormat(&mut pf).ok()?;
        fr.WriteSource(&conv, std::ptr::null()).ok()?;
        fr.Commit().ok()?;
        enc.Commit().ok()?;
        let mut stat = STATSTG::default();
        out.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        out.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut png = vec![0u8; stat.cbSize as usize];
        let mut read = 0u32;
        out.cast::<windows::Win32::System::Com::ISequentialStream>().ok()?
            .Read(png.as_mut_ptr().cast(), png.len() as u32, Some(&mut read)).ok().ok()?;
        png.truncate(read as usize);
        png.starts_with(b"\x89PNG").then_some(png)
    }
}

/// Files on the clipboard for other programs, and their paths as text.
#[cfg(test)]
pub fn clipboard_set_files(h: HWND, paths: &[PathBuf], text: &str) {
    clipboard_set(h, text);
    set_test_media(Some(Clip::Files(paths.to_vec())));
}
#[cfg(not(test))]
pub fn clipboard_set_files(hwnd: HWND, paths: &[PathBuf], text: &str) {
    use std::os::windows::ffi::OsStrExt;
    clipboard_set(hwnd, text);
    // DROPFILES: offset of the names, a point and a flag that don't matter here, wide names.
    let mut data: Vec<u8> = [20u32, 0, 0, 0, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    for p in paths { data.extend(p.as_os_str().encode_wide().chain([0]).flat_map(u16::to_le_bytes)) }
    data.extend([0, 0]);
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() { return }
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len()) {
            let p = GlobalLock(h) as *mut u8;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(15, Some(HANDLE(h.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

/// Adds the same text with its colours to what was just copied (`CF_HTML`).
pub fn clipboard_add_html(hwnd: HWND, html: &str) {
    if cfg!(test) { return }
    let head = |a: usize, b: usize, c: usize, d: usize| format!("Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n");
    let (open, close) = ("<html><body><!--StartFragment-->", "<!--EndFragment--></body></html>");
    let start = head(0, 0, 0, 0).len();
    let from = start + open.len();
    let to = from + html.len();
    let data = format!("{}{open}{html}{close}\0", head(start, to + close.len(), from, to));
    unsafe {
        let format = windows::Win32::System::DataExchange::RegisterClipboardFormatW(w!("HTML Format"));
        if format == 0 || OpenClipboard(Some(hwnd)).is_err() { return }
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len()) {
            let p = GlobalLock(h) as *mut u8;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(format, Some(HANDLE(h.0)));
            }
        }
        let _ = CloseClipboard();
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
    pick_titled(hwnd, folder, if folder { "Open Project" } else { "Open File" })
}

pub fn pick_titled(hwnd: HWND, folder: bool, title: &str) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if folder {
            let opts = dlg.GetOptions().ok()?;
            dlg.SetOptions(opts | FOS_PICKFOLDERS).ok()?;
        }
        let _ = dlg.SetTitle(&HSTRING::from(title));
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
