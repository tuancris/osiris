//! Rename (Shift+F6), Reformat Code (Ctrl+Alt+L) and the VCS change markers in the gutter.
//!
//! Language servers do the semantic work; edits arrive as an LSP `WorkspaceEdit` and are
//! applied as one undo step per open file, or written straight to disk for closed files.
//! Python servers without a formatter fall back to `ruff format` / `black` from the
//! project's virtual environment or PATH, run without a console window.

use super::app::App;
use super::diff::algo::{self, Ignore};
use crate::model::lsp::{self, FileEdits};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::{Duration, Instant};

const NO_WINDOW: u32 = 0x0800_0000;
/// Files above this size get no gutter markers (diffing them on every keystroke isn't free).
const MARKER_LIMIT: usize = 2 * 1024 * 1024;
/// How long a HEAD revision stays trusted before it's re-read in the background.
const BASE_TTL: Duration = Duration::from_secs(15);

pub const ADDED: u8 = 1;
pub const MODIFIED: u8 = 2;
/// Lines were deleted just above this line.
pub const DELETED: u8 = 3;

enum Msg {
    Base(PathBuf, Option<Arc<str>>),
    Formatted { path: PathBuf, version: u64, result: Result<String, String> },
}

pub struct Refactor {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// HEAD content per file (`None`: untracked or not in a repository) and when it was read.
    bases: HashMap<PathBuf, (Option<Arc<str>>, Instant)>,
    loading: std::collections::HashSet<PathBuf>,
    /// Markers per file for one document version.
    markers: HashMap<PathBuf, (u64, Arc<Vec<u8>>)>,
    /// Caret position on screen from the last paint (anchors the Alt+Enter list).
    pub caret_xy: Option<(f32, f32)>,
    /// Entries of the open Alt+Enter list, with the server that offered them.
    pub(super) actions: Vec<(&'static str, lsp::CodeAction)>,
}

impl Default for Refactor {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, bases: HashMap::new(), loading: Default::default(), markers: HashMap::new(), caret_xy: None, actions: Vec::new() }
    }
}

fn hidden(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use crate::compat::CommandExt;
        cmd.creation_flags(NO_WINDOW);
    }
    cmd.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).stdout(std::process::Stdio::piped())
}

/// `git show HEAD:./name` from the file's folder: no need to know the repository root.
fn head_text(path: &Path) -> Option<Arc<str>> {
    let dir = path.parent()?;
    let name = path.file_name()?.to_str()?;
    let out = hidden(std::process::Command::new("git").arg("-C").arg(dir).args(["show", &format!("HEAD:./{name}")])).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Some(Arc::from(text.replace("\r\n", "\n")))
}

/// Per-line markers for `current` against `base` (both `\n`-separated).
pub fn line_markers(base: &str, current: &str) -> Vec<u8> {
    let a = algo::lines(base);
    let b = algo::lines(current);
    let mut out = vec![0u8; b.len()];
    for c in algo::diff_lines(&a, &b, Ignore::None) {
        if c.r0 == c.r1 {
            if let Some(m) = out.get_mut(c.r0.min(b.len().saturating_sub(1))) {
                if *m == 0 {
                    *m = DELETED;
                }
            }
        } else {
            let kind = if c.l0 == c.l1 { ADDED } else { MODIFIED };
            for m in &mut out[c.r0..c.r1.min(b.len())] {
                *m = kind;
            }
        }
    }
    out
}

