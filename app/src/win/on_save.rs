//! Reformat Code, Optimize Imports and Settings › Tools › Actions on Save: text steps of the language
//! server, Ruff and Black that run in order on one open file, each on the result of the one before.
//!
//! Nothing here blocks the window. Saving waits for the steps, but not longer than [`LIMIT`].

use super::app::App;
use crate::model::editor::Document;
use crate::model::lsp;
use ide_core::settings::Settings;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// A save is not held up longer than this by a slow server or tool.
const LIMIT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Imports,
    /// `ruff check --fix-only`.
    Fixes,
    /// The server's `source.fixAll`.
    Cleanup,
    Format,
}

struct Job {
    id: u64,
    path: PathBuf,
    /// Text the running step works on.
    version: u64,
    steps: VecDeque<Step>,
    save: bool,
    /// Say what happened in the status bar.
    report: Option<&'static str>,
    changed: bool,
}

enum Msg {
    Text(u64, Result<String, String>),
    Late(u64),
}

pub struct Steps {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    jobs: Vec<Job>,
    next: u64,
}

impl Default for Steps {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, jobs: Vec::new(), next: 0 }
    }
}

// ------------------------------------------------------------------ tools

/// The Ruff and Black settings, for a background thread.
#[derive(Clone, Default)]
pub struct Tools {
    ruff: String,
    ruff_config: String,
    ruff_first: bool,
    black: String,
    black_first: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Provider {
    Server,
    Ruff,
    Black,
}

/// Whether the nearest pyproject.toml above `path` configures Black.
fn black_project(path: &Path) -> bool {
    path.ancestors().skip(1).map(|d| d.join("pyproject.toml")).find(|f| f.is_file())
        .and_then(|f| std::fs::read_to_string(f).ok())
        .is_some_and(|t| t.lines().any(|l| l.trim_start().starts_with("[tool.black")))
}

impl Tools {
    pub fn new(s: &Settings) -> Self {
        let l = &s.languages;
        Self {
            ruff: l.ruff.path.trim().into(),
            ruff_config: l.ruff.configuration_directory.trim().into(),
            ruff_first: l.ruff.prefer,
            black: l.black.path.trim().into(),
            black_first: l.black.prefer,
        }
    }

    fn provider(&self, server: bool, path: &Path) -> Provider {
        match () {
            _ if self.black_first => Provider::Black,
            _ if self.ruff_first => Provider::Ruff,
            _ if server => Provider::Server,
            _ if black_project(path) => Provider::Black,
            _ => Provider::Ruff,
        }
    }

    fn exe(&self, project: Option<&Path>, tool: &str) -> Option<PathBuf> {
        let own = if tool == "ruff" { &self.ruff } else { &self.black };
        if own.is_empty() { lsp::which(project.unwrap_or(Path::new(".")), tool) } else { Some(PathBuf::from(own)) }
    }

    fn ruff_args(&self, project: Option<&Path>, path: &Path, command: &[&str]) -> Vec<String> {
        let mut args: Vec<String> = command.iter().map(|s| s.to_string()).collect();
        if !self.ruff_config.is_empty() {
            let at = project.unwrap_or(Path::new(".")).join(&self.ruff_config);
            let file = ["ruff.toml", ".ruff.toml", "pyproject.toml"].iter().map(|n| at.join(n)).find(|f| f.is_file()).unwrap_or(at);
            args.extend(["--config".into(), file.to_string_lossy().into_owned()]);
        }
        args.extend(["--stdin-filename".into(), path.to_string_lossy().into_owned(), "-".into()]);
        args
    }

    /// Ruff or Black, whichever the settings and the project choose; the other one when it is missing.
    pub fn python_format(&self, project: Option<&Path>, path: &Path, text: &str) -> Result<String, String> {
        let ruff = ("ruff", self.ruff_args(project, path, &["format"]));
        let black = ("black", vec!["-q".to_owned(), "--stdin-filename".into(), path.to_string_lossy().into_owned(), "-".into()]);
        let order = if self.provider(false, path) == Provider::Black { [black, ruff] } else { [ruff, black] };
        let list = order.into_iter().filter_map(|(tool, args)| Some((self.exe(project, tool)?, args))).collect();
        super::refactor::run_format(project, text, list, "No Python formatter found (install ruff or black in the project environment)")
    }

