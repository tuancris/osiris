//! Native code navigation. Only visible result rows are painted.
use super::super::{
    app::{App, Focus, Hit},
    gfx::R,
    input::Mods,
    panel::Panel,
    tools::Tool,
};
use crate::{
    icons,
    model::{
        highlight,
        lsp::{self, Event},
        nav::search,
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
        Tool::Documentation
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
    label: String,
    suffix: String,
}
impl Row {
    fn at(path: &Path, line: usize, col: usize, label: impl Into<String>) -> Self {
        Self { path: path.into(), line, col, label: label.into(), ..Default::default() }
    }
    fn server(path: &Path, line: u32, col: u32, label: impl Into<String>) -> Self {
        Self { utf16: true, ..Self::at(path, line as usize, col as usize, label) }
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
    analysis: Option<Analysis>,
}
fn buffers(a: &App) -> HashMap<PathBuf, String> {
    a.docs
        .iter()
        .filter(|d| d.doc.dirty())
        .filter_map(|d| Some((d.doc.path.clone()?, d.doc.rope.to_string())))
        .collect()
}
fn rel(a: &App, p: &Path) -> String {
    search::rel_path(a.project.as_deref().unwrap_or(Path::new("")), p)
}
impl Nav {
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
            Tool::Documentation => {
                if !a.lsp_hover_doc() {
                    self.status = "No language server".into()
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
        a.goto(&r.path, r.line, if r.utf16 { 0 } else { r.col });
        if r.utf16 {
            if let Some(d) = a.doc_mut().filter(|d| d.doc.path.as_ref() == Some(&r.path)) {
                let p = lsp::from_lsp(&d.doc.rope, r.line as u32, r.col as u32);
                d.doc.caret = p;
                d.doc.anchor = p;
            }
        }
        a.ensure_caret_visible();
    }
}
impl Panel for Nav {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn opened(&mut self, a: &mut App) {
        self.refresh(a)
    }
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        let mut v = vec![(1, icons::REFRESH, "Refresh")];
        if self.analysis.is_some() {
            v.push((2, icons::STOP, "Stop"))
        }
        v
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            1 => self.refresh(a),
            2 => {
                self.analysis = None;
                self.status = "Stopped".into()
            }
            _ => {}
        }
    }
    fn subtitle(&self, _: &App) -> String {
        if self.rows.is_empty() { String::new() } else { self.rows.len().to_string() }
    }

    fn poll(&mut self, a: &mut App) {
        let tool = self.tool.unwrap();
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
        for e in &a.ide.nav_events {
            match (tool, e) {
                (Tool::Documentation, Event::HoverDoc { lines, .. }) => {
                    self.rows = lines.iter().map(|(_, l)| Row { label: l.clone(), ..Default::default() }).collect();
                    self.status = "No documentation found".into();
                }
                _ => {}
            }
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        let hit = |id| Hit::Panel(t, id);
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
                0,
                false,
                false,
                None,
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
    fn click(&mut self, a: &mut App, id: u32, _: f32, _: f32, _: u32) {
        if id >= 100 {
            self.open(a, (id - 100) as usize);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, _: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_RETURN => self.open(a, self.selected),
            VK_DOWN | VK_UP => {
                self.selected = if VIRTUAL_KEY(vk) == VK_UP {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(self.rows.len().saturating_sub(1))
                };
                self.scroll = (self.selected as f32 * 24. - 48.).max(0.);
            }
            _ => return false,
        }
        true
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
    fn character_offsets_and_outline() {
        let s = "x\r\n# 🦀 Việt needle";
        let hit = search::search_text(s, &search::Query::literal("needle").compile().unwrap(), 1);
        assert_eq!((hit[0].line, hit[0].col), (1, 9));
        let rope = ropey::Rope::from_str(s);
        assert_eq!(lsp::from_lsp(&rope, 1, 10), rope.line_to_char(1) + 9);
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
                        seen[0] = items.iter().any(|s| s.name == "hello");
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
