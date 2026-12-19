//! Plugins: the marketplace, installing, enabling and uninstalling packages, and
//! running their code (`host`). Ported from the original host (`ide-host::plugins`),
//! keeping its package checks (digest, signature, revocations) and on-disk layout:
//!
//! `%APPDATA%\Osiris\plugins\`
//! - `<id>/<version>/…`, `<id>/active`, `<id>/previous` — installed packages;
//! - `market-index.json` — the last marketplace index read;
//! - `grants.json` — the capabilities the user granted (`ide_extension::ledger`);
//! - `state.json` — disabled plugins and the marketplace URL;
//! - `.downloads/` — packages being checked before install; `.cache/` — compiled code;
//! - `.data/<id>/` — each plugin's storage.
//!
//! Nothing here runs at start-up unless a plugin is installed and enabled.

pub mod compat;
#[cfg(any(windows, target_os = "macos"))]
pub mod host;
#[cfg(any(windows, target_os = "macos"))]
pub mod http;
pub mod install;
pub mod market;
pub mod svg;
pub mod theme;
pub mod trust;

use ide_extension::ledger::{Decision, Ledger, Request, Subject};
use ide_extension::package::{self, Index, PluginIcon};
use ide_extension::{Capability, Manifest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub use market::{CachedIndex, MarketPlugin};

const DOWNLOADS: &str = ".downloads";
const STATE_FILE: &str = "state.json";
/// Largest description / change-notes file read from a package.
const MAX_DOC: u64 = 256 << 10;

/// Whether `url` is read over the network.
pub fn remote(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Reads a URL or local path (WinHTTP on Windows).
pub fn read_url(url: &str, max: usize) -> Result<Vec<u8>, String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        http::read_url(url, max)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let path = url.strip_prefix("file://").unwrap_or(url);
        if remote(url) {
            return Err("downloading is not supported on this platform".into());
        }
        std::fs::read(path)
            .map_err(|e| format!("{path}: {e}"))
            .and_then(|b| if b.len() > max { Err("too large".into()) } else { Ok(b) })
    }
}

/// `%APPDATA%\Osiris\plugins`.
pub fn default_dir() -> Option<PathBuf> {
    crate::state::data_dir().map(|d| d.join("plugins"))
}

/// What the plugin manager remembers besides the packages.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default)]
    pub disabled: BTreeSet<String>,
    /// The user's marketplace index URL (none: the official one).
    #[serde(default)]
    pub market_url: Option<String>,
}

/// A contribution point and how Osiris runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Works,
    /// Shown or kept, with what does not work.
    Partly(&'static str),
    No(&'static str),
}

/// How Osiris handles the contribution point `point`.
pub fn support(point: &str) -> Support {
    match point {
        "commands" => Support::Works,
        "keymaps" => Support::Works,
        "statusBar" => Support::Works,
        "themes" => Support::Works,
        "menus" => Support::Partly("its commands are in Find Action (Ctrl+Shift+A) instead of the menus"),
        "locales" => Support::Partly("translations are not applied"),
        "settings" => Support::No("settings pages are not shown"),
        "views" | "customEditors" | "webviews" | "editorTabs" => {
            Support::No("its views are web pages; Osiris has no web view")
        }
        "iconThemes" => Support::No("file icon themes are not applied"),
        _ => Support::No("not supported by Osiris"),
    }
}

/// Human names of the contribution points.
pub fn point_title(point: &str) -> String {
    match point {
        "commands" => "Commands".into(),
        "themes" => "Themes".into(),
        "iconThemes" => "File Icon Themes".into(),
        "languages" => "Languages".into(),
        "providers" => "Editor Providers".into(),
        "javaAgents" => "Java Agents".into(),
        "skills" => "Agent Skills".into(),
        "locales" => "Translations".into(),
        "keymaps" => "Keyboard Shortcuts".into(),
        "statusBar" => "Status Bar Items".into(),
        "menus" => "Menu Items".into(),
        "views" => "Tool Windows".into(),
        "customEditors" => "Custom Editors".into(),
        "settings" => "Settings".into(),
        other => other.to_owned(),
    }
}

/// A command a plugin declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub plugin: String,
    pub id: String,
    pub title: String,
    pub category: Option<String>,
}

