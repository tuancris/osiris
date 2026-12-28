//! The furniture around the editor text, as OpenIDEA and PyCharm draw it: gutter run markers and
//! fold arrows, the right margin, the inspections widget, scrollbar marks, the tab-strip buttons,
//! the status bar items and the branch's incoming/outgoing marker.

use super::app::{App, Focus, Hit, Tool};
use super::gfx::{Align, Font, R};
use super::menu::{Action, MenuItem};
use super::ide::git;
use crate::icons::{self, Icon};
use crate::model::editor::Document;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Gutter columns right of the line numbers: icons, change bar, fold arrows.
pub const ICONS: f32 = 20.0;
pub const BAR: f32 = 4.0;
pub const FOLD: f32 = 16.0;
/// Width kept free at the right of the tab strip for Split and ⋮.
pub const TAB_BUTTONS: f32 = 56.0;

pub const SPLIT: u32 = 1;
pub const TAB_MORE: u32 = 2;
pub const INSPECT: u32 = 3;
pub const PREV: u32 = 4;
pub const NEXT: u32 = 5;
pub const LOCK: u32 = 6;
pub const LSP: u32 = 7;
pub const VIM: u32 = 8;
pub const PYTHON: u32 = 9;

macro_rules! icon {
    ($p:literal) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, ".svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, "_dark.svg"))),
        }
    };
}
const GUTTER_RUN: Icon = icon!("gutter/run");
const LOCKED: Icon = icon!("general/locked");
const SPLIT_ICON: Icon = icon!("general/splitVertically");
const ERROR: Icon = icon!("status/error");
const WARNING: Icon = icon!("status/warning");
const PUSH: Icon = icon!("vcs/changesPush@12x12");
const UPDATE: Icon = icon!("vcs/changesUpdate@12x12");
const UNLOCKED: Icon = Icon {
    light: br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#6c707e" stroke-linecap="round"><rect x="3.5" y="7.5" width="9" height="7" rx="1.5"/><path d="M5.5 7.5V4a2.5 2.5 0 0 1 5 0M8 10v2"/></svg>"##,
    dark: Some(br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#ced0d6" stroke-linecap="round"><rect x="3.5" y="7.5" width="9" height="7" rx="1.5"/><path d="M5.5 7.5V4a2.5 2.5 0 0 1 5 0M8 10v2"/></svg>"##),
};
const BRACES: Icon = Icon {
    light: br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#834df0" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 2.5H5A1.5 1.5 0 0 0 3.500 4v2.300L2 8l1.500 1.700V12A1.500 1.500 0 0 0 5 13.500h1M10 2.500h1A1.500 1.500 0 0 1 12.500 4v2.300L14 8l-1.500 1.700V12a1.500 1.500 0 0 1-1.500 1.500h-1"/></svg>"##,
    dark: Some(br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#a571e6" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 2.5H5A1.5 1.5 0 0 0 3.500 4v2.300L2 8l1.500 1.700V12A1.500 1.500 0 0 0 5 13.500h1M10 2.500h1A1.500 1.500 0 0 1 12.500 4v2.300L14 8l-1.500 1.700V12a1.500 1.500 0 0 1-1.500 1.500h-1"/></svg>"##),
};

// --------------------------------------------------------------- run markers

/// A declaration the gutter can run.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// `if __name__ == "__main__"`, `fn main`, …: runs the file.
    Main,
    /// One test; `args` follow the test runner's own arguments.
    Test { name: String },
    /// Request `index` of an HTTP file.
    Http { index: u32, label: String },
}

fn ident(s: &str) -> String {
    s.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect()
}

/// Runnable declarations of a file as (line, target), from cheap per-line checks.
pub fn targets(path: &Path, lines: impl Iterator<Item = String>) -> Vec<(usize, Target)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let file = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let py_tests = ext == "py" && (file.starts_with("test_") || file.ends_with("_test"));
    if matches!(ext.as_str(), "http" | "rest") {
        let text: String = lines.collect();
        return ide_http::parse::requests(&text).into_iter().map(|r| (r.line as usize, Target::Http { index: r.index, label: super::http::label(&r) })).collect();
    }
    let mut out = Vec::new();
    let (mut class, mut rust_test, mut odoo) = (None::<String>, false, false);
    for (n, line) in lines.enumerate() {
        let s = line.trim_start();
        let top = s.len() == line.len();
        match ext.as_str() {
            "py" => {
                odoo |= top && (s.starts_with("from odoo") || s.starts_with("import odoo"));
                if top && s.starts_with("if __name__") && s.contains("__main__") {
                    out.push((n, Target::Main));
                }
                if top && !s.trim().is_empty() && !s.starts_with(['#', '@', ')']) {
                    class = None;
                }
                // Odoo's own tests need its test runner, not pytest.
                // A unittest class runs whatever its name and file.
                let case = top && s.starts_with("class ") && s.split_once('(').is_some_and(|(_, b)| b.contains("TestCase"));
                if odoo || !(py_tests || case || class.is_some()) {
                    continue;
                }
                if let Some(c) = s.strip_prefix("class ").filter(|c| case || top && c.starts_with("Test")) {
                    let name = ident(c);
                    class = Some(name.clone());
                    out.push((n, Target::Test { name }));
                } else if let Some(f) = s.strip_prefix("async ").unwrap_or(s).strip_prefix("def test").filter(|_| top || class.is_some()) {
                    let f = format!("test{}", ident(f));
                    let name = class.as_ref().map_or(f.clone(), |c| format!("{c}::{f}"));
                    out.push((n, Target::Test { name }));
                }
            }
            "rs" => {
                if s.starts_with("#[") {
                    rust_test |= s.starts_with("#[test]") || s.contains("::test]") || s.contains("::test(");
                    continue;
                }
                let f = s.strip_prefix("pub ").unwrap_or(s);
                let f = f.strip_prefix("async ").unwrap_or(f);
                if let Some(f) = f.strip_prefix("fn ") {
                    let name = ident(f);
                    if rust_test {
                        out.push((n, Target::Test { name }));
                    } else if top && name == "main" {
                        out.push((n, Target::Main));
                    }
                }
                if !s.trim().is_empty() && !s.starts_with("//") {
                    rust_test = false;
                }
            }
            "go" => {
                if top && s.starts_with("func main()") {
                    out.push((n, Target::Main));
                } else if let Some(f) = s.strip_prefix("func Test").filter(|_| top && file.ends_with("_test")) {
                    out.push((n, Target::Test { name: format!("Test{}", ident(f)) }));
                }
            }
            "java" if s.contains("static void main(") => out.push((n, Target::Main)),
            "kt" if top && s.starts_with("fun main(") => out.push((n, Target::Main)),
            "c" | "cc" | "cpp" | "cxx" if top && (s.starts_with("int main(") || s.starts_with("auto main(")) => {
                out.push((n, Target::Main))
            }
            "cs" if s.contains("static void Main(") || s.contains("static async Task Main(") => out.push((n, Target::Main)),
            _ => {}
        }
    }
    out
}

