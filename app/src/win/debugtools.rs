//! Debugging chores that must not block the UI thread: one-click installs of missing debug
//! adapters (like OpenIDEA's Language Servers page) and build-before-debug for Rust, C/C++ and
//! Java projects, the way JetBrains IDEs build before launching. Each job runs on one thread,
//! reports through `notify()` and is picked up by [`poll`] on the next wake-up.

use super::app::{App, Tool};
use super::menu::Action;
use crate::model::adapters::{self, Missing};
use crate::model::dap::{Dap, JavaProject};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What to start again once an install finishes.
#[derive(Clone, Copy, Debug)]
pub enum Retry {
    Current,
    Config(usize),
}

enum Outcome {
    Installed(Missing),
    InstallFailed(Missing, String),
    Built(Launch, Retry, Vec<String>, Vec<(String, String)>),
    BuildFailed(String, String),
    /// A Java Application / Spring Boot configuration was built: run (or debug) it now.
    Java(usize, bool, Result<JavaRun, String>),
}

/// What a built JVM application configuration launches with.
#[derive(Clone, Debug, Default)]
pub struct JavaRun {
    pub classpath: String,
    pub roots: Vec<PathBuf>,
    /// The main class's source, for debugging (java-debug maps it back to the editor).
    pub main_source: Option<PathBuf>,
}

/// The last build, taken by the `run_config` call that follows it.
static JAVA_READY: Mutex<Option<(usize, JavaRun)>> = Mutex::new(None);

pub fn take_java(index: usize) -> Option<JavaRun> {
    let mut g = JAVA_READY.lock();
    if g.as_ref().is_some_and(|(i, _)| *i == index) { g.take().map(|(_, j)| j) } else { None }
}

/// A build finished: what the debugger launches.
pub struct Launch {
    pub program: PathBuf,
    pub cwd: PathBuf,
    pub java: JavaProject,
}

static BUSY: Mutex<Option<String>> = Mutex::new(None);
static PROGRESS: Mutex<Option<String>> = Mutex::new(None);
static RESULT: Mutex<Vec<Outcome>> = Mutex::new(Vec::new());
static RETRY: Mutex<Option<Retry>> = Mutex::new(None);

/// `Action::Cmd` name that installs `tool` (commands are `&'static str`).
pub fn install_cmd(tool: &str) -> &'static str {
    match tool {
        "delve" => "debugger.install:delve",
        "netcoredbg" => "debugger.install:netcoredbg",
        "codelldb" => "debugger.install:codelldb",
        "js-debug" => "debugger.install:js-debug",
        "php-debug" => "debugger.install:php-debug",
        "debugpy" => "debugger.install:debugpy",
        _ => "debugger.install:osiris-java-debug",
    }
}

fn missing_for(tool: &str) -> Missing {
    use adapters::*;
    [DELVE, NETCOREDBG, CODELLDB, JS_DEBUG, PHP_DEBUG, DEBUGPY, JAVA_DEBUG]
        .into_iter()
        .find(|m| m.tool == tool)
        .unwrap_or(JAVA_DEBUG)
}

fn spawn(app: &App, label: String, job: impl FnOnce(&(dyn Fn(String) + Sync)) -> Outcome + Send + 'static) -> bool {
    {
        let mut busy = BUSY.lock();
        if busy.is_some() {
            return false;
        }
        *busy = Some(label);
    }
    let notify = app.notify();
    std::thread::spawn(move || {
        let n = notify.clone();
        let progress = move |line: String| {
            let line = line.trim();
            if !line.is_empty() {
                *PROGRESS.lock() = Some(line.chars().take(160).collect());
                n();
            }
        };
        let r = job(&progress);
        *BUSY.lock() = None;
        RESULT.lock().push(r);
        notify();
    });
    true
}