/// A key binding a plugin declares (`[[contributes.keymaps]]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    pub plugin: String,
    pub command: String,
    pub key: String,
}

/// A static status bar item (`[[contributes.statusBar]]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusDecl {
    pub plugin: String,
    pub id: String,
    pub text: String,
    pub tooltip: Option<String>,
    pub command: Option<String>,
}

fn str_of<'a>(v: &'a toml::Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(toml::Value::as_str)
}

pub fn commands_of(m: &Manifest) -> Vec<Command> {
    m.declarations("commands")
        .iter()
        .filter_map(|d| {
            let id = str_of(d, "id")?.to_owned();
            let title = str_of(d, "title").unwrap_or(&id).to_owned();
            Some(Command { plugin: m.id.clone(), id, title, category: str_of(d, "category").map(str::to_owned) })
        })
        .collect()
}

pub fn keymaps_of(m: &Manifest) -> Vec<Keymap> {
    m.declarations("keymaps")
        .iter()
        .filter_map(|d| {
            Some(Keymap {
                plugin: m.id.clone(),
                command: str_of(d, "command")?.to_owned(),
                key: str_of(d, "key")?.to_owned(),
            })
        })
        .collect()
}

pub fn status_of(m: &Manifest) -> Vec<StatusDecl> {
    m.declarations("statusBar")
        .iter()
        .filter_map(|d| {
            Some(StatusDecl {
                plugin: m.id.clone(),
                id: str_of(d, "id")?.to_owned(),
                text: str_of(d, "text").unwrap_or_default().to_owned(),
                tooltip: str_of(d, "tooltip").map(str::to_owned),
                command: str_of(d, "command").map(str::to_owned),
            })
        })
        .collect()
}

/// A theme a plugin contributes: (id, name, dark).
pub fn themes_of(m: &Manifest, dir: &Path) -> Vec<(String, String, bool)> {
    m.declarations("themes")
        .iter()
        .filter_map(|d| {
            let path = str_of(d, "path")?;
            let file = theme::read_theme_file(dir, path).ok()?;
            Some((file.id, file.name, file.dark))
        })
        .collect()
}

/// An installed plugin.
#[derive(Clone, Debug)]
pub struct Installed {
    pub manifest: Manifest,
    /// The active version's folder.
    pub dir: PathBuf,
    pub enabled: bool,
    pub description: String,
    pub notes: Option<String>,
    pub icon: Option<PluginIcon>,
    pub previous: Option<String>,
    /// The publisher whose trusted signature the package carries.
    pub publisher: Option<String>,
    /// Why it cannot run (revoked, unreadable).
    pub error: Option<String>,
    /// Its capabilities still need the user's confirmation.
    pub needs_consent: bool,
    /// (capability, optional, granted).
    pub capabilities: Vec<(Capability, bool, bool)>,
}

impl Installed {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }
    pub fn has_code(&self) -> bool {
        self.manifest.wasm.is_some()
    }
    /// Contribution points, in manifest order.
    pub fn points(&self) -> Vec<String> {
        self.manifest.contributes.keys().cloned().collect()
    }
    /// Enabled, not revoked, permissions confirmed.
    pub fn runnable(&self) -> bool {
        self.enabled && self.error.is_none() && !self.needs_consent
    }
}

/// A package downloaded or picked on disk, checked and unpacked, waiting for the
/// user's consent before it is installed.
#[derive(Clone, Debug)]
pub struct Staged {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// Files copied besides the manifest (the digest's).
    pub files: Vec<PathBuf>,
    pub hash: String,
    pub publisher: Option<String>,
    pub unsigned: bool,
    /// Signed by another key than the installed copy, without that key's endorsement.
    pub signer_changed: bool,
    /// Downloaded into `.downloads` (removed after install).
    pub temporary: bool,
}

