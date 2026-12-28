//! Debug adapters, found like OpenIDEA finds them: Osiris's managed tools first
//! (`%LOCALAPPDATA%\Osiris\tools`, installed with one click), then `PATH` and the usual
//! install spots. A missing adapter comes back as [`Missing`] inside the `io::Error`, so the
//! UI can offer "Install …" instead of a dead-end message. Nothing here runs at startup:
//! lookups happen when Debug is pressed.

use std::path::{Path, PathBuf};

/// An adapter Osiris can install itself (`tool` is its ide-tools name).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missing {
    pub tool: &'static str,
    pub display: &'static str,
}

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is not installed", self.display)
    }
}
impl std::error::Error for Missing {}

impl Missing {
    pub fn err(self) -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::NotFound, self)
    }
}

/// The installable adapter an error from [`super::dap::Dap`] asks for, if any.
pub fn missing_in(e: &std::io::Error) -> Option<Missing> {
    e.get_ref().and_then(|i| i.downcast_ref::<Missing>()).copied()
}

pub const DELVE: Missing = Missing { tool: "delve", display: "Delve (Go debugger)" };
pub const NETCOREDBG: Missing = Missing { tool: "netcoredbg", display: "netcoredbg (.NET debugger)" };
pub const CODELLDB: Missing = Missing { tool: "codelldb", display: "CodeLLDB (Rust/C/C++ debugger)" };
pub const JS_DEBUG: Missing = Missing { tool: "js-debug", display: "JavaScript Debugger (js-debug)" };
pub const PHP_DEBUG: Missing = Missing { tool: "php-debug", display: "PHP Debug (Xdebug adapter)" };
pub const DEBUGPY: Missing = Missing { tool: "debugpy", display: "debugpy (Python debugger)" };
pub const JAVA_DEBUG: Missing = Missing { tool: JAVA_BRIDGE, display: "Java Debugger" };

/// Osiris's own Java adapter: Microsoft's java-debug core driven by `OsirisJava` (no jdtls).
pub const JAVA_BRIDGE: &str = "osiris-java-debug";

/// `%LOCALAPPDATA%\Osiris` (`OSIRIS_DATA` overrides it, for tests).
pub fn data_root() -> PathBuf {
    if let Some(d) = std::env::var_os("OSIRIS_DATA").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"));
    base.unwrap_or_else(std::env::temp_dir).join("Osiris")
}

pub fn tools_root() -> PathBuf {
    data_root().join("tools")
}

fn exe_names(name: &str) -> Vec<String> {
    if !cfg!(windows) || Path::new(name).extension().is_some() {
        return vec![name.to_owned()];
    }
    ["exe", "cmd", "bat"].iter().map(|e| format!("{name}.{e}")).collect()
}

/// `name` on `PATH` (Windows: `.exe`/`.cmd`/`.bat`).
pub fn on_path(name: &str) -> Option<PathBuf> {
    let names = exe_names(name);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|d| d.is_absolute())
        .flat_map(|d| names.iter().map(move |n| d.join(n)).collect::<Vec<_>>())
        .find(|p| p.is_file())
}

/// A file named one of `names` inside the managed install of `tool`.
fn managed(tool: &str, names: &[&str]) -> Option<PathBuf> {
    let root = tools_root().join(tool);
    if !root.is_dir() {
        return None;
    }
    let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    ide_tools::archive::locate(&root, &names).filter(|p| p.is_file())
}

fn env_file(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute() && p.exists())
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn exe(tool: Missing, command: &str, extra: &[PathBuf]) -> std::io::Result<PathBuf> {
    let file = if cfg!(windows) { format!("{command}.exe") } else { command.to_owned() };
    managed(tool.tool, &[&file])
        .or_else(|| on_path(command))
        .or_else(|| extra.iter().map(|d| d.join(&file)).find(|p| p.is_file()))
        .ok_or_else(|| tool.err())
}

pub fn dlv() -> std::io::Result<PathBuf> {
    let gobin: Vec<PathBuf> = std::env::var_os("GOBIN")
        .map(PathBuf::from)
        .into_iter()
        .chain(std::env::var_os("GOPATH").map(|p| PathBuf::from(p).join("bin")))
        .chain(home().map(|h| h.join("go").join("bin")))
        .collect();
    exe(DELVE, "dlv", &gobin)
}

pub fn netcoredbg() -> std::io::Result<PathBuf> {
    exe(NETCOREDBG, "netcoredbg", &[])
}