    fn ruff_check(&self, project: Option<&Path>, path: &Path, text: &str, select: &[&str]) -> Result<String, String> {
        let mut command = vec!["check", "--fix-only", "--quiet"];
        command.extend(select);
        let list = self.exe(project, "ruff").map(|exe| (exe, self.ruff_args(project, path, &command))).into_iter().collect();
        super::refactor::run_format(project, text, list, "Ruff is not installed in the project environment")
    }
}

pub fn python(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("py") || e.eq_ignore_ascii_case("pyi"))
}

// ---------------------------------------------- "Do not format" and @formatter:off

/// Whether Code Style › Formatter › "Do not format" names `path`. A pattern without `/` is a file or
/// folder name, one with `/` a path in the project or a folder above the file.
pub fn excluded(path: &Path, root: Option<&Path>, globs: &[String]) -> bool {
    let rel = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    globs.iter().map(|g| g.trim().trim_start_matches("./")).filter(|g| !g.is_empty()).any(|g| {
        let Some(re) = glob(g.trim_matches('/')) else { return false };
        if g.contains('/') { (1..=parts.len()).any(|i| re.is_match(&parts[..i].join("/"))) } else { parts.iter().any(|p| re.is_match(p)) }
    })
}

pub use crate::model::hidden::glob;

/// Byte ranges from the line of each "off" comment to the end of the line of the next "on" one.
fn protected(text: &str, off: &regex::Regex, on: Option<&regex::Regex>) -> Vec<(usize, usize)> {
    let marker = |line: &str, re: &regex::Regex| {
        re.find(line).is_some_and(|m| !m.is_empty() && ["//", "#", "/*", "<!--", "--", ";", "*", "%", "'"].iter().any(|c| line[..m.start()].contains(c)))
    };
    let (mut out, mut open, mut at) = (Vec::new(), None, 0);
    for line in text.split_inclusive('\n') {
        let end = at + line.trim_end_matches('\n').len();
        if open.is_none() {
            if marker(line, off) { open = Some(at); }
        } else if on.is_some_and(|on| marker(line, on)) {
            out.push((open.take().unwrap(), end));
        }
        at += line.len();
    }
    out.extend(open.map(|a| (a, text.len())));
    out
}

/// `new` with the protected regions of `old` put back.
fn guard(old: &str, new: String, s: &Settings) -> String {
    let c = &s.editor.code_style;
    if !c.formatter_tags_enabled { return new; }
    let re = |tag: &str| (!tag.trim().is_empty()).then(|| regex::Regex::new(&if c.formatter_tags_regexp { tag.to_owned() } else { regex::escape(tag) }).ok()).flatten();
    let Some(off) = re(&c.formatter_off_tag) else { return new };
    let on = re(&c.formatter_on_tag);
    let (a, b) = (protected(old, &off, on.as_ref()), protected(&new, &off, on.as_ref()));
    if a.is_empty() { return new; }
    if a.len() != b.len() { return old.to_owned(); }
    let (mut out, mut at) = (String::with_capacity(new.len()), 0);
    for ((a0, a1), (b0, b1)) in a.into_iter().zip(b) {
        out.push_str(&new[at..b0]);
        out.push_str(&old[a0..a1]);
        at = b1;
    }
    out.push_str(&new[at..]);
    out
}

// -------------------------------------------------------------------- steps

/// Replaces the text line by line, so carets and folds elsewhere stay.
pub(super) fn set_text(d: &mut Document, new: &str) -> bool {
    let edits = super::refactor::line_edits(&d.rope.to_string(), &new.replace("\r\n", "\n"));
    if !edits.is_empty() { d.replace_ranges(&edits); }
    !edits.is_empty()
}

impl App {
    fn server_can(&self, path: &Path, cap: &str) -> bool {
        lsp::language_id(path).and_then(|l| self.ide.lsp.get(l)).is_some_and(|l| l.supports(cap) == Some(true))
    }

    /// Ctrl+Alt+L.
    pub fn reformat(&mut self) {
        let Some(path) = self.doc().and_then(|d| d.doc.path.clone()) else { return };
        if excluded(&path, self.project.as_deref(), &crate::state::options().editor.code_style.do_not_format) {
            self.flash("\"Do not format\" in Code Style excludes this file");
            return;
        }
        self.lsp_sync();
        if !python(&path) && !self.server_can(&path, "documentFormattingProvider") {
            self.flash("No formatter available for this file");
            return;
        }
        self.flash("Reformatting…");
        self.run_steps(path, vec![Step::Format], false, Some("Reformat Code"));
    }

