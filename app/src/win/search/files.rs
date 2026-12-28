//! Find in Files (Ctrl+Shift+F) and Replace in Files (Ctrl+Shift+R): the popup with live results,
//! a preview of the selected match and scopes, as in OpenIDEA. The search itself streams from
//! `model::nav::search` on worker threads and is cancelled by the next keystroke or by closing.

use super::super::app::{App, Focus as AppFocus, Hit};
use super::super::local_history;
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::menu::{Action, MenuItem};
use super::super::panel::Dialog;
use super::super::tools::Tool;
use super::super::ui::TextField;
use super::{Inline, LineColors, List, Preview, Shell, alt_only, code_line, field_h, inline_button, mnemonic, no_mods, search_field};
use crate::icons;
use crate::model::nav::search::{self, FileHit, Query, Replacement, Session};
use std::any::Any;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const QUERY: u32 = 1;
const REPLACE: u32 = 2;
const MASK: u32 = 3;
const DIR: u32 = 4;
const MASK_CHECK: u32 = 5;
const MASK_MENU: u32 = 6;
const CONTEXT: u32 = 7;
const PIN: u32 = 8;
const HEADER: u32 = 9;
const H_QUERY: u32 = 10;
const H_REPLACE: u32 = 11;
const CLEAR: u32 = 12;
const NEWLINE: u32 = 13;
const CASE: u32 = 14;
const WORD: u32 = 15;
const REGEX: u32 = 16;
const R_NEWLINE: u32 = 17;
const PRESERVE: u32 = 18;
const SCOPE: u32 = 20;
const DIR_PICK: u32 = 24;
const MODULE: u32 = 25;
const NAMED: u32 = 26;
const OPEN_WINDOW: u32 = 30;
const REPLACE_ALL: u32 = 31;
const REPLACE_ONE: u32 = 32;
const SPLIT: u32 = 33;
const PREVIEW: u32 = 34;
const CLEAR_OPTIONS: u32 = 35;
const AS_REGEX: u32 = 36;
const YES: u32 = 37;
const NO: u32 = 38;
const STOP: u32 = 39;
const DIFF: u32 = 40;
const ROWS: u32 = 1000;
const M_QUERY: u32 = 20_000;
const M_REPLACE: u32 = 21_000;
const M_MASK: u32 = 22_000;
const M_MODULE: u32 = 23_000;
const M_SCOPE: u32 = 24_000;
const M_CONTEXT: u32 = 25_000;

const HISTORY: &str = "find.history";
const REPLACE_HISTORY: &str = "find.replace_history";
const MASK_HISTORY: &str = "find.mask_history";
const OPTIONS: &str = "find.options";
const DEBOUNCE: Duration = Duration::from_millis(150);

const SCOPES: [&str; 7] = ["Project Files", "Project Production Files", "Project Test Files", "Open Files", "Recently Viewed Files", "Recently Changed Files", "Current File"];
const CONTEXTS: [&str; 6] = ["Anywhere", "In Comments", "In String Literals", "Except Comments", "Except String Literals", "Except Comments and String Literals"];
const MANIFESTS: [&str; 12] = [
    "__manifest__.py", "__openerp__.py", "pyproject.toml", "setup.py", "Cargo.toml", "package.json", "pom.xml", "build.gradle", "build.gradle.kts", "go.mod", "composer.json", "pubspec.yaml",
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Query,
    Replace,
    Mask,
    Dir,
}

/// A running Replace All over closed files.
struct Job {
    stop: Arc<AtomicBool>,
    rx: std::sync::mpsc::Receiver<Outcome>,
    seen: Arc<AtomicUsize>,
    /// Already replaced in open editors.
    open: (usize, usize),
}

#[derive(Default)]
struct Outcome {
    matches: usize,
    files: usize,
    skipped: Vec<String>,
    stopped: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct FindInFiles {
    shell: Shell,
    query: TextField,
    replace: Option<TextField>,
    mask: TextField,
    mask_on: bool,
    dir: TextField,
    focus: Field,
    case: bool,
    word: bool,
    regex: bool,
    preserve: bool,
    scope: u8,
    named: u8,
    context: u8,
    modules: Vec<PathBuf>,
    module: PathBuf,
    masks: Vec<String>,
    pin: bool,
    session: Option<Session>,
    /// Results of the previous query, painted until the new ones arrive (no flicker).
    old: Vec<FileHit>,
    rows: Vec<(u32, u32)>,
    keep: Option<(PathBuf, usize)>,
    moved: bool,
    error: Option<String>,
    due: Option<Instant>,
    list: List,
    preview: Preview,
    diff: bool,
    diff_rows: Option<(String, Vec<(u8, usize, String)>)>,
    diff_scroll: f32,
    split: f32,
    splitting: Option<(f32, f32)>,
    colors: LineColors,
    selecting: Option<Field>,
    rects: [R; 4],
    anchors: HashMap<u32, R>,
    confirm: Option<String>,
    job: Option<Job>,
    root: PathBuf,
    closed: bool,
}

/// Open documents with unsaved text, searched instead of the file on disk.
fn overlay(a: &App) -> HashMap<PathBuf, String> {
    a.docs.iter().filter(|d| d.doc.dirty()).filter_map(|d| Some((d.doc.path.clone()?, d.doc.rope.to_string()))).collect()
}

/// Folders with a module or package manifest, the project root first.
fn modules(root: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> =
        files.iter().filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| MANIFESTS.contains(&n))).filter_map(|p| p.parent().map(Path::to_path_buf)).filter(|p| p != root).collect();
    out.sort();
    out.dedup();
    out.insert(0, root.to_path_buf());
    out
}

impl FindInFiles {
    pub fn new(a: &App, replace: bool) -> Option<Self> {
        let root = a.project.clone()?;
        let o: serde_json::Value = crate::state::get(OPTIONS).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let on = |k: &str| o[k].as_bool().unwrap_or(false);
        let selected = a.doc().map(|d| d.doc.selected_text()).filter(|s| !s.is_empty() && s.len() < 2000);
        let last = super::history(HISTORY).into_iter().next();
        let mut query = TextField::new(selected.or(last).unwrap_or_default()).placeholder("Search");
        query.anchor = 0;
        let modules = modules(&root, &a.files.lock());
        let here = a.doc().and_then(|d| d.doc.path.clone());
        let module = here.as_ref().and_then(|p| modules.iter().filter(|m| p.starts_with(m)).max_by_key(|m| m.components().count()).cloned()).unwrap_or_else(|| root.clone());
        let dir = here.as_ref().and_then(|p| p.parent()).filter(|p| p.starts_with(&root)).unwrap_or(&root).display().to_string();
        let mut f = Self {
            shell: Shell::new(a, "find.size", (820.0, 664.0), (560.0, 400.0), 90.0),
            query,
            replace: replace.then(|| TextField::new("").placeholder("Replace")),
            mask: TextField::new(o["mask"].as_str().unwrap_or("")).placeholder(""),
            mask_on: on("mask_on"),
            dir: TextField::new(dir),
            focus: Field::Query,
            case: on("case"),
            word: on("word"),
            regex: on("regex"),
            preserve: on("preserve"),
            scope: 0,
            named: o["named"].as_u64().unwrap_or(0).min(SCOPES.len() as u64 - 1) as u8,
            context: 0,
            modules,
            module,
            masks: Vec::new(),
            pin: false,
            session: None,
            old: Vec::new(),
            rows: Vec::new(),
            keep: None,
            moved: false,
            error: None,
            due: None,
            list: List::default(),
            preview: Preview::default(),
            diff: false,
            diff_rows: None,
            diff_scroll: 0.0,
            split: crate::state::get("find.split").and_then(|s| s.parse().ok()).unwrap_or(0.34f32).clamp(0.12, 0.85),
            splitting: None,
            colors: LineColors::default(),
            selecting: None,
            rects: [R::default(); 4],
            anchors: HashMap::new(),
            confirm: None,
            job: None,
            root,
            closed: false,
        };
        f.run(a);
        Some(f)
    }

