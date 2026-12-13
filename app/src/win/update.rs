//! Check for Updates: asks GitHub Releases for the newest version, offers it
//! in a notification, then downloads the Windows installer and runs it
//! silently (the installer closes Osiris, replaces it and starts it again).
//! HTTP goes through WinHTTP, so no TLS stack is linked into the binary.

use super::app::App;
use super::menu::Action;
use std::path::PathBuf;
use std::sync::Arc;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub installer: Option<String>,
    pub page: String,
}

pub enum Outcome {
    Newer(Release),
    UpToDate,
    Error(String),
}

/// Result of the background check, picked up by `poll`.
static RESULT: parking_lot::Mutex<Option<(Outcome, bool)>> = parking_lot::const_mutex(None);

pub fn repo() -> Option<String> {
    crate::state::get("update.repo").map(|r| r.trim().trim_start_matches("https://github.com/").trim_end_matches('/').trim_end_matches(".git").to_string()).filter(|r| r.contains('/'))
}

/// Starts a check in the background. `manual` reports "up to date" too.
pub fn check(app: &mut App, manual: bool) {
    let Some(repo) = repo() else {
        if manual {
            app.notice(
                "Updates",
                "Set the GitHub repository that publishes Osiris releases\n(Settings › Appearance & Behavior › Updates).",
                1,
                vec![("Open Settings".into(), Action::Settings(Some("Updates".into())))],
            );
        }
        return;
    };
    if manual {
        app.flash("Checking for updates…");
    }
    let notify = app.notify();
    std::thread::spawn(move || {
        let r = match latest(&repo) {
            Ok(rel) if newer(&rel.version, env!("CARGO_PKG_VERSION")) => Outcome::Newer(rel),
            Ok(_) => Outcome::UpToDate,
            Err(e) => Outcome::Error(e),
        };
        *RESULT.lock() = Some((r, manual));
        notify();
    });
}

/// Called on every wake-up; turns a finished check into a notification.
pub fn poll(app: &mut App) {
    let Some((r, manual)) = RESULT.lock().take() else { return };
    match r {
        Outcome::Newer(rel) => {
            let mut actions = Vec::new();
            if rel.installer.is_some() {
                actions.push(("Download and Install".to_string(), Action::Cmd("update.install")));
            }
            actions.push(("Release Notes".to_string(), Action::Cmd("update.notes")));
            let notes: String = rel.notes.lines().filter(|l| !l.trim().is_empty()).take(3).collect::<Vec<_>>().join("\n");
            app.notice(format!("Osiris {} is available", rel.version), if notes.is_empty() { format!("You have {}.", env!("CARGO_PKG_VERSION")) } else { notes }, 0, actions);
            *PENDING.lock() = Some(rel);
        }
        Outcome::UpToDate => {
            if manual {
                app.notice("Osiris is up to date", format!("Version {} is the latest.", env!("CARGO_PKG_VERSION")), 0, vec![]);
            }
        }
        Outcome::Error(e) => {
            if manual {
                app.notice("Cannot check for updates", e, 2, vec![]);
            }
        }
    }
}

static PENDING: parking_lot::Mutex<Option<Release>> = parking_lot::const_mutex(None);
static DOWNLOADED: parking_lot::Mutex<Option<Result<PathBuf, String>>> = parking_lot::const_mutex(None);

/// Opens the release page in the browser.
pub fn open_notes() {
    if let Some(r) = PENDING.lock().clone() {
        open_url(&r.page);
    }
}

pub fn open_url(url: &str) {
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
    }
}

/// Downloads the installer in the background, then runs it silently.
pub fn install(app: &mut App) {
    let Some(rel) = PENDING.lock().clone() else { return };
    let Some(url) = rel.installer.clone() else { return };
    app.notice("Downloading update", format!("Osiris {}", rel.version), 0, vec![]);
    let notify = app.notify();
    std::thread::spawn(move || {
        let dest = std::env::temp_dir().join(format!("Osiris-{}-setup.exe", rel.version));
        let r = get(&url).and_then(|bytes| {
            if bytes.len() < 100_000 || &bytes[..2] != b"MZ" {
                return Err("the download is not a Windows installer".into());
            }
            std::fs::write(&dest, bytes).map_err(|e| e.to_string()).map(|_| dest.clone())
        });
        *DOWNLOADED.lock() = Some(r);
        notify();
    });
}

