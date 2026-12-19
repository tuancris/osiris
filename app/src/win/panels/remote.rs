//! On-demand workbench integrations. Each panel owns its process and output.
use super::super::{
    app::{App, Focus, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    panel::Panel,
    tools::Tool,
    ui::{Grid, TextField},
};
use crate::{
    icons,
    model::{
        run::{Runner, Stream, python_for},
        runconfig::split_args,
    },
};
use Tool::*;
use std::{
    any::Any,
    path::{Path, PathBuf},
};
const DRIVER: &str = include_str!("science.py");

mod flame;
mod workbench;
pub const EXTRA: [Tool; 21] = [
    Maven,
    Gradle,
    Sbt,
    Flutter,
    Dependencies,
    Notebook,
    Endpoints,
    HttpClient,
    Build,
    Services,
    Coverage,
    Profiler,
    Plots,
    JupyterVariables,
    PullRequests,
    GitHubActions,
    GitHubIssues,
    GraphQL,
    RemoteHost,
    NuGet,
    Logcat,
];

fn spec(t: Tool) -> (&'static str, &'static str, &'static str) {
    match t {
        Build => ("Build", "Build command", ""),
        Maven | Gradle | Sbt | Flutter => ("Run", "Task name", ""),
        Dependencies => ("Analyze", "Detect project type", ""),
        HttpClient => ("Send", "URL", "Optional JSON for POST · empty for GET"),
        Notebook => ("Preview", "Notebook path (defaults to active file)", ""),
        Endpoints => ("Scan", "Filter method, route or file", ""),
        Services => ("Refresh", "Container name filter", ""),
        Coverage => ("Run Coverage", "Python script (defaults to active file)", ""),
        Profiler => ("Profile", "Python script (defaults to active file)", ""),
        Plots => ("Run & Plot", "Python script (defaults to active file)", ""),
        JupyterVariables => ("Refresh", "Local kernel connection file, e.g. kernel-123.json", ""),
        PullRequests | GitHubIssues => ("Search", "Search open items in this repository", ""),
        GitHubActions => ("Refresh", "Branch (all by default)", ""),
        RemoteHost => ("List files", "SSH alias or user@host", "Remote directory (POSIX)"),
        GraphQL => ("Execute", "GraphQL endpoint URL", "Query"),
        NuGet => ("List / Search", "Package name (empty lists project packages)", ""),
        Logcat => ("Start", "Device serial (optional)", "Tag:priority, e.g. ActivityManager:I *:S"),
        _ => unreachable!(),
    }
}
pub fn create(t: Tool) -> Option<Box<dyn Panel>> {
    if t==RemoteHost{return Some(Box::new(super::super::ssh::Browser::default()))}
    if !EXTRA.contains(&t) {
        return None;
    }
    let (_, a, b) = spec(t);
    let mut second = TextField::default().placeholder(b);
    if t == HttpClient {
        second = second.multiline();
    }
    if t == GraphQL {
        second = second.multiline();
        second.set("{ __typename }")
    }
    Some(Box::new(View {
        t,
        fields: [TextField::default().placeholder(a), second],
        focus: 0,
        scan: None,
        detail: None,
        show_detail: false,
        graph: Default::default(),
        build_trusted: false,
        sample: false,
        zoom: 1.,
        run: Runner::new(),
        rows: vec![],
        grid: Grid::default(),
        scroll: 0.,
        images: vec![],
        index: 0,
        rev: 0,
        error: String::new(),
        started: false,
        response: vec![],
        build: Default::default(),
    }))
}
fn artifact_command(root:&Path)->&'static str{
    let cmd=detect(root);
    match cmd{
        "cargo build"=>"cargo build --release",
        "mvn compile" if root.join("mvnw.cmd").is_file()=>r".\mvnw.cmd package -DskipTests",
        "mvn compile"=>"mvn.cmd package -DskipTests",
        "gradle build" if root.join("gradlew.bat").is_file()=>r".\gradlew.bat assemble",
        "gradle build"=>"gradle.bat assemble",
        "go build ./..."=>"go build -o dist/ ./...",
        "cmake --build build"=>"cmake --build build --config Release --target package",
        "" if root.join("setup.py").is_file()=>"python -m build",
        _=>cmd
    }
}
fn detect(root: &Path) -> &'static str {
    [
        ("Cargo.toml", "cargo build"),
        ("pom.xml", "mvn compile"),
        ("build.gradle", "gradle build"),
        ("build.gradle.kts", "gradle build"),
        ("go.mod", "go build ./..."),
        ("package.json", "npm.cmd run build"),
        ("CMakeLists.txt", "cmake --build build"),
        ("pyproject.toml", "python -m build"),
    ]
    .into_iter()
    .find(|(f, _)| root.join(f).is_file())
    .map_or("", |x| x.1)
}
type Job = (PathBuf, Vec<String>);
fn job(t: Tool, root: &Path, file: Option<&Path>, q: &str, b: &str) -> Result<Job, String> {
    let cmd = |exe: &str, args: &[&str]| (PathBuf::from(exe), args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    Ok(match t {
        Maven | Gradle | Flutter | Sbt | Dependencies | HttpClient => workbench::plan(t, root, q, b)?,
        Build => {
            let mut parts = split_args(q).into_iter();
            let exe = parts.next().filter(|s| !s.is_empty()).ok_or("Enter a build command")?;
            (exe.into(), parts.collect())
        }
        Services => {
            let mut j = cmd("docker", &["ps", "-a", "--format", "{{json .}}"]);
            if !q.is_empty() {
                j.1.extend(["--filter".into(), format!("name={q}")])
            }
            j
        }
        Coverage | Profiler | Plots | JupyterVariables => {
            // A saved cProfile snapshot (Run › Open Profiler Snapshot) is read, not run.
            let snapshot = t == Profiler && snapshot_path(Path::new(q));
            let mode = match t {
                Profiler if snapshot => "snapshot",
                Coverage => "coverage",
                Profiler => "profile",
                Plots => "plots",
                _ => "variables",
            };
            let path = if t == JupyterVariables {
                if q.is_empty() {
                    return Err("Enter the connection file of a running local Python kernel".into());
                }
                PathBuf::from(q)
            } else {
                let p = if q.is_empty() { file.ok_or("Select a Python file")?.to_owned() } else { root.join(q) };
                if snapshot && p.is_file() {
                } else if !p.is_file() || p.extension().is_none_or(|s| s != "py") {
                    return Err("Select a saved .py file".into());
                }
                p
            };
            (
                python_for(root),
                vec!["-u".into(), "-c".into(), DRIVER.into(), mode.into(), path.to_string_lossy().into_owned()],
            )
        }
        PullRequests | GitHubIssues | GitHubActions => {
            let (name, fields, opt) = match t {
                PullRequests => ("pr", "number,title,author,headRefName,url", "--search"),
                GitHubIssues => ("issue", "number,title,author,updatedAt,url", "--search"),
                _ => ("run", "databaseId,displayTitle,status,conclusion,headBranch,url", "--branch"),
            };
            let mut j = cmd("gh", &[name, "list", "--limit", "100", "--json", fields]);
            if !q.is_empty() {
                j.1.push(format!("{opt}={q}"))
            }
            j
        }
        GraphQL => {
            if !q.starts_with("https://") && !q.starts_with("http://") {
                return Err("Enter an HTTP or HTTPS endpoint".into());
            }
            if b.is_empty() {
                return Err("Enter a GraphQL query".into());
            }
            cmd(
                if cfg!(windows) { "curl.exe" } else { "/usr/bin/curl" },
                &[
                    "-q",
                    "--globoff",
                    "--silent",
                    "--show-error",
                    "--max-time",
                    "30",
                    "--json",
                    &serde_json::json!({"query":b}).to_string(),
                    "--url",
                    q,
                ],
            )
        }
        RemoteHost => {
            if q.is_empty()
                || q.starts_with('-')
                || !q.bytes().all(|c| c.is_ascii_alphanumeric() || b"@_-.[]:".contains(&c))
            {
                return Err("Enter a valid SSH host".into());
            }
            let dir = if b.is_empty() { "." } else { b };
            // `~` and `~/x` expand through "$HOME"; the rest stays single-quoted, so no shell
            // syntax in the path is ever interpreted.
            let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
            let target = match dir.strip_prefix('~') {
                Some("") => "\"$HOME\"".to_owned(),
                Some(rest) if rest.starts_with('/') => format!("\"$HOME\"{}", quote(rest)),
                _ => quote(dir),
            };
            cmd(if cfg!(windows) { "ssh.exe" } else { "/usr/bin/ssh" }, &["-oBatchMode=yes", "-oConnectTimeout=10", q, &format!("ls -1ApL -- {target}")])
        }
        NuGet => {
            if q.is_empty() {
                cmd("dotnet", &["list", "package"])
            } else {
                cmd("dotnet", &["package", "search", "--take", "40", "--", q])
            }
        }
        Logcat => {
            let mut j = cmd("adb", &[]);
            if !q.is_empty() {
                j.1.extend(["-s".into(), q.into()])
            }
            j.1.extend(["logcat".into(), "-v".into(), "threadtime".into(), "-T".into(), "100".into()]);
            for tag in b.split_whitespace() {
                if tag.starts_with('-') {
                    return Err("Use tag:priority filters".into());
                }
                j.1.push(tag.to_string())
            }
            j
        }
        _ => return Err("Unknown tool".into()),
    })
}
fn columns(t: Tool) -> &'static [&'static str] {
    match t {
        Coverage => &["File", "Covered", "Statements", "Missing"],
        RemoteHost => &["Name", "Type"],
        Notebook => &["Cell", "Type", "Source", "Outputs"],
        Endpoints => &["Method", "URL", "File", "Line"],
        Profiler => &["Function", "Calls", "Self (ms)", "Total (ms)", "Location"],
        JupyterVariables => &["Name", "Type", "Value"],
        PullRequests => &["#", "Title", "Author", "Branch", "URL"],
        GitHubIssues => &["#", "Title", "Author", "Updated", "URL"],
        GitHubActions => &["Run", "Workflow", "Status", "Result", "Branch", "URL"],
        Services => &["Container", "Image", "Status", "Ports"],
        _ => &[],
    }
}
fn decode(t: Tool, line: &str) -> Option<Vec<Vec<String>>> {
    if t == RemoteHost && !line.is_empty() {
        return Some(vec![vec![line.into(), if line.ends_with('/') { "Directory" } else { "File" }.into()]]);
    }
    if matches!(t, Coverage | Profiler | JupyterVariables) {
        let row: Vec<String> = serde_json::from_str(line.strip_prefix("OSIRIS_ROW ")?).ok()?;
        return (row.len() == columns(t).len()).then_some(vec![row]);
    }
    let fields: &[&str] = match t {
        PullRequests => &["number", "title", "author", "headRefName", "url"],
        GitHubIssues => &["number", "title", "author", "updatedAt", "url"],
        GitHubActions => &["databaseId", "displayTitle", "status", "conclusion", "headBranch", "url"],
        Services => &["Names", "Image", "Status", "Ports"],
        _ => return None,
    };
    let data: serde_json::Value = serde_json::from_str(line).ok()?;
    let values = if t == Services { std::slice::from_ref(&data) } else { data.as_array()?.as_slice() };
    Some(
        values
            .iter()
            .map(|v| {
                fields
                    .iter()
                    .map(|&k| {
                        let x = if k == "author" { &v[k]["login"] } else { &v[k] };
                        x.as_str().map(str::to_owned).unwrap_or_else(|| x.to_string())
                    })
                    .collect()
            })
            .collect(),
    )
}
type Image = (u32, u32, Vec<u8>);
fn image(s: &str) -> Option<Image> {
    let mut p = s.strip_prefix("OSIRIS_PLOT ")?.split_whitespace();
    let w: u32 = p.next()?.parse().ok()?;
    let h: u32 = p.next()?.parse().ok()?;
    let hex = p.next()?;
    if !(1..=900).contains(&w) || !(1..=700).contains(&h) || hex.len() != (w * h * 8) as usize || !hex.is_ascii() {
        return None;
    }
    Some((
        w,
        h,
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16)).collect::<Result<_, _>>().ok()?,
    ))
}
#[cfg(test)]
pub(crate) fn check_dialogs(a: &mut App) {
    for (tool, action) in [(Services, 24), (PullRequests, 23), (GitHubIssues, 21)] {
        let mut p = create(tool).unwrap();
        let v = p.as_any().downcast_mut::<View>().unwrap();
        v.rows = vec![vec!["42".into()]];
        v.grid.sel_row = Some(0);
        v.click(a, action, 0., 0., 1);
        assert!(a.dialog.is_some());
        if tool != Services {
            a.with_dialog(|dialog, a| {
                dialog.char(a, 'x');
                dialog.key(a, 13, &Mods { ctrl: false, shift: false, alt: false });
            });
            assert!(a.dialog.is_some());
        }
        a.close_dialog();
        assert!(!v.run.is_running());
    }
}
struct View {
    /// The user agreed to let Dependency Analyzer run this project's build scripts.
    build_trusted: bool,
    graph: flame::Graph,
    sample: bool,
    zoom: f32,
    scan: Option<workbench::Scan>,
    detail: Option<Job>,
    show_detail: bool,
    t: Tool,
    fields: [TextField; 2],
    focus: usize,
    run: Runner,
    rows: Vec<Vec<String>>,
    grid: Grid,
    scroll: f32,
    images: Vec<Image>,
    index: usize,
    rev: u64,
    error: String,
    started: bool,
    response: Vec<(Stream, String)>,
    build: BuildTree,
}
impl Drop for View {
    fn drop(&mut self) {
        self.run.stop()
    }
}
impl View {
    fn reset(&mut self) {
        self.scan = None;
        self.show_detail = false;
        self.graph = Default::default();
        self.zoom = 1.;
        self.rows.clear();
        self.response.clear();
        self.build = Default::default();
        self.images.clear();
        self.index = 0;
        self.grid.reset();
        self.scroll = 0.;
        self.error.clear();
        self.run.console.lock().lines.clear()
    }
    fn launch(&mut self, a: &mut App) {
        if self.run.is_running() {
            return;
        }
        let Some(root) = &a.project else { return };
        let detail = self.detail.take();
        if detail.is_some() {
            self.show_detail = true;
            self.scroll = 0.;
            self.run.console.lock().lines.clear();
        } else {
            self.reset();
        }
        if matches!(self.t, Endpoints | Notebook) {
            self.scan = Some(workbench::Scan::start(
                self.t,
                root.clone(),
                a.doc().and_then(|d| d.doc.path.clone()),
                self.fields[0].text.trim().into(),
                a.notify(),
            ));
            self.started = true;
            return;
        }
        if matches!(self.t, Coverage | Profiler | Plots)
            && self.fields[0].text.trim().is_empty()
            && a.doc().is_some_and(|d| d.doc.dirty())
        {
            self.error = "Save the active file first".into();
            return;
        }
        let file = a.doc().and_then(|d| d.doc.path.as_deref());
        let (exe, args) = match detail
            .map(Ok)
            .unwrap_or_else(|| job(self.t, root, file, self.fields[0].text.trim(), self.fields[1].text.trim()))
        {
            Ok(j) => j,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        let mut args = args;
        if self.t == Profiler && self.sample {
            args[3] = "sample".into();
        }
        self.started = true;
        self.run.start_opts(
            self.t.title().into(),
            exe.clone(),
            args,
            root,
            &[("GH_PROMPT_DISABLED".into(), "1".into())],
            false,
            a.notify(),
        );
        if let Some((Stream::System, s)) = self.run.console.lock().lines.first_mut() {
            *s = format!("{}  ·  {}", self.t.title(), exe.display())
        }
    }
}

pub(crate) fn open_snapshot(a:&mut App,p:&Path){
    if a.project.is_none(){a.flash("Open a project to select its Python interpreter");return}
    if !p.is_file() || !snapshot_path(p){a.flash("Select a cProfile .prof or .pstats file");return}
    a.show_tool(Profiler);
    a.panel::<View,_>(Profiler,|v,a|{
        if v.run.is_running(){a.flash("Profiler is already running");return}
        v.fields[0].set(p.to_string_lossy().into_owned());
        v.detail=None;
        v.launch(a);
    });
}
fn snapshot_path(p:&Path)->bool{
    p.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("prof") || e.eq_ignore_ascii_case("pstats"))
}
impl Panel for View {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn opened(&mut self, a: &mut App) {
        if self.t == Build && self.fields[0].text.is_empty() {
            if let Some(p) = &a.project {
                self.fields[0].set(detect(p))
            }
        }
    }
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        if self.run.is_running() || self.scan.is_some() {
            vec![(2, icons::STOP, "Stop")]
        } else {
            vec![(1, icons::RERUN, spec(self.t).0), (3, icons::DELETE, "Clear")]
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            1 if self.t == Dependencies && !self.build_trusted
                && a.project.as_ref().is_some_and(|r| ["pom.xml", "build.gradle", "build.gradle.kts", "build.sbt", "mvnw.cmd", "gradlew.bat"].iter().any(|f| r.join(f).is_file())) =>
            {
                // Maven, Gradle and sbt execute the project's build scripts and wrappers.
                a.open_dialog(Box::new(super::super::dialogs::ConfirmDialog::new(
                    "Dependency Analyzer",
                    "Analyzing runs this project's build scripts (Maven, Gradle or sbt). Continue only for a project you trust.",
                    "Analyze",
                    |a| {
                        a.panel::<View, _>(Dependencies, |panel, a| {
                            panel.build_trusted = true;
                            panel.launch(a);
                        });
                    },
                )));
            }
            4 if self.t==Build => {
                let Some(root)=a.project.clone() else{return};
                let cmd=artifact_command(&root);
                a.open_dialog(Box::new(super::super::dialogs::InputDialog::new(
                    "Build Artifacts","Packaging command (runs project scripts)",cmd,move |a,command|{
                        if a.project.as_ref()!=Some(&root){return}
                        a.panel::<View,_>(Build,|panel,a|{
                            if panel.run.is_running(){a.flash("Build already in progress");return}
                            let old=panel.fields[0].text.clone();
                            panel.fields[0].set(&command);
                            panel.launch(a);
                            panel.fields[0].set(&old);
                        });
                    }
                )));
            }
            1 => self.launch(a),
            2 => {
                self.scan = None;
                self.run.stop()
            }
            3 => {
                self.reset();
                self.started = false
            }
            _ => (),
        }
    }
    fn poll(&mut self, _: &mut App) {
        if let Some(scan) = &self.scan {
            match scan.rx.try_recv() {
                Ok(Ok(rows)) => {
                    self.rows = rows;
                    if self.rows.is_empty() {
                        self.error = "No results".into()
                    }
                }
                Ok(Err(e)) => self.error = e,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => self.error = "Scan interrupted".into(),
            }
            self.scan = None;
            return;
        }
        let mut c = self.run.console.lock();
        if self.rev == c.revision {
            return;
        }
        let start = c.lines.len().saturating_sub(c.revision.saturating_sub(self.rev) as usize);
        self.rev = c.revision;
        if self.show_detail {
            return;
        }
        if self.t == GraphQL {
            for (kind, line) in &mut c.lines[start..] {
                if *kind == Stream::Out && line.len() < 512000 {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                        *line = serde_json::to_string_pretty(&v).unwrap_or_default();
                    }
                }
            }
        }
        if self.t == GraphQL {
            self.response = c
                .lines
                .iter()
                .flat_map(|(s, line)| line.lines().map(move |part| (*s, part.to_owned())))
                .take(5000)
                .collect();
        }
        if self.t == Build {
            for (_, line) in &c.lines[start..] {
                self.build.feed(line);
            }
        }
        if columns(self.t).is_empty() && self.t != Plots {
            return;
        }
        for (kind, line) in &mut c.lines[start..] {
            if *kind != Stream::Out {
                continue;
            }
            if self.t == Profiler && self.graph.feed(line) {
                line.clear();
                continue;
            }
            if self.t == Plots && self.images.len() < 8 {
                if let Some(img) = image(line) {
                    self.images.push(img);
                    *line = String::new()
                }
            } else if let Some(rows) = decode(self.t, line) {
                self.rows.extend(rows.into_iter().take(5000usize.saturating_sub(self.rows.len())));
                *line = String::new()
            }
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, mut b: R) {
        if a.project.is_none() {
            a.ui_empty(b, "Open a project", &[]);
            return;
        }
        let hit = |i| Hit::Panel(t, i);
        let (label, _, second) = spec(t);
        let running = self.run.is_running() || self.scan.is_some();
        let label = if running { "Stop" } else { label };
        let bw = a.button_w(label).max(62.);
        let focused = matches!(a.focus,Focus::Panel(x) if x==t);
        let stacked = b.w < 420. || matches!(t, GraphQL | HttpClient);
        let w = if !second.is_empty() && !stacked { (b.w - bw - 24.) * 0.5 } else { b.w - bw - 18. };
        if t == Dependencies {
            a.ui_label(R::new(b.x + 8., b.y + 5., w, 28.), "Project dependencies");
        } else {
            a.ui_field(
                &mut self.fields[0],
                R::new(b.x + 6., b.y + 5., w.max(20.), 28.),
                focused && self.focus == 0,
                hit(10),
            );
        }
        a.ui_button(
            R::new(b.r() - bw - 6., b.y + 5., bw, 28.),
            label,
            !running,
            true,
            hit(if running { 2 } else { 1 }),
        );
        let mut top = 38.;
        if !second.is_empty() {
            let r = if stacked {
                let h = if matches!(t, GraphQL | HttpClient) { 64. } else { 28. };
                top += h + 6.;
                R::new(b.x + 6., b.y + 38., b.w - 12., h)
            } else {
                R::new(b.x + w + 12., b.y + 5., w, 28.)
            };
            a.ui_field(&mut self.fields[1], r, focused && self.focus == 1, hit(11))
        }
        b.y += top;
        b.h = (b.h - top).max(0.);
        if !self.error.is_empty() {
            a.ui_empty(b, &self.error, &[]);
            return;
        }
        if self.scan.is_some() {
            a.ui_empty(b, "Reading project…", &[]);
            return;
        }
        if let Some((_, tasks)) = workbench::TASKS.iter().find(|x| x.0 == t) {
            if !self.started || b.w >= 460. {
                let width = if self.started { 156. } else { b.w };
                for (i, task) in tasks.iter().enumerate() {
                    let row = R::new(b.x + 6., b.y + i as f32 * 27., width - 12., 26.);
                    if row.b() > b.b() {
                        break;
                    }
                    if a.is_hover(hit(50 + i as u32)) {
                        a.gfx.fill_round(row, 4., a.theme.toolbar_hover);
                    }
                    a.gfx.icon(icons::RUN, a.theme.dark, row.x + 4., row.y + 5., 16.);
                    a.gfx.text(
                        task,
                        R::new(row.x + 26., row.y, row.w - 26., 26.),
                        Font::Ui13,
                        a.theme.fg_strong,
                        Align::Left,
                    );
                    a.hit(row, hit(50 + i as u32));
                }
                if !self.started {
                    return;
                }
                b.x += width;
                b.w -= width;
            }
        }
        if t == Services {
            let state = {
                let c = a.runner.console.lock();
                format!("Run   ·   {}   {}", if c.running { "Running" } else { "Stopped" }, c.title)
            };
            a.ui_button(R::new(b.x + 6., b.y, b.w - 12., 26.), &state, false, true, hit(9));
            b.y += 32.;
            b.h = (b.h - 32.).max(0.);
        }
        if t == Profiler {
            a.ui_button(R::new(b.x + 5., b.y, 108., 25.), "Statistics", !self.sample, !running, hit(30));
            a.ui_button(R::new(b.x + 118., b.y, 114., 25.), "Flame Graph", self.sample, !running, hit(31));
            b.y += 30.;
            b.h = (b.h - 30.).max(0.);
            if self.sample {
                if !self.started {
                    a.ui_empty(b, "Profile to sample the main Python thread every 10 ms", &[]);
                    return;
                }
                if self.graph.paint(a, b, self.scroll) {
                    return;
                }
            }
        }
        if !self.started {
            let help = match t {
                Services => "Refresh to list Docker containers",
                HttpClient => "Send a GET request or add JSON to POST",
                Notebook => "Preview saved cells without running code",
                Endpoints => "Scan Python, Java, Kotlin, JavaScript and TypeScript routes",
                Dependencies => "Maven, Gradle, sbt, Flutter, Cargo, npm or Python",
                RemoteHost => "SSH · key authentication",
                JupyterVariables => "Connect to a running Python kernel",
                Plots => "Run a saved matplotlib script",
                Coverage => "Run a saved script with coverage.py",
                Profiler => "Run a saved script with cProfile",
                PullRequests | GitHubIssues | GitHubActions => "GitHub CLI · current repository",
                Logcat => "Android Debug Bridge",
                NuGet => "Search NuGet or list installed packages",
                GraphQL => "Query Result",
                _ => "No build output",
            };
            if t == Build {
                a.ui_empty(R::new(b.x, b.y - 12., b.w, b.h), help, &[]);
                a.ui_empty(R::new(b.x, b.y + 12., b.w, b.h), "Build the project to see compiler messages here", &[]);
            } else {
                a.ui_empty(b, help, &[]);
            }
            return;
        }
        if let Some((w, h, data)) = self.images.get(self.index) {
            a.gfx.clip(R::new(b.x, b.y, b.w, (b.h - 36.).max(0.)));
            let scale = ((b.w - 10.) / *w as f32).min((b.h - 42.) / *h as f32).max(0.) * self.zoom;
            let (x, y) = (*w as f32 * scale, *h as f32 * scale);
            if scale > 0. {
                a.gfx.plot(R::new(b.x + (b.w - x) / 2., b.y + (b.h - 36. - y) / 2., x, y), *w, *h, data)
            }
            a.gfx.unclip();
            if b.w >= 270. {
                for (i, label) in ["−", "Fit", "+"].iter().enumerate() {
                    a.ui_button(
                        R::new(b.r() - 177. + i as f32 * 44., b.b() - 32., 41., 26.),
                        label,
                        false,
                        true,
                        hit(6 + i as u32),
                    );
                }
            }
            a.ui_button(R::new(b.x + 6., b.b() - 32., 36., 26.), "<", false, self.index > 0, hit(4));
            a.ui_label(
                R::new(b.x + 50., b.b() - 32., 90., 26.),
                &format!("{} / {}", self.index + 1, self.images.len()),
            );
            a.ui_button(
                R::new(b.r() - 42., b.b() - 32., 36., 26.),
                ">",
                false,
                self.index + 1 < self.images.len(),
                hit(5),
            );
            return;
        }
        if self.show_detail {
            a.ui_button(R::new(b.x + 5., b.y, 95., 25.), "‹ Back", false, !running, hit(29));
            b.y += 30.;
            b.h = (b.h - 30.).max(0.);
        } else if !self.rows.is_empty() || (t == RemoteHost && !self.fields[1].text.is_empty()) {
            // Remote Host keeps Parent for an empty or unreadable folder: the way back up.
            let labels: &[&str] = match t {
                Services => &["Logs", "CPU / RAM", "Processes", "Start", "Stop", "Restart"],
                GitHubActions => &["Jobs", "Log"],
                PullRequests => &["Comments", "Diff", "Checks", "Add comment"],
                GitHubIssues => &["Comments", "Add comment"],
                Profiler => &["Total time", "Self time", "Calls"],
                Coverage => &["Coverage %", "Missing", "File"],
                RemoteHost => &["Parent"],
                Notebook => &["View cell"],
                _ => &[],
            };
            if !labels.is_empty() {
                let mut x = b.x + 5.;
                for (i, label) in labels.iter().enumerate() {
                    let w = a.button_w(label);
                    if x + w > b.r() {
                        break;
                    }
                    a.ui_button(
                        R::new(x, b.y, w, 25.),
                        label,
                        false,
                        !running && (matches!(t, Profiler | Coverage | RemoteHost) || self.grid.sel_row.is_some()),
                        hit(20 + i as u32),
                    );
                    x += w + 4.;
                }
                b.y += 30.;
                b.h = (b.h - 30.).max(0.);
            }
            let cols = columns(t).iter().map(|s| s.to_string()).collect::<Vec<_>>();
            a.ui_grid(
                b,
                &mut self.grid,
                &cols,
                self.rows.len(),
                &|i, j| {
                    let value = self.rows.get(i)?.get(j)?;
                    Some(if t == Notebook && j == 2 {
                        value.lines().next().unwrap_or("").chars().take(100).collect()
                    } else {
                        value.clone()
                    })
                },
                hit(12),
            );
            return;
        }
        let c = self.run.console.lock();
        if t == Build && b.w >= 420. {
            let state = if running {
                "Building..."
            } else if c.lines.last().is_some_and(|(_, l)| l.ends_with("exit code 0")) {
                "Finished"
            } else {
                "Build failed"
            };
            let width = (b.w * 0.36).min(520.);
            self.build.draw(a, R::new(b.x, b.y, width, b.h), state);
            b.x += width + 1.;
            b.w -= width + 1.;
            if let Some(m) = self.build.selected() {
                a.gfx.clip(b);
                a.gfx.text(&m.text, b.inset(8., 4.), Font::Code, a.theme.fg_editor, Align::Left);
                a.gfx.unclip();
                return;
            }
        }
        let lines = if self.t == GraphQL && !self.response.is_empty() { &self.response } else { &c.lines };
        let max = (lines.len() as f32 * 20. - b.h + 6.).max(0.);
        self.scroll = self.scroll.clamp(0., max);
        let off = max - self.scroll;
        a.gfx.clip(b);
        for (i, (kind, line)) in lines.iter().enumerate().skip((off / 20.) as usize) {
            let y = b.y + 3. + i as f32 * 20. - off;
            if y >= b.b() {
                break;
            }
            let color = match kind {
                Stream::Out => a.theme.fg_editor,
                Stream::Err => a.theme.danger,
                _ => a.theme.fg_muted,
            };
            a.gfx.text(line, R::new(b.x + 8., y, b.w - 12., 20.), Font::Code, color, Align::Left)
        }
        a.gfx.unclip();
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        match id {
            50..=69 => {
                if let Some(task) =
                    workbench::TASKS.iter().find(|x| x.0 == self.t).and_then(|x| x.1.get(id as usize - 50))
                {
                    self.fields[0].set(*task);
                    if n >= 2 {
                        self.launch(a)
                    }
                }
            }
            1000.. if self.t == Profiler => self.graph.open(a, id),
            30 | 31 if self.t == Profiler && !self.run.is_running() => {
                if self.sample != (id == 31) {
                    self.reset();
                    self.started = false;
                    self.sample = id == 31;
                }
            }
            6 => self.zoom = (self.zoom / 1.25).max(0.25),
            7 => self.zoom = 1.,
            8 => self.zoom = (self.zoom * 1.25).min(8.),
            29 if !self.run.is_running() => {
                self.show_detail = false;
                self.scroll = 0.;
            }
            23..=25 if self.t == Services && !self.run.is_running() => {
                if let Some(row) = self.grid.sel_row.and_then(|i| self.rows.get(i))
                    && let Some(j) = workbench::detail(Services, &row[0], id - 20)
                {
                    let action = ["Start", "Stop", "Restart"][id as usize - 23];
                    a.open_dialog(Box::new(super::super::dialogs::ConfirmDialog::new(
                        "Docker",
                        &format!("{action} container {}?", row[0]),
                        action,
                        move |a| {
                            a.panel::<View, _>(Services, move |panel, a| {
                                if !panel.run.is_running() {
                                    panel.detail = Some(j);
                                    panel.launch(a);
                                }
                            });
                        },
                    )));
                }
            }
            21 | 23 if matches!((self.t, id), (GitHubIssues, 21) | (PullRequests, 23)) && !self.run.is_running() => {
                if let Some(row) = self.grid.sel_row.and_then(|i| self.rows.get(i))
                    && workbench::detail(self.t, &row[0], 0).is_some()
                {
                    let t = self.t;
                    let key = row[0].clone();
                    let kind = if t == PullRequests { "pr" } else { "issue" };
                    a.open_dialog(Box::new(super::super::dialogs::InputDialog::new(
                        "GitHub",
                        &format!("Comment on {kind} #{key}"),
                        "",
                        move |a, text| {
                            if text.trim().is_empty() {
                                return;
                            }
                            a.open_dialog(Box::new(super::super::dialogs::ConfirmDialog::new(
                                "Publish comment",
                                &format!("Post to {kind} #{key}? {text}"),
                                "Publish",
                                move |a| {
                                    a.panel::<View, _>(t, move |panel, a| {
                                        if !panel.run.is_running() {
                                            panel.detail = Some((
                                                "gh".into(),
                                                vec![kind.into(), "comment".into(), key, "--body".into(), text],
                                            ));
                                            panel.launch(a);
                                        }
                                    });
                                },
                            )));
                        },
                    )));
                }
            }
            20..=22 if !self.run.is_running() => {
                if self.t == RemoteHost {
                    let dir = self.fields[1].text.trim_end_matches('/');
                    let parent = if dir.is_empty() && self.fields[1].text.is_empty() {
                        "..".into()
                    } else {
                        format!("{dir}/..")
                    };
                    self.fields[1].set(parent);
                    self.launch(a)
                } else if matches!(self.t, Profiler | Coverage) {
                    let col = if self.t == Profiler { [3, 2, 1] } else { [1, 3, 0] }[(id - 20) as usize];
                    let num = |s: &str| s.trim_end_matches('%').parse::<f64>().unwrap_or_default();
                    self.rows
                        .sort_by(|a, b| if col == 0 { a[0].cmp(&b[0]) } else { num(&b[col]).total_cmp(&num(&a[col])) });
                    self.grid.reset();
                } else if let Some(row) = self.grid.sel_row.and_then(|i| self.rows.get(i)) {
                    if self.t == Notebook {
                        let mut c = self.run.console.lock();
                        c.lines.clear();
                        for line in row[2].lines().take(5000) {
                            c.push(Stream::Out, line.to_owned());
                        }
                        self.show_detail = true;
                        self.scroll = f32::MAX;
                    } else if let Some(j) = workbench::detail(self.t, &row[0], id - 20) {
                        self.detail = Some(j);
                        self.launch(a);
                    }
                }
            }
            100.. if self.t == Build => {
                self.build.select(id);
                if n >= 2 {
                    self.build.open(a);
                }
            }
            10 | 11 => {
                self.build.sel = None;
                self.focus = (id - 10) as usize;
                let r = a.hit_rect(Hit::Panel(self.t, id));
                self.fields[self.focus].click(a, r, x, y, false, n)
            }
            12 => {
                if let Some((i, j)) = self.grid.cell_at(a, self.rows.len(), x, y) {
                    self.grid.sel_row = Some(i);
                    self.grid.sel_col = Some(j);
                    if n >= 2 {
                        if self.t == RemoteHost && self.rows[i][0].ends_with('/') && !self.run.is_running() {
                            let dir = self.fields[1].text.trim();
                            let path = format!(
                                "{}/{}",
                                if dir.is_empty() { "." } else { dir.trim_end_matches('/') },
                                self.rows[i][0]
                            );
                            self.fields[1].set(path);
                            self.launch(a)
                        } else if matches!(self.t, Profiler | Endpoints) {
                            let row = &self.rows[i];
                            let loc = if self.t == Profiler {
                                row[4].rsplit_once(':')
                            } else {
                                Some((row[2].as_str(), row[3].as_str()))
                            };
                            if let (Some(root), Some((src, line))) = (&a.project, loc) {
                                let path = root.join(src);
                                if path.is_file() {
                                    a.goto(&path, line.parse::<usize>().unwrap_or(1).saturating_sub(1), 0)
                                }
                            }
                        } else if self.t == Coverage {
                            if let Some(root) = &a.project {
                                let p = root.join(&self.rows[i][0]);
                                if p.is_file() {
                                    a.open_file(&p)
                                }
                            }
                        } else if let Some(cell) = self.rows[i].get(j) {
                            super::super::sys::clipboard_set(a.hwnd, cell);
                            a.flash("Copied cell")
                        }
                    }
                }
            }
            4 => self.index = self.index.saturating_sub(1),
            5 if self.index + 1 < self.images.len() => self.index += 1,
            9 => a.show_tool(Run),
            _ => self.action(a, id),
        }
    }
    fn wheel(&mut self, _: &mut App, x: f32, y: f32, l: f32) {
        if self.t == Build && self.build.area.contains(x, y) {
            self.build.off = (self.build.off - l * 23.).max(0.);
            return;
        }
        if self.t == Profiler && self.sample {
            self.scroll = (self.scroll + l * 23.).clamp(0., self.graph.max_scroll());
        } else if self.show_detail || self.rows.is_empty() {
            self.scroll = (self.scroll - l * 20.).max(0.)
        } else {
            self.grid.wheel(l, super::super::input::mods().shift)
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, 10 | 11)
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        if self.t == Build && matches!(vk, 13 | 115) && self.build.selected().is_some() {
            self.build.open(a);
            return true;
        }
        if vk == 9 && !spec(self.t).2.is_empty() {
            self.focus ^= 1;
            return true;
        }
        if vk == 13 && (m.ctrl || !matches!(self.t, GraphQL | HttpClient) || self.focus == 0) {
            self.launch(a);
            return true;
        }
        self.t != Dependencies && self.fields[self.focus].key(vk, m, a.hwnd)
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        self.t != Dependencies && self.fields[self.focus].char(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry() {
        assert_eq!(Tool::ALL.len(), 44);
        assert!(Tool::ALL.contains(&Tool::Agents));
        for t in Tool::ALL {
            if matches!(t, Project | Debug | Run | Problems) {
                continue;
            }
            assert!(super::super::create(t).is_some(), "{t:?}");
        }
    }
    #[test]
    fn artifact_commands(){
        let temp=tempfile::tempdir().unwrap();
        let root=temp.path();
        std::fs::write(root.join("pom.xml"),"").unwrap();
        assert_eq!(artifact_command(root),"mvn.cmd package -DskipTests");
        std::fs::write(root.join("Cargo.toml"),"").unwrap();
        assert_eq!(artifact_command(root),"cargo build --release");
        assert_eq!(detect(root),"cargo build");
        let p=root.join("sample.PSTATS");
        std::fs::write(&p,"").unwrap();
        let (_,args)=job(Profiler,root,None,p.to_str().unwrap(),"").unwrap();
        assert_eq!(args[3],"snapshot");
        assert!(!snapshot_path(Path::new("script.py")));
    }
    #[test]
    fn plans() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"));
        for t in EXTRA {
            if matches!(t, Notebook | Endpoints) {
                continue;
            }
            let q = match t {
                Build => "cargo build",
                RemoteHost => "host",
                GraphQL | HttpClient => "https://example.invalid",
                Coverage | Profiler | Plots => "src/win/panels/science.py",
                JupyterVariables => "kernel.json",
                _ => "",
            };
            assert!(job(t, p, None, q, "{}").is_ok(), "{t:?}")
        }
        assert!(job(RemoteHost, p, None, "-oProxyCommand=x", "").is_err());
        assert!(job(GraphQL, p, None, "file:///x", "{}").is_err());
        assert!(job(Logcat, p, None, "", "-c").is_err());
        assert!(job(RemoteHost, p, None, "user@host", "a'b").unwrap().1.last().unwrap().contains("'\\''"));
    }
    #[test]
    fn results() {
        for t in [GitHubActions, GitHubIssues, PullRequests] {
            let rows = decode(t, r#"[{"title":"A","author":{"login":"me"}}]"#).unwrap();
            assert_eq!(rows[0].len(), columns(t).len());
            if t != GitHubActions {
                assert_eq!(rows[0][2], "me")
            }
        }
        assert_eq!(decode(Services, r#"{"Names":"test"}"#).unwrap()[0][0], "test");
        assert!(image("OSIRIS_PLOT 1 1 ffffffff").is_some());
        assert!(image("OSIRIS_PLOT 900 700 ff").is_none());
    }

    #[test]
    #[ignore = "requires isolated SSH and Docker API fixtures and CLI binaries"]
    fn remote_cli_fixtures() {
        let root = PathBuf::from(std::env::var_os("OSIRIS_CLI_FIXTURES").unwrap());
        let (exe, args) = job(RemoteHost, &root, None, "fixture", "a'b").unwrap();
        let out = std::process::Command::new(exe).arg("-F").arg(root.join("config")).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).contains("probe.txt"));
        for name in ["", "osiris", "absent"] {
            let (exe, args) = job(Services, &root, None, name, "").unwrap();
            let out = std::process::Command::new(exe).args(args).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let rows = String::from_utf8(out.stdout).unwrap();
            if name == "absent" {
                assert!(rows.is_empty())
            } else {
                assert_eq!(decode(Services, rows.trim()).unwrap()[0][0], "osiris");
            }
        }
        for t in [PullRequests, GitHubIssues, GitHubActions] {
            let (exe, args) = job(t, &root, None, "main", "").unwrap();
            let out = std::process::Command::new(exe).args(&args).arg("--help").output().unwrap();
            assert!(out.status.success());
            let help = String::from_utf8_lossy(&out.stdout);
            for key in args[5].split(',') {
                assert!(help.contains(key), "{key}");
            }
            assert!(help.contains(args[6].split('=').next().unwrap()));
        }
    }
    #[test]
    fn http_client_loopback() {
        use std::io::{Read, Write};
        for body in ["", r#"{"test":42}"#] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/demo", listener.local_addr().unwrap());
            let (exe, args) = job(HttpClient, Path::new("."), None, &url, body).unwrap();
            let server = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                s.set_read_timeout(Some(std::time::Duration::from_secs(4))).unwrap();
                let mut bytes = vec![];
                let mut buf = [0; 1024];
                while bytes.len() < 8192 {
                    let n = s.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buf[..n]);
                    if bytes.ends_with(format!("\r\n\r\n{body}").as_bytes()) {
                        break;
                    }
                }
                assert!(bytes.starts_with(if body.is_empty() { b"GET /demo " } else { b"POST /demo " }));
                s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n42").unwrap();
            });
            let out = std::process::Command::new(exe).args(args).env("NO_PROXY", "*").output().unwrap();
            assert!(out.status.success());
            server.join().unwrap();
            assert!(out.stdout.ends_with(b"42"));
        }
    }
    #[test]
    fn graphql_loopback() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/graphql", listener.local_addr().unwrap());
        let (exe, args) = job(GraphQL, Path::new("."), None, &url, "{ answer }").unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(std::time::Duration::from_secs(4))).unwrap();
            let mut data = vec![];
            while data.len() < 8192 {
                let mut buf = [0; 2048];
                let n = socket.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if data.ends_with(b"}") {
                    break;
                }
            }
            let body = String::from_utf8(data).unwrap();
            assert!(body.starts_with("POST /graphql "));
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(body.split_once("\r\n\r\n").unwrap().1).unwrap()["query"],
                "{ answer }"
            );
            socket.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"data\":{\"answer\":42}}").unwrap();
        });
        let out = std::process::Command::new(exe).args(args).env("NO_PROXY", "*").output().unwrap();
        assert!(out.status.success());
        server.join().unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["data"]["answer"], 42);
    }
    #[test]
    fn build_process() {
        let root = Path::new(".");
        let (exe, args) = job(Build, root, None, "cargo --version", "").unwrap();
        let runner = Runner::new();
        runner.start("Build".into(), exe, args, root, std::sync::Arc::new(|| {}));
        for _ in 0..200 {
            if !runner.is_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25))
        }
        assert!(runner.console.lock().lines.iter().any(|(kind, s)| *kind == Stream::Out && s.starts_with("cargo ")));
    }
}