impl App {
    /// Reports a failed debugger start; a missing adapter gets an Install button.
    pub fn debug_failed(&mut self, e: std::io::Error, retry: Retry) {
        if let Some(m) = adapters::missing_in(&e) {
            *RETRY.lock() = Some(retry);
            self.notice(
                format!("{} is required", m.display),
                "Osiris downloads it into its own tools folder (no admin rights) and starts debugging when it is ready.",
                1,
                vec![("Install".into(), Action::Cmd(install_cmd(m.tool)))],
            );
        } else {
            self.notice("Cannot start debugger", e.to_string(), 2, vec![]);
        }
    }

    pub fn install_debugger(&mut self, tool: &str) {
        let m = missing_for(tool);
        let started = spawn(self, format!("Installing {}", m.display), move |p| match adapters::install(m.tool, p) {
            Ok(()) => Outcome::Installed(m),
            Err(e) => Outcome::InstallFailed(m, e),
        });
        self.flash(if started { format!("Installing {}…", m.display) } else { "Another debugger job is running".into() });
    }

    /// Builds the module of a JVM application configuration and resolves its classpath, the
    /// way JetBrains IDEs build before launching; `run_config(index, debug)` runs again after.
    pub fn build_java_config(&mut self, index: usize, debug: bool, module: PathBuf, project: PathBuf, test: bool, main: String) {
        let label = format!("Building {}", module.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        let started = spawn(self, label, move |p| Outcome::Java(index, debug, java_build(&module, &project, test, &main, p)));
        self.flash(if started { "Building…" } else { "Another build is running" });
    }

    #[cfg(target_os = "macos")]
    pub fn debug_swift_package(&mut self, index: usize, cwd: PathBuf, product: String, args: Vec<String>, env: Vec<(String, String)>) {
        let label = format!("Building {product}");
        let started = spawn(self, label.clone(), move |progress| {
            match build_swift_product(&cwd, &product, &env, progress) {
                Ok(program) => Outcome::Built(
                    Launch { program, cwd, java: JavaProject::default() },
                    Retry::Config(index),
                    args,
                    env,
                ),
                Err(error) => Outcome::BuildFailed(label, error),
            }
        });
        self.flash(if started { "Building for debugging…" } else { "Another debugger job is running" });
    }

    /// Builds `file` with debug info, then debugs the result. `false` when `file` needs no build.
    pub fn build_then_debug(&mut self, file: &Path, project: &Path) -> bool {
        let Some(job) = build_job(file, project) else { return false };
        let label = format!("Building {}", file.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        let started = spawn(self, label.clone(), move |p| match job.run(p) {
            Ok(l) => Outcome::Built(l, Retry::Current, vec![], vec![]),
            Err(e) => Outcome::BuildFailed(label, e),
        });
        self.flash(if started { "Building for debugging…" } else { "Another debugger job is running" });
        true
    }
}

/// Wake-up hook: progress into the status bar, finished jobs into notifications / sessions.
pub fn poll(app: &mut App) {
    if let Some(line) = PROGRESS.lock().take() {
        if let Some(label) = BUSY.lock().clone() {
            app.flash(format!("{label}: {line}"));
        }
    }
    let done: Vec<Outcome> = std::mem::take(&mut *RESULT.lock());
    for r in done {
        match r {
            Outcome::Installed(m) => {
                app.notice(format!("{} installed", m.display), "Ready for debugging.", 0, vec![]);
                match RETRY.lock().take() {
                    Some(Retry::Current) => app.debug_current(),
                    Some(Retry::Config(i)) => app.run_config(i, true),
                    None => {}
                }
            }
            Outcome::InstallFailed(m, e) => {
                app.notice(
                    format!("Could not install {}", m.display),
                    e,
                    2,
                    vec![("Retry".into(), Action::Cmd(install_cmd(m.tool)))],
                );
            }
            Outcome::Built(l, retry, args, env) => {
                let bps = app.ide.breakpoints.clone();
                match Dap::compiled_with(&l.program, &args, &env, &l.cwd, bps, app.notify(), &l.java) {
                    Ok(d) => {
                        app.install_debug(d);
                        app.bottom_tool = Some(Tool::Debug);
                    }
                    Err(e) => app.debug_failed(e, retry),
                }
            }
            Outcome::BuildFailed(label, log) => {
                app.notice(format!("{label} failed"), log, 2, vec![]);
            }
            Outcome::Java(i, debug, Ok(run)) => {
                *JAVA_READY.lock() = Some((i, run));
                app.run_config(i, debug);
            }
            Outcome::Java(_, _, Err(log)) => {
                app.notice("Build failed", log, 2, vec![]);
            }
        }
    }
}

// ------------------------------------------------------------------ builds

#[derive(Debug, Clone, PartialEq)]
pub enum BuildJob {
    Cargo { dir: PathBuf, file: PathBuf },
    Rustc { file: PathBuf, cwd: PathBuf },
    Cc { compiler: PathBuf, file: PathBuf, cwd: PathBuf },
    Maven { dir: PathBuf, file: PathBuf },
    Gradle { dir: PathBuf, file: PathBuf },
}

fn find_up(file: &Path, stop: &Path, name: &str) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d.join(name).is_file() {
            return Some(d.to_path_buf());
        }
        if d == stop {
            break;
        }
        dir = d.parent();
    }
    None
}