/// Runs a finished download. Returns true when Osiris should exit.
pub fn poll_download(app: &mut App) -> bool {
    let Some(r) = DOWNLOADED.lock().take() else { return false };
    match r {
        Ok(path) => {
            app.save_all();
            // /S: silent; /UPDATE: relaunch Osiris when done (see packaging/windows/osiris.nsi).
            match std::process::Command::new(&path).args(["/S", "/UPDATE"]).spawn() {
                Ok(_) => true,
                Err(e) => {
                    app.notice("Cannot start the installer", e.to_string(), 2, vec![]);
                    false
                }
            }
        }
        Err(e) => {
            app.notice("Update download failed", e, 2, vec![]);
            false
        }
    }
}

/// Compares dotted versions (`v0.2.10` > `0.2.9`).
pub fn newer(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> { s.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

fn latest(repo: &str) -> Result<Release, String> {
    let body = get(&format!("https://api.github.com/repos/{repo}/releases/latest"))?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
        return Err(format!("GitHub: {msg} ({repo})"));
    }
    let version = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or_default().trim_start_matches(['v', 'V']).to_string();
    let notes = v.get("body").and_then(|t| t.as_str()).unwrap_or_default().to_string();
    let page = v.get("html_url").and_then(|t| t.as_str()).unwrap_or_default().to_string();
    let installer = v.get("assets").and_then(|a| a.as_array()).and_then(|assets| {
        assets.iter().find_map(|a| {
            let name = a.get("name")?.as_str()?.to_lowercase();
            (name.ends_with(".exe") && name.contains("setup")).then(|| a.get("browser_download_url")?.as_str().map(str::to_owned)).flatten()
        })
    });
    Ok(Release { version, notes, installer, page })
}

/// A blocking HTTPS GET through WinHTTP (follows redirects).
pub fn get(url: &str) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("only https URLs are supported")?;
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    unsafe {
        let session = WinHttpOpen(&HSTRING::from(format!("Osiris/{}", env!("CARGO_PKG_VERSION"))), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if session.is_null() {
            return Err(last_error("WinHttpOpen"));
        }
        let guard_s = Handle(session);
        let conn = WinHttpConnect(guard_s.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0);
        if conn.is_null() {
            return Err(last_error("connect"));
        }
        let guard_c = Handle(conn);
        let accept = HSTRING::from("*/*");
        let types = [PCWSTR(accept.as_ptr()), PCWSTR::null()];
        let req = WinHttpOpenRequest(guard_c.0, &HSTRING::from("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), types.as_ptr(), WINHTTP_FLAG_SECURE);
        if req.is_null() {
            return Err(last_error("request"));
        }
        let guard_r = Handle(req);
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n".encode_utf16().collect();
        WinHttpSendRequest(guard_r.0, Some(&headers), None, 0, 0, 0).map_err(|e| format!("cannot reach {host}: {}", e.message()))?;
        WinHttpReceiveResponse(guard_r.0, std::ptr::null_mut()).map_err(|e| format!("no answer from {host}: {}", e.message()))?;
        let mut status = 0u32;
        let mut len = 4u32;
        let _ = WinHttpQueryHeaders(guard_r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut len, std::ptr::null_mut());
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            WinHttpQueryDataAvailable(guard_r.0, &mut avail).map_err(|e| e.message())?;
            if avail == 0 {
                break;
            }
            let mut buf = vec![0u8; avail as usize];
            let mut read = 0u32;
            WinHttpReadData(guard_r.0, buf.as_mut_ptr() as *mut _, avail, &mut read).map_err(|e| e.message())?;
            buf.truncate(read as usize);
            out.extend_from_slice(&buf);
            if out.len() > 512 * 1024 * 1024 {
                return Err("response too large".into());
            }
        }
        if status == 404 {
            return Err("no release found (HTTP 404)".into());
        }
        if !(200..300).contains(&status) && !out.starts_with(b"{") {
            return Err(format!("HTTP {status}"));
        }
        Ok(out)
    }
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

/// Daily automatic check at startup (Settings › Updates).
pub fn auto_check(app: &mut App) {
    if crate::state::get("update.auto").as_deref() == Some("0") || repo().is_none() {
        return;
    }
    let today = super::app::local_date();
    if crate::state::get("update.last").as_deref() == Some(today.as_str()) {
        return;
    }
    crate::state::set("update.last", &today);
    check(app, false);
}

#[allow(dead_code)]
pub fn notify_arc(f: impl Fn() + Send + Sync + 'static) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(f)
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn compares_versions() {
        assert!(newer("v0.2.0", "0.1.59"));
        assert!(newer("0.1.60", "0.1.59"));
        assert!(!newer("0.1.59", "0.1.59"));
        assert!(!newer("0.1.9", "0.1.59"));
        assert!(newer("1.0", "0.9.9"));
    }
}
