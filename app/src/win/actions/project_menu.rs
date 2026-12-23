use super::super::{
    agents,
    diff::{self, DiffRequest, DiffSet, DiffSide},
    refactor, sys,
};
use super::*;
use std::{collections::BTreeMap, fs, io, sync::mpsc::Receiver};

macro_rules! own_icon {
    ($p:literal) => { crate::icons::Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, ".svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, "_dark.svg"))) } };
    ($p:literal, one) => { crate::icons::Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, ".svg")), dark: None } };
}
const CUT: crate::icons::Icon = own_icon!("expui/general/cut");
const BOOKMARK: crate::icons::Icon = own_icon!("expui/bookmarks/bookmark");
const AGENT: crate::icons::Icon = own_icon!("osiris/toolwindows/agents", one);
const DIFF: crate::icons::Icon = own_icon!("expui/vcs/diff");

type Marks = BTreeMap<PathBuf, (String, String)>;
#[derive(Default)]
pub struct ProjectMenuState {
    marks: Marks,
    job: Option<Receiver<Result<Job, String>>>,
}
enum Job {
    Preview(DiffSet, bool),
    Copied,

}

pub(super) fn valid_name(s: &str) -> bool {
    !s.is_empty() && !s.ends_with([' ', '.']) && !s.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
}
fn top(mut v: Vec<PathBuf>) -> Vec<PathBuf> {
    v.sort();
    let mut out = Vec::new();
    for p in v {
        if !out.last().is_some_and(|q: &PathBuf| p.starts_with(q)) {
            out.push(p)
        }
    }
    out
}
fn key(root: &Path) -> String {
    crate::model::runconfig::marks_key(root)
}
fn mark_color(s: &str) -> Option<u32> {
    Some(match s {
        "Blue" => 0x497dd848,
        "Green" => 0x498c5648,
        "Rose" => 0xc7545048,
        "Orange" => 0xd9863348,
        "Violet" => 0x9966cc48,
        "Yellow" => 0xd5ad3248,
        "Sources Root" => 0x478ce52a,
        "Test Sources Root" => 0x51ae612a,
        "Resource Root" => 0xaa66cc24,
        _ => return None,
    })
}

