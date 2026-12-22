//! Updates from GitHub Releases (`tuancris/osiris` unless Settings â€º Updates names another
//! repository). A check runs shortly after startup and every 6 hours while Osiris runs
//! (when "Check for updates automatically" is on); a newer release is announced with
//! "Update and Restart", "Release Notes" and "Skip this version". Update and Restart
//! verifies the GitHub digest before launching NSIS on Windows or staging a
//! replacement bundle beside the running application on macOS.
#[cfg(target_os = "macos")]
#[path = "macos/updater.rs"]
mod updater;
#[cfg(target_os = "macos")]
pub(super) fn discard_staged() { updater::discard(); }

use super::app::App;
use super::menu::Action;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

/// The repository Osiris releases are published in.
pub const DEFAULT_REPO: &str = "tuancris/osiris";
/// Delay of the first automatic check: the window, the project and the editors come first.
const FIRST_CHECK: Duration = Duration::from_secs(15);
/// Interval of the automatic checks while Osiris runs.
const PERIOD: Duration = Duration::from_secs(6 * 60 * 60);

/// The installer of a release.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lower-case hex sha256 from the asset's `digest` (`sha256:â€¦`), when GitHub reports one.
    pub sha256: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub asset: Option<Asset>,
}

pub enum Outcome {
    Newer(Release),
    UpToDate,
    Error(String),
}

/// Result of a background check, picked up by `poll`: (outcome, manual).
static RESULT: parking_lot::Mutex<Option<(Outcome, bool)>> = parking_lot::const_mutex(None);
/// The newest release found, offered by the notification.
static PENDING: parking_lot::Mutex<Option<Release>> = parking_lot::const_mutex(None);
/// The version an automatic check already announced in this session.
static ANNOUNCED: parking_lot::Mutex<Option<String>> = parking_lot::const_mutex(None);
/// Download progress (bytes done, total), consumed by `poll`.
static PROGRESS: parking_lot::Mutex<Option<(u64, Option<u64>)>> = parking_lot::const_mutex(None);
/// A finished download: the verified installer, or why it failed.
static DOWNLOADED: parking_lot::Mutex<Option<Result<(String, PathBuf), String>>> = parking_lot::const_mutex(None);
/// A verified installer waiting for the user to restart: (version, path).
static READY: parking_lot::Mutex<Option<(String, PathBuf)>> = parking_lot::const_mutex(None);
static DOWNLOADING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
/// The "Downloading" notification: (index in `App::notices`, its title).
static DL_NOTICE: parking_lot::Mutex<Option<(usize, String)>> = parking_lot::const_mutex(None);

/// `owner/name` from a setting value (`https://github.com/owner/name.git` works too).
pub fn normalize_repo(value: &str) -> Option<String> {
    let r = value.trim().trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("github.com/");
    let r = r.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = r.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (parts.next().is_none() && ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

/// The repository to check: Settings â€º Updates, else Osiris's own.
pub fn repo() -> String {
    crate::state::get("update.repo").and_then(|r| normalize_repo(&r)).unwrap_or_else(|| DEFAULT_REPO.to_string())
}

fn auto_enabled() -> bool {
    crate::state::get("update.auto").as_deref() != Some("0")
}

fn skipped() -> Option<String> {
    crate::state::get("update.skip")
}

/// Starts a check in the background. `manual` reports "up to date" and errors too,
/// and offers a skipped version again.
pub fn check(app: &mut App, manual: bool) {
    if manual {
        app.flash("Checking for updatesâ€¦");
    }
    let notify = update_waker(app);
    let repo = repo();
    std::thread::spawn(move || {
        *RESULT.lock() = Some((run_check(&repo), manual));
        notify();
    });
}

fn run_check(repo: &str) -> Outcome {
    match latest(repo) {
        Ok(rel) if newer(&rel.version, env!("CARGO_PKG_VERSION")) => Outcome::Newer(rel),
        Ok(_) => Outcome::UpToDate,
        Err(e) => Outcome::Error(e),
    }
}

// The first macOS project can close while a check is running. Resolve the
// main window at delivery time so the remaining project still gets updates.
fn update_waker(app: &App) -> crate::model::run::Notify {
    #[cfg(windows)]
    return app.notify();
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        std::sync::Arc::new(|| unsafe {
            use windows::Win32::{Foundation::{WPARAM, LPARAM}, UI::WindowsAndMessaging::PostMessageW};
            let _ = PostMessageW(None, super::WM_RUN_OUTPUT, WPARAM(0), LPARAM(0));
        })
    }
}

/// Startup: the What's New page of a new version, then the automatic checks (first after
/// a short delay, then every 6 hours), all off the UI thread.
pub fn auto_check(app: &mut App) {
    super::whatsnew::after_start(app);
    let notify = update_waker(app);
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        #[cfg(windows)]
        clean_downloads();
        loop {
            if auto_enabled() {
                *RESULT.lock() = Some((run_check(&repo()), false));
                notify();
            }
            std::thread::sleep(PERIOD);
        }
    });
}