/// Line-level edits turning `old` into `new` as char ranges of `old`, so carets outside
/// changed lines keep their place.
pub fn line_edits(old: &str, new: &str) -> Vec<(usize, usize, String)> {
    let a = algo::lines(old);
    let b = algo::lines(new);
    // Char offset where each line of `old` starts, plus the end.
    let mut starts = Vec::with_capacity(a.len() + 1);
    let mut pos = 0;
    for l in &a {
        starts.push(pos);
        pos += l.chars().count() + 1;
    }
    let total = old.chars().count();
    starts.push(total + 1);
    let at = |i: usize| starts[i].min(total);
    let mut out = Vec::new();
    for c in algo::diff_lines(&a, &b, Ignore::None) {
        let mut text: String = b[c.r0..c.r1].iter().map(|l| format!("{l}\n")).collect();
        let (mut s, mut e) = (at(c.l0), at(c.l1));
        if c.l1 == a.len() {
            // The chunk reaches the end of `old`, which has no trailing newline of its own.
            if c.r1 == b.len() {
                text.pop();
            }
            if c.l0 == c.l1 && c.l0 > 0 && !text.is_empty() {
                // Appending after the last line: insert before the virtual end, with a separator.
                s = total;
                e = total;
                text.insert(0, '\n');
                if text.ends_with('\n') {
                    text.pop();
                }
            }
        }
        out.push((s, e.max(s), text));
    }
    out
}

impl Refactor {
    /// The HEAD text of a file, once read.
    pub fn base(&self, path: &Path) -> Option<Arc<str>> {
        self.bases.get(path)?.0.clone()
    }
}

impl App {
    /// Shift+F6: asks for the new name, then sends `textDocument/rename`.
    pub fn rename_dialog(&mut self) {
        let Some(od) = self.doc() else { return };
        let Some((a, b)) = crate::model::editor::search::word_at(&od.doc.rope, od.doc.caret) else {
            self.flash("Place the caret on a symbol to rename");
            return;
        };
        let old = od.doc.rope.slice(a..b).to_string();
        let has_server = od.doc.path.as_deref().and_then(lsp::language_id).is_some();
        if !has_server {
            self.flash("Rename needs a language server for this file");
            return;
        }
        let pos = od.doc.caret;
        let prompt = format!("Rename '{old}' and its usages to:");
        let initial = old.clone();
        self.open_dialog(Box::new(super::dialogs::InputDialog::new("Rename", &prompt, &initial, move |app, name| {
            let name = name.trim().to_owned();
            if name.is_empty() || name == old {
                return;
            }
            app.lsp_sync();
            let mut outcome = Err("No language server for this file".to_owned());
            if let Some(od) = app.docs.get(app.active)
                && let Some(path) = od.doc.path.clone()
                && let Some(lang) = lsp::language_id(&path)
                && let Some(l) = app.ide.lsp.get_mut(lang)
            {
                outcome = if l.supports("renameProvider") == Some(false) {
                    Err(format!("{} can't rename symbols", l.name))
                } else {
                    l.rename(&path, &od.doc.rope, pos.min(od.doc.rope.len_chars()), &name);
                    Ok(())
                };
            }
            if let Err(e) = outcome {
                app.flash(e);
            }
        })));
    }