    /// Limits the search to a folder (Project view > Find in Files).
    pub fn in_dir(mut self, a: &App, dir: &Path) -> Self {
        self.dir.set(dir.display().to_string());
        self.scope = 2;
        self.run(a);
        self
    }

    fn save_options(&self) {
        let o = serde_json::json!({"case": self.case, "word": self.word, "regex": self.regex, "preserve": self.preserve,
            "mask": self.mask.text, "mask_on": self.mask_on, "named": self.named});
        crate::state::set(OPTIONS, &o.to_string());
    }

    fn build(&self, a: &App) -> Query {
        let mut q = Query::literal(&self.query.text);
        (q.case_sensitive, q.whole_word, q.regex, q.context) = (self.case, self.word, self.regex, self.context);
        if self.mask_on {
            q.mask = self.mask.text.clone();
        }
        q.excluded = a.excluded_dirs();
        match self.scope {
            1 => q.dir = Some(self.module.clone()),
            2 => {
                let d = PathBuf::from(self.dir.text.trim());
                let d = if d.is_absolute() { d } else { self.root.join(d) };
                q.excluded.retain(|e| !d.starts_with(e));
                q.dir = Some(d);
            }
            3 => {
                let open = || a.docs.iter().filter(|d| d.page.is_none()).filter_map(|d| d.doc.path.clone()).collect::<Vec<_>>();
                match self.named {
                    1 | 2 => q.tests = self.named,
                    3 => q.files = Some(open()),
                    4 => {
                        let mut all = open();
                        all.extend(a.closed_tabs.iter().cloned());
                        all.sort();
                        all.dedup();
                        q.files = Some(all);
                    }
                    5 => {
                        let mut all: Vec<PathBuf> = a.git_colors.keys().filter(|p| p.is_file()).cloned().collect();
                        all.sort();
                        q.files = Some(all);
                    }
                    6 => q.files = Some(a.doc().and_then(|d| d.doc.path.clone()).into_iter().collect()),
                    _ => {}
                }
            }
            _ => {}
        }
        q
    }

    /// Starts the search now, dropping (cancelling) the running one.
    fn run(&mut self, a: &App) {
        self.due = None;
        self.error = None;
        if let Some(s) = self.session.take()
            && !s.files.is_empty()
        {
            self.old = s.files.clone();
        }
        if self.query.text.is_empty() {
            self.old.clear();
            self.index();
            self.preview.clear();
            return;
        }
        if self.scope == 2 && !self.build(a).dir.is_some_and(|d| d.is_dir()) {
            self.error = Some("Directory not found".into());
            self.old.clear();
            self.index();
            return;
        }
        match Session::start(&self.root, self.build(a), overlay(a), a.notify()) {
            Ok(s) => self.session = Some(s),
            Err(e) => {
                self.error = Some(e);
                self.old.clear();
            }
        }
        self.index();
    }

    /// Something that affects the results changed: search after a short pause.
    fn changed(&mut self, a: &App) {
        self.moved = false;
        self.keep = None;
        self.due = Some(Instant::now() + DEBOUNCE);
        let notify = a.notify();
        std::thread::spawn(move || {
            std::thread::sleep(DEBOUNCE + Duration::from_millis(5));
            notify();
        });
    }

    fn option_changed(&mut self, a: &App) {
        self.save_options();
        self.moved = false;
        self.keep = None;
        self.run(a);
    }

    fn files(&self) -> &[FileHit] {
        match &self.session {
            Some(s) if !s.files.is_empty() || s.done => &s.files,
            _ => &self.old,
        }
    }

    fn stale(&self) -> bool {
        self.due.is_some() || self.session.as_ref().is_some_and(|s| s.files.is_empty() && !s.done)
    }

    /// Rebuilds the flat rows, keeping the selected match selected while results stream in.
    fn index(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        for (f, file) in self.files().iter().enumerate() {
            rows.extend((0..file.lines.len()).map(|l| (f as u32, l as u32)));
        }
        self.rows = rows;
        let mut sel = if self.moved { self.list.sel.min(self.rows.len().saturating_sub(1)) } else { 0 };
        if self.moved
            && let Some((p, line)) = &self.keep
        {
            let files = self.files();
            if let Some(i) = self.rows.iter().position(|&(f, l)| files[f as usize].lines[l as usize].line == *line && &files[f as usize].path == p) {
                sel = i;
            }
        }
        if sel != self.list.sel {
            self.list.select(sel, self.rows.len());
        }
        if !self.moved {
            self.list.scroll = 0.0;
        }
    }

    fn selected(&self) -> Option<(&FileHit, &search::LineHit)> {
        let &(f, l) = self.rows.get(self.list.sel)?;
        let f = self.files().get(f as usize)?;
        Some((f, f.lines.get(l as usize)?))
    }

    fn picked(&mut self) {
        self.moved = true;
        self.keep = self.selected().map(|(f, l)| (f.path.clone(), l.line));
    }

    fn remember(&self) {
        super::remember(HISTORY, &self.query.text);
        if let Some(r) = &self.replace {
            super::remember(REPLACE_HISTORY, &r.text);
        }
        if self.mask_on {
            super::remember(MASK_HISTORY, &self.mask.text);
        }
    }

    fn open(&mut self, a: &mut App, side: bool) {
        let Some((path, line, col, len)) = self.selected().map(|(f, l)| {
            (f.path.clone(), l.line, l.col, l.ranges.first().map(|r| l.text.get(r.0..r.1).map_or(0, |t| t.chars().count())).unwrap_or(0))
        }) else { return };
        self.remember();
        if side {
            a.open_side(&path);
        }
        a.goto(&path, line, col);
        if let Some(d) = a.doc_mut()
            && d.doc.path.as_ref() == Some(&path)
        {
            d.doc.caret = (d.doc.anchor + len).min(d.doc.rope.len_chars());
        }
        a.ensure_caret_visible();
        if self.pin {
            a.focus = AppFocus::Dialog;
        } else {
            self.closed = true;
        }
    }

    fn open_in_window(&mut self, a: &mut App) {
        if self.query.text.is_empty() || self.error.is_some() {
            return;
        }
        self.remember();
        let q = self.build(a);
        let with = self.replacement().map(|r| r.1);
        self.closed = true;
        super::super::navwin::find::show(a, q, with);
    }

    // -------------------------------------------------------------- replace

