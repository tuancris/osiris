//! `Win32::Networking::WinHttp`: blocking GETs on top of the system `curl` (it ships with
//! macOS and uses the system trust store), streamed so progress and cancellation still work.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Mutex;

use crate::core::{Error, Param, Result, WideArg, PCWSTR, E_FAIL};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct WINHTTP_ACCESS_TYPE(pub u32);
pub const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: WINHTTP_ACCESS_TYPE = WINHTTP_ACCESS_TYPE(0);
pub const WINHTTP_ACCESS_TYPE_NO_PROXY: WINHTTP_ACCESS_TYPE = WINHTTP_ACCESS_TYPE(1);
pub const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: WINHTTP_ACCESS_TYPE = WINHTTP_ACCESS_TYPE(4);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct WINHTTP_OPEN_REQUEST_FLAGS(pub u32);
pub const WINHTTP_FLAG_SECURE: WINHTTP_OPEN_REQUEST_FLAGS = WINHTTP_OPEN_REQUEST_FLAGS(0x0080_0000);

pub const INTERNET_DEFAULT_HTTP_PORT: u16 = 80;
pub const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;

pub const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
pub const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
pub const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

enum Item {
    Session { agent: String, timeout_ms: u32 },
    Connect { session: usize, host: String, port: u16 },
    Request(Box<Request>),
}

struct Request {
    connect: usize,
    verb: String,
    path: String,
    secure: bool,
    headers: Vec<String>,
    body: Vec<u8>,
    child: Option<Child>,
    out: Option<BufReader<ChildStdout>>,
    status: u32,
    length: Option<u64>,
    buffered: Vec<u8>,
}

static ITEMS: Mutex<Option<HashMap<usize, Item>>> = Mutex::new(None);
static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x100);

fn insert(item: Item) -> *mut c_void {
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ITEMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id, item);
    id as *mut c_void
}

fn with<R>(h: *mut c_void, f: impl FnOnce(&mut Item, &mut HashMap<usize, Item>) -> R) -> Option<R> {
    let mut g = ITEMS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    let mut item = map.remove(&(h as usize))?;
    let r = f(&mut item, map);
    map.insert(h as usize, item);
    Some(r)
}

fn fail(msg: impl Into<String>) -> Error {
    Error::new(E_FAIL, msg)
}

pub unsafe fn WinHttpOpen(agent: impl Param<WideArg>, _: WINHTTP_ACCESS_TYPE, _: impl Param<WideArg>, _: impl Param<WideArg>, _: u32) -> *mut c_void {
    insert(Item::Session { agent: agent.param().string(), timeout_ms: 60_000 })
}

pub unsafe fn WinHttpSetTimeouts(h: *mut c_void, _: i32, connect: i32, _: i32, receive: i32) -> Result<()> {
    with(h, |item, _| {
        if let Item::Session { timeout_ms, .. } = item {
            *timeout_ms = (connect.max(0) + receive.max(0)) as u32;
        }
    });
    Ok(())
}

pub unsafe fn WinHttpConnect(session: *mut c_void, host: impl Param<WideArg>, port: impl Into<u16>, _: u32) -> *mut c_void {
    insert(Item::Connect { session: session as usize, host: host.param().string(), port: port.into() })
}

pub unsafe fn WinHttpOpenRequest(
    connect: *mut c_void,
    verb: impl Param<WideArg>,
    path: impl Param<WideArg>,
    _: impl Param<WideArg>,
    _: impl Param<WideArg>,
    _: *const PCWSTR,
    flags: WINHTTP_OPEN_REQUEST_FLAGS,
) -> *mut c_void {
    let verb = verb.param().string();
    insert(Item::Request(Box::new(Request {
        connect: connect as usize,
        verb: if verb.is_empty() { "GET".into() } else { verb },
        path: path.param().string(),
        secure: flags.0 & WINHTTP_FLAG_SECURE.0 != 0,
        headers: Vec::new(),
        body: Vec::new(),
        child: None,
        out: None,
        status: 0,
        length: None,
        buffered: Vec::new(),
    })))
}

pub unsafe fn WinHttpAddRequestHeaders(req: *mut c_void, headers: &[u16], _: u32) -> Result<()> {
    let text = String::from_utf16_lossy(headers);
    with(req, |item, _| {
        if let Item::Request(r) = item {
            r.headers.extend(text.split("\r\n").filter(|h| !h.trim().is_empty()).map(str::to_owned));
        }
    });
    Ok(())
}