    /// Ctrl+Alt+L: language server formatting, else ruff/black for Python.
    pub fn reformat(&mut self) {
        self.lsp_sync();
        let Some(od) = self.docs.get(self.active) else { return };
        let Some(path) = od.doc.path.clone() else { return };
        let width = if od.doc.indent == "\t" { 4 } else { od.doc.indent.len().max(1) as u32 };
        let spaces = od.doc.indent != "\t";
        if let Some(lang) = lsp::language_id(&path)
            && let Some(l) = self.ide.lsp.get_mut(lang)
            && l.supports("documentFormattingProvider") == Some(true)
        {
            l.format(&path, width, spaces);
            return;
        }
        if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("py") || e.eq_ignore_ascii_case("pyi")) {
            let text = od.doc.rope.to_string();
            let version = od.doc.version;
            let project = self.project.clone();
            let tx = self.refactor.tx.clone();
            let notify = self.notify();
            std::thread::spawn(move || {
                let result = python_format(project.as_deref(), &path, &text);
                let _ = tx.send(Msg::Formatted { path, version, result });
                notify();
            });
            self.flash("Reformatting…");
        } else {
            self.flash("No formatter available for this file");
        }
    }

    /// Alt+Enter: asks the language server for quick fixes at the caret or selection.
    pub fn request_code_actions(&mut self) {self.filtered_actions("")}
    pub fn filtered_actions(&mut self,id:&'static str) {
        self.lsp_sync();
        let Some(od) = self.docs.get(self.active) else { return };
        let Some(path) = od.doc.path.clone() else { return };
        let Some(lang) = lsp::language_id(&path) else {
            self.flash("No context actions for this file");
            return;
        };
        let (a, b) = od.doc.selection();
        let diags = self.ide.diags.get(&path).cloned().unwrap_or_default();
        match self.ide.lsp.get_mut(lang) {
            Some(l) if l.supports("codeActionProvider") != Some(false) => l.actions_for(&path, &od.doc.rope, a, b, &diags,id),
            Some(l) => {
                let name = l.name;
                self.flash(format!("{name} offers no context actions"));
            }
            None => self.flash("No language server for this file"),
        }
    }

    pub fn show_code_actions(&mut self, items: Vec<lsp::CodeAction>) {
        if items.is_empty() {
            self.flash("No context actions here");
            return;
        }
        let lang = self.doc().and_then(|d| d.doc.path.as_deref()).and_then(lsp::language_id).unwrap_or_default();
        let menu = items
            .iter()
            .enumerate()
            .take(30)
            .map(|(i, a)| super::menu::MenuItem::new(a.title.clone(), super::menu::Action::CodeAction(i)).checked(a.preferred))
            .collect();
        self.refactor.actions = items.into_iter().take(30).map(|a| (lang, a)).collect();
        let (x, y) = self.refactor.caret_xy.map(|(x, y)| (x, y + self.gfx.line_h)).unwrap_or((self.text_x, 120.0));
        self.open_menu(menu, x, y);
    }

    pub fn run_code_action(&mut self, i: usize) {
        let Some((lang, action)) = self.refactor.actions.get(i).cloned() else { return };
        self.refactor.actions.clear();
        if !action.edits.is_empty() {
            self.apply_file_edits(&action.title, action.edits);
        }
        if let Some(cmd) = &action.command
            && let Some(l) = self.ide.lsp.get_mut(lang)
        {
            l.execute_command(cmd);
        }
    }

    /// Applies a WorkspaceEdit: open documents get one undo step each, closed files are rewritten.
    pub fn apply_file_edits(&mut self, label: &str, files: Vec<FileEdits>) {
        let mut changed = 0usize;
        let mut errors = Vec::new();
        for f in files {
            if f.edits.is_empty() {
                continue;
            }
            if let Some(od) = self.docs.iter_mut().find(|d| d.doc.path.as_deref() == Some(f.path.as_path()) && d.page.is_none()) {
                let rope = &od.doc.rope;
                let mut ranges: Vec<(usize, usize, String)> = f
                    .edits
                    .iter()
                    .map(|e| (lsp::from_lsp(rope, e.start.0, e.start.1), lsp::from_lsp(rope, e.end.0, e.end.1), e.text.replace("\r\n", "\n")))
                    .collect();
                ranges.sort_by_key(|r| (r.0, r.1));
                if ranges.iter().any(|r| r.1 < r.0) || ranges.windows(2).any(|w| w[0].1 > w[1].0) {
                    errors.push(format!("{}: overlapping edits", f.path.display()));
                    continue;
                }
                // Skip no-op replacements so formatting an already formatted file isn't a change.
                ranges.retain(|(a, b, t)| od.doc.rope.slice(*a..*b) != t.as_str());
                if ranges.is_empty() {
                    continue;
                }
                od.doc.replace_ranges(&ranges);
                changed += 1;
                continue;
            }
            let history = super::local_history::store();
            history.before_write(&f.path);
            match rewrite_file(&f) {
                Ok(true) => {
                    history.written(&f.path, "Refactoring");
                    changed += 1;
                }
                Ok(false) => {}
                Err(e) => errors.push(format!("{}: {e}", f.path.display())),
            }
        }
        self.sync_open_docs();
        if !errors.is_empty() {
            self.notice(format!("{label} failed for {} file(s)", errors.len()), errors.join("\n"), 2, vec![]);
        } else if changed == 0 {
            self.flash(format!("{label}: nothing to change"));
        } else {
            self.flash(format!("{label}: {changed} file(s) changed"));
        }
    }

    /// Re-sends every open document the language servers know about (edits can touch inactive tabs).
    fn sync_open_docs(&mut self) {
        for od in &self.docs {
            let Some(path) = od.doc.path.as_deref() else { continue };
            let Some(lang) = lsp::language_id(path) else { continue };
            if let Some(l) = self.ide.lsp.get_mut(lang)
                && l.is_open(path)
            {
                l.sync(path, &od.doc.rope, od.doc.version);
            }
        }
    }

    /// Gutter markers for the active document, if it's tracked by Git.
    pub fn vcs_markers(&mut self) -> Option<Arc<Vec<u8>>> {
        let od = self.docs.get(self.active)?;
        if od.page.is_some() || od.doc.rope.len_bytes() > MARKER_LIMIT {
            return None;
        }
        let path = od.doc.path.clone()?;
        let version = od.doc.version;
        let r = &mut self.refactor;
        let stale = r.bases.get(&path).is_none_or(|(_, t)| t.elapsed() > BASE_TTL);
        if stale && !r.loading.contains(&path) && self.project.as_deref().is_some_and(|p| path.starts_with(p)) {
            r.loading.insert(path.clone());
            let tx = r.tx.clone();
            let notify = self.notify();
            let p = path.clone();
            std::thread::spawn(move || {
                let base = head_text(&p);
                let _ = tx.send(Msg::Base(p, base));
                notify();
            });
        }
        let r = &mut self.refactor;
        let base = r.bases.get(&path)?.0.clone()?;
        if let Some((v, m)) = r.markers.get(&path)
            && *v == version
        {
            return Some(m.clone());
        }
        let od = self.docs.get(self.active)?;
        let m = Arc::new(line_markers(&base, &od.doc.rope.to_string()));
        self.refactor.markers.insert(path, (version, m.clone()));
        Some(m)
    }
}