/// The LLDB DAP of Settings › Debugger, when it is there.
pub fn lldb_dap_setting() -> Option<PathBuf> {
    let s = crate::state::options().debugger.cpp.lldb_dap_executable.trim().trim_matches('"').to_owned();
    Some(PathBuf::from(s)).filter(|p| p.is_absolute() && p.is_file())
}

#[cfg(target_os = "macos")]
pub fn lldb_dap() -> Option<PathBuf> {
    lldb_dap_setting().or_else(|| on_path("lldb-dap")).or_else(|| {
        let output = std::process::Command::new("/usr/bin/xcrun").args(["--find", "lldb-dap"]).output().ok()?;
        let path = PathBuf::from(std::str::from_utf8(&output.stdout).ok()?.trim());
        (output.status.success() && path.is_file()).then_some(path)
    })
}

pub fn codelldb() -> std::io::Result<PathBuf> {
    let vscode: Vec<PathBuf> = home()
        .map(|h| {
            std::fs::read_dir(h.join(".vscode").join("extensions"))
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("vadimcn.vscode-lldb"))
                .map(|e| e.path().join("adapter"))
                .collect()
        })
        .unwrap_or_default();
    exe(CODELLDB, "codelldb", &vscode)
}

pub fn js_debug() -> std::io::Result<PathBuf> {
    env_file("OSIRIS_JS_DEBUG")
        .or_else(|| managed(JS_DEBUG.tool, &["dapDebugServer.js"]))
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("dapDebugServer.js"))
                .find(|p| p.is_file())
        })
        .ok_or_else(|| JS_DEBUG.err())
}

pub fn php_debug() -> std::io::Result<PathBuf> {
    env_file("OSIRIS_PHP_DEBUG").or_else(|| managed(PHP_DEBUG.tool, &["phpDebug.js"])).ok_or_else(|| PHP_DEBUG.err())
}

/// The directory holding `OsirisJava.class` and the java-debug jars.
pub fn java_bridge() -> std::io::Result<PathBuf> {
    if let Some(d) = env_file("OSIRIS_JAVA_DEBUG").filter(|d| d.join("OsirisJava.class").is_file()) {
        return Ok(d);
    }
    // An install from an older bridge source is rebuilt (reported missing) rather than reused.
    let d = tools_root().join(JAVA_BRIDGE);
    (d.join("OsirisJava.class").is_file() && d.join(format!("v{JAVA_BRIDGE_VERSION}")).is_file())
        .then_some(d)
        .ok_or_else(|| JAVA_DEBUG.err())
}

/// A language runtime the adapter needs; not something Osiris installs.
fn runtime(name: &str, what: &str, url: &str, extra: &[PathBuf]) -> std::io::Result<PathBuf> {
    on_path(name)
        .or_else(|| extra.iter().map(|d| d.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))).find(|p| p.is_file()))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("{what} was not found on PATH. Install it from {url}")))
}

pub fn node() -> std::io::Result<PathBuf> {
    let pf: Vec<PathBuf> = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("nodejs")).into_iter().collect();
    runtime("node", "Node.js", "https://nodejs.org", &pf)
}

pub fn ruby() -> std::io::Result<PathBuf> {
    runtime("ruby", "Ruby", "https://rubyinstaller.org", &[])
}

pub fn php() -> std::io::Result<PathBuf> {
    runtime("php", "PHP", "https://www.php.net/downloads.php", &[])
}

/// `java` of `JAVA_HOME`, else on `PATH`. `javac` alongside is needed for the Java debugger.
pub fn java(tool: &str) -> std::io::Result<PathBuf> {
    let home: Vec<PathBuf> = std::env::var_os("JAVA_HOME").map(|h| PathBuf::from(h).join("bin")).into_iter().collect();
    home.iter()
        .map(|d| d.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| p.is_file())
        .or_else(|| on_path(tool))
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("A JDK ({tool}) was not found. Install JDK 17+ (https://adoptium.net) or set JAVA_HOME"),
            )
        })
}