    fn replacement(&self) -> Option<(regex::Regex, Replacement)> {
        let re = Query { pattern: self.query.text.clone(), case_sensitive: self.case, whole_word: self.word, regex: self.regex, ..Default::default() }.compile().ok()?;
        let with = self.replace.as_ref()?.text.clone();
        Some((re, Replacement { with, regex: self.regex, preserve_case: self.preserve, context: self.context }))
    }

    /// Whether the results on screen belong to the text in the fields.
    fn ready(&self) -> bool {
        !self.stale() && self.error.is_none() && !self.rows.is_empty() && self.job.is_none()
    }

    /// Replaces the matches on the selected line and moves on to the next result.
    fn replace_one(&mut self, a: &mut App) {
        if !self.ready() {
            return;
        }
        let Some((re, r)) = self.replacement() else { return };
        let Some((path, line)) = self.selected().map(|(f, l)| (f.path.clone(), l.line)) else { return };
        self.remember();
        match replace_file(a, &path, &re, &r, Some(&[line].into())) {
            Ok(0) => a.flash("The file has changed: search again"),
            Ok(_) => {}
            Err(e) => {
                a.notice("Replace failed", format!("{}: {e}", path.display()), 2, vec![]);
                return;
            }
        }
        let grown = r.with.matches('\n').count();
        let &(f, l) = &self.rows[self.list.sel];
        if let Some(s) = self.session.as_mut() {
            let (f, l) = (f as usize, l as usize);
            s.matches = s.matches.saturating_sub(s.files[f].lines[l].ranges.len());
            s.files[f].lines.remove(l);
            for hit in &mut s.files[f].lines[l..] {
                hit.line += grown;
            }
            if s.files[f].lines.is_empty() {
                s.files.remove(f);
            }
        }
        self.moved = true;
        self.keep = None;
        self.index();
        self.preview.reload(a);
        self.diff_rows = None;
    }

    fn ask_replace_all(&mut self, a: &mut App) {
        if !self.ready() {
            return;
        }
        let Some(s) = &self.session else { return };
        if s.files.len() > 1 || s.limit_hit {
            let (n, f) = (s.matches, s.files.len());
            let more = if s.limit_hit { "more than " } else { "" };
            self.confirm = Some(format!(
                "Replace {more}{n} occurrence{} across {f} file{} with “{}”?",
                if n == 1 { "" } else { "s" },
                if f == 1 { "" } else { "s" },
                self.replace.as_ref().map(|r| r.text.chars().take(60).collect::<String>()).unwrap_or_default()
            ));
        } else {
            self.replace_all(a);
        }
    }

