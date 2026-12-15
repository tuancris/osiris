//! Reading the marketplace: `http(s)://…` through WinHTTP (no TLS stack linked in,
//! redirects followed, the size capped whatever the server announces, timeouts on
//! every phase), `file://…` or a local path from disk.

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

/// Whether `url` is read over the network.
pub fn remote(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Reads `url` (`http(s)://…`, `file://…` or a local path), at most `max` bytes.
pub fn read_url(url: &str, max: usize) -> Result<Vec<u8>, String> {
    if remote(url) {
        return get(url, max).map_err(|e| format!("{url}: {e}"));
    }
    let path = url.strip_prefix("file://").unwrap_or(url);
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    if bytes.len() > max {
        return Err(format!("{path}: larger than {} MiB", max >> 20));
    }
    Ok(bytes)
}

struct Handle(*mut std::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn last_error(what: &str) -> String {
    format!("{what}: {}", windows::core::Error::from_thread().message())
}

fn get(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (false, url.strip_prefix("http://").ok_or("unsupported URL")?),
    };
    let (authority, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse::<u16>().map_err(|e| e.to_string())?),
        _ => (authority, if secure { INTERNET_DEFAULT_HTTPS_PORT } else { INTERNET_DEFAULT_HTTP_PORT }),
    };
    unsafe {
        let session = WinHttpOpen(
            &HSTRING::from(format!("Osiris/{}", env!("CARGO_PKG_VERSION"))),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err(last_error("WinHttpOpen"));
        }
        let session = Handle(session);
        // Resolve, connect, send, receive (ms): a slow server can't hold the read forever.
        let _ = WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 60_000);
        let conn = WinHttpConnect(session.0, &HSTRING::from(host), port, 0);
        if conn.is_null() {
            return Err(last_error("connect"));
        }
        let conn = Handle(conn);
        let accept = HSTRING::from("*/*");
        let types = [PCWSTR(accept.as_ptr()), PCWSTR::null()];
        let req = WinHttpOpenRequest(
            conn.0,
            &HSTRING::from("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            types.as_ptr(),
            if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) },
        );
        if req.is_null() {
            return Err(last_error("request"));
        }
        let req = Handle(req);
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).map_err(|e| format!("cannot reach {host}: {}", e.message()))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|e| format!("no answer from {host}: {}", e.message()))?;
        let mut status = 0u32;
        let mut len = 4u32;
        let _ = WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut len,
            std::ptr::null_mut(),
        );
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status}"));
        }
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            WinHttpQueryDataAvailable(req.0, &mut avail).map_err(|e| e.message())?;
            if avail == 0 {
                break;
            }
            if out.len() + avail as usize > max {
                return Err(format!("larger than {} MiB", max >> 20));
            }
            let start = out.len();
            out.resize(start + avail as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(req.0, out[start..].as_mut_ptr() as *mut _, avail, &mut read).map_err(|e| e.message())?;
            out.truncate(start + read as usize);
        }
        Ok(out)
    }
}