/// How `file` is built for debugging, `None` when it is debugged as it is.
pub fn build_job(file: &Path, project: &Path) -> Option<BuildJob> {
    let ext = file.extension()?.to_string_lossy().to_ascii_lowercase();
    let cwd = project.to_path_buf();
    match ext.as_str() {
        "rs" => Some(match find_up(file, project, "Cargo.toml") {
            Some(dir) => BuildJob::Cargo { dir, file: file.into() },
            None => BuildJob::Rustc { file: file.into(), cwd },
        }),
        "c" | "cpp" | "cc" | "cxx" | "c++" => {
            let cpp = ext != "c";
            let names: &[&str] = if cpp { &["clang++", "g++"] } else { &["clang", "gcc"] };
            let compiler =
                names.iter().find_map(|n| adapters::on_path(n)).unwrap_or_else(|| PathBuf::from(names[0]));
            Some(BuildJob::Cc { compiler, file: file.into(), cwd })
        }
        "java" => {
            if let Some(dir) = find_up(file, project, "pom.xml") {
                return Some(BuildJob::Maven { dir, file: file.into() });
            }
            ["build.gradle", "build.gradle.kts"]
                .iter()
                .find_map(|n| find_up(file, project, n))
                .map(|dir| BuildJob::Gradle { dir, file: file.into() })
        }
        _ => None,
    }
}

fn quiet(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use crate::compat::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.stdin(Stdio::null())
}

/// Runs `c`, streaming stderr lines to `progress`; returns stdout, or the last error lines.
fn run(c: &mut Command, progress: &(dyn Fn(String) + Sync)) -> Result<String, String> {
    if let Some(dir)=c.get_current_dir().map(PathBuf::from){crate::model::run::sdk_env(c,&dir);}
    use std::io::BufRead;
    let mut child = quiet(c).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| {
        format!("{}: {e}", c.get_program().to_string_lossy())
    })?;
    let mut out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut s);
        s
    });
    let mut tail: Vec<String> = Vec::new();
    for line in std::io::BufReader::new(child.stderr.take().unwrap()).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line).trim_end().to_owned();
        progress(line.clone());
        tail.push(line);
        if tail.len() > 400 {
            tail.drain(..200);
        }
    }
    let stdout = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        return Ok(stdout);
    }
    let mut lines: Vec<&str> = tail.iter().map(String::as_str).filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        lines = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    }
    let start = lines.len().saturating_sub(20);
    Err(lines[start..].join("\n"))
}