pub unsafe fn WinHttpSendRequest(req: *mut c_void, headers: Option<&[u16]>, body: Option<*const c_void>, body_len: u32, _: u32, _: usize) -> Result<()> {
    if let Some(h) = headers {
        unsafe { WinHttpAddRequestHeaders(req, h, 0)? };
    }
    let body = match body {
        Some(p) if !p.is_null() && body_len > 0 => unsafe { std::slice::from_raw_parts(p as *const u8, body_len as usize).to_vec() },
        _ => Vec::new(),
    };
    with(req, |item, map| {
        let Item::Request(r) = item else { return Err(fail("not a request")) };
        r.body = body;
        let (host, port, session) = match map.get(&r.connect) {
            Some(Item::Connect { host, port, session }) => (host.clone(), *port, *session),
            _ => return Err(fail("no connection")),
        };
        let (agent, timeout) = match map.get(&session) {
            Some(Item::Session { agent, timeout_ms }) => (agent.clone(), *timeout_ms),
            _ => ("Osiris".to_owned(), 60_000),
        };
        let scheme = if r.secure { "https" } else { "http" };
        let default_port = if r.secure { 443 } else { 80 };
        let authority = if port == default_port || port == 0 { host.clone() } else { format!("{host}:{port}") };
        let url = format!("{scheme}://{authority}{}", if r.path.starts_with('/') { r.path.clone() } else { format!("/{}", r.path) });
        let mut cmd = Command::new("/usr/bin/curl");
        cmd.args(["--disable", "--suppress-connect-headers", "--silent", "--show-error", "--location", "--include", "--compressed", "--globoff"])
            .args(["--max-redirs", "10", "--connect-timeout", &(timeout / 4000).max(5).to_string()])
            .args(["-A", &agent, "-X", &r.verb]);
        if r.secure { cmd.args(["--proto-redir", "=https"]); }
        for h in &r.headers {
            cmd.args(["-H", h]);
        }
        if !r.body.is_empty() {
            cmd.args(["--data-binary", "@-"]);
        }
        cmd.arg(&url).stdin(if r.body.is_empty() { Stdio::null() } else { Stdio::piped() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| fail(format!("curl: {e}")))?;
        if !r.body.is_empty()
            && let Some(mut stdin) = child.stdin.take()
        {
            let body = std::mem::take(&mut r.body);
            std::thread::spawn(move || {
                let _ = std::io::Write::write_all(&mut stdin, &body);
            });
        }
        r.out = child.stdout.take().map(BufReader::new);
        r.child = Some(child);
        Ok(())
    })
    .unwrap_or_else(|| Err(fail("bad handle")))
}

/// Reads the response head. With `--location --include` curl prints one head per hop; the
/// last one (not a 1xx or 3xx) is the response.
pub unsafe fn WinHttpReceiveResponse(req: *mut c_void, _: *mut c_void) -> Result<()> {
    with(req, |item, _| {
        let Item::Request(r) = item else { return Err(fail("not a request")) };
        let out = r.out.as_mut().ok_or_else(|| fail("not sent"))?;
        loop {
            let mut status_line = String::new();
            if out.read_line(&mut status_line).map_err(|e| fail(e.to_string()))? == 0 {
                let mut err = String::new();
                if let Some(c) = r.child.as_mut()
                    && let Some(mut e) = c.stderr.take()
                {
                    let _ = e.read_to_string(&mut err);
                }
                return Err(fail(err.trim().trim_start_matches("curl: ").to_owned()));
            }
            let status: u32 = status_line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            let mut length = None;
            loop {
                let mut line = String::new();
                if out.read_line(&mut line).map_err(|e| fail(e.to_string()))? == 0 {
                    break;
                }
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    length = v.trim().parse().ok();
                }
            }
            if (100..200).contains(&status) || (300..400).contains(&status) && status != 304 {
                continue;
            }
            r.status = status;
            r.length = length;
            return Ok(());
        }
    })
    .unwrap_or_else(|| Err(fail("bad handle")))
}

pub unsafe fn WinHttpQueryHeaders(req: *mut c_void, query: u32, _: impl Param<WideArg>, buf: Option<*mut c_void>, len: *mut u32, _: *mut u32) -> Result<()> {
    let value = with(req, |item, _| match item {
        Item::Request(r) => match query & 0xffff {
            WINHTTP_QUERY_STATUS_CODE => Some(r.status as u64),
            WINHTTP_QUERY_CONTENT_LENGTH => r.length,
            _ => None,
        },
        _ => None,
    })
    .flatten()
    .ok_or_else(|| fail("header not found"))?;
    if query & WINHTTP_QUERY_FLAG_NUMBER != 0
        && let Some(b) = buf
    {
        unsafe { *(b as *mut u32) = value.min(u32::MAX as u64) as u32 };
        if !len.is_null() {
            unsafe { *len = 4 };
        }
    }
    Ok(())
}

pub unsafe fn WinHttpQueryDataAvailable(req: *mut c_void, avail: *mut u32) -> Result<()> {
    let n = with(req, |item, _| {
        let Item::Request(r) = item else { return Err(fail("not a request")) };
        if r.buffered.is_empty()
            && let Some(out) = r.out.as_mut()
        {
            r.buffered.resize(64 * 1024, 0);
            let n = out.read(&mut r.buffered).map_err(|e| fail(e.to_string()))?;
            r.buffered.truncate(n);
            if n == 0
                && let Some(mut c) = r.child.take()
            {
                let ok = c.wait().map(|s| s.success()).unwrap_or(false);
                if !ok {
                    let mut err = String::new();
                    if let Some(mut e) = c.stderr.take() {
                        let _ = e.read_to_string(&mut err);
                    }
                    if !err.trim().is_empty() {
                        return Err(fail(err.trim().trim_start_matches("curl: ").to_owned()));
                    }
                }
            }
        }
        Ok(r.buffered.len() as u32)
    })
    .unwrap_or_else(|| Err(fail("bad handle")))?;
    if !avail.is_null() {
        unsafe { *avail = n };
    }
    Ok(())
}

pub unsafe fn WinHttpReadData(req: *mut c_void, buf: *mut c_void, len: u32, read: *mut u32) -> Result<()> {
    let n = with(req, |item, _| {
        let Item::Request(r) = item else { return 0 };
        let n = r.buffered.len().min(len as usize);
        unsafe { std::ptr::copy_nonoverlapping(r.buffered.as_ptr(), buf as *mut u8, n) };
        r.buffered.drain(..n);
        n as u32
    })
    .unwrap_or(0);
    if !read.is_null() {
        unsafe { *read = n };
    }
    Ok(())
}

pub unsafe fn WinHttpCloseHandle(h: *mut c_void) -> Result<()> {
    let item = ITEMS.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(&(h as usize)));
    if let Some(Item::Request(mut r)) = item
        && let Some(mut c) = r.child.take()
    {
        let _ = c.kill();
        let _ = c.wait();
    }
    Ok(())
}