    /// Open files change in their editors (undoable); the rest is rewritten on a worker thread,
    /// with the previous text kept in Local History.
    fn replace_all(&mut self, a: &mut App) {
        self.confirm = None;
        let Some((re, r)) = self.replacement() else { return };
        let Some(s) = &self.session else { return };
        self.remember();
        let mut q = self.build(a);
        if !s.limit_hit {
            // Exactly the files listed.
            q.files = Some(s.files.iter().map(|f| f.path.clone()).collect());
        }
        let open: Vec<PathBuf> = a.docs.iter().filter(|d| d.page.is_none()).filter_map(|d| d.doc.path.clone()).collect();
        let mut done = (0, 0);
        let targets = parking_lot::Mutex::new(Vec::new());
        let never = AtomicBool::new(false);
        for p in &open {
            let one = Query { files: Some(vec![p.clone()]), ..q.clone() };
            let covered = q.files.as_ref().map_or_else(|| p.starts_with(q.dir.as_ref().unwrap_or(&self.root)), |f| f.contains(p));
            if covered {
                search::each_file(&self.root, &one, &never, &|p, _| targets.lock().push(p.to_path_buf()));
            }
        }
        for p in targets.into_inner() {
            if let Ok(n @ 1..) = replace_file(a, &p, &re, &r, None) {
                done.0 += n;
                done.1 += 1;
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(AtomicUsize::new(0));
        let history = parking_lot::Mutex::new(local_history::store());
        let (root, notify, cancel, count) = (self.root.clone(), a.notify(), stop.clone(), seen.clone());
        std::thread::spawn(move || {
            let out = parking_lot::Mutex::new(Outcome::default());
            search::each_file(&root, &q, &cancel, &|p, rel| {
                if open.iter().any(|o| o == p) {
                    return;
                }
                match rewrite(&history.lock().clone(), p, &re, &r, None) {
                    Ok(0) => {}
                    Ok(n) => {
                        let mut o = out.lock();
                        o.matches += n;
                        o.files += 1;
                        if count.fetch_add(1, Ordering::Relaxed) % 50 == 49 {
                            notify();
                        }
                    }
                    Err(e) => out.lock().skipped.push(format!("{rel}: {e}")),
                }
            });
            let mut out = out.into_inner();
            out.stopped = cancel.load(Ordering::Relaxed);
            let _ = tx.send(out);
            notify();
        });
        self.job = Some(Job { stop, rx, seen, open: done });
    }

    fn poll_job(&mut self, a: &mut App) {
        let Some(out) = self.job.as_ref().and_then(|j| j.rx.try_recv().ok()) else { return };
        let open = self.job.take().map(|j| j.open).unwrap_or_default();
        let (n, f) = (out.matches + open.0, out.files + open.1);
        let text = format!("{n} occurrence{} replaced in {f} file{}{}", if n == 1 { "" } else { "s" }, if f == 1 { "" } else { "s" }, if out.stopped { " (stopped)" } else { "" });
        if out.skipped.is_empty() {
            a.flash(text);
        } else {
            a.notice(text, out.skipped.iter().take(20).cloned().collect::<Vec<_>>().join("\n"), 1, vec![]);
        }
        a.refresh_tree_keep();
        if self.pin || out.stopped {
            self.run(a);
            self.preview.reload(a);
        } else {
            self.closed = true;
        }
    }

    // ----------------------------------------------------------------- ui

    fn toggle(&mut self, a: &App, id: u32) {
        match id {
            CASE => self.case ^= true,
            WORD => self.word ^= true,
            REGEX => self.regex ^= true,
            PRESERVE => {
                self.preserve ^= true;
                self.diff_rows = None;
                self.save_options();
                return;
            }
            MASK_CHECK => {
                self.mask_on ^= true;
                self.focus = if self.mask_on { Field::Mask } else { Field::Query };
            }
            _ => {}
        }
        self.option_changed(a);
    }

    fn set_scope(&mut self, a: &App, s: u8) {
        self.scope = s;
        self.focus = if s == 2 { Field::Dir } else { Field::Query };
        if s == 2 {
            self.dir.anchor = 0;
            self.dir.caret = self.dir.text.len();
        }
        self.option_changed(a);
    }

    fn field(&mut self) -> &mut TextField {
        match self.focus {
            Field::Replace if self.replace.is_some() => self.replace.as_mut().unwrap(),
            Field::Mask => &mut self.mask,
            Field::Dir => &mut self.dir,
            _ => &mut self.query,
        }
    }

    fn edited(&mut self, a: &App) {
        match self.focus {
            Field::Replace => self.diff_rows = None,
            Field::Mask => {
                self.mask_on = !self.mask.text.trim().is_empty();
                self.save_options();
                self.changed(a)
            }
            _ => self.changed(a),
        }
    }

    fn newline(&mut self, a: &App, replace: bool) {
        self.focus = if replace { Field::Replace } else { Field::Query };
        let f = self.field();
        f.multiline = true;
        f.insert("\n");
        self.edited(a);
    }

    fn history_menu(&mut self, a: &mut App, replace: bool) {
        let (key, base, id) = if replace { (REPLACE_HISTORY, M_REPLACE, H_REPLACE) } else { (HISTORY, M_QUERY, H_QUERY) };
        let items: Vec<MenuItem> = super::history(key).iter().enumerate().map(|(i, s)| MenuItem::new(s.replace('\n', "⏎").chars().take(80).collect::<String>(), Action::Dialog(base + i as u32))).collect();
        let items = if items.is_empty() { vec![MenuItem::new("No recent searches", Action::None).enabled(false)] } else { items };
        let r = self.anchors.get(&id).copied().unwrap_or(self.rects[replace as usize]);
        a.open_menu(items, r.x, r.b() + 4.0);
    }

    fn rel(&self, p: &Path) -> String {
        let r = search::rel_path(&self.root, p);
        if r.is_empty() { self.root.file_name().unwrap_or_default().to_string_lossy().into_owned() } else { r }
    }

    fn step(&mut self, down: bool) {
        self.list.key(if down { VK_DOWN.0 } else { VK_UP.0 }, self.rows.len());
        self.picked();
    }

    fn status(&self) -> String {
        if let Some(j) = &self.job {
            return format!("Replacing… {} files", j.seen.load(Ordering::Relaxed));
        }
        match &self.session {
            Some(s) if !s.files.is_empty() => s.summary(),
            Some(s) if !s.done => "Searching…".into(),
            _ => String::new(),
        }
    }

    fn paint_header(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let bar = R::new(r.x, r.y, r.w, 42.0);
        a.push_hit(bar, Hit::Dialog(HEADER));
        let title = if self.replace.is_some() { "Replace in Files" } else { "Find in Files" };
        a.gfx.text(title, R::new(r.x + 20.0, r.y, 160.0, 42.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        let x = r.x + 20.0 + a.gfx.measure(title, Font::Ui13Bold) + 10.0;
        a.gfx.text(&self.status(), R::new(x, r.y, 220.0, 42.0), Font::Ui12, t.fg_faint, Align::Left);
        let mut right = r.r() - 14.0;
        for (id, ic, on) in [(PIN, icons::PIN, self.pin), (CONTEXT, icons::FILTER, self.context != 0)] {
            right -= 24.0;
            let b = R::new(right, r.y + 9.0, 24.0, 24.0);
            inline_button(a, b, &Inline::new(id, ic, on), Hit::Dialog(id));
            self.anchors.insert(id, b);
            right -= 10.0;
        }
        let mr = R::new(right - 144.0, r.y + 9.0, 144.0, 24.0);
        a.gfx.fill_round(mr, 4.0, t.input_bg);
        let focused = self.focus == Field::Mask;
        a.gfx.stroke_round(mr, 4.0, if focused { t.accent } else { t.tab_border_inactive }, if focused { 2.0 } else { 1.0 });
        self.mask.bare = true;
        let text = R::new(mr.x + 6.0, mr.y, mr.w - 28.0, mr.h);
        a.ui_field(&mut self.mask, text, focused, Hit::Dialog(MASK));
        self.rects[2] = text;
        let b = R::new(mr.r() - 22.0, mr.y, 20.0, 24.0);
        a.gfx.icon(icons::CHEVRON_DOWN, t.dark, b.x + 2.0, b.y + 5.0, 14.0);
        a.push_hit(b, Hit::Dialog(MASK_MENU));
        self.anchors.insert(MASK_MENU, mr);
        let label = "File mask:";
        let lw = a.gfx.measure(label, Font::Ui13);
        let cx = mr.x - 10.0 - lw - 24.0;
        a.ui_checkbox(cx, r.y + 9.0, "", self.mask_on, Hit::Dialog(MASK_CHECK));
        mnemonic(a, "File mas&k:", cx + 24.0, bar, Font::Ui13, t.fg_strong);
        a.push_hit(R::new(cx, r.y + 9.0, lw + 26.0, 24.0), Hit::Dialog(MASK_CHECK));
        a.gfx.fill(R::new(r.x, bar.b(), r.w, 1.0), t.border_popup);
    }

    fn paint_scopes(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let mut x = r.x;
        for (i, l) in ["In &Project", "&Module", "&Directory", "&Scope"].iter().enumerate() {
            let w = a.gfx.measure(&l.replace('&', ""), Font::Ui13);
            let b = R::new(x, r.y, w + 20.0, 22.0);
            let hit = Hit::Dialog(SCOPE + i as u32);
            if self.scope == i as u8 {
                a.gfx.fill_round(b, 5.0, t.toolbar_pressed);
            } else if a.hover_is(hit) {
                a.gfx.fill_round(b, 5.0, t.toolbar_hover);
            }
            mnemonic(a, l, x + 10.0, b, Font::Ui13, t.fg_strong);
            a.push_hit(b, hit);
            x = b.r() + 2.0;
        }
        x += 10.0;
        let c = R::new(x, r.y - 1.0, r.r() - x, 24.0);
        match self.scope {
            1 => {
                let s = self.rel(&self.module);
                a.ui_combo(c, &s, Hit::Dialog(MODULE));
                self.anchors.insert(MODULE, c);
            }
            2 => {
                let focused = self.focus == Field::Dir;
                let f = R::new(c.x, c.y, c.w - 28.0, c.h);
                self.dir.bare = false;
                a.ui_field(&mut self.dir, f, focused, Hit::Dialog(DIR));
                self.rects[3] = f;
                a.ui_icon_button(f.r() + 4.0, c.y, icons::FOLDER, Hit::Dialog(DIR_PICK), true);
            }
            3 => {
                a.ui_combo(c, SCOPES[self.named as usize], Hit::Dialog(NAMED));
                self.anchors.insert(NAMED, c);
            }
            _ => {}
        }
    }

    fn paint_results(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        if self.rows.is_empty() || self.error.is_some() {
            let options: Vec<&str> = [(self.case, "Match case"), (self.word, "Words"), (self.regex, "Regex"), (self.mask_on && !self.mask.text.trim().is_empty(), "File mask"), (self.context != 0, "Context")]
                .iter()
                .filter(|o| o.0)
                .map(|o| o.1)
                .collect();
            if let Some(e) = &self.error {
                a.gfx.text(e, R::new(r.x + 20.0, r.y + r.h / 2.0 - 10.0, r.w - 40.0, 20.0), Font::Ui13, t.danger, Align::Center);
            } else if self.query.text.is_empty() {
                a.ui_empty(r, "Type search query to find in files", &[]);
            } else if self.stale() || self.session.as_ref().is_some_and(|s| !s.done) {
                a.ui_empty(r, "Searching…", &[]);
            } else if !options.is_empty() {
                let text = format!("Nothing found. Search option{} used: {}", if options.len() == 1 { "" } else { "s" }, options.join(", "));
                a.ui_empty(r, &text, &[("Clear options  Alt+Shift+Backspace", Hit::Dialog(CLEAR_OPTIONS))]);
            } else if self.query.text.contains(['*', '|', '\\', '[', '(', '+', '^', '$']) {
                a.ui_empty(r, "Nothing found", &[("Search with Regex", Hit::Dialog(AS_REGEX))]);
            } else {
                a.ui_empty(r, "Nothing found", &[]);
            }
            return;
        }
        let view = R::new(r.x + 7.0, r.y, r.w - 14.0, r.h);
        let n = self.rows.len();
        a.gfx.clip(r);
        let mut colors = std::mem::take(&mut self.colors);
        for (i, row) in self.list.visible(view, 24.0, n) {
            let (fi, li) = self.rows[i];
            let file = &self.files()[fi as usize];
            let hit = &file.lines[li as usize];
            let selected = i == self.list.sel;
            let h = Hit::Dialog(ROWS + i as u32);
            if selected {
                a.gfx.fill_round(row, 4.0, t.tree_selected);
            } else if a.hover_is(h) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            a.push_hit(row, h);
            let num = (hit.line + 1).to_string();
            let nw = a.gfx.measure(&num, Font::Ui13);
            let name = file.name().to_owned();
            let fw = a.gfx.measure(&name, Font::Ui13).min(row.w * 0.4);
            // The first match of a file shows its name bright; the others are dimmed.
            let c = if selected || li == 0 { t.fg_secondary } else { t.fg_muted };
            a.gfx.text(&num, R::new(row.r() - 8.0 - nw - 1.0, row.y, nw + 2.0, row.h), Font::Ui13, if selected { t.fg_strong } else { c }, Align::Right);
            let fx = row.r() - 8.0 - nw - 7.0 - fw;
            a.gfx.text(&name, R::new(fx, row.y, fw + 1.0, row.h), Font::Ui13, if selected { t.fg_strong } else { c }, Align::Left);
            // Code without its indentation.
            let skip = hit.text.len() - hit.text.trim_start().len();
            let text = &hit.text[skip..];
            let marks: Vec<(usize, usize)> = hit.ranges.iter().filter(|m| m.1 > skip).map(|m| (m.0.saturating_sub(skip), m.1 - skip)).collect();
            let clip = R::new(row.x, row.y, (fx - row.x - 12.0).max(0.0), row.h);
            a.gfx.clip(clip);
            code_line(a, text, colors.get(&file.path, text), &marks, row.x + 8.0, row, Font::Code, super::MATCH_BG, Some(super::MATCH_FG));
            a.gfx.unclip();
        }
        self.colors = colors;
        a.gfx.unclip();
        a.ui_vscroll(r, n as f32 * 24.0, self.list.scroll, None);
    }

    /// The preview as a diff of the pending replacement.
    fn paint_diff(&mut self, a: &mut App, r: R, path: &Path) {
        let t = a.theme;
        a.gfx.fill(r, t.island);
        a.push_hit(r, Hit::Dialog(PREVIEW));
        self.preview.poll();
        let Some((re, rep)) = self.replacement() else { return };
        let line = self.preview.line;
        let key = format!("{}|{}|{rep:?}", path.display(), re.as_str());
        if self.diff_rows.as_ref().is_none_or(|d| d.0 != key) {
            let Some(rope) = self.preview.text().filter(|t| t.len_bytes() < 2 * 1024 * 1024) else { return };
            let rows = diff_rows(&rope.to_string(), &search::replace_edits(path, &rope.to_string(), &re, &rep, None));
            self.diff_scroll = -1.0;
            self.diff_rows = Some((key, rows));
        }
        let rows = &self.diff_rows.as_ref().unwrap().1;
        let lh = a.gfx.line_h;
        if self.diff_scroll < 0.0 {
            let at = rows.iter().position(|d| d.0 != 2 && d.1 >= line).unwrap_or(0);
            self.diff_scroll = at as f32 * lh - r.h / 3.0;
        }
        self.diff_scroll = self.diff_scroll.clamp(0.0, (rows.len() as f32 * lh - r.h).max(0.0));
        a.gfx.clip(r);
        let from = (self.diff_scroll / lh) as usize;
        for (i, (kind, n, text)) in rows.iter().enumerate().skip(from).take((r.h / lh) as usize + 2) {
            let row = R::new(r.x, r.y + i as f32 * lh - self.diff_scroll, r.w, lh);
            let bg = match (kind, t.dark) {
                (1, true) => 0x5e2a2aff,
                (1, false) => 0xffd8d8ff,
                (2, true) => 0x294436ff,
                (2, false) => 0xd5f0d5ff,
                _ => 0,
            };
            if bg != 0 {
                a.gfx.fill(row, bg);
            }
            a.gfx.text(&(n + 1).to_string(), R::new(r.x, row.y, 40.0, lh), Font::Code12, t.line_number, Align::Right);
            a.gfx.text(["", "-", "+"][*kind as usize], R::new(r.x + 46.0, row.y, 12.0, lh), Font::Code, t.fg_muted, Align::Left);
            code_line(a, text, &[], &[], r.x + 60.0, row, Font::Code, 0, None);
        }
        a.gfx.unclip();
        let n = rows.len();
        a.ui_vscroll(r, n as f32 * lh, self.diff_scroll, None);
    }
}

/// Lines of `text` with the edited ones doubled: 0 unchanged, 1 removed, 2 added.
fn diff_rows(text: &str, edits: &[(usize, usize, String)]) -> Vec<(u8, usize, String)> {
    let mut out = Vec::new();
    let mut e = edits.iter().peekable();
    let (mut at, mut line, mut new_line) = (0usize, 0usize, 0usize);
    while at <= text.len() {
        let end = |from: usize| text[from..].find('\n').map_or(text.len(), |i| from + i);
        let mut stop = end(at);
        let first = e.peek().is_some_and(|x| x.0 <= stop);
        if !first {
            out.push((0, line, text[at..stop].trim_end_matches('\r').to_owned()));
            line += 1;
            new_line += 1;
        } else {
            let mut mine = Vec::new();
            while let Some(x) = e.next_if(|x| x.0 <= stop) {
                stop = end(x.1.max(at)).max(stop);
                mine.push((x.0 - at, x.1 - at, x.2.clone()));
            }
            let old = &text[at..stop];
            let new = search::apply_edits(old, &mine);
            for l in old.lines() {
                out.push((1, line, l.to_owned()));
                line += 1;
            }
            for l in new.split('\n') {
                out.push((2, new_line, l.trim_end_matches('\r').to_owned()));
                new_line += 1;
            }
        }
        if stop >= text.len() {
            break;
        }
        at = stop + 1;
    }
    out
}

/// Replaces in an open editor (one undo step) or in the file. Returns the number of replacements.
pub(crate) fn replace_file(a: &mut App, path: &Path, re: &regex::Regex, r: &Replacement, line: Option<&std::collections::BTreeSet<usize>>) -> Result<usize, String> {
    let Some(i) = a.docs.iter().position(|d| d.page.is_none() && d.doc.path.as_deref() == Some(path)) else { return rewrite(&local_history::store(), path, re, r, line) };
    let d = &mut a.docs[i];
    let text = d.doc.rope.to_string();
    let edits: Vec<(usize, usize, String)> =
        search::replace_edits(path, &text, re, r, line).into_iter().map(|(b, e, s)| (d.doc.rope.byte_to_char(b), d.doc.rope.byte_to_char(e), s)).collect();
    if !edits.is_empty() {
        d.doc.extra.clear();
        d.doc.replace_ranges(&edits);
        d.hl = crate::model::highlight::Highlights::compute(&d.lang, &d.doc.rope, d.doc.version);
        a.lsp_sync();
    }
    Ok(edits.len())
}

/// Rewrites a closed UTF-8 file, keeping its BOM and line ends and its old text in Local History.
pub(crate) fn rewrite(history: &local_history::Store, path: &Path, re: &regex::Regex, r: &Replacement, line: Option<&std::collections::BTreeSet<usize>>) -> Result<usize, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Ok(0);
    }
    let bom = bytes.starts_with(b"\xEF\xBB\xBF");
    let Ok(text) = std::str::from_utf8(if bom { &bytes[3..] } else { &bytes }) else {
        return if re.is_match(&String::from_utf8_lossy(&bytes)) { Err("not UTF-8, skipped".into()) } else { Ok(0) };
    };
    let edits = search::replace_edits(path, text, re, r, line);
    if edits.is_empty() {
        return Ok(0);
    }
    history.before_write(path);
    let mut out = if bom { b"\xEF\xBB\xBF".to_vec() } else { Vec::new() };
    out.extend(search::apply_edits(text, &edits).into_bytes());
    std::fs::write(path, out).map_err(|e| e.to_string())?;
    history.written(path, "Replace in Files");
    Ok(edits.len())
}

impl Dialog for FindInFiles {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn chromeless(&self) -> bool {
        true
    }
    fn dismiss_outside(&self) -> bool {
        !self.pin && self.job.is_none()
    }
    fn floating(&self) -> Option<R> {
        Some(self.shell.r)
    }
    fn title(&self) -> String {
        "Find in Files".into()
    }
    fn size(&self) -> (f32, f32) {
        (self.shell.r.w, self.shell.r.h)
    }
    fn done(&self) -> bool {
        self.closed
    }

    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        self.paint_header(a, r);
        let wrap = |id| Hit::Dialog(id);
        let mut y = r.y + 49.0;
        let h = field_h(&self.query);
        let fr = R::new(r.x + 9.0, y, r.w - 18.0, h);
        let b = [
            Inline::new(NEWLINE, icons::NEW_LINE, false),
            Inline::new(CASE, icons::MATCH_CASE, self.case),
            Inline::new(WORD, icons::EXACT_WORDS, self.word),
            Inline::new(REGEX, icons::REGEX, self.regex),
        ];
        self.rects[0] = search_field(a, &mut self.query, fr, self.focus == Field::Query, &wrap, QUERY, Some(H_QUERY), Some(CLEAR), &b);
        self.anchors.insert(H_QUERY, R::new(fr.x, fr.y, 24.0, fr.h));
        y += h;
        if let Some(mut f) = self.replace.take() {
            let h = field_h(&f);
            let fr = R::new(r.x + 9.0, y + 3.0, r.w - 18.0, h);
            let b = [Inline::new(R_NEWLINE, icons::NEW_LINE, false), Inline::new(PRESERVE, icons::PRESERVE_CASE, self.preserve)];
            self.rects[1] = search_field(a, &mut f, fr, self.focus == Field::Replace, &wrap, REPLACE, Some(H_REPLACE), None, &b);
            self.anchors.insert(H_REPLACE, R::new(fr.x, fr.y, 24.0, fr.h));
            self.replace = Some(f);
            y += h + 3.0;
        }
        self.paint_scopes(a, R::new(r.x + 20.0, y + 10.0, r.w - 34.0, 22.0));
        y += 41.0;
        let foot = R::new(r.x, r.b() - 47.0, r.w, 47.0);
        let area = foot.y - y;
        let list_h = (area * self.split).clamp(48.0, (area - 90.0).max(48.0));
        self.paint_results(a, R::new(r.x, y, r.w, list_h));
        let sep = y + list_h;
        a.gfx.fill(R::new(r.x, sep, r.w, 1.0), t.border_popup);
        // Preview.
        let head = R::new(r.x, sep + 1.0, r.w, 31.0);
        let body = R::new(r.x + 1.0, head.b(), r.w - 2.0, foot.y - head.b());
        match self.selected().filter(|_| self.error.is_none()).map(|(f, l)| (f.path.clone(), l.line, f.name().to_owned(), f.dir().to_owned())) {
            Some((path, line, name, dir)) => {
                a.gfx.text(&name, R::new(r.x + 20.0, head.y, 400.0, head.h), Font::Ui13, t.fg_strong, Align::Left);
                let x = r.x + 20.0 + a.gfx.measure(&name, Font::Ui13) + 8.0;
                a.gfx.text(&dir, R::new(x, head.y, r.r() - x - 12.0, head.h), Font::Ui13, t.fg_faint, Align::Left);
                self.preview.show(a, &path, line);
                if self.diff && self.replace.is_some() {
                    self.paint_diff(a, body, &path);
                } else {
                    let re = self.replacement_regex();
                    self.preview.paint(a, body, re.as_ref(), Hit::Dialog(PREVIEW));
                }
            }
            None => a.gfx.fill(body, t.island),
        }
        a.push_hit(R::new(r.x, sep - 4.0, r.w, 8.0), Hit::Dialog(SPLIT));
        // Footer.
        a.gfx.fill(R::new(r.x, foot.y, r.w, 1.0), t.border_popup);
        let ready = self.ready();
        let mut x = r.r() - 20.0;
        let by = foot.y + 9.0;
        if self.replace.is_some() {
            let has = self.job.is_none();
            for (label, id, primary, on) in [("Replace", REPLACE_ONE, true, ready), ("Replace All", REPLACE_ALL, false, ready && has)] {
                let w = a.button_w(label);
                x -= w;
                a.ui_button(R::new(x, by, w, 28.0), label, primary, on, Hit::Dialog(id));
                x -= 10.0;
            }
        }
        let w = a.button_w("Open in Find Window");
        x -= w;
        a.ui_button(R::new(x, by, w, 28.0), "Open in Find Window", false, !self.query.text.is_empty(), Hit::Dialog(OPEN_WINDOW));
        a.gfx.text(&crate::win::settings::shortcut_text("Ctrl+Enter"), R::new(x - 90.0, by, 82.0, 28.0), Font::Ui12, t.fg_faint, Align::Right);
        if self.replace.is_some() {
            a.ui_checkbox(r.x + 20.0, by + 2.0, "Preview", self.diff, Hit::Dialog(DIFF));
        }
        // Replace All confirmation or progress, over the footer.
        if let Some(q) = self.confirm.clone() {
            a.gfx.fill(R::new(r.x + 1.0, foot.y, r.w - 2.0, 46.0), t.popup);
            a.gfx.fill(R::new(r.x, foot.y, r.w, 1.0), t.border_popup);
            a.push_hit(foot, Hit::Dialog(HEADER));
            let w = a.button_w("Replace");
            let yes = R::new(r.r() - 20.0 - w, by, w, 28.0);
            let cw = a.button_w("Cancel");
            let no = R::new(yes.x - 10.0 - cw, by, cw, 28.0);
            a.gfx.text(&q, R::new(r.x + 20.0, foot.y, no.x - r.x - 30.0, foot.h), Font::Ui13, t.fg_strong, Align::Left);
            a.ui_button(no, "Cancel", false, true, Hit::Dialog(NO));
            a.ui_button(yes, "Replace", true, true, Hit::Dialog(YES));
        } else if self.job.is_some() {
            a.gfx.fill(R::new(r.x + 1.0, foot.y + 1.0, r.w - 2.0, 45.0), t.popup);
            let w = a.button_w("Stop");
            a.gfx.text(&self.status(), R::new(r.x + 20.0, foot.y, r.w - 140.0, foot.h), Font::Ui13, t.fg_strong, Align::Left);
            a.ui_button(R::new(r.r() - 20.0 - w, by, w, 28.0), "Stop", false, true, Hit::Dialog(STOP));
        }
        self.shell.grip(a, r);
        // Tab and Enter are the popup's own.
        a.dlg.controls.clear();
    }

    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.shell.release();
        self.splitting = None;
        self.selecting = None;
        let shift = super::super::input::mods().shift;
        match id {
            HEADER => self.shell.press(x, y, false),
            super::CORNER => self.shell.press(x, y, true),
            SPLIT => self.splitting = Some((y, self.split)),
            QUERY | REPLACE | MASK | DIR => {
                self.focus = [Field::Query, Field::Replace, Field::Mask, Field::Dir][id as usize - 1];
                self.selecting = Some(self.focus);
                let r = self.rects[id as usize - 1];
                self.field().click(a, r, x, y, shift, clicks);
            }
            CASE | WORD | REGEX | PRESERVE | MASK_CHECK => self.toggle(a, id),
            AS_REGEX => self.toggle(a, REGEX),
            CLEAR => {
                self.query.set("");
                self.focus = Field::Query;
                self.run(a);
            }
            NEWLINE => self.newline(a, false),
            R_NEWLINE => self.newline(a, true),
            H_QUERY => self.history_menu(a, false),
            H_REPLACE => self.history_menu(a, true),
            PIN => self.pin ^= true,
            DIFF => self.diff ^= true,
            CLEAR_OPTIONS => self.clear_options(a),
            20..=23 => self.set_scope(a, (id - SCOPE) as u8),
            DIR_PICK => {
                // The native picker runs a message loop: open it after this event.
                a.pending_action = Some(Action::Cmd("find.pickDirectory"));
            }
            MASK_MENU => {
                let mut all = super::history(MASK_HISTORY);
                for m in ["*.py", "*.xml", "*.js", "*.ts, *.tsx", "*.css, *.scss", "*.json", "*.rs"] {
                    if !all.iter().any(|x| x == m) {
                        all.push(m.into());
                    }
                }
                all.truncate(12);
                self.masks = all.clone();
                let items = all.into_iter().enumerate().map(|(i, m)| MenuItem::new(m, Action::Dialog(M_MASK + i as u32))).collect();
                a.open_menu_below(items, self.anchors[&MASK_MENU]);
            }
            MODULE => {
                let items = self.modules.iter().take(400).enumerate().map(|(i, m)| MenuItem::new(self.rel(m), Action::Dialog(M_MODULE + i as u32)).icon(icons::MODULE).checked(*m == self.module)).collect();
                a.open_menu_below(items, self.anchors[&MODULE]);
            }
            NAMED => {
                let items = SCOPES.iter().enumerate().map(|(i, m)| MenuItem::new(*m, Action::Dialog(M_SCOPE + i as u32)).checked(i as u8 == self.named)).collect();
                a.open_menu_below(items, self.anchors[&NAMED]);
            }
            CONTEXT => {
                let items = CONTEXTS.iter().enumerate().map(|(i, m)| MenuItem::new(*m, Action::Dialog(M_CONTEXT + i as u32)).checked(i as u8 == self.context)).collect();
                a.open_menu_below(items, self.anchors[&CONTEXT]);
            }
            OPEN_WINDOW => self.open_in_window(a),
            REPLACE_ONE => self.replace_one(a),
            REPLACE_ALL => self.ask_replace_all(a),
            YES => self.replace_all(a),
            NO => self.confirm = None,
            STOP => {
                if let Some(j) = &self.job {
                    j.stop.store(true, Ordering::Relaxed);
                }
            }
            PREVIEW if clicks == 2 && !self.diff => {
                if let Some(path) = self.selected().map(|s| s.0.path.clone()) {
                    let line = self.preview.line_at(a, y);
                    self.remember();
                    a.goto(&path, line, 0);
                    a.ensure_caret_visible();
                    self.closed = !self.pin;
                }
            }
            ROWS..M_QUERY => {
                self.list.select((id - ROWS) as usize, self.rows.len());
                self.picked();
                if clicks == 2 {
                    self.open(a, false);
                }
            }
            _ => {}
        }
    }

    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            M_QUERY..M_REPLACE => {
                if let Some(s) = super::history(HISTORY).into_iter().nth((id - M_QUERY) as usize) {
                    self.query.set(s);
                    self.focus = Field::Query;
                    self.option_changed(a);
                }
            }
            M_REPLACE..M_MASK => {
                if let (Some(s), Some(f)) = (super::history(REPLACE_HISTORY).into_iter().nth((id - M_REPLACE) as usize), self.replace.as_mut()) {
                    f.set(s);
                    self.focus = Field::Replace;
                    self.diff_rows = None;
                }
            }
            M_MASK..M_MODULE => {
                if let Some(m) = self.masks.get((id - M_MASK) as usize).cloned() {
                    self.mask.set(m);
                    self.mask_on = true;
                    self.option_changed(a);
                }
            }
            M_MODULE..M_SCOPE => {
                if let Some(m) = self.modules.get((id - M_MODULE) as usize) {
                    self.module = m.clone();
                    self.option_changed(a);
                }
            }
            M_SCOPE..M_CONTEXT => {
                self.named = (id - M_SCOPE) as u8;
                self.option_changed(a);
            }
            _ if id >= M_CONTEXT => {
                self.context = (id - M_CONTEXT) as u8;
                self.option_changed(a);
            }
            _ => {}
        }
    }

    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        if self.shell.drag(a, x, y) {
            return;
        }
        if let Some((y0, s0)) = self.splitting {
            let area = (self.shell.r.h - 47.0 - 49.0 - 71.0).max(100.0);
            self.split = (s0 + (y - y0) / area).clamp(0.12, 0.85);
            crate::state::set("find.split", &format!("{:.3}", self.split));
            return;
        }
        if let Some(f) = self.selecting {
            self.focus = f;
            let r = self.rects[match f { Field::Query => 0, Field::Replace => 1, Field::Mask => 2, Field::Dir => 3 }];
            self.field().click(a, r, x, y, true, 1);
        }
    }

    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if self.confirm.is_some() {
            match key {
                VK_RETURN => self.replace_all(a),
                VK_ESCAPE => self.confirm = None,
                _ => {}
            }
            return true;
        }
        if self.job.is_some() {
            if key == VK_ESCAPE {
                self.job.as_ref().unwrap().stop.store(true, Ordering::Relaxed);
            }
            return true;
        }
        let n = self.rows.len();
        match key {
            VK_C if alt_only(m) => self.toggle(a, CASE),
            VK_W if alt_only(m) => self.toggle(a, WORD),
            VK_X if alt_only(m) => self.toggle(a, REGEX),
            VK_E if alt_only(m) && self.replace.is_some() => self.toggle(a, PRESERVE),
            VK_K if alt_only(m) => self.toggle(a, MASK_CHECK),
            VK_P if alt_only(m) => self.set_scope(a, 0),
            VK_M if alt_only(m) => self.set_scope(a, 1),
            VK_D if alt_only(m) => self.set_scope(a, 2),
            VK_S if alt_only(m) => self.set_scope(a, 3),
            VK_A if alt_only(m) && self.replace.is_some() => self.ask_replace_all(a),
            VK_DOWN if alt_only(m) => {
                let replace = self.focus == Field::Replace;
                self.history_menu(a, replace)
            }
            VK_BACK if m.alt && m.shift => self.clear_options(a),
            VK_F if m.ctrl && m.shift => {
                self.replace = None;
                self.focus = Field::Query;
            }
            VK_R if m.ctrl && m.shift => {
                self.replace.get_or_insert_with(|| TextField::new("").placeholder("Replace"));
                self.focus = Field::Replace;
            }
            VK_RETURN if m.ctrl && m.shift => {
                let replace = self.focus == Field::Replace;
                self.newline(a, replace)
            }
            VK_RETURN if m.alt && m.shift && self.replace.is_some() => self.ask_replace_all(a),
            VK_RETURN if m.ctrl => self.open_in_window(a),
            VK_RETURN if m.shift => self.open(a, true),
            VK_RETURN if no_mods(m) => {
                if self.due.is_some() {
                    self.run(a);
                } else if self.replace.is_some() {
                    self.replace_one(a);
                } else {
                    self.open(a, false);
                }
            }
            VK_F4 if no_mods(m) => self.open(a, false),
            VK_F3 => self.step(!m.shift),
            VK_L if m.ctrl => self.step(!m.shift),
            VK_TAB => {
                let order: Vec<Field> = [(true, Field::Query), (self.replace.is_some(), Field::Replace), (self.scope == 2, Field::Dir), (self.mask_on, Field::Mask)].into_iter().filter(|f| f.0).map(|f| f.1).collect();
                let i = order.iter().position(|f| *f == self.focus).unwrap_or(0);
                self.focus = order[(i + if m.shift { order.len() - 1 } else { 1 }) % order.len()];
                let f = self.field();
                f.anchor = 0;
                f.caret = f.text.len();
            }
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT if !m.ctrl && !m.alt => {
                if matches!(key, VK_UP | VK_DOWN) && self.field().multiline && self.field().key(vk, m, a.hwnd) {
                    return true;
                }
                self.list.key(vk, n);
                self.picked();
            }
            VK_ESCAPE => return false,
            _ => {
                let hwnd = a.hwnd;
                let f = self.field();
                let before = f.text.clone();
                if VK_V == key && m.ctrl {
                    f.multiline = true;
                }
                f.key(vk, m, hwnd);
                if f.text != before {
                    self.edited(a);
                }
            }
        }
        true
    }

    fn char(&mut self, a: &mut App, ch: char) -> bool {
        if self.job.is_some() || self.confirm.is_some() {
            return true;
        }
        if self.field().char(ch) {
            self.edited(a);
        }
        true
    }

    fn wheel(&mut self, a: &mut App, _x: f32, y: f32, lines: f32) {
        if y < self.list.view.b() {
            self.list.wheel(lines, self.rows.len());
        } else if self.diff && self.replace.is_some() {
            self.diff_scroll = (self.diff_scroll + lines * a.gfx.line_h).max(0.0);
        } else {
            self.preview.wheel(a, lines);
        }
    }

    fn poll(&mut self, a: &mut App) {
        self.poll_job(a);
        self.preview.poll();
        if self.due.is_some_and(|d| Instant::now() >= d) {
            self.run(a);
        }
        if let Some(s) = self.session.as_mut()
            && s.poll()
        {
            if !s.files.is_empty() || s.done {
                self.old.clear();
            }
            self.index();
        }
    }

    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, QUERY | REPLACE | MASK | DIR)
    }
}