#[cfg(target_os = "macos")]
fn build_swift_product(cwd: &Path, product: &str, env: &[(String, String)], progress: &(dyn Fn(String) + Sync)) -> Result<PathBuf, String> {
    let mut build = Command::new("swift");
    build.current_dir(cwd).envs(env.iter().map(|(key, value)| (key, value)));
    run(build.args(["build", "--product", product]), progress)?;
    let mut path = Command::new("swift");
    path.current_dir(cwd).envs(env.iter().map(|(key, value)| (key, value)));
    let bin_dir = run(path.args(["build", "--show-bin-path"]), progress)?;
    let program = Path::new(bin_dir.trim()).join(product);
    if !crate::model::dap::is_native_program(&program) {
        return Err(format!("Swift did not build an executable at {}", program.display()));
    }
    Ok(program)
}

fn debug_dir() -> PathBuf {
    let d = std::env::temp_dir().join("osiris-debug");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn tool(name: &str) -> PathBuf {
    adapters::on_path(name).unwrap_or_else(|| PathBuf::from(name))
}

impl BuildJob {
    pub fn run(&self, progress: &(dyn Fn(String) + Sync)) -> Result<Launch, String> {
        let plain = |program: PathBuf, cwd: &Path| Launch { program, cwd: cwd.to_path_buf(), java: JavaProject::default() };
        match self {
            BuildJob::Cargo { dir, file } => {
                let out = run(
                    Command::new(crate::model::run::sdk_path(dir,"cargo").unwrap_or_else(||tool("cargo")))
                        .args(["build", "--message-format=json-render-diagnostics"])
                        .current_dir(dir),
                    progress,
                )?;
                let exe = cargo_executable(&out, file).ok_or("cargo built no executable for this file (is it a library?)")?;
                Ok(plain(exe, dir))
            }
            BuildJob::Rustc { file, cwd } => {
                let exe = debug_dir().join(format!("{}{}", stem(file), std::env::consts::EXE_SUFFIX));
                let rustc = crate::model::run::sdk_sibling(cwd, "cargo", "rustc").unwrap_or_else(|| tool("rustc"));
                run(Command::new(rustc).current_dir(cwd).args(["-g", "-C", "opt-level=0", "-o"]).arg(&exe).arg(file), progress)?;
                Ok(plain(exe, cwd))
            }
            BuildJob::Cc { compiler, file, cwd } => {
                let exe = debug_dir().join(format!("{}{}", stem(file), std::env::consts::EXE_SUFFIX));
                run(Command::new(compiler).current_dir(cwd).args(["-g", "-O0", "-o"]).arg(&exe).arg(file), progress)?;
                Ok(plain(exe, cwd))
            }
            BuildJob::Maven { dir, file } => {
                let cp_file = debug_dir().join(format!("maven-cp-{}.txt", std::process::id()));
                let wrapper = dir.join(if cfg!(windows) { "mvnw.cmd" } else { "mvnw" });
                let maven = if wrapper.is_file() { wrapper } else { tool("mvn") };
                run(
                    Command::new(maven)
                        .args(["-q", "-B", "-DskipTests", "test-compile", "dependency:build-classpath", "-Dmdep.includeScope=test"])
                        .arg(format!("-Dmdep.outputFile={}", cp_file.display()))
                        .current_dir(dir),
                    progress,
                )?;
                let deps = std::fs::read_to_string(&cp_file).unwrap_or_default();
                let _ = std::fs::remove_file(&cp_file);
                let classes = [dir.join("target").join("classes"), dir.join("target").join("test-classes")];
                Ok(java_launch(file, dir, &classes, deps.trim(), &[dir.join("src/main/java"), dir.join("src/test/java")]))
            }
            BuildJob::Gradle { dir, file } => {
                let init = debug_dir().join("osiris-classpath.gradle");
                std::fs::write(&init, GRADLE_INIT).map_err(|e| e.to_string())?;
                let wrapper = dir.join(if cfg!(windows) { "gradlew.bat" } else { "gradlew" });
                let gradle = if wrapper.is_file() { wrapper } else { tool("gradle") };
                let out = run(
                    Command::new(gradle)
                        .args(["-q", "--console=plain", "--init-script"])
                        .arg(&init)
                        .args(["testClasses", "osirisClasspath"])
                        .current_dir(dir),
                    progress,
                )?;
                let cp = out.lines().find_map(|l| l.strip_prefix("OSIRIS_CP=")).unwrap_or("").trim().to_owned();
                Ok(java_launch(file, dir, &[], &cp, &[dir.join("src/main/java"), dir.join("src/test/java")]))
            }
        }
    }
}

fn find_up_any(from: &Path, stop: &Path, names: &[&str]) -> Option<(PathBuf, &'static str)> {
    let mut dir = Some(from);
    while let Some(d) = dir {
        for n in names {
            if d.join(n).is_file() {
                return Some((d.to_path_buf(), if n.starts_with("pom") { "maven" } else { "gradle" }));
            }
        }
        if d == stop {
            break;
        }
        dir = d.parent();
    }
    None
}

fn java_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if p.is_dir() {
            if !name.starts_with('.') && !matches!(name.as_ref(), "target" | "build" | "out" | "node_modules") {
                java_files(&p, out);
            }
        } else if name.ends_with(".java") {
            out.push(p);
        }
    }
}