type Targets = Rc<Vec<(usize, Target)>>;

/// Totals of the active file's problems: errors, warnings, weak warnings.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
struct Counts([usize; 3]);

#[derive(Default)]
struct State {
    targets: Option<(PathBuf, u64, Targets)>,
    /// The tab strip last scrolled to this tab, and how far it can scroll.
    shown_tab: Option<(usize, usize)>,
    tab_overflow: f32,
    python: Option<(PathBuf, Instant, String)>,
    readonly: Option<(PathBuf, Instant, bool)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Commits to push and to pull for (project, branch), refreshed off the UI thread.
struct Sync {
    key: (PathBuf, String),
    at: Instant,
    ahead: u32,
    behind: u32,
}
static SYNC: Mutex<Option<Sync>> = Mutex::new(None);

fn parse_counts(s: &str) -> Option<(u32, u32)> {
    let mut it = s.split_whitespace().map(|v| v.parse().ok());
    Some((it.next()??, it.next()??))
}

/// `Python 3.12 (.venv)` for a virtual environment, else the version its folder names.
pub fn interpreter_label(exe: &Path) -> String {
    let home = exe.parent().map(|p| if p.ends_with("Scripts") || p.ends_with("bin") { p.parent().unwrap_or(p) } else { p });
    let Some(home) = home.filter(|h| !h.as_os_str().is_empty()) else { return "Python".into() };
    let name = home.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Ok(cfg) = std::fs::read_to_string(home.join("pyvenv.cfg")) {
        let version = cfg.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            matches!(k.trim(), "version" | "version_info").then(|| v.trim().split('.').take(2).collect::<Vec<_>>().join("."))
        });
        return format!("Python {} ({name})", version.unwrap_or_default()).replace("  ", " ");
    }
    let digits: String = name.chars().filter(|c| c.is_ascii_digit()).collect();
    if name.to_ascii_lowercase().starts_with("python") && digits.len() >= 2 {
        return format!("Python {}.{}", &digits[..1], &digits[1..]);
    }
    "Python".into()
}