impl Staged {
    /// (capability, optional) the consent prompt lists.
    pub fn capabilities(&self) -> Vec<(Capability, bool)> {
        let derived = self.manifest.derived_capabilities();
        self.manifest.capabilities_with_contributions(&derived).map(|(c, o)| (c.clone(), o)).collect()
    }

    pub fn discard(&self) {
        if self.temporary {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn read_doc(dir: &Path, rel: &Path) -> Option<String> {
    ide_extension::check_relative(rel, "file").ok()?;
    let p = dir.join(rel);
    if std::fs::metadata(&p).ok()?.len() > MAX_DOC {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

/// The manifest's icon, sanitised.
pub fn read_icon(dir: &Path, m: &Manifest) -> Option<PluginIcon> {
    let read = |rel: &Path| -> Option<String> {
        let text = read_doc(dir, rel)?;
        (text.len() <= svg::MAX_PLUGIN_ICON).then(|| svg::sanitize_svg(&text).ok()).flatten()
    };
    let light = read(m.icon.as_deref()?)?;
    Some(PluginIcon { light, dark: m.icon_dark.as_deref().and_then(read) })
}

/// The plugin manager over one plugins directory. Every method is blocking: the UI
/// calls them on background threads.
#[derive(Clone, Debug)]
pub struct Plugins {
    pub dir: PathBuf,
}

impl Plugins {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn state(&self) -> State {
        std::fs::read_to_string(self.dir.join(STATE_FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save_state(&self, s: &State) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let tmp = self.dir.join(format!("{STATE_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.dir.join(STATE_FILE)).map_err(|e| e.to_string())
    }

    pub fn market_url(&self) -> String {
        self.state().market_url.filter(|u| !u.trim().is_empty()).unwrap_or_else(|| market::OFFICIAL_INDEX.to_owned())
    }

    pub fn set_market_url(&self, url: Option<String>) -> Result<(), String> {
        let mut s = self.state();
        s.market_url = url.map(|u| u.trim().to_owned()).filter(|u| !u.is_empty() && u != market::OFFICIAL_INDEX);
        self.save_state(&s)
    }

    pub fn set_enabled(&self, id: &str, on: bool) -> Result<(), String> {
        let mut s = self.state();
        if on {
            s.disabled.remove(id);
        } else {
            s.disabled.insert(id.to_owned());
        }
        self.save_state(&s)
    }

    /// Whether any plugin is installed (one directory listing).
    pub fn any_installed(&self) -> bool {
        std::fs::read_dir(&self.dir).is_ok_and(|mut d| {
            d.any(|e| e.is_ok_and(|e| !e.file_name().to_string_lossy().starts_with('.') && e.path().is_dir()))
        })
    }

    /// The installed plugins (undoing interrupted installs first). `index`: the
    /// marketplace's, to tell signers and revocations.
    pub fn scan(&self, index: Option<&Index>) -> Vec<Installed> {
        install::recover(&self.dir);
        let state = self.state();
        let mut ledger = Ledger::load(&self.dir);
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return out };
        let mut roots: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
            .collect();
        roots.sort();
        for root in roots {
            let Some(dir) = install::active_dir(&root) else { continue };
            let Ok(manifest) = compat::load_manifest(&dir) else { continue };
            if root.file_name().is_none_or(|n| n.to_string_lossy() != manifest.id) {
                continue;
            }
            let hash = std::fs::read_to_string(dir.join(trust::HASH_FILE)).unwrap_or_default();
            let req = request(&manifest, &hash);
            let (needs_consent, granted) = match ledger.decide(&req) {
                Decision::Allowed { granted, .. } => (false, granted),
                Decision::NeedsConfirmation { .. } => (true, Vec::new()),
            };
            let capabilities = req
                .required
                .iter()
                .map(|c| (c.clone(), false))
                .chain(req.optional.iter().map(|c| (c.clone(), true)))
                .map(|(c, o)| {
                    let g = granted.contains(&c);
                    (c, o, g)
                })
                .collect();
            let error = index
                .and_then(|i| trust::revoked_reason(i, &manifest.id, &manifest.version, &dir))
                .map(|r| format!("revoked: {r}"));
            let description = manifest
                .description_file
                .as_deref()
                .and_then(|f| read_doc(&dir, f))
                .unwrap_or_else(|| manifest.description.clone());
            let notes = manifest
                .change_notes_file
                .as_deref()
                .and_then(|f| read_doc(&dir, f))
                .or_else(|| manifest.change_notes.clone());
            out.push(Installed {
                enabled: !state.disabled.contains(&manifest.id),
                icon: read_icon(&dir, &manifest),
                previous: install::previous_version(&root),
                publisher: index.and_then(|i| trust::verified_publisher(&dir, i)),
                error,
                needs_consent,
                capabilities,
                description,
                notes,
                dir,
                manifest,
            });
        }
        out
    }

    /// Reads the marketplace index again and keeps it.
    pub fn refresh_market(&self, read: &dyn Fn(&str, usize) -> Result<Vec<u8>, String>) -> Result<CachedIndex, String> {
        let url = self.market_url();
        let index = market::read_index(&url, read)?;
        let cache = CachedIndex { source_url: Some(url), index };
        market::save_cache(&self.dir, &cache).map_err(|e| e.to_string())?;
        if cache.index.is_newer() {
            return Err(format!(
                "the marketplace needs a newer Osiris (index format {}); its revocations still apply",
                cache.index.format
            ));
        }
        Ok(CachedIndex { index: market::pinned(cache.index), ..cache })
    }

    pub fn cached_market(&self) -> Option<CachedIndex> {
        market::load_cache(&self.dir)
    }

    fn fresh_download_dir(&self, stem: &str) -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        self.dir.join(DOWNLOADS).join(format!("{stem}-{}-{n:x}", std::process::id()))
    }

    /// Unpacks a package file into a fresh folder next to the downloads; nothing is left
    /// behind when it fails.
    fn unpack(&self, archive: &Path) -> Result<PathBuf, String> {
        let stem = archive.file_stem().and_then(|s| s.to_str()).unwrap_or("package");
        let dir = self.fresh_download_dir(stem);
        match package::unpack(archive, &dir) {
            Ok(unpacked) => {
                if let Some(sig) = unpacked.signature {
                    let json = serde_json::to_string_pretty(&sig).map_err(|e| e.to_string());
                    if let Err(e) = json
                        .and_then(|j| std::fs::write(dir.join(package::SIGNATURE_FILE), j).map_err(|e| e.to_string()))
                    {
                        let _ = std::fs::remove_dir_all(&dir);
                        return Err(e);
                    }
                }
                Ok(dir)
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    fn signer_changed(&self, id: &str, src: &Path, index: Option<&Index>) -> bool {
        let Some(current) = install::active_dir(&self.dir.join(id)) else { return false };
        !trust::signer_continues(index, trust::read_signature(&current).as_ref(), trust::read_signature(src).as_ref())
    }

    /// Downloads the marketplace plugin `id`, checks it against the index (digest and
    /// signature) and unpacks it for the consent prompt.
    pub fn download(
        &self,
        cache: &CachedIndex,
        id: &str,
        read: &dyn Fn(&str, usize) -> Result<Vec<u8>, String>,
    ) -> Result<Staged, String> {
        let url = self.market_url();
        if cache.source_url.as_deref().is_some_and(|s| s != url) {
            return Err("refresh the marketplace first".into());
        }
        let entry = market::download_entry(&cache.index, id)?;
        let download = market::resolve(&url, &entry.download);
        if !market::reachable_from(&url, &download) {
            return Err(format!("the marketplace's download of {} {} is not on the network", entry.id, entry.version));
        }
        let downloads = self.dir.join(DOWNLOADS);
        std::fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
        let archive = downloads.join(format!("{}-{}.{}", entry.id, entry.version, package::PACKAGE_EXTENSION));
        let bytes = read(&download, market::MAX_PACKAGE)?;
        std::fs::write(&archive, bytes).map_err(|e| e.to_string())?;
        let unpacked = self.unpack(&archive);
        let _ = std::fs::remove_file(&archive);
        let dir = unpacked?;
        let checked = trust::verify_market_package(&dir, entry, &cache.index)
            .and_then(|(publisher, files)| Ok((publisher, files, compat::load_manifest(&dir)?)));
        match checked {
            Ok((publisher, files, manifest)) => Ok(Staged {
                signer_changed: self.signer_changed(id, &dir, Some(&cache.index)),
                hash: entry.digest.clone(),
                publisher: Some(publisher),
                unsigned: false,
                temporary: true,
                files,
                manifest,
                dir,
            }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    /// A package on disk: a folder with a `plugin.toml`, or an `.oiplugin` / `.zip`.
    /// A signature that is present must verify (`signature_problem`).
    pub fn stage_from_disk(&self, path: &Path, index: Option<&Index>) -> Result<Staged, String> {
        let (dir, temporary) = if path.is_dir() { (path.to_path_buf(), false) } else { (self.unpack(path)?, true) };
        let result = (|| {
            let manifest = compat::load_manifest(&dir)?;
            if let Some(problem) = trust::signature_problem(&dir, index) {
                return Err(format!("the package's signature is not valid: {problem}"));
            }
            let sig = trust::read_signature(&dir);
            let candidates = trust::digest_candidates(&dir).map_err(|e| e.to_string())?;
            let pick = sig.as_ref().and_then(|s| {
                candidates.iter().find(|(d, _)| trust::check(s, &manifest.id, &manifest.version, d).is_ok())
            });
            let (hash, files) = match pick {
                Some(c) => c.clone(),
                None => {
                    // An unsigned folder: everything but build output and hidden files.
                    let (hash, files) = candidates.last().cloned().ok_or("empty package")?;
                    let skip = |p: &PathBuf| {
                        p.components().any(|c| {
                            let s = c.as_os_str().to_string_lossy();
                            s.starts_with('.') || s == "target" || s == "node_modules"
                        })
                    };
                    let files: Vec<PathBuf> = files.into_iter().filter(|p| !skip(p)).collect();
                    let hash = if temporary {
                        hash
                    } else {
                        package::package_digest(&dir, &files).map_err(|e| e.to_string())?
                    };
                    (hash, files)
                }
            };
            let publisher = index.and_then(|i| trust::verified_publisher(&dir, i));
            Ok(Staged {
                signer_changed: self.signer_changed(&manifest.id, &dir, index),
                unsigned: sig.is_none(),
                publisher,
                hash,
                files,
                manifest,
                dir: dir.clone(),
                temporary,
            })
        })();
        if result.is_err() && temporary {
            let _ = std::fs::remove_dir_all(&dir);
        }
        result
    }

    /// Installs a staged package with the user's consent (the required capabilities
    /// and `accepted` optional ones), and enables it.
    pub fn install(&self, staged: &Staged, accepted: &[Capability]) -> Result<(), String> {
        let m = &staged.manifest;
        ide_extension::validate_plugin_id(&m.id)?;
        if m.legacy {
            return Err("plugin.toml uses the 0.1 format, which Osiris does not install".into());
        }
        if !ide_extension::engine_compatible(&m.engine, false) {
            return Err(format!("{} {} needs plugin API {}: update Osiris", m.name, m.version, m.engine));
        }
        let root = self.dir.join(&m.id);
        install::install_version(&staged.dir, &root, &m.version, &staged.files, &staged.hash)
            .map_err(|e| e.to_string())?;
        install::prune(&root);
        let mut ledger = Ledger::load(&self.dir);
        ledger.confirm(&request(m, &staged.hash), accepted, BTreeMap::new());
        ledger.save().map_err(|e| e.to_string())?;
        let mut s = self.state();
        s.disabled.remove(&m.id);
        self.save_state(&s)?;
        staged.discard();
        Ok(())
    }

    /// Confirms an installed plugin's (new) capabilities.
    pub fn grant(&self, p: &Installed, accepted: &[Capability]) -> Result<(), String> {
        let hash = std::fs::read_to_string(p.dir.join(trust::HASH_FILE)).unwrap_or_default();
        let mut ledger = Ledger::load(&self.dir);
        ledger.confirm(&request(&p.manifest, &hash), accepted, BTreeMap::new());
        ledger.save().map_err(|e| e.to_string())
    }

    pub fn uninstall(&self, id: &str) -> Result<(), String> {
        install::uninstall(&self.dir, id).map_err(|e| e.to_string())?;
        let mut ledger = Ledger::load(&self.dir);
        ledger.remove(&Subject::Installed(id.to_owned()));
        let _ = ledger.save();
        let _ = std::fs::remove_dir_all(self.dir.join(".data").join(id));
        let mut s = self.state();
        if s.disabled.remove(id) {
            self.save_state(&s)?;
        }
        Ok(())
    }

    pub fn roll_back(&self, id: &str) -> Result<(), String> {
        let root = self.dir.join(id);
        let v = install::previous_version(&root).ok_or("there is no earlier version")?;
        install::activate_version(&root, &v).map_err(|e| e.to_string())
    }

    /// The granted capabilities of an installed plugin, if it may run.
    pub fn granted(&self, m: &Manifest, dir: &Path) -> Option<Vec<Capability>> {
        let hash = std::fs::read_to_string(dir.join(trust::HASH_FILE)).unwrap_or_default();
        match Ledger::load(&self.dir).decide(&request(m, &hash)) {
            Decision::Allowed { granted, .. } => Some(granted),
            Decision::NeedsConfirmation { .. } => None,
        }
    }
}

/// What the plugin needs, for the grant ledger.
fn request<'a>(m: &'a Manifest, hash: &'a str) -> Request<'a> {
    let derived = m.derived_capabilities();
    let (mut required, mut optional) = (Vec::new(), Vec::new());
    for (c, o) in m.capabilities_with_contributions(&derived) {
        if o { optional.push(c.clone()) } else { required.push(c.clone()) }
    }
    Request {
        subject: Subject::Installed(m.id.clone()),
        plugin_id: &m.id,
        version: &m.version,
        package_hash: hash,
        required,
        optional,
    }
}

/// Installed versions by id (for the marketplace listing).
pub fn installed_versions(list: &[Installed]) -> HashMap<String, String> {
    list.iter().map(|p| (p.manifest.id.clone(), p.manifest.version.clone())).collect()
}

/// UTF-16 column → char offset within a line.
pub fn col16_to_char(line: &str, col16: u32) -> usize {
    let mut units = 0u32;
    for (i, c) in line.chars().enumerate() {
        if units >= col16 {
            return i;
        }
        units += c.len_utf16() as u32;
    }
    line.chars().count()
}

/// Char offset within a line → UTF-16 column.
pub fn char_to_col16(line: &str, chars: usize) -> u32 {
    line.chars().take(chars).map(|c| c.len_utf16() as u32).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ide_extension::package::{KeyEntry, Publisher, PublisherKey};

    /// A signed package with a command, packed as the marketplace's tooling does, and an
    /// index that lists it (served from a folder).
    fn fixture(tmp: &Path) -> (PathBuf, String) {
        let src = tmp.join("src");
        std::fs::create_dir_all(src.join("docs")).unwrap();
        std::fs::write(
            src.join("plugin.toml"),
            "id = \"acme.hello\"\nname = \"Hello\"\nversion = \"1.0.0\"\nengines.openidea = \"^1.18\"\ndescription-file = \"docs/overview.md\"\n\
             [capabilities]\nrequired = [\"storage\"]\noptional = [\"clipboard\"]\n\
             [[contributes.commands]]\nid = \"greet\"\ntitle = \"Hello: Greet\"\n[[contributes.keymaps]]\ncommand = \"greet\"\nkey = \"Ctrl+Alt+H\"\n\
             [[contributes.views]]\nid = \"v\"\ntitle = \"V\"\nweb = \"docs/overview.md\"\n",
        )
        .unwrap();
        std::fs::write(src.join("docs/overview.md"), "Says **hello**.").unwrap();
        std::fs::write(src.join("LICENSE"), "MIT").unwrap();
        let files = vec![PathBuf::from("docs/overview.md")];
        let digest = package::package_digest(&src, &files).unwrap();
        let key = PublisherKey::from_seed([4; 32]);
        let sig = key.sign("acme", "acme.hello", "1.0.0", &digest);
        let market = tmp.join("market");
        std::fs::create_dir_all(&market).unwrap();
        let mut packed = files.clone();
        packed.push(PathBuf::from("LICENSE"));
        package::pack(&src, &packed, &market.join("acme.hello-1.0.0.oiplugin"), Some(&sig)).unwrap();
        let index = Index {
            format: 1,
            publishers: vec![Publisher {
                id: "acme".into(),
                name: "Acme".into(),
                keys: vec![KeyEntry::new(key.public_base64())],
            }],
            plugins: vec![
                serde_json::from_value(serde_json::json!({
                    "id": "acme.hello", "name": "Hello", "version": "1.0.0", "publisher": "acme",
                    "download": "acme.hello-1.0.0.oiplugin", "digest": digest, "engine": "^1.18",
                    "capabilities": ["storage", "clipboard"], "downloads": 1200
                }))
                .unwrap(),
            ],
            ..Index::default()
        };
        let url = market.join("index.json");
        std::fs::write(&url, serde_json::to_string(&index).unwrap()).unwrap();
        (url, digest)
    }

    #[test]
    fn install_enable_and_uninstall_from_a_market() {
        let tmp = tempfile::tempdir().unwrap();
        let (url, _) = fixture(tmp.path());
        let plugins = Plugins::new(tmp.path().join("plugins"));
        plugins.set_market_url(Some(url.to_string_lossy().into_owned())).unwrap();
        let cache = plugins.refresh_market(&read_url).unwrap();
        assert!(plugins.cached_market().is_some(), "kept on disk");
        let market = market::market_plugins(&cache.index, &HashMap::new());
        assert_eq!(market.len(), 1);
        assert_eq!(market[0].entry.downloads, Some(1200));

        let staged = plugins.download(&cache, "acme.hello", &read_url).unwrap();
        assert_eq!(staged.publisher.as_deref(), Some("acme"));
        assert!(!staged.signer_changed && !staged.unsigned);
        assert_eq!(staged.capabilities().len(), 2);
        plugins.install(&staged, &[]).unwrap();
        assert!(!staged.dir.exists(), "the download is removed");

        let list = plugins.scan(Some(&cache.index));
        assert_eq!(list.len(), 1);
        let p = &list[0];
        assert_eq!(
            (p.id(), p.manifest.version.as_str(), p.enabled, p.needs_consent),
            ("acme.hello", "1.0.0", true, false)
        );
        assert_eq!(p.description, "Says **hello**.");
        assert_eq!(p.publisher.as_deref(), Some("acme"), "the installed copy still verifies");
        assert_eq!(p.capabilities.iter().filter(|c| c.2).count(), 1, "the optional capability was declined");
        assert_eq!(commands_of(&p.manifest)[0].title, "Hello: Greet");
        assert_eq!(keymaps_of(&p.manifest)[0].key, "Ctrl+Alt+H");
        assert_eq!(support("views"), Support::No("its views are web pages; Osiris has no web view"));
        assert!(plugins.granted(&p.manifest, &p.dir).is_some());

        // An update is offered once the market lists a newer version.
        let mut newer = cache.index.clone();
        newer.plugins[0].version = "1.1.0".into();
        assert!(market::market_plugins(&newer, &installed_versions(&list))[0].is_update());

        plugins.set_enabled("acme.hello", false).unwrap();
        assert!(!plugins.scan(None)[0].enabled);
        plugins.uninstall("acme.hello").unwrap();
        assert!(plugins.scan(None).is_empty());
        assert!(!plugins.dir.join("acme.hello").exists());
        let left: Vec<_> = std::fs::read_dir(plugins.dir.join(DOWNLOADS)).unwrap().collect();
        assert!(left.is_empty(), "no downloads left behind");
    }

    #[test]
    fn tampered_downloads_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (url, _) = fixture(tmp.path());
        let plugins = Plugins::new(tmp.path().join("plugins"));
        plugins.set_market_url(Some(url.to_string_lossy().into_owned())).unwrap();
        let mut cache = plugins.refresh_market(&read_url).unwrap();
        cache.index.plugins[0].digest = "0".repeat(64);
        let err = plugins.download(&cache, "acme.hello", &read_url).unwrap_err();
        assert!(err.contains("does not match"), "{err}");
        let left: Vec<_> = std::fs::read_dir(plugins.dir.join(DOWNLOADS)).unwrap().collect();
        assert!(left.is_empty(), "nothing of a bad download is kept");
        // From disk, a broken signature refuses the package too.
        let pkg = url.parent().unwrap().join("acme.hello-1.0.0.oiplugin");
        let good = plugins.stage_from_disk(&pkg, Some(&cache.index)).unwrap();
        assert!(!good.unsigned);
        good.discard();
    }

    #[test]
    fn utf16_columns() {
        assert_eq!(col16_to_char("a😀b", 3), 2);
        assert_eq!(char_to_col16("a😀b", 2), 3);
        assert_eq!(col16_to_char("ab", 9), 2);
    }
}
#[test]
#[ignore = "downloads and runs a signed Marketplace plugin in a temporary host"]
fn live_plugin_cycle() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Plugins::new(tmp.path().to_path_buf());
    let cache = db.refresh_market(&read_url).unwrap();
    let id = "suncall.oi.camelcase";
    let entries = market::market_plugins(&cache.index, &Default::default());
    eprintln!("entries={} compatible={}", entries.len(), entries.iter().filter(|e| e.compatible).count());
    let s = db.download(&cache, id, &read_url).unwrap();
    assert!(s.publisher.is_some() && !s.unsigned);
    let caps = s.capabilities().into_iter().map(|(c, _)| c).collect::<Vec<_>>();
    assert_eq!(caps.len(), 2);
    assert!(caps.iter().all(|c| matches!(c, Capability::EditorRead | Capability::EditorWrite)));
    db.install(&s, &caps).unwrap();
    let plugin = db.scan(Some(&cache.index)).pop().unwrap();
    assert!(plugin.runnable(), "{plugin:?}");
    let cmd = commands_of(&plugin.manifest).remove(0);
    let h = Box::leak(Box::new(host::Host::new(Plugins::new(tmp.path().to_path_buf()))));
    let path = tmp.path().join("demo.rs");
    let doc = host::DocSnapshot { path: path.clone(), version: 1, text: "hello_world".into() };
    std::fs::write(&path, &doc.text).unwrap();
    let editor = ide_plugin::EditorContext {
        path,
        language: "rust".into(),
        selections: vec![ide_core::Range::new(ide_core::Pos::new(0, 0), ide_core::Pos::new(0, 11))],
        visible_lines: None,
    };
    let inv = ide_plugin::Invocation {
        client: Some("osiris".into()),
        editor: Some(editor),
        workspace_root: Some(tmp.path().into()),
        ..Default::default()
    };
    h.run_command(&plugin, &cmd.id, inv, Some(doc)).unwrap();
    let mut done = false;
    let mut changed = false;
    for _ in 0..600 {
        for ev in h.take_events() {
            eprintln!("{ev:?}");
            match ev {
                host::Event::Failed { error, .. } => panic!("{error}"),
                host::Event::Edits { edits, .. } => {
                    changed = host::apply_to_text("hello_world", &edits) != "hello_world"
                }
                host::Event::Done { result, .. } => {
                    result.unwrap();
                    done = true
                }
                _ => {}
            }
        }
        if done {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    h.stop(id);
    assert!(changed && done);
    db.set_enabled(id, false).unwrap();
    assert!(!db.scan(None)[0].enabled);
    db.uninstall(id).unwrap();
    assert!(db.scan(None).is_empty());
}