/// Builds `module` (Maven, Gradle, or plain `javac` into `.osiris/out`) and returns the
/// runtime (or test) classpath with the module's source roots.
pub fn java_build(module: &Path, project: &Path, test: bool, main: &str, progress: &(dyn Fn(String) + Sync)) -> Result<JavaRun, String> {
    let roots_of = |dir: &Path| -> Vec<PathBuf> {
        let v: Vec<PathBuf> = ["src/main/java", "src/test/java", "src/main/kotlin"].iter().map(|r| dir.join(r)).filter(|r| r.is_dir()).collect();
        if v.is_empty() {
            [dir.join("src"), dir.to_path_buf()].into_iter().find(|d| d.is_dir()).into_iter().collect()
        } else {
            v
        }
    };
    let mut parts: Vec<PathBuf> = vec![];
    let roots;
    match find_up_any(module, project, &["pom.xml", "build.gradle", "build.gradle.kts"]) {
        Some((dir, "maven")) => {
            let cp_file = debug_dir().join(format!("maven-cp-{}-{}.txt", std::process::id(), crate::model::runconfig::fresh_id()));
            let wrapper = dir.join(if cfg!(windows) { "mvnw.cmd" } else { "mvnw" });
            let mvn = if wrapper.is_file() { wrapper } else { tool("mvn") };
            run(
                Command::new(mvn)
                    .args(["-q", "-B", "-DskipTests", if test { "test-compile" } else { "compile" }, "dependency:build-classpath"])
                    .arg(format!("-Dmdep.includeScope={}", if test { "test" } else { "runtime" }))
                    .arg(format!("-Dmdep.outputFile={}", cp_file.display()))
                    .current_dir(&dir),
                progress,
            )?;
            let deps = std::fs::read_to_string(&cp_file).unwrap_or_default();
            let _ = std::fs::remove_file(&cp_file);
            if test {
                parts.push(dir.join("target").join("test-classes"));
            }
            parts.push(dir.join("target").join("classes"));
            parts.extend(std::env::split_paths(deps.trim()).filter(|p| !p.as_os_str().is_empty()));
            roots = roots_of(&dir);
        }
        Some((dir, _)) => {
            let init = debug_dir().join("osiris-classpath.gradle");
            std::fs::write(&init, GRADLE_INIT).map_err(|e| e.to_string())?;
            let wrapper = dir.join(if cfg!(windows) { "gradlew.bat" } else { "gradlew" });
            let gradle = if wrapper.is_file() { wrapper } else { tool("gradle") };
            let out = run(
                Command::new(gradle)
                    .args(["-q", "--console=plain", "--init-script"])
                    .arg(&init)
                    .args([if test { "testClasses" } else { "classes" }, "osirisClasspath"])
                    .current_dir(&dir),
                progress,
            )?;
            let cp = out.lines().find_map(|l| l.strip_prefix("OSIRIS_CP=")).unwrap_or("").trim().to_owned();
            parts.extend(std::env::split_paths(&cp).filter(|p| !p.as_os_str().is_empty()));
            roots = roots_of(&dir);
        }
        None => {
            roots = roots_of(module);
            let out = project.join(".osiris").join("out").join("production");
            let _ = std::fs::remove_dir_all(&out);
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let mut libs: Vec<PathBuf> = vec![];
            for lib in ["lib", "libs"] {
                if let Ok(rd) = std::fs::read_dir(module.join(lib)) {
                    libs.extend(rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jar"))));
                }
            }
            let mut files = vec![];
            for r in &roots {
                java_files(r, &mut files);
            }
            files.sort();
            files.dedup();
            if files.is_empty() {
                return Err(format!("No Java sources in {}", module.display()));
            }
            // An @argfile keeps long source lists under the Windows command-line limit.
            let args = debug_dir().join(format!("javac-{}.txt", crate::model::runconfig::fresh_id()));
            let quote = |p: &Path| format!("\"{}\"", p.display().to_string().replace('\\', "/"));
            let mut text = vec!["-g".to_string(), "-encoding".into(), "UTF-8".into(), "-d".into(), quote(&out)];
            if !libs.is_empty() {
                text.push("-cp".into());
                text.push(quote(Path::new(&std::env::join_paths(&libs).map_err(|e| e.to_string())?)));
            }
            text.extend(files.iter().map(|f| quote(f)));
            std::fs::write(&args, text.join("\n")).map_err(|e| e.to_string())?;
            let javac = crate::model::run::sdk_path(project,"java").map(|p|p.with_file_name(if cfg!(windows) { "javac.exe" } else { "javac" })).map_or_else(||adapters::java("javac"),Ok).map_err(|e| e.to_string())?;
            let r = run(Command::new(javac).arg(format!("@{}", args.display())).current_dir(module), progress);
            let _ = std::fs::remove_file(&args);
            r?;
            parts.push(out);
            parts.extend(libs);
        }
    }
    // java.exe reads its arguments in the ANSI code page: a Vietnamese folder name in -cp
    // arrives as `?`. Such entries go by their 8.3 short names.
    let parts: Vec<PathBuf> = parts
        .into_iter()
        .filter(|p| p.exists())
        .map(|p| if p.to_string_lossy().is_ascii() { p } else { crate::model::dap::short_path(&p).map(PathBuf::from).unwrap_or(p) })
        .collect();
    let classpath = std::env::join_paths(&parts).map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    let rel = format!("{}.java", main.split('$').next().unwrap_or(main).replace('.', "/"));
    let main_source = roots.iter().map(|r| r.join(&rel)).find(|p| p.is_file());
    Ok(JavaRun { classpath, roots, main_source })
}

const GRADLE_INIT: &str = r#"allprojects {
    plugins.withId('java') {
        tasks.register('osirisClasspath') {
            doLast {
                def cp = project.sourceSets.test.runtimeClasspath.files + project.sourceSets.main.runtimeClasspath.files
                println('OSIRIS_CP=' + cp.findAll { it.exists() }.join(File.pathSeparator))
            }
        }
    }
}
"#;