#[derive(Default)]
struct BuildTree {
    files: Vec<(String, bool, Vec<Diagnostic>)>,
    pending: String,
    folded: bool,
    sel: Option<(usize, usize)>,
    area: R,
    off: f32,
    count: usize,
}
struct Diagnostic {
    line: usize,
    col: usize,
    text: String,
}
impl BuildTree {
    fn feed(&mut self, line: &str) {
        if self.count >= 2000 {
            return;
        }
        let s = line.trim();
        let parsed = if let Some(loc) = s.strip_prefix("--> ") {
            let mut parts = loc.rsplitn(3, ':');
            let col = parts.next().and_then(|x| x.parse().ok());
            let row = parts.next().and_then(|x| x.parse().ok());
            parts.next().zip(row).zip(col).map(|((file, row), col)| (file, row, col, std::mem::take(&mut self.pending)))
        } else if let Some((loc, msg)) = s.split_once("): ") {
            loc.rsplit_once('(').and_then(|(file, n)| {
                let mut parts = n.split(',');
                Some((
                    file,
                    parts.next()?.parse().ok()?,
                    parts.next().and_then(|x| x.parse().ok()).unwrap_or(1),
                    msg.to_owned(),
                ))
            })
        } else {
            if s.starts_with("error") || s.starts_with("warning") {
                self.pending = s.chars().take(1024).collect();
            }
            s.match_indices(':').find_map(|(i, _)| {
                let (num, msg) = s[i + 1..].split_once(':')?;
                let row = num.parse().ok()?;
                let (col, text) = msg.split_once(':').and_then(|(c, t)| Some((c.parse().ok()?, t))).unwrap_or((1, msg));
                Some((&s[..i], row, col, text.trim().to_owned()))
            })
        };
        if let Some((file, line, col, text)) = parsed {
            if file.is_empty() || file.len() > 1024 || line == 0 {
                return;
            }
            let i = self.files.iter().position(|f| f.0 == file).unwrap_or_else(|| {
                self.files.push((file.into(), false, vec![]));
                self.files.len() - 1
            });
            self.files[i].2.push(Diagnostic { line, col, text: text.chars().take(2048).collect() });
            self.count += 1;
        }
    }
    fn selected(&self) -> Option<&Diagnostic> {
        let (i, j) = self.sel?;
        self.files.get(i)?.2.get(j)
    }
    fn open(&self, a: &mut App) {
        if let (Some((i, _)), Some(m), Some(root)) = (self.sel, self.selected(), a.project.as_ref()) {
            let file = &self.files[i].0;
            if file.starts_with(r"\\") || file.starts_with("//") {
                return;
            }
            let path = root.join(file);
            if path.is_file() {
                a.goto(&path, m.line - 1, m.col.saturating_sub(1));
            }
        }
    }
    fn select(&mut self, id: u32) {
        self.sel = None;
        if id == 100 {
            self.folded = !self.folded;
        } else if id < 3000 {
            if let Some(f) = self.files.get_mut((id - 101) as usize) {
                f.1 = !f.1;
            }
        } else {
            let k = (id - 3000) as usize;
            self.sel = Some((k / 2000, k % 2000));
        }
    }
    fn draw(&mut self, a: &mut App, r: R, state: &str) {
        self.area = r;
        let n =
            if self.folded { 0 } else { self.files.iter().map(|f| 1 + if f.1 { 0 } else { f.2.len() }).sum::<usize>() };
        self.off = self.off.min(((n + 1) as f32 * 23. - r.h).max(0.));
        let mut y = r.y - self.off;
        let hit = |n| Hit::Panel(Build, n);
        a.gfx.clip(r);
        if y + 23. > r.y {
            a.ui_tree_row(
                R::new(r.x, y, r.w, 23.),
                0,
                n > 0 || self.folded,
                !self.folded,
                Some(Build.icon()),
                "Build",
                state,
                self.sel.is_none(),
                true,
                hit(100),
            );
        }
        y += 23.;
        if !self.folded {
            for (i, (path, closed, msgs)) in self.files.iter().enumerate() {
                if y >= r.b() {
                    break;
                }
                if y + 23. > r.y {
                    a.ui_tree_row(
                        R::new(r.x, y, r.w, 23.),
                        1,
                        true,
                        !closed,
                        None,
                        path,
                        "",
                        false,
                        false,
                        hit(101 + i as u32),
                    );
                }
                y += 23.;
                if *closed {
                    continue;
                }
                for (j, m) in msgs.iter().enumerate() {
                    if y >= r.b() {
                        break;
                    }
                    if y + 23. > r.y {
                        a.ui_tree_row(
                            R::new(r.x, y, r.w, 23.),
                            2,
                            false,
                            false,
                            None,
                            &format!("{}:{}  {}", m.line, m.col, m.text),
                            "",
                            self.sel == Some((i, j)),
                            true,
                            hit(3000 + (i * 2000 + j) as u32),
                        );
                    }
                    y += 23.;
                }
            }
        }
        a.gfx.unclip();
        a.gfx.fill(R::new(r.r(), r.y, 1., r.h), a.theme.border);
    }
}
#[test]
fn build_messages_group_and_select() {
    let mut b = BuildTree::default();
    for l in [
        "error[E001]: invalid",
        "  --> src/main.rs:12:9",
        "src/main.rs:3:4: warning",
        r"C:\test dir\Main.java:7: error: missing",
        "src/app.cs(8,4): error CS1002",
    ] {
        b.feed(l)
    }
    assert_eq!(b.files.len(), 3);
    b.select(3000);
    assert_eq!(b.selected().unwrap().text, "error[E001]: invalid");
    b.select(5000);
    assert_eq!(b.selected().unwrap().line, 7);
    b.select(7000);
    assert_eq!(b.selected().unwrap().col, 4);
}