impl FindInFiles {
    fn replacement_regex(&self) -> Option<regex::Regex> {
        if self.query.text.is_empty() {
            return None;
        }
        Query { pattern: self.query.text.clone(), case_sensitive: self.case, whole_word: self.word, regex: self.regex, ..Default::default() }.compile().ok()
    }

    fn clear_options(&mut self, a: &App) {
        (self.case, self.word, self.regex, self.mask_on, self.context) = (false, false, false, false, 0);
        self.option_changed(a);
    }

    #[cfg(test)]
    pub fn test_settled(&self) -> bool {
        self.due.is_none() && self.session.as_ref().is_none_or(|s| s.done)
    }
    #[cfg(test)]
    pub fn test_rows(&self) -> Vec<(PathBuf, usize)> {
        self.rows.iter().map(|&(f, l)| { let f = &self.files()[f as usize]; (f.path.clone(), f.lines[l as usize].line) }).collect()
    }

    pub fn pick(&mut self, a: &App, dir: &Path) {
        self.dir.set(dir.display().to_string());
        self.set_scope(a, 2);
    }
}

impl App {
    /// Ctrl+Shift+F / Ctrl+Shift+R. Folders chosen in the Project view limit the search.
    pub fn open_find_in_files(&mut self, replace: bool) {
        let scope = self.find_scope.take();
        let Some(mut f) = FindInFiles::new(self, replace) else {
            self.flash("Open a project first");
            return;
        };
        if let Some(dir) = scope.as_ref().and_then(|s| s.first()).filter(|d| Some(*d) != self.project.as_ref()) {
            f = f.in_dir(self, dir);
        }
        self.open_dialog(Box::new(f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_of_a_replacement() {
        let text = "a\nfoo foo\nb\n";
        let re = Query::literal("foo").compile().unwrap();
        let r = Replacement { with: "x\ny".into(), ..Default::default() };
        let d = diff_rows(text, &search::replace_edits(Path::new("a.txt"), text, &re, &r, None));
        let shown: Vec<(u8, &str)> = d.iter().map(|d| (d.0, d.2.as_str())).collect();
        assert_eq!(shown, [(0, "a"), (1, "foo foo"), (2, "x"), (2, "y x"), (2, "y"), (0, "b"), (0, "")]);
    }

    #[test]
    fn finds_modules() {
        let root = Path::new("/p");
        let files: Vec<PathBuf> = ["/p/setup.py", "/p/a/__manifest__.py", "/p/a/m.py", "/p/b/c/package.json"].iter().map(PathBuf::from).collect();
        assert_eq!(modules(root, &files), ["/p", "/p/a", "/p/b/c"].map(PathBuf::from));
    }
}
