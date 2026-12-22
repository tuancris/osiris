//! Native code navigation. Only visible result rows are painted.
use super::super::{
    app::{App, Focus, Hit},
    gfx::R,
    input::Mods,
    panel::{ACTION_TOGGLE_BOOKMARK, Panel},
    tools::Tool,
    ui::TextField,
};
use crate::{
    icons,
    model::{
        highlight,
        lsp::{self, Event},
        nav::{search, todo},
    },
};
use std::{
    any::Any,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub fn create(t: Tool) -> Option<Box<dyn Panel>> {
    match t {
        Tool::Find
        | Tool::Todo
        | Tool::Bookmarks
        | Tool::FindUsages
        | Tool::Structure
        | Tool::Hierarchy
        | Tool::Documentation
        | Tool::Duplicates
        | Tool::InspectionResults => Some(Box::new(Nav { tool: Some(t), ..Default::default() })),
        _ => None,
    }
}
#[derive(Default)]
struct Row {
    path: PathBuf,
    line: usize,
    col: usize,
    utf16: bool,
    match_len: usize,
    label: String,
    suffix: String,
    depth: usize,
    call: Option<serde_json::Value>,
    icon: Option<icons::Icon>,
}
impl Row {
    fn at(path: &Path, line: usize, col: usize, label: impl Into<String>) -> Self {
        Self { path: path.into(), line, col, label: label.into(), ..Default::default() }
    }
    fn server(path: &Path, line: u32, col: u32, label: impl Into<String>) -> Self {
        Self { utf16: true, ..Self::at(path, line as usize, col as usize, label) }
    }
}
fn outline(rows: &mut Vec<Row>, path: &Path, items: &[lsp::Symbol], depth: usize) {
    for s in items {
        rows.push(Row { depth, suffix: s.detail.clone(), icon: Some(crate::win::search::structure::icon(s.kind)), ..Row::server(path, s.line, s.col, &s.name) });
        outline(rows, path, &s.children, depth + 1);
    }
}
struct Analysis {
    cancel: ide_core::CancellationToken,
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<ide_analysis::DuplicatesReport>,
}
impl Drop for Analysis {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.cancel.cancel();
    }
}
fn analyse(
    root: &Path,
    overlay: &HashMap<PathBuf, String>,
    stop: &AtomicBool,
    cancel: &ide_core::CancellationToken,
) -> ide_analysis::DuplicatesReport {
    let files = parking_lot::Mutex::new(Vec::new());
    search::walk(root, root, stop, &|p, r| {
        files.lock().push(ide_analysis::SourceFile { path: p.into(), rel_path: r.into() })
    });
    let languages = highlight::languages();
    let load = |p: &Path| Some((languages.detect(p, None), overlay.get(p).cloned().or_else(|| search::read_text(p))?));
    ide_analysis::find_duplicates(&languages.syntax, &files.into_inner(), &load, &Default::default(), cancel)
}
#[derive(Default)]
pub(crate) struct Nav {
    tool: Option<Tool>,
    rows: Vec<Row>,
    status: String,
    scroll: f32,
    selected: usize,
    fields: [TextField; 2],
    field: usize,
    options: [bool; 3],
    scope: search::Query,
    preset: Option<search::Query>,
    results: Option<search::Session>,
    todos: Option<todo::Scan>,
    analysis: Option<Analysis>,
    source: Option<PathBuf>,
    token: u64,
    loaded: bool,
    /// Structure: document version of the rows, and the one of the last frame.
    shown: Option<u64>,
    seen: u64,
}
fn buffers(a: &App) -> HashMap<PathBuf, String> {
    a.docs
        .iter()
        .filter(|d| d.doc.dirty())
        .filter_map(|d| Some((d.doc.path.clone()?, d.doc.rope.to_string())))
        .collect()
}
fn mark_key(root: &Path) -> String {
    format!("bookmarks.{}", root.to_string_lossy().replace('%', "%25").replace('=', "%3D"))
}
fn rel(a: &App, p: &Path) -> String {
    search::rel_path(a.project.as_deref().unwrap_or(Path::new("")), p)
}
impl Nav {
    /// Shows the results of a Find in Files query when the tool window opens.
    pub(crate) fn preset(&mut self, q: search::Query) {
        self.fields = [TextField::new(&q.pattern).placeholder("Find in Files"), TextField::new(&q.mask).placeholder("File mask")];
        self.options = [q.case_sensitive, q.whole_word, q.regex];
        self.preset = Some(q);
    }
    fn find_query(&self) -> search::Query {
        let mut q = self.scope.clone();
        q.pattern.clone_from(&self.fields[0].text);
        q.mask.clone_from(&self.fields[1].text);
        [q.case_sensitive, q.whole_word, q.regex] = self.options;
        q
    }
    fn marks(&mut self, a: &mut App) {
        let Some(root) = &a.project else { return };
        if !self.loaded {
            a.ide.bookmarks =
                crate::state::get(&mark_key(root)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            self.loaded = true;
        }
        self.rows.clear();
        for (p, lines) in &a.ide.bookmarks {
            for &l in lines {
                self.rows.push(Row::at(p, l, 0, format!("{}:{}", rel(a, p), l + 1)));
            }
        }
        self.rows.sort_by(|x, y| (&x.path, x.line).cmp(&(&y.path, y.line)));
        self.status = "No bookmarks   ·   F11".into();
    }
    fn refresh(&mut self, a: &mut App) {
        self.rows.clear();
        self.scroll = 0.;
        self.selected = 0;
        let Some(root) = a.project.clone() else {
            self.status = "Open a project".into();
            return;
        };
        self.status = "Loading…".into();
        match self.tool.unwrap() {
            Tool::Bookmarks => self.marks(a),
            Tool::Find => {
                self.results = None;
                if self.fields[0].text.is_empty() {
                    self.status = "No search results".into();
                    return;
                }
                let q = self.find_query();
                match search::Session::start(&root, q, buffers(a), a.notify()) {
                    Ok(s) => self.results = Some(s),
                    Err(e) => self.status = e,
                }
            }
            Tool::Todo => self.todos = Some(todo::Scan::start(&root, a.notify())),
            Tool::InspectionResults => {
                for (p, ds) in &a.ide.diags {
                    if !p.starts_with(&root) {
                        continue;
                    }
                    for d in ds {
                        self.rows.push(Row {
                            suffix: format!("{}:{}", rel(a, p), d.line + 1),
                            ..Row::server(p, d.line, d.col, d.message.lines().next().unwrap_or(""))
                        });
                    }
                }
                self.rows.sort_by(|x, y| (&x.path, x.line).cmp(&(&y.path, y.line)));
                self.status = "No diagnostics in analysed files".into();
            }
            Tool::Duplicates => {
                self.analysis = None;
                let cancel = ide_core::CancellationToken::new();
                let c = cancel.clone();
                let stop = Arc::new(AtomicBool::new(false));
                let s = stop.clone();
                let (tx, rx) = mpsc::channel();
                let notify = a.notify();
                let overlay = buffers(a);
                std::thread::spawn(move || {
                    let report = analyse(&root, &overlay, &s, &c);
                    let _ = tx.send(report);
                    notify();
                });
                self.analysis = Some(Analysis { cancel, stop, rx });
            }
            Tool::Structure => {
                self.source = a.doc().and_then(|d| d.doc.path.clone());
                self.shown = None;
                if let Some(d) = a.doc().filter(|d| d.page.is_none() && d.doc.rope.len_bytes() <= 4 * 1024 * 1024) {
                    self.shown = Some(d.doc.version);
                    if let Some(path) = &d.doc.path {
                        outline(&mut self.rows, path, &crate::model::outline::symbols(path, &d.doc.rope.to_string()), 0);
                    }
                }
                // A server only fills in for languages without a grammar.
                if self.rows.is_empty() && a.lsp_document_symbols().is_none() {
                    self.status = if a.doc().is_some() { "No symbols" } else { "No structure" }.into()
                }
            }
            Tool::Documentation => {
                if !a.lsp_hover_doc() {
                    self.status = "No language server".into()
                }
            }
            Tool::Hierarchy => {
                if let Err(e) = a.lsp_prepare_call_hierarchy() {
                    self.status = e
                }
            }
            Tool::FindUsages => {
                if a.doc().is_some() {
                    if !a.find_usages() {
                        self.status = "No language server for this file".into()
                    }
                } else {
                    self.status = "Open a file and select a symbol".into()
                }
            }
            _ => {}
        }
    }
    fn open(&mut self, a: &mut App, i: usize) {
        let Some(r) = self.rows.get(i) else { return };
        self.selected = i;
        if r.path.as_os_str().is_empty() {
            return;
        }
        if self.tool == Some(Tool::Bookmarks) && r.path.is_dir() {
            if let Some(t)=a.tree.as_mut(){t.reveal(&r.path);}
            a.refresh_rows();
            if let Some(i)=a.rows.iter().position(|item|item.path==r.path){
                a.select_tree_row(i,false); a.show_tool(Tool::Project); a.scroll_tree_to_sel();
            }
            return;
        }
        a.goto(&r.path, r.line, if r.utf16 { 0 } else { r.col });
        if r.match_len > 0 && let Some(d) = a.doc_mut().filter(|d| d.doc.path.as_ref() == Some(&r.path)) {
            d.doc.caret = (d.doc.anchor + r.match_len).min(d.doc.rope.len_chars());
        }
        if r.utf16 {
            if let Some(d) = a.doc_mut().filter(|d| d.doc.path.as_ref() == Some(&r.path)) {
                let p = lsp::from_lsp(&d.doc.rope, r.line as u32, r.col as u32);
                d.doc.caret = p;
                d.doc.anchor = p;
            }
        }
        a.ensure_caret_visible();
        if let Some(raw) = &r.call {
            self.token += 1;
            if a.lsp_incoming_calls(&r.path, raw.clone(), self.token) {
                self.rows.truncate(i + 1);
            }
        }
    }
}
impl Panel for Nav {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn opened(&mut self, a: &mut App) {
        if self.tool == Some(Tool::Find) {
            self.scope = self.preset.take().unwrap_or_else(|| search::Query {
                files: a.find_scope.take(),
                excluded: a.excluded_dirs(),
                ..Default::default()
            });
            self.field = 0;
            if self.fields[0].text.is_empty() {
                self.fields[0] = TextField::new("").placeholder("Find in Files");
            }
            if self.fields[1].text.is_empty() {
                self.fields[1] = TextField::new("").placeholder("File mask");
            }
            self.fields[0].anchor = 0;
            self.fields[0].caret = self.fields[0].text.len();
        }
        if self.tool == Some(Tool::FindUsages) && a.ide.nav_events.iter().any(|e| matches!(e, Event::Locations { .. }))
        {
            return;
        }
        self.refresh(a)
    }
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        let mut v = vec![(1, icons::REFRESH, "Refresh")];
        if self.tool == Some(Tool::Bookmarks) {
            v.push((ACTION_TOGGLE_BOOKMARK, icons::ADD, "Toggle Bookmark (F11)"))
        }
        if self.analysis.is_some()
            || self.results.as_ref().is_some_and(|s| !s.done)
            || self.todos.as_ref().is_some_and(|s| !s.done)
        {
            v.push((2, icons::STOP, "Stop"))
        }
        v
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            1 => self.refresh(a),
            2 => {
                self.analysis = None;
                self.results = None;
                self.todos = None;
                self.status = "Stopped".into()
            }
            ACTION_TOGGLE_BOOKMARK => {
                self.marks(a);
                let Some(d) = a.doc() else { return };
                let Some(path) = d.doc.path.clone() else { return };
                let l = d.doc.rope.char_to_line(d.doc.caret);
                let lines = a.ide.bookmarks.entry(path).or_default();
                if !lines.insert(l) {
                    lines.remove(&l);
                }
                a.ide.bookmarks.retain(|_, ls| !ls.is_empty());
                if let Some(root) = &a.project {
                    if let Ok(s) = serde_json::to_string(&a.ide.bookmarks) {
                        crate::state::set(&mark_key(root), &s)
                    }
                }
                self.marks(a)
            }
            _ => {}
        }
    }
    fn subtitle(&self, _: &App) -> String {
        if let Some(s) = &self.results {
            return format!(
                "{}  {}",
                s.summary(),
                match (&self.scope.dir, &self.scope.files, self.scope.tests) {
                    (Some(dir), _, _) => dir.display().to_string(),
                    (_, Some(files), _) => format!("{} scoped files", files.len()),
                    (_, _, 1) => "Production files".into(),
                    (_, _, 2) => "Test files".into(),
                    _ => String::new(),
                }
            );
        }
        if self.rows.is_empty() { String::new() } else { self.rows.len().to_string() }
    }

    fn poll(&mut self, a: &mut App) {
        let tool = self.tool.unwrap();
        if tool == Tool::Bookmarks && !self.loaded {
            self.marks(a)
        }
        if let Some(s) = &mut self.results {
            if s.poll() {
                self.rows.clear();
                for f in &s.files {
                    for l in &f.lines {
                        self.rows.push(Row {
                            suffix: format!("{}:{}", f.rel, l.line + 1),
                            match_len: l.match_len,
                            ..Row::at(&f.path, l.line, l.col, l.text.trim())
                        });
                    }
                }
                self.status = if s.done { "No search results" } else { "Searching…" }.into();
            }
        }
        if let Some(s) = &mut self.todos {
            if s.poll() && s.done {
                if let Some(root) = &a.project {
                    for (p, text) in buffers(a) {
                        if p.starts_with(root) {
                            s.update_file(root, &p, &text)
                        }
                    }
                }
                self.rows.clear();
                for f in &s.files {
                    for l in &f.items {
                        self.rows.push(Row {
                            suffix: format!("{}:{}", f.rel, l.line + 1),
                            ..Row::at(&f.path, l.line, l.col, &l.text)
                        });
                    }
                }
                self.status = "No TODO items".into();
            }
        }
        if let Some(job) = &self.analysis {
            match job.rx.try_recv() {
                Ok(report) => {
                    self.analysis = None;
                    self.status = "No duplicates found".into();
                    for (i, g) in report.groups.iter().enumerate() {
                        for f in &g.fragments {
                            let p = a.project.clone().unwrap_or_default().join(&f.rel_path);
                            self.rows.push(Row {
                                suffix: format!("{}:{}", f.rel_path, f.range.start.line + 1),
                                ..Row::server(
                                    &p,
                                    f.range.start.line,
                                    f.range.start.col,
                                    format!("#{}   {} tokens   {} lines", i + 1, g.tokens, g.lines),
                                )
                            });
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.analysis = None;
                    self.status = "Analysis failed".into()
                }
                _ => {}
            }
        }
        let mut prepare = None;
        for e in &a.ide.nav_events {
            match (tool, e) {
                (Tool::FindUsages, Event::Locations { kind: lsp::LocKind::References, items }) => {
                    self.rows.clear();
                    self.scroll = 0.;
                    self.selected = 0;
                    self.status = "No usages found".into();
                    for l in items {
                        self.rows.push(Row::server(
                            &l.path,
                            l.line,
                            l.col,
                            format!("{}:{}:{}", rel(a, &l.path), l.line + 1, l.col + 1),
                        ))
                    }
                }
                (Tool::Structure, Event::Symbols { path, items }) if self.source.as_ref() == Some(path) => {
                    self.rows.clear();
                    outline(&mut self.rows, path, items, 0);
                    self.status = "No symbols".into();
                }
                (Tool::Documentation, Event::HoverDoc { lines, .. }) => {
                    self.rows = lines.iter().map(|(_, l)| Row { label: l.clone(), ..Default::default() }).collect();
                    self.status = "No documentation found".into();
                }
                (Tool::Hierarchy, Event::CallItems { token, items }) if *token == 0 || *token == self.token => {
                    if *token == 0 {
                        self.rows.clear();
                        prepare = items.first().map(|i| (i.path.clone(), i.raw.clone()));
                    }
                    let depth = if *token == 0 { 0 } else { self.rows.last().map_or(0, |r| r.depth + 1) };
                    for i in items {
                        let (l, c) = i.call.unwrap_or((i.line, i.col));
                        self.rows.push(Row {
                            depth,
                            call: Some(i.raw.clone()),
                            suffix: format!("{}:{}", rel(a, &i.path), l + 1),
                            ..Row::server(&i.path, l, c, &i.name)
                        });
                    }
                    self.status = "No call hierarchy found".into();
                }
                (_, Event::NavError { what, message, .. })
                    if (tool == Tool::Hierarchy && what.to_ascii_lowercase().contains("call"))
                        || (tool == Tool::Structure && what.ends_with("documentSymbol")) =>
                {
                    self.status = message.clone()
                }
                _ => {}
            }
        }
        if let Some((path, raw)) = prepare {
            self.token += 1;
            a.lsp_incoming_calls(&path, raw, self.token);
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, mut b: R) {
        if t == Tool::Structure && self.source != a.doc().and_then(|d| d.doc.path.clone()) {
            self.refresh(a)
        }
        // After an edit the outline follows once the text stood still for a frame.
        if t == Tool::Structure && let Some(v) = a.doc().map(|d| d.doc.version) {
            if self.shown.is_some_and(|s| s != v) && self.seen == v {
                let (sel, scroll) = (self.selected, self.scroll);
                self.refresh(a);
                (self.selected, self.scroll) = (sel.min(self.rows.len().saturating_sub(1)), scroll);
            }
            self.seen = v;
        }
        let hit = |id| Hit::Panel(t, id);
        if t == Tool::Find {
            let w = (b.w - 98.).max(80.);
            let focused = matches!(a.focus, Focus::Panel(Tool::Find));
            for i in 0..2 {
                let x = if i == 0 { 0. } else { w * 0.7 };
                let width = if i == 0 { w * 0.7 } else { w * 0.3 };
                a.ui_field(
                    &mut self.fields[i],
                    R::new(b.x + x + 6., b.y + 4., width - 6., 26.),
                    focused && self.field == i,
                    hit(i as u32),
                );
            }
            a.ui_button(
                R::new(b.x + w + 6., b.y + 4., 82., 26.),
                "Find",
                true,
                !self.fields[0].text.is_empty(),
                hit(2),
            );
            let mut x = b.x + 8.;
            for (i, l) in ["Match case", "Words", "Regex"].iter().enumerate() {
                x += a.ui_checkbox(x, b.y + 33., l, self.options[i], hit(i as u32 + 3)) + 10.;
            }
            if self.scope.files.is_some() || self.scope.dir.is_some() || self.scope.tests != 0 {
                a.ui_button(R::new(x, b.y + 33., 120., 24.), "Whole project", false, true, hit(6));
            }
            b.y += 60.;
            b.h = (b.h - 60.).max(0.);
        }
        if self.rows.is_empty() {
            a.ui_empty(b, &self.status, &[]);
            return;
        }
        let height = self.rows.len() as f32 * 24.;
        self.scroll = self.scroll.clamp(0., (height - b.h).max(0.));
        a.gfx.clip(b);
        for i in (self.scroll / 24.) as usize..self.rows.len() {
            let y = b.y + i as f32 * 24. - self.scroll;
            if y >= b.b() {
                break;
            }
            let r = &self.rows[i];
            let rect = R::new(b.x, y, b.w, 24.);
            a.ui_tree_row(
                rect,
                r.depth,
                false,
                false,
                r.icon,
                &r.label,
                &r.suffix,
                self.selected == i && t != Tool::Documentation,
                matches!(a.focus, Focus::Panel(_)),
                hit(100 + i as u32),
            );
        }
        a.gfx.unclip();
        a.ui_vscroll(b, height, self.scroll, None)
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        if id >= 100 {
            self.open(a, (id - 100) as usize);
            return;
        }
        if self.tool != Some(Tool::Find) {
            return;
        }
        match id {
            0 | 1 => {
                self.field = id as usize;
                let r = a.hit_rect(Hit::Panel(Tool::Find, id));
                self.fields[self.field].click(a, r, x, y, false, n);
            }
            2 => self.refresh(a),
            3..=5 => {
                let i = id as usize - 3;
                self.options[i] = !self.options[i];
                self.refresh(a)
            }
            6 => {
                self.scope.files = None;
                self.scope.dir = None;
                self.scope.tests = 0;
                self.scope.excluded = a.excluded_dirs();
                self.refresh(a)
            }
            _ => {}
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        self.tool == Some(Tool::Find) && id < 2
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let find = self.tool == Some(Tool::Find);
        match VIRTUAL_KEY(vk) {
            VK_TAB if find => self.field = 1 - self.field,
            VK_RETURN if find && (self.rows.is_empty() || self.results.as_ref().is_none_or(|s| s.query != self.find_query())) => {
                self.refresh(a)
            }
            VK_RETURN => self.open(a, self.selected),
            VK_DOWN | VK_UP => {
                self.selected = if VIRTUAL_KEY(vk) == VK_UP {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(self.rows.len().saturating_sub(1))
                };
                self.scroll = (self.selected as f32 * 24. - 48.).max(0.);
            }
            _ if find => return self.fields[self.field].key(vk, m, a.hwnd),
            _ => return false,
        }
        true
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        self.tool == Some(Tool::Find) && self.fields[self.field].char(c)
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.scroll = (self.scroll + lines * 24.).max(0.)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn project(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("osiris-nav-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }
    #[test]
    fn real_analysis_unsaved_overlay() {
        let root = project("analysis");
        let source = (0..36).map(|i| format!("value{i} = calculate({i}, {i}+3)\n")).collect::<String>();
        let a = root.join("first.py");
        let b = root.join("second.py");
        std::fs::write(&a, &source).unwrap();
        std::fs::write(&b, "pass\n").unwrap();
        let r = analyse(
            &root,
            &HashMap::from([(b.clone(), source)]),
            &AtomicBool::new(false),
            &ide_core::CancellationToken::new(),
        );
        assert!(r.groups.iter().any(|g| g.fragments.iter().any(|f| f.rel_path == "first.py")
            && g.fragments.iter().any(|f| f.rel_path == "second.py")));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn pinned_query_keeps_directory_and_filters() {
        let mut nav = Nav::default();
        let q = search::Query {
            pattern: "foo".into(),
            mask: "*.rs".into(),
            dir: Some("build/src".into()),
            excluded: vec!["vendor".into()],
            context: 1,
            case_sensitive: true,
            ..Default::default()
        };
        nav.preset(q.clone());
        nav.scope = nav.preset.take().unwrap();
        assert_eq!(nav.find_query(), q);
        nav.fields[0].text = "bar".into();
        assert_eq!(nav.find_query(), search::Query { pattern: "bar".into(), ..q });
    }
    #[test]
    fn character_offsets_and_outline() {
        let s = "x\r\n# 🦀 Việt needle";
        let hit = search::search_text(s, &search::Query::literal("needle").compile().unwrap(), 1);
        assert_eq!((hit[0].line, hit[0].col), (1, 9));
        let rope = ropey::Rope::from_str(s);
        assert_eq!(lsp::from_lsp(&rope, 1, 10), rope.line_to_char(1) + 9);
        assert_ne!(mark_key(Path::new("a=b")), mark_key(Path::new("a%3Db")));
    }
    #[test]
    #[ignore = "requires basedpyright-langserver in PATH"]
    fn python_rename_and_quick_fix() {
        let root = project("lsp-rename");
        let p = root.join("main.py");
        let other = root.join("other.py");
        let src = "def hello(name: str) -> str:\n    return name.upper()\n\nhello('a')\n";
        std::fs::write(&p, src).unwrap();
        std::fs::write(&other, "from main import hello\nhello('b')\n").unwrap();
        let mut server = lsp::Lsp::start(lsp::find_server("python", &root).unwrap(), &root, Arc::new(|| {})).unwrap();
        let rope = ropey::Rope::from_str(src);
        server.did_open(&p, "python", &rope, 1);
        // Rename across files needs the workspace analysed: wait for main.py's first diagnostics.
        let mut analysed = false;
        for _ in 0..1400 {
            analysed |= server.poll().iter().any(|e| matches!(e, Event::Diagnostics { path, .. } if *path == p));
            if analysed {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(analysed);
        server.rename(&p, &rope, 5, "greet");
        server.code_actions(&p, &rope, 0, 3, &[]);
        let (mut renamed, mut actions) = (None, None);
        for _ in 0..1400 {
            for e in server.poll() {
                match e {
                    Event::Edits { files, .. } => renamed = Some(files),
                    Event::CodeActions(a) => actions = Some(a),
                    Event::Message(m) | Event::Exited(m) => panic!("{m}"),
                    _ => {}
                }
            }
            if renamed.is_some() && actions.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let files = renamed.expect("rename answered");
        let mut main = rope.clone();
        let f = files.iter().find(|f| f.path == p).expect("main.py edited");
        assert!(lsp::apply_text_edits(&mut main, &f.edits));
        assert_eq!(main.to_string(), src.replace("hello", "greet"));
        // The closed importer is part of the same WorkspaceEdit.
        assert!(files.iter().any(|f| f.path == other && f.edits.len() == 2), "{files:?}");
        assert!(actions.is_some());
        drop(server);
        for _ in 0..100 {
            if std::fs::remove_dir_all(&root).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    #[test]
    #[ignore = "requires basedpyright-langserver in PATH"]
    fn python_navigation() {
        let root = project("lsp");
        let p = root.join("main.py");
        let src =
            "def hello(name: str) -> str:\n    return name.upper()\n\ndef caller():\n    return hello('Osiris')\n";
        std::fs::write(&p, src).unwrap();
        let mut server = lsp::Lsp::start(lsp::find_server("python", &root).unwrap(), &root, Arc::new(|| {})).unwrap();
        let rope = ropey::Rope::from_str(src);
        server.did_open(&p, "python", &rope, 1);
        server.document_symbols(&p);
        server.hover_doc(&p, &rope, 5);
        server.references(&p, &rope, 5);
        server.prepare_call_hierarchy(&p, &rope, 5);
        let mut seen = [false; 4];
        for _ in 0..1400 {
            for e in server.poll() {
                match e {
                    Event::Symbols { items, .. } => {
                        let mut r = vec![];
                        outline(&mut r, &p, &items, 0);
                        seen[0] = r.iter().any(|s| s.label == "hello");
                    }
                    Event::HoverDoc { lines, .. } => seen[1] = !lines.is_empty(),
                    Event::Locations { items, .. } => seen[2] = items.iter().any(|l| l.line == 4),
                    Event::CallItems { token: 0, items } => {
                        if let Some(i) = items.first() {
                            server.incoming_calls(i.raw.clone(), 1);
                        }
                    }
                    Event::CallItems { token: 1, items } => seen[3] = items.iter().any(|i| i.name == "caller"),
                    Event::NavError { message, .. } | Event::Exited(message) => panic!("{message}"),
                    _ => {}
                }
            }
            if seen.iter().all(|&x| x) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        drop(server);
        // Wire shuts down on a worker. Windows can briefly retain the working directory.
        for _ in 0..100 {
            if std::fs::remove_dir_all(&root).is_ok() {
                assert_eq!(seen, [true; 4]);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(seen, [true; 4]);
    }
}