    /// Ctrl+Alt+O: false when the language server has to be asked in the usual way.
    pub fn optimize_imports(&mut self) -> bool {
        let Some(path) = self.doc().and_then(|d| d.doc.path.clone()).filter(|p| python(p)) else { return false };
        if Tools::new(&crate::state::options()).exe(self.project.as_deref(), "ruff").is_none() { return false; }
        self.run_steps(path, vec![Step::Imports], false, Some("Optimize Imports"));
        true
    }

    /// Whether imports can be tidied without asking a language server.
    pub(super) fn can_tidy(&self) -> bool {
        self.steps.jobs.is_empty() && Tools::new(&crate::state::options()).exe(self.project.as_deref(), "ruff").is_some()
    }

    /// What saving `path` runs, in order; the formatter has the last word.
    fn save_steps(&self, path: &Path) -> Vec<Step> {
        let s = crate::state::options();
        let (l, a, py) = (&s.languages, &s.actions_on_save, python(path));
        let mut v = Vec::new();
        if a.optimize_imports && (py || self.server_can(path, "codeActionProvider")) { v.push(Step::Imports); }
        if py && l.ruff.fix_on_save { v.push(Step::Fixes); }
        if a.cleanup && self.server_can(path, "codeActionProvider") { v.push(Step::Cleanup); }
        let server = self.server_can(path, "documentFormattingProvider");
        let own = py && match Tools::new(&s).provider(server, path) {
            Provider::Ruff => l.ruff.run_on_save,
            Provider::Black => l.black.run_on_save,
            Provider::Server => false,
        };
        if (s.editor.format_on_save && (py || server) || own) && !excluded(path, self.project.as_deref(), &s.editor.code_style.do_not_format) {
            v.push(Step::Format);
        }
        v
    }

    /// Ctrl+S: the actions on save for every changed file, then the files are written.
    pub fn save_with_actions(&mut self) {
        let work: Vec<_> = self.docs.iter()
            .filter(|d| d.doc.dirty() && d.page.is_none() && d.view.is_none() && !d.doc.locked)
            .filter_map(|d| d.doc.path.clone())
            .map(|p| (self.save_steps(&p), p))
            .filter(|(s, _)| !s.is_empty())
            .collect();
        for (steps, path) in work {
            if !self.steps.jobs.iter().any(|j| j.save && j.path == path) { self.run_steps(path, steps, true, None); }
        }
        if !self.steps.jobs.iter().any(|j| j.save) { self.save_and_upload(); }
    }

    pub(super) fn run_steps(&mut self, path: PathBuf, steps: Vec<Step>, save: bool, report: Option<&'static str>) {
        let r = &mut self.steps;
        r.next += 1;
        let id = r.next;
        if report.is_some() { r.jobs.retain(|j| j.save || j.path != path); }
        r.jobs.push(Job { id, path, version: 0, steps: steps.into(), save, report, changed: false });
        let (tx, notify) = (r.tx.clone(), self.notify());
        std::thread::spawn(move || {
            std::thread::sleep(if save { LIMIT } else { LIMIT * 8 });
            let _ = tx.send(Msg::Late(id));
            notify();
        });
        self.step_on(id);
    }