/// `PYTHONPATH` entry that makes `python -m debugpy.adapter` work: `None` when the interpreter
/// has its own debugpy, Osiris's managed copy when it doesn't, [`DEBUGPY`] when neither.
pub fn debugpy_path(python: &Path) -> std::io::Result<Option<PathBuf>> {
    let mut c = std::process::Command::new(python);
    c.args(["-c", "import debugpy.adapter"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    if c.status().is_ok_and(|s| s.success()) {
        return Ok(None);
    }
    let lib = tools_root().join(DEBUGPY.tool).join("lib");
    if lib.join("debugpy").join("__init__.py").is_file() {
        return Ok(Some(lib));
    }
    Err(DEBUGPY.err())
}

/// Installs `tool` into [`tools_root`], reporting progress lines. Blocking: run off the UI thread.
pub fn install(tool: &str, progress: &(dyn Fn(String) + Sync)) -> Result<(), String> {
    install_with(tool, &ide_core::CancellationToken::new(), &|e| match e {
        ide_tools::InstallEvent::Line { text } => progress(text),
        ide_tools::InstallEvent::Progress { message, .. } => progress(message),
    })
}

/// [`install`] that can be cancelled and reports how far a download is.
pub fn install_with(tool: &str, cancel: &ide_core::CancellationToken, emit: &(dyn Fn(ide_tools::InstallEvent) + Sync)) -> Result<(), String> {
    if tool == JAVA_BRIDGE {
        return install_java_bridge(&|text| emit(ide_tools::InstallEvent::Line { text }));
    }
    ide_tools::Tools::new(&data_root()).install(tool, &[], cancel, emit).map(|_| ()).map_err(|e| e.to_string())
}

/// Removes a tool [`install`] put into [`tools_root`]. Blocking.
pub fn uninstall(tool: &str) -> Result<(), String> {
    if tool == JAVA_BRIDGE {
        let dir = tools_root().join(tool);
        return if dir.exists() { std::fs::remove_dir_all(dir).map_err(|e| e.to_string()) } else { Ok(()) };
    }
    ide_tools::Tools::new(&data_root()).uninstall(tool, &[]).map(|_| ()).map_err(|e| e.to_string())
}

/// Bump when the bridge source or build target changes so installed copies are rebuilt.
pub const JAVA_BRIDGE_VERSION: u32 = 3;
const JAVA_BRIDGE_SOURCE: &str = include_str!("../../../java/osiris-debug/OsirisJava.java");
/// Maven Central artifacts of java-debug core and its dependencies, with their SHA-256.
const JAVA_BRIDGE_JARS: &[(&str, &str)] = &[
    (
        "com/microsoft/java/com.microsoft.java.debug.core/0.53.1/com.microsoft.java.debug.core-0.53.1",
        "50c58683cc97e91e95d73a6160df0316f3a1832045d33e7ea93fdf852a65fb38",
    ),
    ("commons-io/commons-io/2.14.0/commons-io-2.14.0", "e35d1df7232568ed4b81d9a9ed94a0159b3ff6cf1915cc21eef5cb55d7b157a2"),
    (
        "org/apache/commons/commons-lang3/3.6/commons-lang3-3.6",
        "89c27f03fff18d0b06e7afd7ef25e209766df95b6c1269d6c3ebbdea48d5f284",
    ),
    ("com/google/code/gson/gson/2.8.9/gson-2.8.9", "d3999291855de495c94c743761b8ab5176cfeabe281a5ab0d8e8d45326fd703e"),
    (
        "org/reactivestreams/reactive-streams/1.0.4/reactive-streams-1.0.4",
        "f75ca597789b3dac58f61857b9ac2e1034a68fa672db35055a8fb4509e325f28",
    ),
    ("io/reactivex/rxjava2/rxjava/2.2.21/rxjava-2.2.21", "59df6541a840018f0f4c899aae4f4c1f4383f4c16feb5268615fbe384d28501c"),
];

fn quiet(c: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.stdin(std::process::Stdio::null())
}

fn curl() -> PathBuf {
    #[cfg(windows)]
    if let Some(sys) = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32").join("curl.exe")) {
        if sys.is_file() {
            return sys;
        }
    }
    PathBuf::from("curl")
}

fn install_java_bridge(progress: &(dyn Fn(String) + Sync)) -> Result<(), String> {
    use sha2::Digest;
    let javac = java("javac").map_err(|e| e.to_string())?;
    let root = tools_root();
    let dest = root.join(JAVA_BRIDGE);
    let staging = root.join(format!(".{JAVA_BRIDGE}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = (|| {
        for (key, digest) in JAVA_BRIDGE_JARS {
            let name = format!("{}.jar", key.rsplit('/').next().unwrap());
            progress(format!("Downloading {name}…"));
            let file = staging.join(&name);
            let out = quiet(&mut std::process::Command::new(curl()))
                .args(["-fsSL", "--retry", "2", "-o"])
                .arg(&file)
                .arg(format!("https://repo.maven.apache.org/maven2/{key}.jar"))
                .output()
                .map_err(|e| format!("curl: {e}"))?;
            if !out.status.success() {
                return Err(format!("Download of {name} failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
            }
            let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
            if hex(&sha2::Sha256::digest(&bytes)) != *digest {
                return Err(format!("{name}: checksum mismatch"));
            }
        }
        progress("Compiling the Java debug bridge…".into());
        let src = staging.join("OsirisJava.java");
        std::fs::write(&src, JAVA_BRIDGE_SOURCE).map_err(|e| e.to_string())?;
        let out = quiet(&mut std::process::Command::new(&javac))
            .args(["--release", "17", "-encoding", "UTF-8", "-nowarn", "-cp"])
            .arg(staging.join("*"))
            .arg("-d")
            .arg(&staging)
            .arg(&src)
            .output()
            .map_err(|e| format!("javac: {e}"))?;
        if !out.status.success() {
            return Err(format!("javac failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        std::fs::write(staging.join(format!("v{JAVA_BRIDGE_VERSION}")), "").map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&staging, &dest).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `package a.b;` of a Java source, so `Foo.java` there runs as `a.b.Foo`.
pub fn java_main_class(file: &Path) -> String {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let text = std::fs::read_to_string(file).unwrap_or_default();
    match java_package(&text) {
        Some(p) => format!("{p}.{stem}"),
        None => stem,
    }
}

pub fn java_package(text: &str) -> Option<String> {
    let mut in_block = false;
    for line in text.lines() {
        let mut l = line.trim();
        if in_block {
            match l.find("*/") {
                Some(i) => {
                    l = l[i + 2..].trim();
                    in_block = false;
                }
                None => continue,
            }
        }
        if l.starts_with("/*") {
            match l.find("*/") {
                Some(i) => l = l[i + 2..].trim(),
                None => {
                    in_block = true;
                    continue;
                }
            }
        }
        if l.is_empty() || l.starts_with("//") || l.starts_with('@') {
            continue;
        }
        let rest = l.strip_prefix("package")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let name: String = rest.trim().trim_end_matches(';').split_whitespace().collect();
        return (!name.is_empty()).then_some(name);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_round_trips_through_io_error() {
        let e = CODELLDB.err();
        assert_eq!(missing_in(&e), Some(CODELLDB));
        assert!(e.to_string().contains("CodeLLDB"));
        assert_eq!(missing_in(&std::io::Error::other("x")), None);
    }

    #[test]
    fn java_package_parsing() {
        assert_eq!(java_package("package a.b;\nclass X{}"), Some("a.b".into()));
        assert_eq!(java_package("/* lic\n * x */\n// c\n@Ann\npackage  com.acme.app ;\n"), Some("com.acme.app".into()));
        assert_eq!(java_package("/** a */ package q;"), Some("q".into()));
        assert_eq!(java_package("import x.y;\nclass X{}"), None);
        assert_eq!(java_package("public class Probe {}"), None);
        assert_eq!(java_package("packagex y;"), None);
    }

    #[test]
    fn managed_tools_win_over_path() {
        let data = std::env::temp_dir().join(format!("osiris-adapters-{}", std::process::id()));
        let bin = data.join("tools").join("netcoredbg").join("pkg").join("netcoredbg");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join(if cfg!(windows) { "netcoredbg.exe" } else { "netcoredbg" });
        std::fs::write(&exe, b"x").unwrap();
        let js = data.join("tools").join("js-debug").join("pkg").join("js-debug").join("src");
        std::fs::create_dir_all(&js).unwrap();
        std::fs::write(js.join("dapDebugServer.js"), b"x").unwrap();
        // SAFETY: test-only override, read back on this thread.
        unsafe { std::env::set_var("OSIRIS_DATA", &data) };
        let found = netcoredbg().unwrap();
        let server = js_debug();
        let none = php_debug();
        unsafe { std::env::remove_var("OSIRIS_DATA") };
        let _ = std::fs::remove_dir_all(&data);
        assert_eq!(found, exe);
        assert_eq!(server.unwrap().file_name().unwrap(), "dapDebugServer.js");
        assert_eq!(missing_in(&none.unwrap_err()), Some(PHP_DEBUG));
    }
}