/// Called on every wake-up: finished checks become notifications, downloads show progress.
pub fn poll(app: &mut App) {
    super::whatsnew::poll(app);
    if let Some((done, total)) = PROGRESS.lock().take() {
        let text = progress_text(done, total);
        let dl = DL_NOTICE.lock().clone();
        if let Some((i, title)) = dl
            && let Some(n) = app.notices.get_mut(i).filter(|n| n.title == title)
        {
            n.body = text.clone();
            if app.balloon.is_some_and(|(b, _)| b == i) {
                app.balloon = Some((i, Instant::now()));
            }
        }
        app.flash(text);
    }
    let Some((r, manual)) = RESULT.lock().take() else { return };
    match r {
        Outcome::Newer(rel) => {
            *PENDING.lock() = Some(rel.clone());
            if !manual {
                let quiet = skipped().as_deref() == Some(rel.version.as_str())
                    || ANNOUNCED.lock().as_deref() == Some(rel.version.as_str())
                    || DOWNLOADING.load(Ordering::Acquire)
                    || READY.lock().as_ref().is_some_and(|(v, _)| *v == rel.version);
                if quiet {
                    return;
                }
            }
            *ANNOUNCED.lock() = Some(rel.version.clone());
            let mut actions = Vec::new();
            if rel.asset.is_some() {
                let label = "Update and Restart";
                actions.push((label.to_string(), Action::Cmd("update.install")));
            }
            actions.push(("Release Notes".to_string(), Action::Cmd("update.notes")));
            actions.push(("Skip this version".to_string(), Action::Cmd("update.skip")));
            let body = summary(&rel.notes).unwrap_or_else(|| format!("You have {}.", env!("CARGO_PKG_VERSION")));
            app.notice(format!("Osiris {} is available", rel.version), body, 0, actions);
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

/// The notification's text: the first lines of the notes, without Markdown.
pub fn summary(notes: &str) -> Option<String> {
    let mut lines = Vec::new();
    for raw in notes.lines() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with("```") || l.chars().all(|c| matches!(c, '-' | '*' | '_' | '=')) {
            if !lines.is_empty() && l.starts_with('#') {
                break;
            }
            continue;
        }
        let l = l.trim_start_matches(['-', '*', '+']).trim();
        let mut plain = String::new();
        super::whatsnew::plain_inline(l, &mut plain);
        let mut plain = plain.trim().to_string();
        if plain.chars().count() > 60 {
            plain = plain.chars().take(57).collect::<String>().trim_end().to_string() + "â€¦";
        }
        lines.push(plain);
        if lines.len() == 3 {
            break;
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn progress_text(done: u64, total: Option<u64>) -> String {
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    match total.filter(|t| *t > 0) {
        Some(t) => format!("Downloading updateâ€¦ {:.1} of {:.1} MB ({}%)", mb(done), mb(t), (done * 100 / t).min(100)),
        None => format!("Downloading updateâ€¦ {:.1} MB", mb(done)),
    }
}

/// "Release Notes": the notes of the offered version in a What's New tab.
pub fn open_notes() {
    super::with_app(|app| match PENDING.lock().clone() {
        Some(r) => super::whatsnew::open(app, &r.version, Some(r.notes.clone()), Some(r.page.clone())),
        None => super::whatsnew::open_current(app),
    });
}

/// "Skip this version": automatic checks stay quiet until a newer release.
pub fn skip(app: &mut App) {
    let Some(r) = PENDING.lock().clone() else { return };
    crate::state::set("update.skip", &r.version);
    app.balloon = None;
    app.flash(format!("Osiris {} will not be offered again. Help â€º Check for Updates still finds it.", r.version));
}

pub fn open_url(url: &str) {
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
    }
}

#[cfg(windows)]
fn download_dir() -> PathBuf {
    std::env::temp_dir().join("Osiris-update")
}

/// Installers of earlier updates (the running installer may still hold the newest one).
#[cfg(windows)]
fn clean_downloads() {
    if let Ok(dir) = std::fs::read_dir(download_dir()) {
        for e in dir.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// "Update and Restart": downloads the installer in the background, then restarts.
pub fn install(app: &mut App) {
    let Some(rel) = PENDING.lock().clone() else { return };
    if READY.lock().as_ref().is_some_and(|(v, _)| *v == rel.version) {
        restart(app);
        return;
    }
    let Some(asset) = rel.asset.clone() else {
        open_url(&rel.page);
        return;
    };
    if DOWNLOADING.swap(true, Ordering::AcqRel) {
        app.flash("The update is already downloading");
        return;
    }
    CANCEL.store(false, Ordering::Release);
    let title = format!("Downloading Osiris {}", rel.version);
    app.notice(title.clone(), progress_text(0, Some(asset.size)), 0, vec![("Cancel".into(), Action::Cmd("update.cancel"))]);
    *DL_NOTICE.lock() = Some((app.notices.len() - 1, title));
    let notify = update_waker(app);
    std::thread::spawn(move || {
        let r = download(&asset, &rel.version, &notify).map(|p| (rel.version.clone(), p));
        *DOWNLOADED.lock() = Some(r);
        DOWNLOADING.store(false, Ordering::Release);
        notify();
    });
}

pub fn cancel() {
    CANCEL.store(true, Ordering::Release);
}

fn download(asset: &Asset, _version: &str, notify: &crate::model::run::Notify) -> Result<PathBuf, String> {
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut on_progress = |done: u64, total: Option<u64>| {
        if last.elapsed() >= Duration::from_millis(200) {
            last = Instant::now();
            *PROGRESS.lock() = Some((done, total.or(Some(asset.size).filter(|s| *s > 0))));
            notify();
        }
        !CANCEL.load(Ordering::Acquire)
    };
    #[cfg(target_os = "macos")]
    return updater::download(asset, _version, &mut on_progress);
    #[cfg(windows)]
    {
    let (status, bytes) = fetch(&asset.url, "application/octet-stream", &mut on_progress)?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    verify(&bytes, asset)?;
    let dir = download_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(&asset.name);
    let part = dir.join(format!("{}.part", asset.name));
    std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
    }
}

/// Checks a downloaded installer: a Windows executable of the announced size whose
/// sha256 matches the digest GitHub published for the asset.
#[cfg(any(windows, test))]
pub fn verify(bytes: &[u8], asset: &Asset) -> Result<(), String> {
    if asset.size > 0 && bytes.len() as u64 != asset.size {
        return Err(format!("the download is incomplete ({} of {} bytes)", bytes.len(), asset.size));
    }
    if cfg!(windows) && !bytes.starts_with(b"MZ") {
        return Err("the download is not a Windows installer".into());
    }
    if cfg!(target_os = "macos")
        && !bytes.len().checked_sub(512).is_some_and(|offset| bytes[offset..].starts_with(b"koly"))
    {
        return Err("the download is not a macOS disk image".into());
    }
    if asset.sha256.is_none(){return Err("No SHA-256 digest published for this installer".into())}
    if let Some(expected) = &asset.sha256 {
        use sha2::Digest;
        let actual: String = sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
        if actual != *expected {
            return Err(format!("the download is damaged: sha256 {actual} does not match the published {expected}"));
        }
    }
    Ok(())
}

/// Picks up a finished download. Returns true when Osiris should exit for the installer.
pub fn poll_download(app: &mut App) -> bool {
    let Some(r) = DOWNLOADED.lock().take() else { return false };
    let notice = DL_NOTICE.lock().take();
    if let Some((i, title)) = notice
        && app.balloon.is_some_and(|(b, _)| b == i)
        && app.notices.get(i).is_some_and(|n| n.title == title)
    {
        app.balloon = None;
    }
    match r {
        Ok((version, path)) => {
            *READY.lock() = Some((version, path));
            finish(app)
        }
        Err(_) if CANCEL.load(Ordering::Acquire) => {
            app.flash("Update download cancelled");
            false
        }
        Err(e) => {
            app.notice("Update download failed", e, 2, vec![("Retry".into(), Action::Cmd("update.install"))]);
            false
        }
    }
}

/// "Restart and Update" of an update downloaded earlier.
pub fn restart(app: &mut App) {
    if finish(app) {
        unsafe {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
            // WPARAM 1: closing for an update, no exit confirmation.
            let _ = PostMessageW(Some(app.hwnd), WM_CLOSE, WPARAM(1), LPARAM(0));
        }
    }
}

/// Saves the editors and starts the installer. Returns true when Osiris should exit.
fn finish(app: &mut App) -> bool {
    let Some((version, _path)) = READY.lock().clone() else { return false };
    #[cfg(target_os = "macos")]
    {
        if !super::workspaces::single_window() || app.docs.iter().any(|d|
            d.page.is_none() && d.doc.path.is_none() && d.doc.dirty()) {
            app.notice(format!("Osiris {version} is ready"), "Save untitled files and close other project windows first.", 0,
                vec![("Restart and Update".into(), Action::Cmd("update.restart"))]);
            return false;
        }
        true
    }
    #[cfg(windows)]
    {
        if !ready_to_quit(app) {
            app.notice(
                format!("Osiris {version} is ready to install"),
                "Restart when your work is saved.",
                0,
                vec![("Restart and Update".into(), Action::Cmd("update.restart"))],
            );
            return false;
        }
        true
    }
}

// NSIS requires /D= to be the last argument and unquoted even for paths with spaces.
#[cfg(windows)]
fn installer_command(setup: &std::path::Path, exe: &std::path::Path) -> std::io::Result<std::process::Command> {
    use std::os::windows::process::CommandExt;
    let dir = exe.parent().ok_or_else(|| std::io::Error::other("Missing installation directory"))?;
    if !exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("osiris.exe")) {
        return Err(std::io::Error::other("Use the installer manually for a renamed Osiris executable"));
    }
    let mut dest = std::ffi::OsString::from("/D=");
    dest.push(dir);
    let mut cmd = std::process::Command::new(setup);
    cmd.args(["/S", "/UPDATE"]).arg(format!("/WAITPID={}", std::process::id())).raw_arg(dest);
    Ok(cmd)
}

#[cfg(windows)]
pub fn launch_after_save(app: &mut App) -> bool {
    let mut ready = READY.lock();
    let Some((_, path)) = ready.as_ref() else { return false };
    match std::env::current_exe().and_then(|exe| installer_command(path, &exe)).and_then(|mut cmd| cmd.spawn()) {
        Ok(_) => { ready.take(); true }
        Err(e) => {
            app.notice("Cannot start the installer", e.to_string(), 2, vec![("Retry".into(), Action::Cmd("update.restart"))]);
            false
        }
    }
}

#[cfg(target_os = "macos")]
pub fn launch_after_save(app: &mut App) -> bool {
    let mut ready = READY.lock();
    let Some((_, path)) = ready.as_ref() else {return false};
    if !super::workspaces::single_window() || app.docs.iter().any(|d| d.page.is_none() && d.doc.dirty()) {
        return false;
    }
    match updater::replace(path) {
        Ok(()) => { *ready = None; true }
        Err(e) => { app.notice("Update postponed", e, 2, vec![("Retry".into(), Action::Cmd("update.restart"))]); false }
    }
}

/// Saves every editor; asks before dropping new files that were never saved.
#[cfg(windows)]
fn ready_to_quit(app: &mut App) -> bool {
    app.save_all();
    let failed: Vec<String> = app.docs.iter().filter(|d| d.page.is_none() && d.doc.path.is_some() && d.doc.dirty()).map(|d| d.doc.title()).collect();
    if !failed.is_empty() {
        app.notice("Update postponed", format!("Could not save {}", failed.join(", ")), 1, vec![]);
        return false;
    }
    let untitled = app.docs.iter().filter(|d| d.page.is_none() && d.doc.path.is_none() && d.doc.dirty()).count();
    if untitled == 0 {
        return true;
    }
    use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONWARNING, MB_YESNO, MessageBoxW};
    let text = format!(
        "{untitled} untitled editor{} with unsaved text will be lost when Osiris restarts.\n\nRestart and update now?",
        if untitled == 1 { "" } else { "s" }
    );
    unsafe { MessageBoxW(Some(app.hwnd), &HSTRING::from(text), &HSTRING::from("Update Osiris"), MB_YESNO | MB_ICONWARNING) == IDYES }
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

/// Whether an asset is the Windows installer (`Osiris-<version>-windows-x64-setup.exe`).
pub fn is_installer(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let tail = if cfg!(windows) { "-windows-x64-setup.exe" } else { "-macos-universal.dmg" };
    let head = "osiris-";
    !n.contains(['/', '\\', ':']) && n.len() > head.len() + tail.len() && n.starts_with(head) && n.ends_with(tail)
}

/// The installer among a release's assets.
pub fn pick_asset(assets: &[serde_json::Value]) -> Option<Asset> {
    assets.iter().find_map(|a| {
        let name = a.get("name")?.as_str()?;
        if !is_installer(name) || a.get("state").and_then(|s| s.as_str()).is_some_and(|s| s != "uploaded") {
            return None;
        }
        Some(Asset {
            name: name.to_string(),
            url: a.get("browser_download_url")?.as_str()?.to_string(),
            size: a.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
            sha256: a.get("digest").and_then(|d| d.as_str()).and_then(parse_digest),
        })
    })
}

/// `sha256:<64 hex>` â†’ the lower-case hex; other algorithms are not checked.
pub fn parse_digest(d: &str) -> Option<String> {
    let (alg, hex) = d.trim().split_once(':')?;
    (alg.eq_ignore_ascii_case("sha256") && hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// A release from the GitHub API's JSON.
pub fn parse_release(v: &serde_json::Value) -> Result<Release, String> {
    if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
        return Err(format!("GitHub: {msg}"));
    }
    let version = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or_default().trim().trim_start_matches(['v', 'V']).to_string();
    if version.is_empty() {
        return Err("GitHub returned a release without a tag".into());
    }
    let notes = v.get("body").and_then(|t| t.as_str()).unwrap_or_default().replace("\r\n", "\n");
    let page = v.get("html_url").and_then(|t| t.as_str()).unwrap_or_default().to_string();
    let asset = v.get("assets").and_then(|a| a.as_array()).and_then(|a| pick_asset(a));
    Ok(Release { version, notes, page, asset })
}

fn api_json(url: &str) -> Result<serde_json::Value, String> {
    let (status, body) = fetch(url, "application/vnd.github+json", &mut |_, _| true)?;
    if status == 404 {
        return Err("no release found (HTTP 404)".into());
    }
    if !(200..300).contains(&status) && !body.starts_with(b"{") {
        return Err(format!("HTTP {status}"));
    }
    serde_json::from_slice(&body).map_err(|e| format!("unexpected answer from GitHub: {e}"))
}

fn latest(repo: &str) -> Result<Release, String> {
    parse_release(&api_json(&format!("https://api.github.com/repos/{repo}/releases/latest"))?).map_err(|e| format!("{e} ({repo})"))
}

/// The release of one version (`v0.2.0` or `0.2.0` tag), for the What's New page.
pub fn release_of(version: &str) -> Result<Release, String> {
    let repo = repo();
    let mut last = String::new();
    for tag in [format!("v{version}"), version.to_string()] {
        match api_json(&format!("https://api.github.com/repos/{repo}/releases/tags/{tag}")).and_then(|v| parse_release(&v)) {
            Ok(r) => return Ok(r),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// A blocking HTTPS GET through WinHTTP (follows redirects): (status, body). `progress`
/// gets (bytes read, Content-Length) and stops the transfer by returning false.
fn fetch(url: &str, accept: &str, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(u32, Vec<u8>), String> {
    let mut out = Vec::new();
    let status = fetch_into(url, accept, &mut |bytes,total| {
        out.extend_from_slice(bytes);
        if !progress(out.len() as u64,total) { return Err("cancelled".into()); }
        Ok(())
    })?;
    Ok((status,out))
}

fn fetch_into(url: &str, accept: &str, sink: &mut dyn FnMut(&[u8], Option<u64>) -> Result<(),String>) -> Result<u32,String> {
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
        let any = HSTRING::from("*/*");
        let types = [PCWSTR(any.as_ptr()), PCWSTR::null()];
        let req = WinHttpOpenRequest(guard_c.0, &HSTRING::from("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), types.as_ptr(), WINHTTP_FLAG_SECURE);
        if req.is_null() {
            return Err(last_error("request"));
        }
        let guard_r = Handle(req);
        let headers: Vec<u16> = format!("Accept: {accept}\r\n").encode_utf16().collect();
        WinHttpSendRequest(guard_r.0, Some(&headers), None, 0, 0, 0).map_err(|e| format!("cannot reach {host}: {}", e.message()))?;
        WinHttpReceiveResponse(guard_r.0, std::ptr::null_mut()).map_err(|e| format!("no answer from {host}: {}", e.message()))?;
        let number = |query: u32| -> Option<u32> {
            let mut v = 0u32;
            let mut len = 4u32;
            WinHttpQueryHeaders(guard_r.0, query | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut v as *mut u32 as *mut _), &mut len, std::ptr::null_mut()).ok().map(|_| v)
        };
        let status = number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        let total = number(WINHTTP_QUERY_CONTENT_LENGTH).map(u64::from);
        let mut buf = vec![0u8; 64 * 1024];
        let mut received = 0u64;
        loop {
            let mut avail = 0u32;
            WinHttpQueryDataAvailable(guard_r.0, &mut avail).map_err(|e| e.message())?;
            if avail == 0 { break; }
            let mut read = 0u32;
            WinHttpReadData(guard_r.0, buf.as_mut_ptr().cast(), avail.min(buf.len() as u32), &mut read).map_err(|e| e.message())?;
            if read == 0 { break; }
            received += u64::from(read);
            if received > 512 * 1024 * 1024 { return Err("response too large".into()); }
            sink(&buf[..read as usize], total)?;
        }
        Ok(status)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[ignore = "requires GitHub connectivity"]
    fn live_github_release() {
        let rel = latest(DEFAULT_REPO).unwrap();
        assert!(!rel.version.is_empty());
        assert!(rel.page.starts_with("https://github.com/tuancris/osiris/releases/"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "run alone with an isolated OSIRIS_DATA_DIR"]
    fn mac_release_notification() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::w;
        assert!(std::env::var_os("OSIRIS_DATA_DIR").is_some());
        let h = unsafe { CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Update"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None) }.unwrap();
        let mut app = App::new(h, super::super::gfx::Gfx::new(h, 96.).unwrap(), true);
        let rel = parse_release(&json!({
            "tag_name":"v9.9.9", "body":"New editor tools", "assets":[
                {"name":"Osiris-9.9.9-macos-universal.dmg","browser_download_url":"https://example.test/update.dmg"}
            ]
        })).unwrap();
        for manual in [false, false, true] {
            *RESULT.lock() = Some((Outcome::Newer(rel.clone()), manual));
            poll(&mut app);
        }
        assert_eq!(app.notices.len(), 2);
        let notice = &app.notices[0];
        assert!(notice.title.contains("9.9.9"));
        assert_eq!(notice.actions[0].0, "Update and Restart");
        assert_eq!(notice.actions[1].0, "Release Notes");
        assert_eq!(notice.actions[2].0, "Skip this version");
        crate::state::set("update.last_run", "0.2.1");
        super::super::whatsnew::after_start(&mut app);
        assert_eq!(super::super::whatsnew::active(&app).unwrap(), format!("whatsnew:{}",env!("CARGO_PKG_VERSION")));
        app.docs.clear();
        super::super::whatsnew::after_start(&mut app);
        assert!(app.docs.is_empty());
        unsafe { let _ = DestroyWindow(h); }
    }

    #[test]
    #[cfg(windows)]
    fn update_destination_is_the_running_install() {
        use std::path::Path;
        let setup = Path::new(r"C:\Temp\setup.exe");
        let exe = Path::new(r"D:\My Apps\Osiris\osiris.exe");
        let cmd = installer_command(setup, exe).unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args[0], "/S");
        assert_eq!(args[1], "/UPDATE");
        assert_eq!(args[2], std::ffi::OsStr::new(&format!("/WAITPID={}", std::process::id())));
        assert_eq!(args[3], r"/D=D:\My Apps\Osiris");
        assert!(installer_command(setup, Path::new(r"C:\Temp\other.exe")).is_err());
    }

    #[test]
    fn compares_versions() {
        assert!(newer("v0.2.0", "0.1.59"));
        assert!(newer("0.1.60", "0.1.59"));
        assert!(!newer("0.1.59", "0.1.59"));
        assert!(!newer("0.1.9", "0.1.59"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("V0.2.0", "0.2.0"));
        assert!(newer("0.2.0.1", "0.2.0"));
    }

    #[test]
    fn default_and_configured_repository() {
        assert_eq!(DEFAULT_REPO, "tuancris/osiris");
        assert_eq!(normalize_repo("https://github.com/tuancris/osiris.git").as_deref(), Some("tuancris/osiris"));
        assert_eq!(normalize_repo(" owner/name/ ").as_deref(), Some("owner/name"));
        assert_eq!(normalize_repo("owner"), None);
        assert_eq!(normalize_repo("a/b/c"), None);
        assert_eq!(normalize_repo("own er/x"), None);
    }

    #[cfg(windows)]
    #[test]
    fn picks_the_windows_installer() {
        let hex = "ab".repeat(32);
        let assets = vec![
            json!({"name": "Osiris-0.2.0-windows-x64-setup.exe.blockmap", "browser_download_url": "https://x/1", "size": 10}),
            json!({"name": "osiris-0.2.0-macos.dmg", "browser_download_url": "https://x/2", "size": 10}),
            json!({"name": "Osiris-0.2.0-windows-x64-setup.exe", "browser_download_url": "https://x/3", "size": 27_000_000, "digest": format!("sha256:{}", hex.to_uppercase()), "state": "uploaded"}),
        ];
        let a = pick_asset(&assets).unwrap();
        assert_eq!(a.url, "https://x/3");
        assert_eq!(a.size, 27_000_000);
        assert_eq!(a.sha256.as_deref(), Some(hex.as_str()));
        assert!(is_installer("OSIRIS-1.0.0-WINDOWS-X64-SETUP.EXE"));
        assert!(is_installer("Osiris-1-windows-x64-setup.exe"));
        assert!(!is_installer("osiris-windows-x64-setup.exe"));
        assert!(!is_installer("Other-0.2.0-windows-x64-setup.exe"));
        assert!(pick_asset(&[json!({"name": "Osiris-0.2.0-windows-x64-setup.exe", "browser_download_url": "https://x", "state": "new"})]).is_none());
        assert_eq!(pick_asset(&[json!({"name": "Osiris-0.2.0-windows-x64-setup.exe", "browser_download_url": "https://x"})]).unwrap().sha256, None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn selects_and_checks_a_mac_disk_image() {
        use sha2::{Digest, Sha256};
        let mut bytes = vec![0; 528];
        bytes[16..20].copy_from_slice(b"koly");
        let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
        let asset = pick_asset(&[
            json!({"name": "Osiris-1-windows-x64-setup.exe", "browser_download_url": "https://example.test/osiris.exe"}),
            json!({"name": "Osiris-1-macos-universal.dmg", "browser_download_url": "https://example.test/osiris.dmg",
                "size": bytes.len(), "digest": digest}),
        ]).unwrap();
        assert!(asset.url.ends_with(".dmg"));
        assert!(verify(&bytes, &asset).is_ok());
        bytes[0] = 1;
        assert!(verify(&bytes, &asset).is_err());
    }

    #[test]
    fn parses_digests() {
        let hex = "0123456789abcdef".repeat(4);
        assert_eq!(parse_digest(&format!("sha256:{hex}")).as_deref(), Some(hex.as_str()));
        assert_eq!(parse_digest(&format!("SHA256:{}", hex.to_uppercase())).as_deref(), Some(hex.as_str()));
        assert_eq!(parse_digest("sha512:abcd"), None);
        assert_eq!(parse_digest("sha256:xyz"), None);
        assert_eq!(parse_digest(&hex), None);
    }

    #[cfg(windows)]
    #[test]
    fn verifies_downloads() {
        use sha2::Digest;
        let mut bytes = b"MZ".to_vec();
        bytes.extend(std::iter::repeat_n(7u8, 1000));
        let hex: String = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        let asset = |size: u64, sha256: Option<String>| Asset { name: "Osiris-0.2.0-windows-x64-setup.exe".into(), url: String::new(), size, sha256 };
        assert!(verify(&bytes, &asset(bytes.len() as u64, Some(hex.clone()))).is_ok());
        assert!(verify(&bytes, &asset(0, None)).is_err());
        assert!(verify(&bytes, &asset(bytes.len() as u64, Some("0".repeat(64)))).unwrap_err().contains("damaged"));
        assert!(verify(&bytes, &asset(5000, Some(hex.clone()))).unwrap_err().contains("incomplete"));
        let mut not_exe = bytes.clone();
        not_exe[0] = b'<';
        assert!(verify(&not_exe, &asset(0, None)).is_err());
    }

    #[test]
    fn parses_releases() {
        let v = json!({
            "tag_name": "v0.2.0",
            "body": "## Highlights\r\n- **Native** UI\r\n",
            "html_url": "https://github.com/tuancris/osiris/releases/tag/v0.2.0",
            "assets": [{"name": "Osiris-0.2.0-windows-x64-setup.exe", "browser_download_url": "https://github.com/tuancris/osiris/releases/download/v0.2.0/Osiris-0.2.0-windows-x64-setup.exe", "size": 3}]
        });
        let r = parse_release(&v).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.notes, "## Highlights\n- **Native** UI\n");
        assert_eq!(r.asset.is_some(), cfg!(windows));
        assert!(parse_release(&json!({"message": "Not Found"})).is_err());
        assert!(parse_release(&json!({"tag_name": ""})).is_err());
    }

    #[test]
    fn summarizes_notes() {
        let notes = "### Highlights\n\n- **Native** Win32 + Direct2D UI, [no WebView](https://x)\n- Starts in `150 ms`\n- Third\n- Fourth\n";
        assert_eq!(summary(notes).unwrap(), "Native Win32 + Direct2D UI, no WebView\nStarts in 150 ms\nThird");
        assert_eq!(summary(""), None);
        assert!(summary(&format!("- {}", "word ".repeat(30))).unwrap().ends_with('â€¦'));
    }
}