    /// Starts the next step of a job, or ends it.
    fn step_on(&mut self, id: u64) {
        loop {
            let Some(j) = self.steps.jobs.iter_mut().find(|j| j.id == id) else { return };
            let Some(step) = j.steps.pop_front() else { return self.end_steps(id) };
            let path = j.path.clone();
            let Some(od) = self.docs.iter().find(|d| d.doc.path.as_ref() == Some(&path)) else { return self.end_steps(id) };
            j.version = od.doc.version;
            let (width, spaces) = if od.doc.indent == "\t" { (4, false) } else { (od.doc.indent.len().max(1) as u32, true) };
            let tools = Tools::new(&crate::state::options());
            let py = python(&path);
            let server = self.server_can(&path, "documentFormattingProvider");
            let tool = py && match step {
                Step::Imports => tools.exe(self.project.as_deref(), "ruff").is_some() || !self.server_can(&path, "codeActionProvider"),
                Step::Fixes => true,
                Step::Cleanup => false,
                Step::Format => tools.provider(server, &path) != Provider::Server,
            };
            let od = self.docs.iter().find(|d| d.doc.path.as_ref() == Some(&path)).unwrap();
            if tool {
                let (text, project, tx, notify) = (od.doc.rope.to_string(), self.project.clone(), self.steps.tx.clone(), self.notify());
                std::thread::spawn(move || {
                    let root = project.as_deref();
                    let r = match step {
                        Step::Format => tools.python_format(root, &path, &text),
                        // Import rules only: unused ones go, the rest is sorted.
                        Step::Imports => tools.ruff_check(root, &path, &text, &["--select", "I,F401"]),
                        _ => tools.ruff_check(root, &path, &text, &[]),
                    };
                    let _ = tx.send(Msg::Text(id, r));
                    notify();
                });
                return;
            }
            let Some(lang) = lsp::language_id(&path) else { continue };
            let Some(l) = self.ide.lsp.get_mut(lang) else { continue };
            if l.is_open(&path) { l.sync(&path, &od.doc.rope, od.doc.version) } else { l.did_open(&path, lang, &od.doc.rope, od.doc.version) }
            match step {
                Step::Format => l.format(&path, width, spaces, id),
                Step::Imports => l.source_action(&path, &od.doc.rope, "code.optimizeImports", id),
                _ => l.source_action(&path, &od.doc.rope, "code.cleanup", id),
            }
            return;
        }
    }

    /// The language server's answer to a step.
    pub fn step_edits(&mut self, id: u64, edits: Result<Vec<lsp::TextEdit>, String>) {
        let Some(j) = self.steps.jobs.iter().find(|j| j.id == id) else { return };
        let Some(od) = self.docs.iter().find(|d| d.doc.path.as_ref() == Some(&j.path)) else { return self.end_steps(id) };
        // Positions belong to the text the server was sent.
        let r = edits.and_then(|e| {
            let mut rope = od.doc.rope.clone();
            if od.doc.version != j.version || lsp::apply_text_edits(&mut rope, &e) { Ok(rope.to_string()) } else { Err("overlapping edits".into()) }
        });
        self.step_text(id, r);
    }

    fn step_text(&mut self, id: u64, r: Result<String, String>) {
        let Some(j) = self.steps.jobs.iter_mut().find(|j| j.id == id) else { return };
        let Some(od) = self.docs.iter_mut().find(|d| d.doc.path.as_ref() == Some(&j.path)) else { return self.end_steps(id) };
        if od.doc.version != j.version {
            // Typed on meanwhile: that text wins.
            j.steps.clear();
            if j.report.take().is_some() { self.flash("The file changed meanwhile; try again"); }
            return self.end_steps(id);
        }
        match r {
            Ok(new) => {
                let new = guard(&od.doc.rope.to_string(), new.replace("\r\n", "\n"), &crate::state::options());
                j.changed |= set_text(&mut od.doc, &new);
            }
            Err(e) => {
                if j.report.take().is_some() || j.save { self.flash(e); }
            }
        }
        self.step_on(id);
    }

    fn end_steps(&mut self, id: u64) {
        let Some(i) = self.steps.jobs.iter().position(|j| j.id == id) else { return };
        let j = self.steps.jobs.remove(i);
        if let Some(name) = j.report { self.flash(format!("{name}: {}", if j.changed { "done" } else { "nothing to change" })); }
        if j.changed {
            self.lsp_sync();
            self.rehighlight();
        }
        if j.save && !self.steps.jobs.iter().any(|j| j.save) { self.save_and_upload(); }
    }
}

/// Drains background results; called from the window's notify handler.
pub fn poll(app: &mut App) {
    while let Ok(msg) = app.steps.rx.try_recv() {
        match msg {
            Msg::Text(id, r) => app.step_text(id, r),
            Msg::Late(id) => {
                if let Some(j) = app.steps.jobs.iter_mut().find(|j| j.id == id) {
                    let what = if j.save { "Actions on save took too long; the file is saved without them" } else { "The formatter does not answer" };
                    j.report = None;
                    app.end_steps(id);
                    app.flash(what);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "on_save_tests.rs"]
mod tests;