/// Drains background results; called from the window's notify handler.
pub fn poll(app: &mut App) {
    while let Ok(msg) = app.refactor.rx.try_recv() {
        match msg {
            Msg::Base(path, base) => {
                app.refactor.loading.remove(&path);
                let same = app.refactor.bases.get(&path).is_some_and(|(b, _)| *b == base);
                if !same {
                    app.refactor.markers.remove(&path);
                    // Committed or checked out, maybe outside Osiris.
                    super::vcs::blame::stale();
                }
                app.refactor.bases.insert(path, (base, Instant::now()));
            }
            Msg::Formatted { path, version, result } => match result {
                Ok(text) => {
                    let Some(od) = app.docs.iter_mut().find(|d| d.doc.path.as_ref() == Some(&path)) else { continue };
                    if od.doc.version != version {
                        app.flash("The file changed while it was being reformatted; try again");
                        continue;
                    }
                    let old = od.doc.rope.to_string();
                    let edits = line_edits(&old, &text.replace("\r\n", "\n"));
                    if edits.is_empty() {
                        app.flash("Reformat Code: nothing to change");
                    } else {
                        od.doc.replace_ranges(&edits);
                        app.flash("Reformat Code: done");
                        app.lsp_sync();
                    }
                }
                Err(e) => app.flash(e),
            },
        }
    }
}

/// Edits a file that isn't open in the editor, preserving BOM and line endings.
fn rewrite_file(f: &FileEdits) -> Result<bool, String> {
    let raw = std::fs::read(&f.path).map_err(|e| e.to_string())?;
    let text = String::from_utf8(raw).map_err(|_| "not UTF-8".to_owned())?;
    let bom = text.starts_with('\u{feff}');
    let body = if bom { &text[3..] } else { &text[..] };
    let crlf = body.contains("\r\n");
    let mut rope = ropey::Rope::from_str(&body.replace("\r\n", "\n"));
    let edits: Vec<lsp::TextEdit> = f.edits.iter().map(|e| lsp::TextEdit { text: e.text.replace("\r\n", "\n"), ..e.clone() }).collect();
    if !lsp::apply_text_edits(&mut rope, &edits) {
        return Err("overlapping edits".into());
    }
    let mut out = rope.to_string();
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    if bom {
        out.insert(0, '\u{feff}');
    }
    if out == text {
        return Ok(false);
    }
    std::fs::write(&f.path, out).map_err(|e| e.to_string())?;
    Ok(true)
}