fn java_launch(file: &Path, dir: &Path, classes: &[PathBuf], deps: &str, roots: &[PathBuf]) -> Launch {
    let mut parts: Vec<PathBuf> = classes.iter().filter(|c| c.is_dir()).cloned().collect();
    parts.extend(std::env::split_paths(deps).filter(|p| !p.as_os_str().is_empty()));
    let classpath = std::env::join_paths(&parts).ok().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty());
    Launch {
        program: file.to_path_buf(),
        cwd: dir.to_path_buf(),
        java: JavaProject {
            classpath,
            source_roots: roots.iter().filter(|r| r.is_dir()).cloned().collect(),
            main_class: None,
        },
    }
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "main".into())
}

/// The executable cargo built for `file`: the bin whose source is `file`, else the only (or
/// first) bin. `cargo --message-format=json` prints one artifact object per line.
pub fn cargo_executable(json_lines: &str, file: &Path) -> Option<PathBuf> {
    let norm = |p: &str| PathBuf::from(p.replace('/', "\\").to_ascii_lowercase());
    let want = norm(&file.to_string_lossy());
    let mut bins: Vec<(PathBuf, PathBuf)> = Vec::new();
    for line in json_lines.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["reason"] != "compiler-artifact" {
            continue;
        }
        let (Some(exe), Some(src)) = (v["executable"].as_str(), v["target"]["src_path"].as_str()) else { continue };
        if !v["target"]["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == "bin")) {
            continue;
        }
        bins.push((norm(src), PathBuf::from(exe)));
    }
    bins.iter().find(|(src, _)| *src == want).or_else(|| bins.first()).map(|(_, exe)| exe.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_artifact_picks_the_files_bin() {
        let out = r#"{"reason":"compiler-artifact","target":{"kind":["lib"],"src_path":"C:\\p\\src\\lib.rs"},"executable":null}
{"reason":"compiler-artifact","target":{"kind":["bin"],"src_path":"C:\\p\\src\\main.rs"},"executable":"C:\\p\\target\\debug\\p.exe"}
{"reason":"compiler-artifact","target":{"kind":["bin"],"src_path":"C:\\p\\src\\bin\\tool.rs"},"executable":"C:\\p\\target\\debug\\tool.exe"}
{"reason":"build-finished","success":true}"#;
        assert_eq!(cargo_executable(out, Path::new(r"C:\p\src\bin\tool.rs")).unwrap(), PathBuf::from(r"C:\p\target\debug\tool.exe"));
        assert_eq!(cargo_executable(out, Path::new(r"C:\p\src\lib.rs")).unwrap(), PathBuf::from(r"C:\p\target\debug\p.exe"));
        assert_eq!(cargo_executable("", Path::new("x.rs")), None);
    }

    #[test]
    fn build_jobs_by_project_kind() {
        let root = std::env::temp_dir().join(format!("osiris-buildjob-{}", std::process::id()));
        let src = root.join("crate").join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(root.join("crate").join("Cargo.toml"), "[package]\nname='x'").unwrap();
        let mvn = root.join("m").join("src").join("main").join("java").join("a");
        std::fs::create_dir_all(&mvn).unwrap();
        std::fs::write(root.join("m").join("pom.xml"), "<project/>").unwrap();
        let main = src.join("main.rs");
        let job = build_job(&main, &root);
        let loose = build_job(&root.join("one.rs"), &root);
        let java = build_job(&mvn.join("App.java"), &root);
        let plain_java = build_job(&root.join("Probe.java"), &root);
        let c = build_job(&root.join("t.c"), &root);
        let py = build_job(&root.join("t.py"), &root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(job, Some(BuildJob::Cargo { dir: root.join("crate"), file: main }));
        assert!(matches!(loose, Some(BuildJob::Rustc { .. })));
        assert!(matches!(java, Some(BuildJob::Maven { dir, .. }) if dir == root.join("m")));
        assert_eq!(plain_java, None);
        assert!(matches!(c, Some(BuildJob::Cc { .. })));
        assert_eq!(py, None);
    }

    #[test]
    fn failed_build_reports_the_compiler_errors() {
        let root = std::env::temp_dir().join(format!("osiris-rustc-fail-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("bad.rs");
        std::fs::write(&file, "fn main() { let x: u32 = \"no\"; }\n").unwrap();
        let r = BuildJob::Rustc { file, cwd: root.clone() }.run(&|_| {});
        let _ = std::fs::remove_dir_all(&root);
        let e = r.err().expect("must fail");
        assert!(e.contains("mismatched types"), "{e}");
    }

    #[test]
    fn rustc_builds_a_loose_file_with_debug_info() {
        let root = std::env::temp_dir().join(format!("osiris-rustc-ok-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("osiris_loose_probe.rs");
        std::fs::write(&file, "fn main() { let answer = 41; println!(\"{}\", answer + 1); }\n").unwrap();
        let l = BuildJob::Rustc { file, cwd: root.clone() }.run(&|_| {}).unwrap();
        let out = Command::new(&l.program).output().unwrap();
        let pdb = l.program.with_extension("pdb");
        let has_debug = !cfg!(windows) || pdb.is_file();
        let _ = std::fs::remove_file(&l.program);
        let _ = std::fs::remove_file(&pdb);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");
        assert!(has_debug, "no PDB next to the executable");
    }
}


#[cfg(all(test, target_os = "macos"))]
#[test]
#[ignore = "requires the Swift and LLDB toolchains"]
fn swift_package_build_run_debug() {
    use crate::model::dap::Event;
    use crate::model::run::{Runner, Stream};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let temp = tempfile::Builder::new().prefix("osiris swift qa ").tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let mut init = Command::new("swift");
    run(init.current_dir(&root).args(["package", "init", "--type", "executable", "--name", "Qa"]), &|_| {}).unwrap();
    let source = root.join("Sources/main.swift");
    let source = if source.is_file() { source } else { root.join("Sources/Qa/main.swift") };
    std::fs::write(&source, "import Foundation\nlet answer = 41\nprint(answer + 1, CommandLine.arguments[1], ProcessInfo.processInfo.environment[\"OSIRIS_SWIFT_TEST\"]!)\n").unwrap();

    let config = crate::model::runconfig::RunConfig {
        kind: "swiftpm".into(),
        values: [("product".into(), "Qa".into()), ("arguments".into(), "'two words'".into())].into(),
        env: "OSIRIS_SWIFT_TEST=ok".into(),
        ..Default::default()
    };
    let (swift, args, cwd, env) = config.launch(&root).unwrap();
    let notify: crate::model::run::Notify = Arc::new(|| {});
    let runner = Runner::new();
    runner.launch("Swift".into(), vec![("Swift".into(), (swift, args.clone(), cwd.clone(), env.clone()))], false, notify.clone());
    let start = Instant::now();
    while runner.is_running() && start.elapsed() < Duration::from_secs(45) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!runner.is_running());
    {
        let console = runner.console.lock();
        let lines: Vec<_> = console.lines.iter().map(|(_, line)| line.as_str()).collect();
        assert!(console.lines.iter().any(|(stream, line)| matches!(stream, Stream::Out) && line.ends_with("42 two words ok")), "{lines:?}");
    }

    let program = build_swift_product(&cwd, "Qa", &env, &|line| eprintln!("{line}")).unwrap();
    let mut dap = Dap::compiled(&program, &args[3..], &env, &cwd, BTreeMap::from([(source.clone(), BTreeSet::from([2]))]), notify).unwrap();
    let start = Instant::now();
    let mut stopped = false;
    while dap.is_active() && start.elapsed() < Duration::from_secs(30) {
        for event in dap.poll() {
            eprintln!("{event:?}");
            if let Event::Stopped { path, line } = event {
                assert_eq!((path.as_deref(), line), (Some(source.as_path()), 2));
                stopped = true;
                dap.resume();
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(stopped && !dap.is_active());
    assert!(dap.console.lock().lines.iter().any(|(_, line)| line.contains("42 two words ok")));
}