impl App {
    /// Runnable declarations of the active file, recomputed after edits.
    fn run_targets(&self) -> Targets {
        let Some(d) = self.doc().map(|d| &d.doc) else { return Rc::default() };
        let Some(path) = d.path.as_ref().filter(|_| d.rope.len_bytes() < 2_000_000 && self.project.is_some()) else {
            return Rc::default();
        };
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if let Some((p, v, t)) = &s.targets
                && p == path
                && *v == d.version
            {
                return t.clone();
            }
            let t: Targets = Rc::new(targets(path, d.rope.lines().map(|l| l.to_string())));
            s.targets = Some((path.clone(), d.version, t.clone()));
            t
        })
    }

    fn target_at(&self, line: usize) -> Option<Target> {
        self.run_targets().iter().find(|t| t.0 == line).map(|t| t.1.clone())
    }

    /// The run arrow and fold arrow of `line`. `gx` is the gutter's right edge.
    pub(super) fn paint_gutter_marks(&self, d: &Document, line: usize, gx: f32, y: f32, breakpoint: bool, hover: bool) {
        let dark = self.theme.dark;
        let lh = self.gfx.line_h;
        if !breakpoint && super::shell::gutter_icon("run") && self.target_at(line).is_some() {
            self.gfx.icon(GUTTER_RUN, dark, gx - FOLD - BAR - ICONS + 3.0, y + (lh - 14.0) / 2.0, 14.0);
        }
        super::panels::database::sql_gutter(self, d, line, gx - FOLD - BAR - ICONS + 3.0, y);
        let folded = d.fold_at(line).is_some();
        let o = &crate::state::options().editor.folding;
        let arrows = hover || o.outline_visibility == ide_core::settings::FoldingOutlineVisibility::Always;
        if o.show_outline && o.show_bottom_arrows && arrows && !folded && line > 0 && d.region_at(line).is_none() && d.region_ends(line) {
            self.gfx.icon(icons::CHEVRON_UP, dark, gx - FOLD + 1.0, y + (lh - 14.0) / 2.0, 14.0);
        }
        if o.show_outline && (folded || arrows && d.region_at(line).is_some_and(|r| r.end > r.start)) {
            let ic = if folded { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN };
            self.gfx.icon(ic, dark, gx - FOLD + 1.0, y + (lh - 14.0) / 2.0, 14.0);
        }
    }

    /// A press in the gutter: fold arrows, run markers, else a breakpoint.
    pub(super) fn click_gutter(&mut self, x: f32, y: f32) {
        self.focus = Focus::Editor;
        let gx = self.text_x - 5.0;
        let Some(line) = self.pos_at(self.text_x, y).and_then(|p| self.doc().map(|d| d.doc.rope.char_to_line(p))) else { return };
        let opt = crate::state::options();
        let o = &opt.editor.folding;
        if x >= gx - FOLD {
            if let Some(od) = self.doc_mut() {
                let at = if od.doc.fold_at(line).is_none() && od.doc.region_at(line).is_none() && o.show_bottom_arrows { od.doc.region_ending(line).map_or(line, |r| r.start) } else { line };
                od.doc.toggle_fold(at);
                od.doc.scroll_line = od.doc.scroll_line.min(od.doc.line_to_row(at) as f32);
            }
        } else if x >= gx - FOLD - BAR - ICONS && super::shell::gutter_icon("run")
            && let Some(t) = self.target_at(line)
        {
            if let Target::Http { index, .. } = t { return super::http::run_index(self, index); }
            let items = self.target_menu(&t, line);
            self.open_menu(items, x, y);
        } else if x >= gx - FOLD - BAR - 2.0 && super::diff::hunk::open_at(self, line) {
        } else if x < gx - FOLD - BAR {
            self.breakpoint_click(line, &super::input::mods(), x, y);
        }
    }

    /// The middle button enables or disables a breakpoint and closes a tab.
    pub(super) fn on_middle_down(&mut self, x: f32, y: f32) -> bool {
        if self.dialog.is_some() || self.menu.is_some() || self.popup.is_some() {
            return false;
        }
        match self.hit_at(x, y) {
            Some(Hit::Tab(i) | Hit::TabClose(i)) => {
                self.close_tab(i);
                true
            }
            Some(Hit::Gutter) if x < self.text_x - 5.0 - FOLD - BAR => {
                let at = self.pos_at(self.text_x, y).and_then(|p| self.doc().and_then(|d| Some((d.doc.path.clone()?, d.doc.rope.char_to_line(p)))));
                if let Some((p, l)) = at {
                    self.track_lines();
                    self.toggle_breakpoint_enabled(&p, l);
                }
                true
            }
            Some(Hit::Panel(t, id)) => self.with_panel(t, |p, app| p.middle(app, id, x, y)).unwrap_or(false),
            _ => false,
        }
    }

    fn target_menu(&self, t: &Target, line: usize) -> Vec<MenuItem> {
        let mut v = match t {
            Target::Main => {
                let n = self.doc().and_then(|d| d.doc.path.as_ref()?.file_stem().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                vec![
                    MenuItem::new(format!("Run '{n}'"), Action::Cmd("run.runContext")).icon(icons::RUN).key("Ctrl+Shift+F10"),
                    MenuItem::new(format!("Debug '{n}'"), Action::Cmd("run.debugContext")).icon(icons::DEBUG),
                ]
            }
            Target::Http { label, .. } => return vec![MenuItem::new(format!("Run '{label}'"), Action::Cmd("http.runRequest")).icon(icons::RUN).key("Ctrl+Enter")],
            Target::Test { name } => {
                vec![MenuItem::new(format!("Run '{}'", name.replace("::", ".")), Action::RunTest(line)).icon(icons::RUN)]
            }
        };
        v.push(MenuItem::sep());
        v.push(MenuItem::new("Modify Run Configuration…", Action::Cmd("run.configs")).icon(icons::EDIT));
        v
    }

    /// Runs the single test declared on `line`.
    pub fn run_test_at(&mut self, line: usize) {
        self.save_all();
        let (Some(project), Some(path), Some(Target::Test { name })) =
            (self.project.clone(), self.doc().and_then(|d| d.doc.path.clone()), self.target_at(line))
        else {
            return;
        };
        let dir = path.parent().unwrap_or(&project).to_path_buf();
        let short = name.rsplit("::").next().unwrap_or(&name).to_owned();
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (prog, args, cwd) = match path.extension().and_then(|e| e.to_str()) {
            Some("py") => {
                let text = self.doc().map(|d| d.doc.rope.to_string()).unwrap_or_default();
                (crate::model::run::python_for(&project), crate::model::tests::python_target(&project, &path, &text, &name), project)
            }
            Some("rs") => ("cargo".into(), s(&["test", &short, "--", "--nocapture"]), dir),
            Some("go") => ("go".into(), s(&["test", "-v", "-run", &format!("^{short}$"), "."]), dir),
            _ => return,
        };
        self.archive_run();
        self.runner.start_opts(short, prog, args, &cwd, &[], true, self.notify());
        self.show_run(Tool::Run);
        self.console_follow = true;
    }

    // ------------------------------------------------------------- editor

    /// The right margin (Code Style › Hard wrap at), behind the text.
    pub(super) fn paint_margin(&self, body: R, text_x: f32, scroll_x: f32) {
        let o = &crate::state::options().editor;
        if !o.appearance.hard_wrap_guides {
            return;
        }
        let columns = std::iter::once(o.code_style.hard_wrap_at).chain(o.code_style.visual_guides.iter().copied());
        for c in columns.filter(|c| *c > 0) {
            let x = (text_x + c as f32 * self.gfx.char_w - scroll_x).round();
            if x > text_x && x < body.r() {
                self.gfx.fill(R::new(x, body.y, 1.0, body.h), self.theme.indent_guide);
            }
        }
    }

    fn problem_counts(&self) -> Counts {
        let mut c = [0; 3];
        if let Some(p) = self.doc().and_then(|d| d.doc.path.as_ref()) {
            for d in self.ide.diags.get(p).into_iter().flatten() {
                c[match d.severity { 1 => 0, 2 => 1, 3 => 2, _ => continue }] += 1;
            }
        }
        Counts(c)
    }

    /// Top-right of the editor: ✓, or problem counts with previous/next arrows.
    pub(super) fn paint_inspections(&mut self, body: R) {
        if self.doc().is_none_or(|d| d.doc.path.is_none()) || body.w < 160.0 {
            return;
        }
        let t = self.theme;
        let Counts(c) = self.problem_counts();
        let shown: Vec<_> = [(0, ERROR), (1, WARNING), (2, WARNING)].into_iter().filter(|(i, _)| c[*i] > 0).collect();
        let text = |n: usize| n.to_string();
        let w = if shown.is_empty() {
            22.0
        } else {
            8.0 + shown.iter().map(|(i, _)| 22.0 + self.gfx.measure(&text(c[*i]), Font::Ui12)).sum::<f32>()
        };
        let nav = if shown.is_empty() { 0.0 } else { 49.0 };
        let r = R::new(body.r() - 21.0 - nav - w, body.y + 4.0, w, 22.0);
        self.gfx.fill_round(R::new(r.x - 1.0, r.y - 1.0, w + nav + 2.0, 24.0), 4.0, t.island);
        self.button_bg(r, Hit::Chrome(INSPECT), 4.0);
        self.hit(r, Hit::Chrome(INSPECT));
        if shown.is_empty() {
            self.gfx.icon(icons::CHECKMARK, t.dark, r.x + 4.0, r.y + 4.0, 14.0);
            return;
        }
        let mut x = r.x + 5.0;
        for (i, ic) in shown {
            let s = text(c[i]);
            let sw = self.gfx.measure(&s, Font::Ui12);
            self.gfx.icon(ic, t.dark, x, r.y + 4.0, 14.0);
            self.gfx.text(&s, R::new(x + 16.0, r.y, sw + 2.0, 22.0), Font::Ui12, t.fg_muted, Align::Left);
            x += 22.0 + sw;
        }
        self.gfx.fill(R::new(r.r() + 1.0, r.y + 3.0, 1.0, 16.0), t.indent_guide);
        for (n, (id, ic)) in [(PREV, icons::CHEVRON_UP), (NEXT, icons::CHEVRON_DOWN)].into_iter().enumerate() {
            let b = R::new(r.r() + 4.0 + n as f32 * 22.0, r.y, 22.0, 22.0);
            self.button_bg(b, Hit::Chrome(id), 4.0);
            self.gfx.icon(ic, t.dark, b.x + 4.0, b.y + 4.0, 14.0);
            self.hit(b, Hit::Chrome(id));
        }
    }

    /// Problems and changed lines along the scrollbar. Clicking there scrolls as before.
    pub(super) fn paint_stripe_marks(&self, body: R, vcs: Option<&[u8]>) {
        let Some(d) = self.doc().map(|d| &d.doc) else { return };
        let t = self.theme;
        // Short files map lines to where they are on screen, long ones to the whole track.
        let rows = d.row_count().max(1) as f32;
        let unit = (body.h / rows).min(self.gfx.line_h);
        let at = |line: usize| body.y + d.line_to_row(line) as f32 * unit;
        if let Some(m) = vcs.filter(|_| crate::state::options().editor.general.highlight_modified_lines_in_scrollbar) {
            let mut i = 0;
            while i < m.len() {
                let (k, a) = (m[i], i);
                while i < m.len() && m[i] == k {
                    i += 1;
                }
                if k == 0 || d.hidden(a) {
                    continue;
                }
                let c = match k {
                    super::refactor::ADDED => super::shell::gutter(t.dark).0,
                    super::refactor::DELETED => if t.dark { 0x868a91ff } else { 0x9fa2a8ff },
                    _ => super::shell::gutter(t.dark).1,
                };
                self.gfx.fill(R::new(body.r() - 4.0, at(a), 3.0, ((i - a) as f32 * unit).max(2.0)), c);
            }
        }
        for &(a, _, write) in self.usages_of(d).into_iter().flatten() {
            let line = d.rope.char_to_line(a);
            if !d.hidden(line) {
                self.gfx.fill(R::new(body.r() - 9.0, at(line) + (unit / 2.0 - 1.0).max(0.0), 8.0, 2.0), super::usages::colors(t.dark, write).1);
            }
        }
        let Some(diags) = d.path.as_ref().and_then(|p| self.ide.diags.get(p)) else { return };
        // Errors last, so they stay visible over warnings on the same pixel.
        for severity in [3, 2, 1] {
            let c = match severity { 1 => t.danger, 2 => t.warning, _ => t.fg_faint };
            for g in diags.iter().filter(|g| g.severity == severity && (g.line as usize) < d.rope.len_lines() && !d.hidden(g.line as usize)) {
                self.gfx.fill(R::new(body.r() - 9.0, at(g.line as usize) + (unit / 2.0 - 1.0).max(0.0), 8.0, 2.0), c);
            }
        }
    }

    fn step_problem(&mut self, next: bool) {
        let Some(d) = self.doc().map(|d| &d.doc) else { return };
        let Some(path) = d.path.clone() else { return };
        let here = d.line_col(d.caret);
        let mut at: Vec<_> = self.ide.diags.get(&path).into_iter().flatten().filter(|g| g.severity < 4).map(|g| (g.line as usize, g.col as usize, g.severity)).collect();
        // Errors first: the others only when there are none.
        if crate::state::options().editor.code_editing.next_error_errors_only && at.iter().any(|g| g.2 == 1) { at.retain(|g| g.2 == 1); }
        let mut at: Vec<_> = at.into_iter().map(|g| (g.0, g.1)).collect();
        at.sort_unstable();
        let to = if next { at.iter().find(|p| **p > here).or(at.first()) } else { at.iter().rev().find(|p| **p < here).or(at.last()) };
        if let Some(&(l, c)) = to {
            self.goto(&path, l, c);
            self.ensure_caret_visible();
        }
    }

    // --------------------------------------------------------------- tabs

    /// Keeps the active tab in view. Returns true when the strip has to be painted again.
    pub(super) fn reveal_tab(&mut self, strip: R, tab: Option<(f32, f32)>, end: f32) -> bool {
        let overflow = (end + self.tab_scroll - strip.r()).max(0.0);
        let key = (self.active, self.docs.len());
        let moved = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.tab_overflow = overflow;
            s.shown_tab.replace(key) != Some(key)
        });
        let old = self.tab_scroll;
        if moved && let Some((a, b)) = tab {
            if b > strip.r() {
                self.tab_scroll += b - strip.r() + 4.0;
            } else if a < strip.x + 4.0 {
                self.tab_scroll -= strip.x + 4.0 - a;
            }
        }
        self.tab_scroll = self.tab_scroll.clamp(0.0, overflow);
        (self.tab_scroll - old).abs() > 0.5
    }

    /// Wheel over the tab strip.
    pub(super) fn scroll_tabs(&mut self, lines: f32) {
        let max = STATE.with(|s| s.borrow().tab_overflow);
        self.tab_scroll = (self.tab_scroll + lines * 40.0).clamp(0.0, max);
    }

    pub(super) fn paint_tab_buttons(&mut self, strip: R) {
        super::viewers::paint_tab_buttons(self, strip.r() - TAB_BUTTONS, strip.y + 9.0);
        for (id, ic, x) in [(SPLIT, SPLIT_ICON, strip.r() - 51.0), (TAB_MORE, icons::MORE_V, strip.r() - 28.5)] {
            let b = R::new(x, strip.y + 9.0, 22.0, 22.0);
            self.button_bg(b, Hit::Chrome(id), 4.0);
            self.gfx.icon(ic, self.theme.dark, b.x + 3.0, b.y + 3.0, 16.0);
            self.hit(b, Hit::Chrome(id));
        }
    }

    // --------------------------------------------------------- status bar

    /// The right-hand items; returns where they begin.
    pub(super) fn paint_status_items(&mut self, y: f32, h: f32) -> f32 {
        let t = self.theme;
        let mut rx = self.width - 14.0;
        let Some(d) = self.doc() else { return rx };
        if d.page.is_some() || d.doc.locked {
            return rx;
        }
        let (line, col) = d.doc.line_col(d.doc.caret);
        let sel = d.doc.has_selection().then(|| {
            let (a, b) = d.doc.selection();
            let lines = d.doc.rope.char_to_line(b) - d.doc.rope.char_to_line(a);
            if lines > 0 { format!(" ({} chars, {} line breaks)", b - a, lines) } else { format!(" ({} chars)", b - a) }
        });
        let indent = if d.doc.indent.starts_with('\t') { "Tab".to_string() } else { format!("{} spaces", d.doc.indent.len()) };
        let path = d.doc.path.clone();
        let sep = if d.doc.crlf { "CRLF" } else if d.doc.cr { "CR" } else { "LF" };
        let lang = path.as_deref().and_then(crate::model::lsp::language_id);
        let lsp = lang.is_some_and(|l| crate::model::servers::language(l).is_some());
        let python = path.as_ref().is_some_and(|p| p.extension().is_some_and(|e| e == "py" || e == "pyi" || e == "pyw"));
        // Right to left.
        if let Some(p) = &path {
            let b = R::new(rx - 22.0, y + 4.0, 22.0, h - 8.0);
            self.button_bg(b, Hit::Chrome(LOCK), 4.0);
            let ic = if self.read_only(p) { LOCKED } else { UNLOCKED };
            self.gfx.icon(ic, t.dark, b.x + 4.0, y + (h - 14.0) / 2.0, 14.0);
            self.hit(b, Hit::Chrome(LOCK));
            rx = b.x - 8.0;
        }
        let mut items = vec![(Hit::StatusIndent, indent)];
        if python {
            items.insert(0, (Hit::Chrome(PYTHON), self.python_label()));
        }
        items.push((Hit::Chrome(VIM), super::vim::status().unwrap_or_else(|| "Vim".into())));
        items.push((Hit::StatusEnc, "UTF-8".into()));
        items.push((Hit::StatusSep, sep.into()));
        if lsp {
            items.push((Hit::Chrome(LSP), String::new()));
        }
        items.push((Hit::StatusPos, format!("{}:{}{}", line + 1, col + 1, sel.unwrap_or_default())));
        for (hit, s) in items {
            let w = if s.is_empty() { 14.0 } else { self.gfx.measure(&s, Font::Ui13) };
            rx -= w + 8.0;
            let r = R::new(rx, y + 4.0, w + 8.0, h - 8.0);
            self.button_bg(r, hit, 4.0);
            if s.is_empty() {
                self.gfx.icon(BRACES, t.dark, rx + 4.0, y + (h - 14.0) / 2.0, 14.0);
            } else {
                self.gfx.text(&s, R::new(rx + 4.0, y, w + 2.0, h), Font::Ui13, t.fg_muted, Align::Left);
            }
            self.hit(r, hit);
            rx -= 8.0;
        }
        rx
    }

    fn read_only(&self, path: &Path) -> bool {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if let Some((p, at, v)) = &s.readonly
                && p == path
                && at.elapsed() < Duration::from_secs(2)
            {
                return *v;
            }
            let v = std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
            s.readonly = Some((path.to_path_buf(), Instant::now(), v));
            v
        })
    }

    fn python_label(&self) -> String {
        let Some(project) = self.project.clone() else { return "Python".into() };
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if let Some((p, at, v)) = &s.python
                && *p == project
                && at.elapsed() < Duration::from_secs(5)
            {
                return v.clone();
            }
            let mut exe = crate::model::run::python_for(&project);
            if exe.components().count() == 1 {
                let file = if cfg!(windows) { "python.exe" } else { "python3" };
                let path = std::env::var_os("PATH").unwrap_or_default();
                if let Some(p) = std::env::split_paths(&path).map(|d| d.join(file)).find(|p| p.is_file()) {
                    exe = p;
                }
            }
            let v = interpreter_label(&exe);
            s.python = Some((project, Instant::now(), v.clone()));
            v
        })
    }

    // ---------------------------------------------------------- title bar

    /// Commits waiting to be pushed / pulled on the current branch (last known).
    pub(super) fn sync_counts(&self) -> (u32, u32) {
        let (Some(project), Some(branch)) = (self.project.clone(), self.branch.clone()) else { return (0, 0) };
        let key = (project, branch);
        let mut s = SYNC.lock().unwrap_or_else(|e| e.into_inner());
        let same = s.as_ref().filter(|x| x.key == key);
        let now = same.map_or((0, 0), |x| (x.ahead, x.behind));
        if same.is_some_and(|x| x.at.elapsed() < Duration::from_secs(10)) {
            return now;
        }
        *s = Some(Sync { key: key.clone(), at: Instant::now(), ahead: now.0, behind: now.1 });
        let notify = self.notify();
        std::thread::spawn(move || {
            let (ok, out) = git(&key.0, &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]);
            let new = out.first().filter(|_| ok).and_then(|l| parse_counts(l)).unwrap_or_default();
            let mut s = SYNC.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(x) = s.as_mut().filter(|x| x.key == key)
                && (x.ahead, x.behind) != new
            {
                (x.ahead, x.behind) = new;
                drop(s);
                notify();
            }
        });
        now
    }

    /// Outgoing and incoming arrows after the branch name; returns their width.
    pub(super) fn paint_sync(&self, x: f32, y: f32, (ahead, behind): (u32, u32)) {
        let mut x = x;
        for (n, ic) in [(behind, UPDATE), (ahead, PUSH)] {
            if n > 0 {
                self.gfx.icon(ic, self.theme.dark, x, y, 12.0);
                x += 14.0;
            }
        }
    }

    // ------------------------------------------------------------- clicks

    /// A released click on `id` (or on the position / encoding / indent items).
    pub(super) fn click_chrome(&mut self, h: Hit) {
        let r = self.hit_rect(h);
        // Status bar menus open upwards.
        let up = |app: &mut App, items: Vec<MenuItem>| {
            let rows: f32 = items.iter().map(|i| if i.label.is_empty() { 9.0 } else { 26.0 }).sum();
            app.open_menu(items, r.x, r.y - rows - 14.0);
        };
        match h {
            Hit::StatusPos => self.goto_line_dialog(),
            Hit::StatusEnc => up(self, vec![MenuItem::new("UTF-8", Action::None).checked(true)]),
            Hit::StatusIndent => {
                let Some(now) = self.doc().map(|d| d.doc.indent.clone()) else { return };
                let mut v: Vec<_> = [2u8, 4, 8]
                    .into_iter()
                    .map(|n| MenuItem::new(format!("{n} spaces"), Action::SetIndent(n)).checked(now.len() == n as usize && !now.starts_with('\t')))
                    .collect();
                v.push(MenuItem::new("Tab", Action::SetIndent(0)).checked(now.starts_with('\t')));
                v.push(MenuItem::sep());
                v.push(MenuItem::new("Configure Indents…", Action::Settings(Some("Code Style".into()))));
                up(self, v);
            }
            Hit::Chrome(SPLIT) => self.split_editor(false),
            Hit::Chrome(TAB_MORE) => {
                let items = self.tab_menu();
                self.open_menu_below(items, r);
            }
            Hit::Chrome(INSPECT) => self.show_tool(Tool::Problems),
            Hit::Chrome(id @ (PREV | NEXT)) => self.step_problem(id == NEXT),
            Hit::Chrome(LOCK) => {
                STATE.with(|s| s.borrow_mut().readonly = None);
                self.pending_action = Some(Action::Cmd("file.toggleReadOnly"));
            }
            Hit::Chrome(VIM) => super::vim::toggle(self),
            Hit::Chrome(PYTHON) => self.pending_action = Some(Action::Settings(Some("Python Interpreter".into()))),
            Hit::Chrome(LSP) => {
                let Some(lang) = self.doc().and_then(|d| crate::model::lsp::language_id(d.doc.path.as_deref()?)) else { return };
                use crate::model::{lsp, servers};
                let mut v = match self.ide.lsp.get(lang).map(|l| l.name) {
                    Some(name) => vec![
                        MenuItem::new(format!("{name}: running"), Action::None).enabled(false),
                        MenuItem::new("Restart Language Server", Action::RestartLsp(lang)).icon(icons::RERUN),
                        MenuItem::new("Stop Language Server", Action::StopLsp(name)).icon(icons::STOP),
                    ],
                    None => {
                        let found = self.project.as_deref().is_some_and(|p| lsp::find_server(lang, p).is_ok());
                        let mut v = vec![MenuItem::new("No language server is running", Action::None).enabled(false)];
                        if found {
                            v.push(MenuItem::new("Start Language Server", Action::RestartLsp(lang)).icon(icons::RERUN));
                        } else if let Some((tool, _)) = lsp::installable(lang).filter(|t| servers::enabled(t.0) && !servers::busy(t.0)) {
                            v.push(MenuItem::new(format!("Install {tool}"), Action::InstallServer(lang, true)).icon(icons::DOWNLOAD));
                        }
                        v
                    }
                };
                v.push(MenuItem::new("Language Servers…", Action::Settings(Some("Language Servers".into()))).icon(icons::SETTINGS16));
                up(self, v);
            }
            _ => {}
        }
    }

    pub fn set_indent(&mut self, n: u8) {
        if let Some(d) = self.doc_mut() {
            d.doc.indent = if n == 0 { "\t".into() } else { " ".repeat(n as usize) };
        }
    }

    pub fn restart_lsp(&mut self, lang: &'static str) {
        self.ide.lsp.remove(lang);
        self.ide.lsp_failed.remove(lang);
        self.lsp_sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(file: &str, text: &str) -> Vec<(usize, Target)> {
        targets(Path::new(file), text.lines().map(str::to_owned))
    }
    fn test(n: &str) -> Target {
        Target::Test { name: n.into() }
    }

    #[test]
    fn run_targets_by_language() {
        let py = "import x\nclass TestA:\n    def test_one(self):\n        pass\ndef test_two():\n    pass\nif __name__ == \"__main__\":\n    run()\n";
        assert_eq!(find("test_a.py", py), [(1, test("TestA")), (2, test("TestA::test_one")), (4, test("test_two")), (6, Target::Main)]);
        assert_eq!(find("a.py", py), [(6, Target::Main)]);
        assert!(find("test_a.py", "from odoo.tests import X\nclass TestA(X):\n    def test_b(self): pass").is_empty());
        assert_eq!(find("a.rs", "fn main() {}\n#[test]\n#[ignore]\nfn works() {}\nfn other() {}"), [(0, Target::Main), (3, test("works"))]);
        assert_eq!(find("a_test.go", "func TestX(t *testing.T) {\nfunc main() {"), [(0, test("TestX")), (1, Target::Main)]);
        assert_eq!(find("A.java", "class A {\n  public static void main(String[] a) {}"), [(1, Target::Main)]);
        assert!(find("a.txt", "fn main() {}").is_empty());
    }

    #[test]
    fn labels_and_counts() {
        assert_eq!(parse_counts("3\t1"), Some((3, 1)));
        assert_eq!(parse_counts("fatal: no upstream"), None);
        assert_eq!(interpreter_label(Path::new("python")), "Python");
        let sep = |p: &str| p.replace('/', std::path::MAIN_SEPARATOR_STR);
        assert_eq!(interpreter_label(Path::new(&sep("/opt/Python312/python.exe"))), "Python 3.12");
        let t = tempfile::tempdir().unwrap();
        let bin = t.path().join(".venv").join("Scripts");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(t.path().join(".venv/pyvenv.cfg"), "home = x\nversion = 3.11.9\n").unwrap();
        assert_eq!(interpreter_label(&bin.join("python.exe")), "Python 3.11 (.venv)");
    }
}