/// ruff, then black: project virtualenv first, then PATH.
pub(crate) fn python_format(project: Option<&Path>, path: &Path, text: &str) -> Result<String, String> {
    let mut candidates: Vec<(PathBuf, Vec<String>)> = Vec::new();
    let file = path.to_string_lossy().into_owned();
    for (tool, args) in [("ruff", vec!["format".to_owned(), "--stdin-filename".into(), file.clone(), "-".into()]), ("black", vec!["-q".to_owned(), "--stdin-filename".into(), file.clone(), "-".into()])] {
        if let Some(p) = project {
            for venv in [".venv", "venv", "env"] {
                let exe = p.join(venv).join(if cfg!(windows) { "Scripts" } else { "bin" }).join(if cfg!(windows) { format!("{tool}.exe") } else { tool.to_owned() });
                if exe.is_file() {
                    candidates.push((exe, args.clone()));
                }
            }
        }
        candidates.push((PathBuf::from(tool), args));
    }
    run_format(project,text,candidates,"No Python formatter found (install ruff or black in the project environment)")
}
pub(crate) fn batch_format(project:Option<&Path>,path:&Path,text:&str)->Result<String,String>{
    let file=path.to_string_lossy().to_string();
    let (tool,args)=match path.extension().and_then(|e|e.to_str()){
        Some("py"|"pyi")=>return python_format(project,path,text),
        Some("rs")=>("rustfmt",vec!["--emit".into(),"stdout".into(),"--edition".into(),"2024".into()]),
        Some("go")=>("gofmt",vec![]),
        Some("c"|"cpp"|"h"|"hpp")=>("clang-format",vec![format!("--assume-filename={file}")]),
        _=>("prettier",vec!["--stdin-filepath".into(),file]),
    };
    let mut candidates=vec![(PathBuf::from(tool),args.clone())];
    if tool=="prettier" {
        if let Some(root)=project {
            let js=root.join("node_modules/prettier/bin/prettier.cjs");
            if js.is_file(){candidates.insert(0,("node".into(),vec![js.display().to_string(),args[0].clone(),args[1].clone()]));}
        }
        candidates.push(("prettier.cmd".into(),args));
    }
    let out=run_format(project,text,candidates,&format!("Missing {tool} for {}",path.display()))?;
    Ok(out.replace("\r\n","\n"))
}
fn run_format(project:Option<&Path>,text:&str,candidates:Vec<(PathBuf,Vec<String>)>,missing:&str)->Result<String,String>{
    use std::io::Write;
    for (exe, args) in candidates {
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(&args);
        if let Some(p) = project {
            cmd.current_dir(p);
        }
        hidden(&mut cmd).stdin(std::process::Stdio::piped());
        let Ok(mut child) = cmd.spawn() else { continue };
        let input = text.to_owned();
        let mut stdin = child.stdin.take();
        let writer = std::thread::spawn(move || {
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(input.as_bytes());
            }
        });
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let _ = writer.join();
        let name = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if out.status.success() {
            return String::from_utf8(out.stdout).map_err(|_| format!("{name} returned invalid UTF-8"));
        }
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{name}: {}", err.lines().find(|l| !l.trim().is_empty()).unwrap_or("formatting failed")));
    }
    Err(missing.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires rustfmt and ruff"]
    fn batch_format_stdin(){
        let root=tempfile::tempdir().unwrap();
        for (file,src,expected) in [("demo.rs","fn main(){let x=4;}","let x = 4;"),("demo.py","x=4","x = 4")]{
            let p=root.path().join(file);
            let out=batch_format(Some(root.path()),&p,src).unwrap();
            assert!(out.contains(expected),"{out}");
            assert!(!p.exists());
        }
    }
    fn apply(old: &str, edits: &[(usize, usize, String)]) -> String {
        let mut rope = ropey::Rope::from_str(old);
        for (a, b, t) in edits.iter().rev() {
            rope.remove(*a..*b);
            rope.insert(*a, t);
        }
        rope.to_string()
    }

    #[test]
    fn line_edits_rebuild_the_new_text() {
        let cases = [
            ("a\nb\nc", "a\nB\nc"),
            ("a\nb\nc\n", "a\nc\n"),
            ("a\nb", "a\nb\nc"),
            ("a\nb\n", "a\nb\nc\n"),
            ("x=1\ny=2", "x = 1\ny = 2\n"),
            ("", "hello\n"),
            ("one\n", ""),
            ("é\nü\nß", "é\nü2\nß\nend"),
            ("same\n", "same\n"),
        ];
        for (old, new) in cases {
            let e = line_edits(old, new);
            assert_eq!(apply(old, &e), new, "{old:?} -> {new:?} via {e:?}");
        }
        assert!(line_edits("same\n", "same\n").is_empty());
    }

    #[test]
    fn markers_follow_added_modified_deleted() {
        let m = line_markers("a\nb\nc\nd\n", "a\nB\nc\nnew\n");
        // b → B modified, d deleted and "new" added in its place → modified.
        assert_eq!(m[0], 0);
        assert_eq!(m[1], MODIFIED);
        assert_eq!(m[2], 0);
        assert_eq!(m[3], MODIFIED);
        let m = line_markers("a\nb\nc\n", "a\nc\n");
        assert_eq!(m[1], DELETED);
        let m = line_markers("a\n", "a\nz\n");
        assert_eq!(m[1], ADDED);
    }

    #[test]
    fn workspace_edit_on_closed_file_keeps_crlf_and_bom() {
        let dir = std::env::temp_dir().join(format!("osiris-ren-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("m.py");
        std::fs::write(&p, "\u{feff}def old():\r\n    return old\r\n").unwrap();
        let uri = lsp::path_to_uri(&p);
        let we = serde_json::json!({ "changes": { uri: [
            { "range": { "start": { "line": 1, "character": 11 }, "end": { "line": 1, "character": 14 } }, "newText": "new" },
            { "range": { "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 7 } }, "newText": "new" }
        ] } });
        let files = lsp::parse_workspace_edit(&we);
        assert_eq!(files.len(), 1);
        assert!(rewrite_file(&files[0]).unwrap());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "\u{feff}def new():\r\n    return new\r\n");
        assert!(!rewrite_file(&FileEdits { path: p.clone(), edits: vec![] }).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn code_actions_keep_edits_and_commands() {
        let v = serde_json::json!([
            { "title": "Organize imports", "command": "pyright.organizeimports", "arguments": ["file:///a.py"] },
            { "title": "Disabled", "disabled": { "reason": "no" }, "command": { "command": "x" } },
            { "title": "Add import os", "kind": "quickfix", "isPreferred": true, "edit": { "changes": { "file:///c%3A/a.py": [
                { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "import os\n" } ] } } },
            { "title": "Nothing to do" }
        ]);
        let a = lsp::parse_code_actions(&v);
        assert_eq!(a.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["Add import os", "Organize imports"]);
        assert_eq!(a[0].edits[0].edits[0].text, "import os\n");
        assert_eq!(a[1].command.as_ref().unwrap()["command"], "pyright.organizeimports");
    }

    #[test]
    fn document_changes_form_is_parsed() {
        let we = serde_json::json!({ "documentChanges": [
            { "textDocument": { "uri": "file:///c%3A/x/a.py", "version": 3 }, "edits": [ { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "newText": "b" } ] },
            { "kind": "create", "uri": "file:///c%3A/x/new.py" }
        ] });
        let files = lsp::parse_workspace_edit(&we);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].edits[0].text, "b");
    }
}