impl App {
    pub fn load_tree_marks(&mut self) {
        self.project_menu_state = Default::default();
        if let Some(root) = &self.project {
            self.project_menu_state.marks =
                crate::state::get(&key(root)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        }
    }
    pub fn excluded_dirs(&self) -> Vec<PathBuf> {
        self.project_menu_state.marks.iter().filter(|(_, (k, _))| k == "Excluded").map(|(p, _)| p.clone()).collect()
    }
    /// What a folder was marked as (Mark Directory as).
    pub fn tree_mark(&self, p: &Path) -> Option<&str> {
        self.project_menu_state.marks.get(p).map(|m| m.0.as_str())
    }
    pub fn tree_tint(&self, path: &Path) -> Option<u32> {
        let marks = &self.project_menu_state.marks;
        if marks.is_empty() {
            return None;
        }
        path.ancestors().find_map(|p| {
            let (kind, color) = marks.get(p)?;
            mark_color(color).or_else(|| mark_color(kind))
        })
    }
    fn targets(&self, p: &Path) -> Vec<PathBuf> {
        if self.rows.get(self.tree_range()).unwrap_or_default().iter().any(|r| r.path == p) {
            self.selected_paths()
        } else {
            vec![p.into()]
        }
    }
    pub fn tree_context_menu(&self,path:&Path,is_dir:bool)->Vec<MenuItem>{self.path_menu(path,is_dir,self.targets(path))}
    pub(super) fn path_menu(&self,path:&Path,is_dir:bool,paths:Vec<PathBuf>)->Vec<MenuItem>{
        let one = paths.len() == 1;
        let rows = self.rows.get(self.tree_range()).unwrap_or_default();
        let dirs = if one { is_dir } else { rows.iter().all(|r| r.is_dir) };
        let files = if one { !is_dir } else { rows.iter().all(|r| !r.is_dir) };
        let root = self.project.as_ref().is_none_or(|r| paths.contains(r));
        let dir = if is_dir { path } else { path.parent().unwrap_or(path) };
        let item = |label: &str, c| m(label, Action::PathCmd(c, path.into()));
        let at = |label: &str, c| m(label, Action::PathCmd(c, dir.into()));
        let sep = MenuItem::sep;
        let sub = MenuItem::sub;
        let mut v = vec![
            sub(
                "New",
                vec![
                    at("File", "tree.newfile"),
                    at("Directory", "tree.newdir"),
                    sep(),
                    at("Python File", "tree.newpy"),
                    at("Python Package", "tree.newpkg"),
                    at("XML File", "project.xml"),
                    at("JavaScript File", "project.js"),
                    at("JSON File", "project.json"),
                    at("HTML File", "project.html"),
                    at("CSS File", "project.css"),
                ],
            ),
            sep(),
            item("Cut", "project.cut").icon(CUT).key("Ctrl+X").enabled(!root),
            item("Copy", "project.copy").icon(icons::COPY).key("Ctrl+C").enabled(!root),
            sub(
                "Copy Path/Reference…",
                vec![
                    item("Absolute Path", "tree.copypath").key("Ctrl+Shift+C"),
                    item("File Name", "project.name"),
                    item("Path From Content Root", "project.relative"),
                    item("Path From Source Root", "project.source"),
                ],
            ),
            at("Paste", "project.paste").icon(icons::DB_PASTE).key("Ctrl+V").enabled(self.tree_clipboard.is_some()),
            sep(),
        ];
        if one && files {
            v.push(item("Jump to Source", "project.open").key("F4"));
        }
        v.extend([
            item("Find in Files…", "project.find").icon(icons::SEARCH).key("Ctrl+Shift+F"),
            item("Replace in Files…", "project.replace").key("Ctrl+Shift+R"),
            sep(),
        ]);
        let mut methods = vec![];
        if one && !root {
            let rename = item("Rename…", "tree.rename").key("Shift+F6");
            v.push(rename.clone());
            methods.push(rename);
        }
        methods.extend([
            item(
                if !one {
                    "Move…"
                } else if dirs {
                    "Move Directory…"
                } else {
                    "Move File…"
                },
                "project.move",
            ),
            item(
                if !one {
                    "Copy…"
                } else if dirs {
                    "Copy Directory…"
                } else {
                    "Copy File…"
                },
                "project.duplicate",
            ),
            sep(),
            item("Safe Delete…", "tree.safeDelete"),
        ]);
        v.extend([
            sub("Refactor", methods).enabled(!root),
            item("Delete…", "tree.delete").key("Delete").enabled(!root),
            sep(),
            item("Reformat Code", "project.format").key("Ctrl+Alt+L"),
        ]);
        if one
            && files
            && self.project.as_ref().is_some_and(|root| crate::model::run::command_for(root, path).is_some())
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            v.extend([
                sep(),
                item(&format!("Run '{name}'"), "tree.run").icon(icons::RUN).key("Ctrl+Shift+F10"),
                item(&format!("Debug '{name}'"), "tree.debug").icon(icons::DEBUG),
            ]);
        }
        if one {
            v.extend([sep(), item("Build Module", "project.build")]);
        }
        v.extend([
            sep(),
            item(
                if paths.iter().all(|p| self.ide.bookmarks.get(p).is_some_and(|l| l.contains(&0))) {
                    "Remove Bookmark"
                } else {
                    "Add Bookmark"
                },
                "project.bookmark",
            )
            .icon(BOOKMARK),
            sep(),
            item("Send to Agent", "project.agent").icon(AGENT),
            sep(),
        ]);
        if files {
            v.push(item("Open in Right Split", "project.split"));
        }
        let mut open = vec![item("Explorer", "tree.reveal")];
        if files {
            open.push(item("Associated Application", "project.associated"));
        }
        open.push(at("Terminal", "tree.terminal"));
        v.extend([sub("Open In", open), sep()]);
        if one {
            v.push(sub(
                "Local History",
                vec![item("Show History", "project.history"), item("Put Label…", "project.label")],
            ));
        }
        v.push(
            sub(
                "Git",
                vec![
                    item("Add", "project.stage"),
                    item("Unstage", "project.unstage"),
                    item("Show Diff", "project.diff"),
                    item("Show Staged Changes", "project.cached"),
                    item("Show Unstaged Changes", "project.worktree"),
                    item("Show History with Renames", "project.follow").enabled(one && files),
                    item("Show Changes by Commit", "project.patches"),
                    item("Show History", "project.log"),
                    item("Annotate", "project.blame").enabled(one && files),
                    sep(),
                    m("Commit…", Action::Tool(Tool::Commit)),
                    m("Branches…", Action::Cmd("git.branches")),
                ],
            )
            .icon(icons::BRANCH),
        );
        v.push(item("Reload from Disk", "project.reload").icon(icons::REFRESH).key("Ctrl+Alt+Y"));
        if one || paths.len() == 2 && (dirs || files) {
            v.extend([
                sep(),
                item(
                    if one {
                        "Compare With…"
                    } else if dirs {
                        "Compare Directories"
                    } else {
                        "Compare Files"
                    },
                    "project.compare",
                )
                .icon(DIFF)
                .key("Ctrl+D"),
            ]);
        }
        v.push(sep());
        let choice = |label: &'static str, color: bool| {
            let mut i = item(label, label);
            i.action = Action::PathCmd(if color { "project.tint" } else { "project.mark" }, path.join(label));
            i.checked(paths.iter().all(|p| {
                self.project_menu_state.marks.get(p).is_some_and(|(k, c)| if color { c == label } else { k == label })
            }))
        };
        if dirs {
            v.push(sub(
                "Mark Directory as",
                ["Sources Root", "Test Sources Root", "Resource Root", "Excluded", "Unmark"]
                    .into_iter()
                    .map(|s| choice(s, false))
                    .collect(),
            ));
        }
        {
            v.push(sub(
                "File Color",
                ["Blue", "Green", "Rose", "Orange", "Violet", "Yellow", "None"]
                    .into_iter()
                    .map(|s| choice(s, true))
                    .collect(),
            ));
        }
        v
    }

    pub fn project_command(&mut self, c: &'static str, p: PathBuf) {
        self.dispatch_project(c,p,false)
    }
    pub(super) fn dispatch_project(&mut self,c:&'static str,mut p:PathBuf,single:bool){
        let Some(root) = self.project.clone() else { return };
        let label = if matches!(c, "project.tint" | "project.mark") {
            let s = p.file_name().unwrap().to_string_lossy().into_owned();
            p.pop();
            s
        } else {
            String::new()
        };
        let paths = if single {vec![p.clone()]}else{self.targets(&p)};
        let selected = top(paths.clone());
        match c {
            "project.find" | "project.replace" => {
                self.find_scope = Some(if selected.len() == 1 && p.is_file() {
                    vec![p.parent().unwrap_or(&root).into()]
                } else {
                    selected
                });
                self.open_find_in_files(c == "project.replace");
            }
            "project.xml" | "project.js" | "project.json" | "project.html" | "project.css" => {
                self.open_dialog(Box::new(InputDialog::new("New File", "Name:", "", move |a, s| {
                    let ext = &c[7..];
                    let s = s.trim();
                    if !valid_name(s) {
                        a.flash("Invalid name");
                        return;
                    }
                    let f = p.join(if s.ends_with(ext) { s.to_string() } else { format!("{s}{ext}") });
                    match fs::File::create_new(&f) {
                        Ok(_) => {
                            a.refresh_tree_keep();
                            a.open_file(&f)
                        }
                        Err(e) => a.flash(e.to_string()),
                    }
                })));
            }
            "project.cut" | "project.copy" => {
                if selected.contains(&root) {
                    self.flash("Cannot transfer project root");
                    return;
                }
                self.tree_clipboard = Some((selected, c == "project.cut"));
                self.copy_tree_paths();
                self.flash(if c == "project.cut" { "Cut" } else { "Copied" });
            }
            "project.name" | "project.relative" | "project.source" => {
                let text = paths
                    .iter()
                    .map(|p| {
                        if c == "project.name" {
                            return p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        }
                        let base = if c == "project.source" {
                            p.ancestors()
                                .skip(1)
                                .find(|d| {
                                    self.project_menu_state
                                        .marks
                                        .get(*d)
                                        .is_some_and(|(m, _)| m.ends_with("Sources Root"))
                                })
                                .unwrap_or(&root)
                        } else {
                            &root
                        };
                        p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                sys::clipboard_set(self.hwnd, &text);
                self.flash("Copied");
            }
            "project.move" | "project.duplicate" | "project.paste" => {
                let (sources, cut, dest) = if c == "project.paste" {
                    let Some((v, cut)) = self.tree_clipboard.clone() else { return };
                    (v, cut, p)
                } else {
                    let Some(dest) = sys::pick(self.hwnd, true) else { return };
                    (selected, c == "project.move", dest)
                };
                if cut {
                    if self.docs.iter().any(|d| {
                        d.doc.dirty() && d.doc.path.as_ref().is_some_and(|p| sources.iter().any(|s| p.starts_with(s)))
                    }) {
                        self.flash("Save edited files before moving");
                        return;
                    }
                    match plan(&sources, &dest, true) {
                        Ok(plan) => {
                            for (src, dst) in plan {
                                if let Err(e) = fs::rename(&src, &dst) {
                                    self.flash(e.to_string());
                                    break;
                                }
                                for d in &mut self.docs {
                                    if let Some(path) = &d.doc.path
                                        && let Ok(suffix) = path.strip_prefix(&src)
                                    {
                                        d.doc.path = Some(if suffix.as_os_str().is_empty() {
                                            dst.clone()
                                        } else {
                                            dst.join(suffix)
                                        });
                                    }
                                }
                            }
                            if c == "project.paste" {
                                self.tree_clipboard = None
                            }
                            self.refresh_tree_keep();
                        }
                        Err(e) => self.flash(e.to_string()),
                    }
                } else {
                    self.project_job(move || {
                        for (src, dst) in plan(&sources, &dest, false).map_err(|e| e.to_string())? {
                            copy_new(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
                        }
                        Ok(Job::Copied)
                    });
                }
            }
            "project.open" => self.open_file(&p),
            "project.split" => {
                self.open_file(&p);
                if self.doc().and_then(|d| d.doc.path.as_ref()) != Some(&p) {
                    return;
                }
                self.split_editor(false);
                self.open_file(&p);
                for path in paths {
                    if path != p {
                        self.open_file(&path);
                    }
                }
            }
            "project.associated" => {
                use windows::core::{HSTRING, PCWSTR};
                for path in paths {
                    unsafe {
                        windows::Win32::UI::Shell::ShellExecuteW(
                            None,
                            &HSTRING::from("open"),
                            &HSTRING::from(path.as_os_str()),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                        );
                    }
                }
            }
            "project.reload" => {
                self.refresh_tree_keep();
                self.reload_tree_files();
            }
            "project.agent" => agents::attach_project(self, paths),
            "project.bookmark" => {
                self.show_tool(Tool::Bookmarks);
                let remove = paths.iter().all(|p| self.ide.bookmarks.get(p).is_some_and(|l| l.contains(&0)));
                for path in paths {
                    let lines = self.ide.bookmarks.entry(path).or_default();
                    if remove {
                        lines.remove(&0);
                    } else {
                        lines.insert(0);
                    }
                }
                self.ide.bookmarks.retain(|_, ls| !ls.is_empty());
                if let Ok(s) = serde_json::to_string(&self.ide.bookmarks) {
                    crate::state::set(
                        &format!("bookmarks.{}", root.to_string_lossy().replace('%', "%25").replace('=', "%3D")),
                        &s,
                    );
                }
                self.show_tool(Tool::Bookmarks);
            }
            "project.mark" | "project.tint" => {
                let marks = &mut self.project_menu_state.marks;
                for path in paths {
                    let (kind, color) = marks.entry(path).or_default();
                    if c == "project.tint" {
                        *color = if label == "None" { String::new() } else { label.clone() }
                    } else {
                        *kind = if label == "Unmark" { String::new() } else { label.clone() }
                    }
                }
                marks.retain(|_, (k, c)| !k.is_empty() || !c.is_empty());
                if let Ok(s) = serde_json::to_string(marks) {
                    crate::state::set(&key(&root), &s);
                }
            }
            "project.diff" => super::super::vcs::cmds::diff_head(self, selected, None),
            "project.cached" | "project.worktree" | "project.follow" | "project.patches" | "project.log" | "project.stage" | "project.unstage" | "project.blame" => {
                if self.terminal.is_running() {
                    self.flash("A terminal job is still running");
                    return;
                }
                let cwd = if p.is_dir() { &p } else { p.parent().unwrap_or(&root) };
                let base = cwd.ancestors().find(|d| d.join(".git").exists()).unwrap_or(&root);
                let mut args = vec!["--literal-pathspecs".to_string(), "-C".into(), base.display().to_string()];
                args.extend(
                    match c {
                        "project.stage" => vec!["add"],
                        "project.unstage" => vec!["restore", "--staged"],
                        "project.cached"=>vec!["diff","--cached"],
                        "project.worktree"=>vec!["diff"],
                        "project.follow"=>vec!["log","--follow","--oneline","-100"],
                        "project.patches"=>vec!["log","-10","--stat","--oneline"],
                        "project.blame" => vec!["blame"],
                        _ => vec!["log", "--oneline", "-100"],
                    }
                    .into_iter()
                    .map(String::from),
                );
                args.push("--".into());
                for path in selected {
                    let Ok(rel) = path.strip_prefix(base) else {
                        self.flash("Select paths in one repository");
                        return;
                    };
                    args.push(if rel.as_os_str().is_empty() { ".".into() } else { rel.display().to_string() });
                }
                self.git_stream(&args.iter().map(String::as_str).collect::<Vec<_>>());
            }
            "project.build" => {
                if self.terminal.is_running() {
                    self.flash("A terminal job is still running");
                    return;
                }
                let mut module = None;
                for d in p.ancestors().filter(|d| d.starts_with(&root) && d.is_dir()) {
                    let build = if d.join("pom.xml").is_file() {
                        ("mvn.cmd", vec!["compile"])
                    } else if d.join("Cargo.toml").is_file() {
                        ("cargo", vec!["build"])
                    } else if d.join("build.gradle").is_file() || d.join("build.gradle.kts").is_file() {
                        ("gradle.bat", vec!["build"])
                    } else if d.join("go.mod").is_file() {
                        ("go", vec!["build", "./..."])
                    } else if d.join("tsconfig.json").is_file() {
                        ("tsc.cmd", vec!["--build"])
                    } else if d.join("package.json").is_file() {
                        ("npm.cmd", vec!["run", "build"])
                    } else {
                        continue;
                    };
                    module = Some((d, build));
                    break;
                }
                let Some((p, (cmd, args))) = module else {
                    self.flash("No build system found for this module");
                    return;
                };
                self.terminal.start(
                    "Build Module".into(),
                    cmd.into(),
                    args.into_iter().map(String::from).collect(),
                    p,
                    self.notify(),
                );
                self.panel::<super::super::terminal::Terminal, _>(Tool::Terminal, |t, _| t.git_output());
                self.bottom_tool = Some(Tool::Terminal);
            }
            "project.history" => {
                if p.is_dir() {
                    let mut memory=BTreeMap::new();
                    for (path,h) in &self.closed_history {
                        if path.starts_with(&p){memory.entry(path.clone()).or_insert((None,h.clone()));}
                    }
                    for d in &self.docs {
                        if let Some(path)=&d.doc.path && path.starts_with(&p) {
                            memory.insert(path.clone(),(Some(d.doc.rope.clone()),d.snapshots.clone()));
                        }
                    }
                    self.project_job(move || {
                        let mut files=Vec::new();
                        for path in walk(&[p])? {
                            let entry=memory.get(&path);
                            if entry.is_none() && !super::super::app::history_dir(&path).is_some_and(|d|d.is_dir()){continue}
                            let current=match entry.and_then(|e|e.0.as_ref()){
                                Some(r) if r.len_bytes()<=512*1024=>r.to_string(),
                                Some(_)=>continue,
                                None=>match read(&path){Some(s) if s.len()<=512*1024=>s,_=>continue}
                            };
                            let prior=entry.and_then(|e|e.1.iter().find(|(_,r)|r.len_bytes()<=512*1024 && r!=current.as_str()))
                                .map(|(s,r)|(s.clone(),r.to_string())).or_else(||disk_revision(&path,&current));
                            if let Some((stamp,old))=prior {
                                files.push(request(path,&stamp,old,"Current",current));
                                if files.len()==32{break}
                            }
                        }
                        if files.is_empty(){return Err("No previous changes found".into())}
                        Ok(Job::Preview(DiffSet{title:"Local History · up to 32 changed files · F7 next".into(),files,selected:0},false))
                    });
                } else {
                    self.open_file(&p);
                    if self.doc().and_then(|d| d.doc.path.as_ref()) == Some(&p) {
                        self.show_history();
                    }
                }
            }
            "project.label" => {
                self.open_dialog(Box::new(InputDialog::new("Put Label", "Label:", "", move |a, name| {
                    if name.trim().is_empty() {
                        return;
                    }
                    let mut count = 0;
                    for d in &mut a.docs {
                        if d.doc.path.as_ref().is_some_and(|path| path.starts_with(&p))
                            && d.doc.rope.len_bytes() <= 512 * 1024
                        {
                            d.snapshots.push_front((name.clone(), d.doc.rope.clone()));
                            d.snapshots.truncate(16);
                            count += 1;
                        }
                    }
                    a.flash(format!("Labeled {count} open files"));
                })))
            }
            "project.compare" => {
                let mut pair = paths;
                if pair.len() == 1 {
                    let Some(other) = sys::pick(self.hwnd, p.is_dir()) else { return };
                    pair.push(other);
                }
                if pair.len() != 2 || pair[0].is_dir() != pair[1].is_dir() {
                    self.flash("Select two files or two directories");
                    return;
                }
                self.project_job(move || compare(&pair[0], &pair[1]));
            }
            "project.format" if paths.len() == 1 && p.is_file() => {
                self.open_file(&p);
                if self.doc().and_then(|d| d.doc.path.as_ref()) == Some(&p) {
                    self.reformat();
                }
            }
            "project.format" => self.batch(selected, None),
            _ => {}
        }
    }
    fn batch(&mut self, paths: Vec<PathBuf>, replace: Option<(String, String)>) {
        let root = self.project.clone();
        let marks = self.project_menu_state.marks.clone();
        self.project_job(move || {
            let mut set = DiffSet {
                title: if replace.is_some() { "Replace in Files" } else { "Reformat Files" }.into(),
                ..Default::default()
            };
            let mut size = 0;
            for path in walk(&paths)? {
                if path.ancestors().any(|d| marks.get(d).is_some_and(|(k, _)| k == "Excluded")) {
                    continue;
                }
                if replace.is_none() && !matches!(path.extension().and_then(|s|s.to_str()),Some("py"|"pyi"|"rs"|"go"|"c"|"cpp"|"h"|"hpp"|"js"|"jsx"|"ts"|"tsx"|"css"|"html"|"json"|"yaml"|"yml")) {
                    continue;
                }
                let Some(old) = read(&path) else { continue };
                let new = if let Some((from, to)) = &replace {
                    if old.matches(from).count().saturating_mul(to.len()) > 16 * 1024 * 1024 {
                        return Err("Replacement too large".into());
                    }
                    old.replace(from, to)
                } else {
                    refactor::batch_format(root.as_deref(), &path, &old)?
                };
                if old == new {
                    continue;
                }
                size += old.len() + new.len();
                if size > 16 * 1024 * 1024 || set.files.len() >= 1000 {
                    return Err("Preview exceeds 16 MiB or 1,000 files. Narrow the selection.".into());
                }
                set.files.push(request(path, "Before", old, "After", new));
            }
            set.title = format!("{} · {} files · F7 next", set.title, set.files.len());
            Ok(Job::Preview(set, true))
        });
    }
    fn project_job(&mut self, work: impl FnOnce() -> Result<Job, String> + Send + 'static) {
        if self.project_menu_state.job.is_some() {
            self.flash("Project operation already running");
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.project_menu_state.job = Some(rx);
        let notify = self.notify();
        self.flash("Working…");
        std::thread::spawn(move || {
            let _ = tx.send(work());
            notify();
        });
    }
    pub fn poll_project_job(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let Some(rx) = &self.project_menu_state.job else { return };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            _ => Err("Project operation interrupted".into()),
        };
        self.project_menu_state.job = None;
        match result {
            Err(e) => {
                self.refresh_tree_keep();
                self.flash(e)
            }
            Ok(Job::Copied) => {
                self.refresh_tree_keep();
                self.flash("Copied")
            }
            Ok(Job::Preview(set, true)) => diff::open_preview(self, set),
            Ok(Job::Preview(set, false)) => diff::open_diff(self, set),

        }
    }
}

fn disk_revision(path:&Path,current:&str)->Option<(String,String)>{
    use super::super::app::{history_dir,history_files,history_label};
    history_files(&history_dir(path)?).into_iter().take(8).find_map(|file|{
        if !file.symlink_metadata().ok()?.is_file(){return None}
        let old=read(&file)?;
        (old.len()<=512*1024 && old!=current).then(||(history_label(&file).unwrap_or_else(||"Previous revision".into()),old))
    })
}
fn plain(path: &Path) -> io::Result<bool> {
    let m = path.symlink_metadata()?;
    if crate::compat::is_link(&m) {
        return Err(io::Error::other("Links and junctions are not supported"));
    }
    Ok(m.is_dir())
}
fn plan(src: &[PathBuf], dest: &Path, cut: bool) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    let base = dest.canonicalize()?;
    let mut out = vec![];
    let mut used = std::collections::HashSet::new();
    for p in src {
        let dir = plain(p)?;
        let full = p.canonicalize()?;
        if base.starts_with(&full) {
            return Err(io::Error::other("Cannot paste into a descendant"));
        }
        let mut dst = dest.join(p.file_name().ok_or_else(|| io::Error::other("Missing name"))?);
        if !cut && full.parent() == Some(base.as_path()) {
            let stem = if dir { p.file_name() } else { p.file_stem() }.unwrap_or_default().to_string_lossy();
            let ext = if dir {
                String::new()
            } else {
                p.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default()
            };
            for i in 1..=10000 {
                let suffix = if i == 1 { String::new() } else { i.to_string() };
                dst = dest.join(format!("{stem}_copy{suffix}{ext}"));
                if !dst.try_exists()? {
                    break;
                }
            }
        }
        if dst.try_exists()? || !used.insert(dst.to_string_lossy().to_lowercase()) {
            return Err(io::Error::other(format!("Already exists: {}", dst.display())));
        }
        out.push((p.clone(), dst))
    }
    Ok(out)
}
fn copy_new(src: &Path, dst: &Path) -> io::Result<()> {
    if plain(src)? {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let e = entry?;
            copy_new(&e.path(), &dst.join(e.file_name()))?;
        }
    } else {
        let mut input = fs::File::open(src)?;
        let mut output = fs::File::create_new(dst)?;
        io::copy(&mut input, &mut output)?;
    }
    Ok(())
}
fn walk(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut pending = paths.to_vec();
    let mut out = vec![];
    while let Some(p) = pending.pop() {
        if out.len() + pending.len() > 30000 {
            return Err("Select fewer than 30,000 files".into());
        }
        match plain(&p) {
            Ok(true) => {
                for entry in fs::read_dir(&p).map_err(|e| e.to_string())? {
                    let e = entry.map_err(|e| e.to_string())?;
                    if !matches!(
                        e.file_name().to_str(),
                        Some(".git" | ".osiris" | ".venv" | "node_modules" | "__pycache__" | "target")
                    ) {
                        pending.push(e.path());
                    }
                }
            }
            Ok(false) => out.push(p),
            Err(_) => continue,
        }
    }
    out.sort();
    Ok(out)
}
fn read(p: &Path) -> Option<String> {
    if plain(p).ok()? || p.metadata().ok()?.len() > 2 * 1024 * 1024 {
        return None;
    }
    let s = fs::read_to_string(p).ok()?;
    if s.contains('\0') {
        return None;
    }
    Some(s.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}
fn request(path: PathBuf, l: &str, a: String, r: &str, b: String) -> DiffRequest {
    DiffRequest {
        path,
        left: DiffSide { title: l.into(), text: a },
        right: DiffSide { title: r.into(), text: b },
        right_editable: false,
    }
}
fn compare(a: &Path, b: &Path) -> Result<Job, String> {
    let mut set = DiffSet { title: "Compare UTF-8 files · F7 next".into(), ..Default::default() };
    let mut size = 0;
    let mut names = std::collections::BTreeSet::new();
    for base in [a, b] {
        for path in walk(&[base.into()])? {
            names.insert(path.strip_prefix(base).unwrap().to_path_buf());
        }
    }
    for name in names {
        let file = |p: &Path| if name.as_os_str().is_empty() { p.to_path_buf() } else { p.join(&name) };
        let l = file(a);
        let r = file(b);
        let (left, right) = (read(&l), read(&r));
        if left == right {
            continue;
        }
        let (x, y) = (left.unwrap_or_default(), right.unwrap_or_default());
        size += x.len() + y.len();
        if size > 16 * 1024 * 1024 {
            return Err("Comparison too large".into());
        }
        set.files.push(request(l.clone(), &l.display().to_string(), x, &r.display().to_string(), y));
    }
    Ok(Job::Preview(set, false))
}
pub(crate) fn apply_preview(app: &mut App, set: &DiffSet) {
    use crate::model::lsp::{FileEdits, TextEdit};
    let mut edits = vec![];
    for f in &set.files {
        if read(&f.path).as_ref() != Some(&f.left.text)
            || app
                .docs
                .iter()
                .any(|d| d.doc.path.as_ref() == Some(&f.path) && (d.doc.dirty() || d.doc.rope != f.left.text.as_str()))
        {
            app.flash(format!("Changed or unsaved: {}. Nothing applied.", f.path.display()));
            return;
        }
        let text = &f.left.text;
        let end = (text.matches('\n').count() as u32, text.rsplit('\n').next().unwrap().encode_utf16().count() as u32);
        edits.push(FileEdits {
            path: f.path.clone(),
            edits: vec![TextEdit { start: (0, 0), end, text: f.right.text.clone() }],
        });
    }
    app.apply_file_edits("Project edits", edits);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_history_skips_identical_revision(){
        let root=tempfile::tempdir().unwrap();
        let path=root.path().join("a.py");
        let dir=super::super::super::app::history_dir(&path).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("1.rev"),"old\r\n").unwrap();
        fs::write(dir.join("2.rev"),"current").unwrap();
        assert_eq!(disk_revision(&path,"current").unwrap().1,"old\n");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn multi_transfer() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let src = root.join("src");
        let file = src.join("tên.py");
        let other = root.join("test.py");
        fs::create_dir(&src).unwrap();
        fs::write(&file, "text").unwrap();
        fs::write(&other, "other").unwrap();
        let paths = top(vec![file.clone(), src.clone(), other.clone()]);
        assert_eq!(paths.len(), 2);
        assert!(plan(&paths, &src, false).is_err());
        for (a, b) in plan(&paths, root, false).unwrap() {
            copy_new(&a, &b).unwrap();
        }
        assert_eq!(fs::read_to_string(root.join("src_copy/tên.py")).unwrap(), "text");
        assert!(copy_new(&other, &file).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "text");
        assert!(plan(&paths, root, true).is_err());
        assert!(!valid_name("../x"));
        assert!(!valid_name(".."));
        assert!(!valid_name("x:ads"));
    }
    #[test]
    fn folder_diff_ignores_metadata_and_detects_unique_files() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        for dir in [&a, &b] {
            fs::create_dir_all(dir.join(".git")).unwrap();
            fs::write(dir.join("equal"), "a").unwrap();
        }
        fs::write(a.join(".git/config"), "hidden").unwrap();
        fs::write(b.join("file"), "abc").unwrap();
        let Job::Preview(set, false) = compare(&a, &b).unwrap() else { panic!() };
        assert_eq!(set.files.len(), 1);
        assert_eq!(set.files[0].right.text, "abc");
    }
}
