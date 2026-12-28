//! The Debug tool window (OpenIDEA's DebugToolWindow + VariablesView): session tabs, the icon
//! toolbar, Threads & Variables with the evaluate field and Set Value, and the Console with its prompt.

use super::app::{App, Drag, Focus, Hit, Tool};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::paint::HEADER_H;
use super::panel::Dialog;
use super::run_view::{B_FIND, B_LEVELS, B_WRAP, FIND, SOFT_WRAP};
use super::tool_chrome::TOOLBAR_H;
use super::ui::TextField;
use crate::icons::{self, Icon};
use crate::model::dap::{Dap, Event, Frame, State, VarRow};
use ide_language::SyntaxHighlightKind as K;
use std::path::Path;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

macro_rules! icon {
    ($p:literal) => {
        Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, ".svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, "_dark.svg"))) }
    };
    ($p:literal, one) => {
        Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/debugger/", $p, ".svg")), dark: None }
    };
}
const RESUME: Icon = icon!("run/resume");
const PAUSE: Icon = icon!("run/pause");
const OVER: Icon = icon!("run/stepOver");
const INTO: Icon = icon!("run/stepInto");
const OUT: Icon = icon!("run/stepOut");
const VIEW_BPS: Icon = icon!("run/viewBreakpoints");
const MUTE_BPS: Icon = icon!("run/muteBreakpoints");
const EVALUATE: Icon = icon!("run/evaluateExpression");
const VARIABLE: Icon = icon!("nodes/variable");
const FIELD: Icon = icon!("nodes/field");
const METHOD: Icon = icon!("nodes/method");
const T_RUNNING: Icon = icon!("threadRunning", one);
const T_SUSPENDED: Icon = icon!("threadSuspended", one);
const T_BREAKPOINT: Icon = icon!("threadBreakpoint", one);

/// Ids of [`Hit::Dbg`]; the first ones are [`BUTTONS`].
const B_RERUN: u8 = 0;
const B_STOP: u8 = 1;
const B_RESUME: u8 = 2;
const B_PAUSE: u8 = 3;
const B_OVER: u8 = 4;
const B_INTO: u8 = 5;
const B_OUT: u8 = 6;
const B_VIEW: u8 = 7;
const B_MUTE: u8 = 8;
const B_MORE: u8 = 9;
pub const EVAL: u8 = 20;
const ADD_WATCH: u8 = 21;
const HISTORY: u8 = 22;
pub const SPLIT: u8 = 23;
const FRAMES_BAR: u8 = 24;
const VARS_BAR: u8 = 25;
const HIDDEN: u8 = 26;
const FRAMES_AREA: u8 = 27;
const VARS_AREA: u8 = 28;
pub const EDIT: u8 = 29;
pub const REPL: u8 = 30;

const ROW: f32 = 24.0;
const FIELD_H: f32 = 28.0;
pub const TIMER_TIP: usize = 5;
const TIP_MS: u32 = 500;

/// id, icon, group, tooltip, shortcut, command.
const BUTTONS: [(u8, Icon, u8, &str, &str, &str); 10] = [
    (B_RERUN, icons::RERUN, 0, "Rerun", "", "debug.rerun"),
    (B_STOP, icons::STOP, 0, "Stop", "Ctrl+F2", "debug.stop"),
    (B_RESUME, RESUME, 1, "Resume Program", "F9", "debug.resume"),
    (B_PAUSE, PAUSE, 1, "Pause Program", "", "debug.pause"),
    (B_OVER, OVER, 1, "Step Over", "F8", "debug.over"),
    (B_INTO, INTO, 1, "Step Into", "F7", "debug.into"),
    (B_OUT, OUT, 1, "Step Out", "Shift+F8", "debug.out"),
    (B_VIEW, VIEW_BPS, 2, "View Breakpoints", "Ctrl+Shift+F8", "debug.viewBreakpoints"),
    (B_MUTE, MUTE_BPS, 2, "Mute Breakpoints", "", "debugview.mute"),
    (B_MORE, icons::MORE_V, 2, "More", "", "debugview.more"),
];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Pane {
    Frames,
    #[default]
    Vars,
    Eval,
    Edit,
    Repl,
}

pub struct DebugUi {
    /// The line with the Run to Cursor button.
    pub inlay: Option<usize>,
    pub pane: Pane,
    /// Width of the frames pane as a share of the window.
    split: f32,
    scroll: [f32; 2],
    /// Thumb top, height and the largest scroll of each pane.
    thumb: [(f32, f32, f32); 2],
    /// Key of the selected variable.
    pub sel: Option<String>,
    pub show_all: bool,
    pub eval: TextField,
    pub repl: TextField,
    /// Variable whose value is being typed.
    pub edit: Option<(String, TextField)>,
    pub history: Vec<String>,
    recall: Option<usize>,
    reveal: bool,
    tip: Option<(Hit, Instant)>,
    /// Completion of the expression field being typed in.
    pub expr: super::expr::Expr,
    /// The last answer for View as Table, and the number of its last request.
    pub table: Option<(u64, Result<String, String>)>,
    pub table_token: u64,
}

impl Default for DebugUi {
    fn default() -> Self {
        DebugUi {
            inlay: None,
            pane: Pane::Vars,
            split: crate::state::get("debug.split").and_then(|v| v.parse().ok()).filter(|v| (0.1..0.9).contains(v)).unwrap_or(0.34),
            scroll: [0.0; 2],
            thumb: [(0.0, 0.0, 0.0); 2],
            sel: None,
            show_all: false,
            eval: bare("Evaluate expression"),
            repl: bare("Evaluate in the selected frame"),
            edit: None,
            history: crate::state::get("debug.history").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(),
            recall: None,
            reveal: false,
            tip: None,
            expr: Default::default(),
            table: None,
            table_token: 0,
        }
    }
}

fn bare(hint: &str) -> TextField {
    let mut f = TextField::new("").placeholder(hint);
    f.bare = true;
    f
}

pub fn saved_watches() -> Vec<String> {
    crate::state::get("debug.watches").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
pub fn save_watches<'a>(w: impl Iterator<Item = &'a str>) {
    crate::state::set("debug.watches", &serde_json::to_string(&w.collect::<Vec<_>>()).unwrap_or_default());
}

/// Library code: outside the project, or in an environment inside it (OpenIDEA's `isLibraryFrame`).
fn is_library(f: &Frame, root: Option<&Path>) -> bool {
    let Some(p) = &f.path else { return true };
    let s = p.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    if ["/node_modules/", "/site-packages/", "/dist-packages/", "/.cargo/registry", "/.rustup", "/go/pkg/mod", "/.m2/repository", "/.gradle/caches", "<node_internals>"].iter().any(|l| s.contains(l)) {
        return true;
    }
    root.is_some_and(|r| {
        let r = r.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        !s.starts_with(&format!("{}/", r.trim_end_matches('/')))
    })
}

#[derive(Debug, PartialEq)]
enum FrameRow {
    Frame(usize, bool),
    Hidden(usize),
}

/// Runs of library frames collapse to one row; the first and the selected frame always show.
fn group_frames(frames: &[Frame], root: Option<&Path>, selected: usize, all: bool) -> Vec<FrameRow> {
    let mut out = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    let flush = |run: &mut Vec<usize>, out: &mut Vec<FrameRow>| {
        match run.len() {
            0 => {}
            1 => out.push(FrameRow::Frame(run[0], true)),
            n => out.push(FrameRow::Hidden(n)),
        }
        run.clear();
    };
    for (i, f) in frames.iter().enumerate() {
        let lib = is_library(f, root);
        if !lib || all || i == 0 || i == selected {
            flush(&mut run, &mut out);
            out.push(FrameRow::Frame(i, lib));
        } else {
            run.push(i);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// How a value is coloured (OpenIDEA's `classifyValue`).
fn value_kind(v: &str, ty: &str) -> Option<K> {
    let v = v.trim();
    if matches!(v, "null" | "nil" | "None" | "undefined" | "true" | "false" | "True" | "False" | "NaN" | "Infinity" | "-Infinity" | "nullptr" | "<nil>") {
        return Some(K::Keyword);
    }
    let q = v.trim_start_matches(['b', 'r', 'u']);
    if v.len() > 1 && q.starts_with(['\'', '"', '`']) && v.ends_with(['\'', '"', '`']) {
        return Some(K::String);
    }
    let n = v.trim_start_matches(['-', '+']);
    if n.starts_with(|c: char| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+')) {
        return Some(K::Number);
    }
    if v.starts_with(['{', '[', '(', '<']) {
        return None;
    }
    let ty = ty.to_ascii_lowercase();
    ty.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| matches!(w, "str" | "string" | "char")).then_some(K::String)
}

fn one_line(v: &str) -> String {
    if v.contains('\n') { v.lines().map(str::trim).collect::<Vec<_>>().join(" ") } else { v.to_owned() }
}

fn editable(r: &VarRow, d: &Dap) -> bool {
    !r.scope && r.parent != 0 && d.state == State::Stopped && d.cap("supportsSetVariable")
}

fn watch_index(key: &str) -> Option<usize> {
    key.strip_prefix("#watch")?.parse().ok()
}

impl App {
    pub(super) fn debug_rows(&mut self) -> Vec<VarRow> {
        self.ide.dap.as_mut().map(|d| d.rows()).unwrap_or_default()
    }

    fn debug_row(&mut self, i: usize) -> Option<VarRow> {
        let key = self.ide.var_keys.get(i)?.clone();
        self.debug_rows().into_iter().find(|r| r.key == key)
    }

    fn frame_rows(&self) -> Vec<FrameRow> {
        self.ide.dap.as_ref().map(|d| group_frames(&d.frames, self.project.as_deref(), d.frame, self.dbg.show_all)).unwrap_or_default()
    }

    pub fn debug_focus(&mut self, p: Pane) {
        self.dbg.expr.close();
        if p != Pane::Edit {
            self.dbg.edit = None;
        }
        self.dbg.pane = p;
        self.focus = Focus::Panel(Tool::Debug);
        self.caret_on = true;
    }

    /// A breakpoint brings Threads & Variables to the front; finishing a step keeps the tab.
    pub fn debug_stopped(&mut self) {
        self.dbg.expr.close();
        self.dbg.edit = None;
        self.dbg.reveal = true;
        if self.ide.dap.as_ref().is_some_and(|d| d.stop_reason != "step") {
            self.debug_console = false;
        }
    }

    // ---------------------------------------------------------------- paint

    pub fn paint_debug(&mut self, r: R) {
        let t = self.theme;
        self.panel_header(r, Tool::Debug, &[]);
        let focused = self.focus == Focus::Panel(Tool::Debug) || self.focus == Focus::Console;
        // One tab per session, in the order they started.
        let mut tabs: Vec<(u64, usize, String, bool)> = self.ide.background.iter().enumerate().map(|(i, (d, _))| (d.id, i, d.title.clone(), d.is_active())).collect();
        tabs.extend(self.ide.dap.as_ref().map(|d| (d.id, usize::MAX, d.title.clone(), d.is_active())));
        tabs.sort_by_key(|t| t.0);
        let mut x = self.hit_rect(Hit::PanelHeader(Tool::Debug)).r() + 6.0;
        let space = (r.r() - x - 68.0).max(0.0);
        let most = (space / tabs.len().max(1) as f32 - 4.0).max(0.0);
        for (_, i, title, _) in &tabs {
            let w = self.session_tab_w(title, "", true, true).min(260.0).min(most);
            if w < 40.0 { break }
            self.session_tab(x, r.y + 20.5, w, Some(icons::DEBUG), title, "", *i == usize::MAX, focused, Hit::DebugSession(*i), Some(Hit::DebugClose(*i)));
            x += w + 4.0;
        }
        self.gfx.fill(R::new(r.x, r.y + HEADER_H - 1.0, r.w, 1.0), t.border);
        let Some((state, console)) = self.ide.dap.as_ref().map(|d| (d.state, d.console.clone())) else {
            let body = R::new(r.x, r.y + HEADER_H, r.w, (r.h - HEADER_H - 4.0).max(0.0));
            self.hint_lines(body, &[("Not debugging", None, ""), ("Start a debug configuration with Shift+F9 or click a line number to set a breakpoint.", None, "")]);
            return;
        };
        let bar = if r.h > HEADER_H + 48.0 { TOOLBAR_H } else { 0.0 };
        if bar > 0.0 {
            let y = r.y + HEADER_H + 3.0;
            let mut x = r.x + 6.0;
            let mut group = 0;
            let muted = crate::model::bp::muted();
            for (id, ic, g, ..) in BUTTONS {
                if x + 38.0 > r.r() { break }
                if g != group {
                    x = self.tool_rule(x, y);
                    group = g;
                }
                let on = match id {
                    B_STOP => state != State::Ended,
                    B_PAUSE => state == State::Running,
                    B_RESUME | B_OVER | B_INTO | B_OUT => state == State::Stopped,
                    _ => true,
                };
                x = self.tool_button(x, y, Hit::Dbg(id), ic, on, id == B_MUTE && muted);
            }
            x += 8.0;
            for (label, console) in [("Threads & Variables", false), ("Console", true)] {
                let w = self.gfx.measure(label, Font::Ui13) + 16.0;
                if x + w > r.r() - 4.0 { break }
                let b = R::new(x, y + 1.0, w, 24.0);
                let h = Hit::DebugConsole(console);
                if self.debug_console == console { self.gfx.fill_round(b, 4.0, t.toolbar_pressed) } else { self.button_bg(b, h, 4.0) }
                self.gfx.text(label, b, Font::Ui13, if self.debug_console == console { t.fg_strong } else { t.fg }, Align::Center);
                self.hit(b, h);
                x += w + 2.0;
            }
            self.gfx.fill(R::new(r.x, r.y + HEADER_H + bar - 1.0, r.w, 1.0), t.border);
        }
        let body = R::new(r.x, r.y + HEADER_H + bar, r.w, (r.h - HEADER_H - bar - 4.0).max(0.0));
        if self.debug_console {
            self.paint_debug_console(body, state, &console);
        } else {
            let fw = (body.w * self.dbg.split).clamp(160.0f32.min(body.w / 2.0), (body.w - 200.0).max(body.w / 2.0)).round();
            self.paint_frames(R::new(body.x, body.y, fw, body.h), state);
            self.gfx.fill(R::new(body.x + fw, body.y, 1.0, body.h), t.border);
            self.paint_variables(R::new(body.x + fw + 1.0, body.y, body.w - fw - 1.0, body.h), state);
            self.hit(R::new(body.x + fw - 3.0, body.y, 7.0, body.h), Hit::Dbg(SPLIT));
        }
    }

    fn paint_debug_console(&mut self, body: R, state: State, console: &std::sync::Arc<parking_lot::Mutex<crate::model::run::Console>>) {
        let t = self.theme;
        let rail = 34.0;
        let mut y = body.y + 4.0;
        let wrap = crate::state::options().console.soft_wrap;
        for (h, ic, pressed) in [
            (Hit::RunBar(B_FIND), FIND, self.con.find.is_some()),
            (Hit::RunBar(B_LEVELS), icons::FILTER, self.con.levels != 31),
            (Hit::RunFollow, icons::SCROLL_TO_END, self.console_follow),
            (Hit::RunBar(B_WRAP), SOFT_WRAP, wrap),
        ] {
            if y + 26.0 > body.b() { break }
            self.tool_button(body.x + 4.0, y, h, ic, true, pressed);
            y += 28.0;
        }
        self.gfx.fill(R::new(body.x + rail, body.y, 1.0, body.h), t.border);
        let prompt = if state == State::Stopped && body.h > 80.0 { FIELD_H } else { 0.0 };
        let out = R::new(body.x + rail + 1.0, body.y, body.w - rail - 1.0, body.h - prompt);
        let c = console.lock();
        self.paint_console(out, &c.lines, None, Some((&c.colors, c.line_id(0))));
        drop(c);
        if prompt > 0.0 {
            let f = R::new(out.x, out.b(), out.w, prompt);
            self.gfx.fill(R::new(f.x, f.y, f.w, 1.0), t.border);
            self.gfx.text(">>>", R::new(f.x + 12.0, f.y, 30.0, f.h), Font::Code12, t.fg_muted, Align::Left);
            let focused = self.debug_has(Pane::Repl);
            let mut field = std::mem::take(&mut self.dbg.repl);
            self.ui_field(&mut field, R::new(f.x + 42.0, f.y, f.w - 50.0, f.h), focused, Hit::Dbg(REPL));
            self.dbg.repl = field;
        }
    }

    fn debug_has(&self, p: Pane) -> bool {
        self.focus == Focus::Panel(Tool::Debug) && self.dbg.pane == p && self.active_window
    }

    /// Clamps a pane's scroll and paints its bar over the rows.
    fn debug_scrollbar(&mut self, i: usize, r: R, content: f32, id: u8) {
        if content > r.h {
            let th = (r.h * r.h / content).max(24.0).min(r.h * 0.95);
            let max = content - r.h;
            self.dbg.thumb[i] = (r.y + (r.h - th) * (self.dbg.scroll[i] / max).clamp(0.0, 1.0), th, max);
        }
        self.vscroll(r, content, self.dbg.scroll[i], Some(Hit::Dbg(id)));
    }

    fn row_bg(&mut self, row: R, selected: bool, focused: bool, hit: Hit) {
        let t = self.theme;
        if selected {
            self.gfx.fill_round(row, 4.0, if focused { t.tree_selected } else { t.tree_selected_inactive });
        } else if self.is_hover(hit) {
            self.gfx.fill_round(row, 4.0, t.tree_hover);
        }
        self.hit(row, hit);
    }

    fn note(&self, r: R, y: f32, s: &str) {
        self.gfx.text(s, R::new(r.x + 12.0, y, (r.w - 20.0).max(0.0), ROW), Font::Ui13, self.theme.fg_muted, Align::Left);
    }

    fn paint_frames(&mut self, r: R, state: State) {
        let t = self.theme;
        let Some(d) = self.ide.dap.as_ref() else { return };
        let paused = state == State::Stopped;
        let mut y = r.y;
        self.gfx.clip(r);
        if !d.threads.is_empty() {
            let name = d.threads.iter().find(|x| Some(x.0) == d.thread).map(|x| x.1.clone()).unwrap_or_else(|| "Select a thread".into());
            let (ic, status) = if !paused { (T_RUNNING, "Running") } else if d.stop_reason.contains("breakpoint") { (T_BREAKPOINT, "At breakpoint") } else { (T_SUSPENDED, "Suspended") };
            let h = R::new(r.x + 4.0, y + 2.0, r.w - 8.0, FIELD_H - 4.0);
            self.button_bg(h, Hit::DebugThread, 4.0);
            self.gfx.icon(ic, t.dark, h.x + 6.0, h.y + 4.0, 16.0);
            let sw = self.gfx.measure(status, Font::Ui12) + 2.0;
            let nw = self.gfx.measure(&name, Font::Ui13).min((h.w - sw - 62.0).max(20.0));
            self.gfx.text(&name, R::new(h.x + 28.0, h.y, nw + 2.0, h.h), Font::Ui13, t.fg, Align::Left);
            self.gfx.text(status, R::new(h.x + 36.0 + nw, h.y, sw, h.h), Font::Ui12, t.fg_muted, Align::Left);
            self.gfx.icon(icons::CHEVRON_DOWN, t.dark, h.r() - 20.0, h.y + 4.0, 16.0);
            self.hit(h, Hit::DebugThread);
            self.gfx.fill(R::new(r.x, y + FIELD_H - 1.0, r.w, 1.0), t.border);
            y += FIELD_H;
        }
        let list = R::new(r.x, y, r.w, (r.b() - y).max(0.0));
        self.hit(list, Hit::Dbg(FRAMES_AREA));
        let Some(d) = self.ide.dap.as_ref() else { return };
        let note = match state {
            State::Ended => Some("Finished".to_owned()),
            State::Starting => Some("Starting…".to_owned()),
            State::Running => Some("Running…".to_owned()),
            State::Stopped if !d.stop_text.is_empty() => Some(one_line(&d.stop_text)),
            State::Stopped => None,
        };
        let frames = d.frames.clone();
        let sel = d.frame;
        let rows = self.frame_rows();
        let top = 4.0 + if note.is_some() { ROW } else { 0.0 };
        let content = top + rows.len() as f32 * ROW + 4.0;
        if std::mem::take(&mut self.dbg.reveal)
            && let Some(i) = rows.iter().position(|x| matches!(x, FrameRow::Frame(f, _) if *f == sel))
        {
            let at = top + i as f32 * ROW;
            self.dbg.scroll[0] = self.dbg.scroll[0].min(at).max(at + ROW - list.h);
        }
        self.dbg.scroll[0] = self.dbg.scroll[0].clamp(0.0, (content - list.h).max(0.0));
        let y0 = list.y - self.dbg.scroll[0];
        self.gfx.clip(list);
        if let Some(n) = &note { self.note(list, y0 + 4.0, n) }
        let focused = self.debug_has(Pane::Frames);
        for (i, row) in rows.iter().enumerate() {
            let rr = R::new(list.x + 4.0, y0 + top + i as f32 * ROW, list.w - 8.0, ROW);
            if rr.b() < list.y || rr.y > list.b() { continue }
            match row {
                FrameRow::Hidden(n) => {
                    self.row_bg(rr, false, false, Hit::Dbg(HIDDEN));
                    self.gfx.text(&format!("{n} library frames hidden"), R::new(rr.x + 8.0, rr.y, rr.w - 16.0, ROW), Font::Ui13, t.fg_muted, Align::Left);
                }
                FrameRow::Frame(i, lib) => {
                    let f = &frames[*i];
                    self.row_bg(rr, *i == sel, focused, Hit::DebugFrame(*i));
                    self.gfx.icon(METHOD, t.dark, rr.x + 8.0, rr.y + 4.0, 16.0);
                    let mut x = rr.x + 30.0;
                    let right = rr.r() - 8.0;
                    let line = if f.path.is_some() && f.line > 0 { format!(":{}", f.line) } else { String::new() };
                    let lw = self.gfx.measure(&line, Font::Ui13);
                    let nw = self.gfx.measure(&f.name, Font::Ui13).min((right - x - lw).max(0.0));
                    self.gfx.text(&f.name, R::new(x, rr.y, nw + 1.0, ROW), Font::Ui13, if *lib { t.fg_muted } else { t.fg }, Align::Left);
                    x += nw;
                    self.gfx.text(&line, R::new(x, rr.y, (right - x).max(0.0), ROW), Font::Ui13, t.fg, Align::Left);
                    x += lw;
                    if let Some(n) = f.path.as_ref().and_then(|p| p.file_name()) {
                        self.gfx.text(&format!(", {}", n.to_string_lossy()), R::new(x, rr.y, (right - x).max(0.0), ROW), Font::Ui12, t.fg_muted, Align::Left);
                    }
                }
            }
        }
        self.gfx.unclip();
        // Rows scrolled under the thread selector must not take its clicks.
        if y > r.y { self.hit(R::new(r.x + 4.0, r.y + 2.0, r.w - 8.0, FIELD_H - 4.0), Hit::DebugThread) }
        self.debug_scrollbar(0, list, content, FRAMES_BAR);
        self.gfx.unclip();
    }

    /// One row of the variables tree; `hits` are the row, its arrow and its link.
    pub(super) fn paint_var(&mut self, rr: R, v: &VarRow, selected: bool, focused: bool, hits: [Hit; 3]) {
        let t = self.theme;
        let [row, arrow, show] = hits;
        self.row_bg(rr, selected, focused, row);
        let mut x = rr.x + 4.0 + v.depth as f32 * 16.0;
        if v.has_children {
            self.gfx.icon(if v.expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, rr.y + 4.0, 16.0);
            self.hit(R::new(x - 2.0, rr.y, 20.0, ROW), arrow);
        }
        x += 18.0;
        let special = v.key.starts_with('#') && !v.key.contains('/');
        let ic = if v.scope { icons::FOLDER } else if v.key == "#eval" { EVALUATE } else if special { icons::SHOW } else if v.depth == 0 { VARIABLE } else { FIELD };
        self.gfx.icon(ic, t.dark, x, rr.y + 4.0, 16.0);
        x += 20.0;
        let right = rr.r() - 8.0;
        let put = |a: &App, s: &str, x: f32, most: f32, f: Font, c: u32| {
            let w = a.gfx.measure(s, f).min(most.min(right - x).max(0.0));
            a.gfx.text(s, R::new(x, rr.y, w + 1.0, ROW), f, c, Align::Left);
            x + w
        };
        if v.scope {
            put(self, &v.name, x, right - x, Font::Ui13, t.fg);
            return;
        }
        let name_c = if v.changed { t.link } else if special { t.fg } else { t.syntax(K::Property) };
        x = put(self, &one_line(&v.name), x, rr.w * 0.45, Font::Ui13, name_c) + 4.0;
        x = put(self, "=", x, 20.0, Font::Ui13, t.fg_muted) + 4.0;
        if self.dbg.edit.as_ref().is_some_and(|e| e.0 == v.key) {
            let er = R::new(x, rr.y + 1.0, (right - x).max(40.0), ROW - 2.0);
            let on = self.debug_has(Pane::Edit);
            if let Some((k, mut e)) = self.dbg.edit.take() {
                self.ui_field(&mut e, er, on, Hit::Dbg(EDIT));
                self.dbg.edit = Some((k, e));
            }
            return;
        }
        if v.key == "#eval" && v.ty == "error" {
            put(self, &one_line(&v.value), x, right - x, Font::Ui13, t.danger);
            return;
        }
        if !v.ty.is_empty() {
            x = put(self, &format!("{{{}}}", v.ty), x, rr.w * 0.3, Font::Ui13, t.fg_muted) + 4.0;
        }
        // Measuring a huge value would cost more than painting the row.
        let text: String = one_line(&v.value.chars().take(600).collect::<String>());
        let color = value_kind(&v.value, &v.ty).map_or(t.fg, |k| t.syntax(k));
        // PyCharm's link to the table of a DataFrame or an array.
        let table = crate::model::dftable::table_name(&v.ty).filter(|_| self.ide.dap.as_ref().is_some_and(|d| d.has_tables()));
        let long = v.value.chars().nth(600).is_some() || self.gfx.measure(&text, Font::Code12) > right - x;
        if long || table.is_some() {
            let link = table.map_or("…Show".to_owned(), |n| format!("…View as {n}"));
            let sw = self.gfx.measure(&link, Font::Ui13);
            let end = put(self, &text, x, right - x - sw - 4.0, Font::Code12, color) + 4.0;
            put(self, &link, end, sw + 2.0, Font::Ui13, t.link);
            if self.is_hover(show) { self.gfx.fill(R::new(end, rr.b() - 5.0, sw, 1.0), t.link) }
            self.hit(R::new(end, rr.y, sw, ROW), show);
        } else {
            put(self, &text, x, right - x, Font::Code12, color);
        }
    }

    fn paint_variables(&mut self, r: R, state: State) {
        let t = self.theme;
        let paused = state == State::Stopped;
        // Evaluate field.
        let f = R::new(r.x, r.y, r.w, FIELD_H);
        let focused = self.debug_has(Pane::Eval);
        self.gfx.fill(f, t.input_bg);
        self.gfx.fill(R::new(f.x, f.b() - 1.0, f.w, 1.0), if focused { t.accent } else { t.border });
        let field_r = R::new(f.x + 6.0, f.y, (f.w - 64.0).max(20.0), f.h - 1.0);
        let mut field = std::mem::take(&mut self.dbg.eval);
        if paused {
            self.ui_field(&mut field, field_r, focused, Hit::Dbg(EVAL));
        } else {
            self.gfx.text("Evaluate expression", R::new(field_r.x + 2.0, field_r.y, field_r.w, field_r.h), Font::Ui13, t.fg_faint, Align::Left);
        }
        let typed = !field.text.trim().is_empty();
        self.dbg.eval = field;
        self.tool_button(f.r() - 56.0, f.y + 1.0, Hit::Dbg(ADD_WATCH), icons::ADD, paused && typed, false);
        self.tool_button(f.r() - 29.0, f.y + 1.0, Hit::Dbg(HISTORY), icons::CHEVRON_DOWN, paused, false);

        let list = R::new(r.x, r.y + FIELD_H, r.w, (r.h - FIELD_H).max(0.0));
        self.hit(list, Hit::Dbg(VARS_AREA));
        let rows = self.debug_rows();
        self.ide.var_keys = rows.iter().map(|x| x.key.clone()).collect();
        if rows.is_empty() {
            let s = match state {
                State::Ended => "The session has finished.",
                State::Stopped => "Loading…",
                _ => "Variables are available while suspended.",
            };
            self.note(list, list.y + 4.0, s);
            return;
        }
        let content = rows.len() as f32 * ROW + 8.0;
        self.dbg.scroll[1] = self.dbg.scroll[1].clamp(0.0, (content - list.h).max(0.0));
        let y0 = list.y + 4.0 - self.dbg.scroll[1];
        let focused = self.debug_has(Pane::Vars);
        self.gfx.clip(list);
        for (i, v) in rows.iter().enumerate() {
            let rr = R::new(list.x + 4.0, y0 + i as f32 * ROW, list.w - 8.0, ROW);
            if rr.b() < list.y || rr.y > list.b() { continue }
            self.paint_var(rr, v, self.dbg.sel.as_deref() == Some(v.key.as_str()), focused, [Hit::DebugVar(i), Hit::DebugVarArrow(i), Hit::DebugVarShow(i)]);
        }
        self.gfx.unclip();
        // Rows scrolled under the evaluate field must not take its clicks.
        self.hits.push((f, Hit::Dbg(VARS_AREA)));
        if paused { self.hits.push((field_r, Hit::Dbg(EVAL))) }
        if paused && typed { self.hits.push((R::new(f.r() - 56.0, f.y + 1.0, 26.0, 26.0), Hit::Dbg(ADD_WATCH))) }
        if paused { self.hits.push((R::new(f.r() - 29.0, f.y + 1.0, 26.0, 26.0), Hit::Dbg(HISTORY))) }
        self.debug_scrollbar(1, list, content, VARS_BAR);
    }

    /// The completion popup of the focused expression field, over everything else.
    pub fn paint_debug_expr(&mut self) {
        if !self.dbg.expr.open() { return }
        let (pane, id) = match self.dbg.pane { Pane::Eval => (Pane::Eval, EVAL), Pane::Repl => (Pane::Repl, REPL), _ => return self.dbg.expr.close() };
        let r = self.hit_rect(Hit::Dbg(id));
        if !self.debug_has(pane) || r.w <= 0.0 { return self.dbg.expr.close() }
        let Some(f) = self.debug_field().map(std::mem::take) else { return };
        self.paint_expr(Hit::Dbg(id), &f, r, Hit::Dbg(super::expr::PANEL_ROW - 1), |k| Hit::Dbg(super::expr::PANEL_ROW + k as u8));
        if let Some(slot) = self.debug_field() { *slot = f }
    }

    // --------------------------------------------------------------- tooltip

    /// The pointer moved to another control: its tooltip shows after a short rest.
    pub fn tip_track(&mut self, h: Option<Hit>) {
        self.dbg.tip = h.filter(|h| self.tip_text(*h).is_some()).map(|h| (h, Instant::now()));
        #[cfg(not(test))]
        if self.dbg.tip.is_some() {
            unsafe { windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.hwnd), TIMER_TIP, TIP_MS + 20, None); }
        }
    }

    pub fn tip_text(&self, h: Hit) -> Option<(String, &'static str)> {
        let s = |a: &str, k: &'static str| Some((a.to_owned(), k));
        match h {
            Hit::Dialog(id) => self.dialog.as_ref()?.tip(id),
            Hit::Tab(i) if crate::state::options().editor.tabs.show_full_path_on_hover => self.docs.get(i)?.doc.path.as_ref().map(|p| (p.display().to_string(), "")),
            Hit::View(id) => super::viewers::tip(id),
            Hit::Dbg(B_MUTE) if crate::model::bp::muted() => s("Unmute Breakpoints", ""),
            Hit::Dbg(id) if (id as usize) < BUTTONS.len() => s(BUTTONS[id as usize].3, BUTTONS[id as usize].4),
            Hit::Dbg(ADD_WATCH) => s("Add to Watches", "Ctrl+Shift+Enter"),
            Hit::Dbg(HISTORY) => s("History", ""),
            Hit::BottomRerun => s("Rerun", "Ctrl+F5"),
            Hit::BottomStop => s("Stop", "Ctrl+F2"),
            Hit::RunDebug => s("Debug", ""),
            Hit::RunStep(false) => s("Up the Stack Trace", ""),
            Hit::RunStep(true) => s("Down the Stack Trace", ""),
            Hit::RunFollow => s("Scroll to End", ""),
            Hit::ClearRun => s("Clear All", ""),
            Hit::Test(id) => super::test_view::tip(id).map(|(a, k)| (a.to_owned(), k)),
            Hit::RunMore => s("More", ""),
            Hit::RunBar(B_FIND) => s("Find", "Ctrl+F"),
            Hit::RunBar(B_LEVELS) => s("Log Levels", ""),
            Hit::RunBar(B_WRAP) => s("Soft-Wrap", ""),
            Hit::Panel(Tool::Services, id) => super::panels::services::tip(id),
            Hit::Panel(Tool::HttpClient, id) => super::http::tip(id),
            Hit::Panel(Tool::Terminal, id) => super::terminal::tip(id),
            Hit::Panel(Tool::DatabaseOutput, id) => super::panels::database::tip(id),
            Hit::Panel(tool, id) => self.panels.get(&tool)?.tip(id),
            _ => None,
        }
    }

    pub fn paint_tip(&mut self) {
        let Some((h, at)) = self.dbg.tip else { return };
        if self.hover != Some(h) || self.menu.is_some() || self.pressed.is_some() || at.elapsed().as_millis() < TIP_MS as u128 { return }
        let Some((text, key)) = self.tip_text(h) else { return };
        let key = &super::settings::shortcut_text(key);
        let (t, b) = (self.theme, self.hit_rect(h));
        let kw = if key.is_empty() { 0.0 } else { self.gfx.measure(key, Font::Ui12) + 10.0 };
        let tw = self.gfx.measure(&text, Font::Ui12);
        let w = tw + kw + 18.0;
        let y = if b.b() + 32.0 > self.height { b.y - 30.0 } else { b.b() + 5.0 };
        let r = R::new(b.x.min(self.width - w - 4.0).max(4.0), y, w, 25.0);
        self.gfx.fill_round(r, 6.0, t.tooltip);
        self.gfx.stroke_round(r, 6.0, t.border_popup, 1.0);
        self.gfx.text(&text, R::new(r.x + 9.0, r.y, tw + 2.0, r.h), Font::Ui12, t.fg_strong, Align::Left);
        self.gfx.text(key, R::new(r.x + 19.0 + tw, r.y, kw, r.h), Font::Ui12, t.fg_muted, Align::Left);
    }

    // ----------------------------------------------------------------- mouse

    pub fn debug_press(&mut self, id: u8, x: f32, y: f32, clicks: u32) {
        if id >= super::expr::PANEL_ROW - 1 {
            if id >= super::expr::PANEL_ROW && let Some(mut f) = self.debug_field().map(std::mem::take) {
                self.dbg.expr.pick((id - super::expr::PANEL_ROW) as usize, &mut f);
                if let Some(slot) = self.debug_field() { *slot = f }
            }
            return;
        }
        match id {
            EVAL | REPL | EDIT => {
                let r = self.hit_rect(Hit::Dbg(id));
                let pane = match id { EVAL => Pane::Eval, REPL => Pane::Repl, _ => Pane::Edit };
                self.debug_focus(pane);
                let mut f = self.debug_field().map(std::mem::take).unwrap_or_default();
                f.click(self, r, x, y, false, clicks);
                if let Some(slot) = self.debug_field() { *slot = f }
            }
            SPLIT => self.drag = Drag::DebugSplit { x0: x, w0: self.dbg.split },
            FRAMES_BAR | VARS_BAR => {
                let vars = id == VARS_BAR;
                let (top, h, _) = self.dbg.thumb[vars as usize];
                let inside = (top..=top + h).contains(&y);
                self.drag = Drag::DebugThumb { vars, grab: if inside { (y - top) / h.max(1.0) } else { 0.5 } };
                if !inside { self.debug_drag(x, y) }
            }
            FRAMES_AREA => self.debug_focus(Pane::Frames),
            VARS_AREA => self.debug_focus(Pane::Vars),
            HIDDEN => self.dbg.show_all = true,
            _ => {}
        }
    }

    /// The button was released over the control it was pressed on: the command to run.
    pub fn debug_release(&mut self, id: u8) -> Option<&'static str> {
        match id {
            ADD_WATCH => self.debug_add_watch(),
            HISTORY => {
                let items = if self.dbg.history.is_empty() {
                    vec![MenuItem::new("No history", Action::None).enabled(false)]
                } else {
                    self.dbg.history.iter().rev().take(20).map(|h| MenuItem::new(h.clone(), Action::DebugEval(h.clone()))).collect()
                };
                let r = self.hit_rect(Hit::Dbg(HISTORY));
                self.open_menu_below(items, r);
            }
            _ => return BUTTONS.get(id as usize).map(|b| b.5),
        }
        None
    }

    pub fn debug_drag(&mut self, x: f32, y: f32) {
        match self.drag {
            Drag::DebugSplit { x0, w0 } => {
                let w = self.layout().bottom.map_or(1.0, |r| r.w.max(1.0));
                self.dbg.split = (w0 + (x - x0) / w).clamp(0.1, 0.89);
                crate::state::set("debug.split", &format!("{:.3}", self.dbg.split));
            }
            Drag::DebugThumb { vars, grab } => {
                let i = vars as usize;
                let track = self.hit_rect(Hit::Dbg(if vars { VARS_BAR } else { FRAMES_BAR }));
                let (_, h, max) = self.dbg.thumb[i];
                if track.h > h {
                    self.dbg.scroll[i] = max * ((y - track.y - grab * h) / (track.h - h)).clamp(0.0, 1.0);
                }
            }
            _ => {}
        }
    }

    pub fn debug_wheel(&mut self, x: f32, lines: f32) {
        let i = (x > self.hit_rect(Hit::Dbg(SPLIT)).x) as usize;
        self.dbg.scroll[i] = (self.dbg.scroll[i] + lines * 20.0).max(0.0);
    }

    pub fn debug_var_click(&mut self, i: usize, clicks: u32) {
        self.debug_focus(Pane::Vars);
        let Some(key) = self.ide.var_keys.get(i).cloned() else { return };
        self.dbg.sel = Some(key.clone());
        if clicks == 2 && self.debug_row(i).is_some_and(|r| r.has_children) {
            self.debug_cmd(|d| d.toggle(&key));
        }
    }

    /// Shows (or copies) a variable's whole value.
    pub fn debug_var_show(&mut self, i: usize, copy: bool) {
        let Some(r) = self.debug_row(i) else { return };
        if let Some(t) = self.table_for(&r).filter(|_| !copy) {
            self.open_dialog(Box::new(t));
            return;
        }
        self.debug_show_row(&r, copy);
    }

    pub(super) fn debug_show_row(&mut self, r: &VarRow, copy: bool) {
        if let Some(Event::FullValue(n, v, c)) = self.ide.dap.as_mut().and_then(|d| d.full_value(&r.key, &r.name, &r.value, copy)) {
            self.debug_full_value(n, v, c);
        }
    }

    pub fn debug_full_value(&mut self, name: String, text: String, copy: bool) {
        if copy {
            super::sys::clipboard_set(self.hwnd, &text);
            return;
        }
        let d = Box::new(ValueDialog { name, text: unquote(&text), scroll: 0.0, height: 0.0, view: 0.0, done: false });
        // Asked for in the Evaluate dialog: it stays below.
        if self.dialog_child.is_none() && self.dialog.as_mut().is_some_and(|d| d.as_any().is::<super::debug_dialogs::Evaluate>()) {
            self.with_dialog(|_, a| a.open_child_dialog(d));
        } else if self.dialog.is_none() && self.focus == Focus::Dialog {
            self.open_child_dialog(d);
        } else {
            self.open_dialog(d);
        }
    }

    pub fn debug_close(&mut self, i: usize, confirmed: bool) {
        let d = if i == usize::MAX { self.ide.dap.as_ref() } else { self.ide.background.get(i).map(|b| &b.0) };
        let Some((id, live, title)) = d.map(|d| (d.id, d.is_active(), d.title.clone())) else { return };
        if live && !confirmed {
            let msg = format!("The process '{title}' is running. Terminate it?");
            self.open_dialog(Box::new(super::dialogs::ConfirmDialog::new("Process Is Running", &msg, "Terminate", move |a| {
                // Another session may have ended or been selected meanwhile.
                if a.ide.dap.as_ref().is_some_and(|d| d.id == id) { a.debug_close(usize::MAX, true) }
                else if let Some(i) = a.ide.background.iter().position(|b| b.0.id == id) { a.debug_close(i, true) }
            })));
            return;
        }
        if i == usize::MAX {
            if let Some(mut d) = self.ide.dap.take() { d.stop() }
            self.ide.exec_line = None;
            if let Some(last) = self.ide.background.len().checked_sub(1) { self.switch_debug(last) }
        } else {
            self.ide.background.remove(i).0.stop();
        }
    }

    // -------------------------------------------------------------- keyboard

    fn debug_field(&mut self) -> Option<&mut TextField> {
        match self.dbg.pane {
            Pane::Eval => Some(&mut self.dbg.eval),
            Pane::Repl => Some(&mut self.dbg.repl),
            Pane::Edit => self.dbg.edit.as_mut().map(|e| &mut e.1),
            _ => None,
        }
    }

    fn debug_owns_keys(&self) -> bool {
        self.focus == Focus::Panel(Tool::Debug) && self.bottom_tool == Some(Tool::Debug) && self.menu.is_none() && self.dialog.is_none() && self.popup.is_none()
    }

    pub fn debug_char(&mut self, ch: char) -> bool {
        self.caret_on = true;
        if !self.debug_owns_keys() { return false }
        let used = self.debug_field().is_some_and(|f| f.char(ch));
        let owner = Hit::Dbg(match self.dbg.pane { Pane::Eval => EVAL, Pane::Repl => REPL, _ => return used });
        if used && let Some(f) = self.debug_field().map(std::mem::take) {
            self.dbg.recall = None;
            self.expr_changed(owner, &f, false);
            if let Some(slot) = self.debug_field() { *slot = f }
        }
        used
    }

    fn debug_add_watch(&mut self) {
        let e = self.dbg.eval.text.trim().to_owned();
        if e.is_empty() { return }
        self.debug_remember(&e);
        self.debug_cmd(|d| d.add_watch(e));
        self.dbg.eval.set("");
    }

    pub(super) fn debug_remember(&mut self, e: &str) {
        self.dbg.history.retain(|h| h != e);
        self.dbg.history.push(e.to_owned());
        self.dbg.recall = None;
        let n = self.dbg.history.len();
        self.dbg.history.drain(..n.saturating_sub(50));
        crate::state::set("debug.history", &serde_json::to_string(&self.dbg.history).unwrap_or_default());
    }

    pub fn debug_eval_recall(&mut self, e: String) {
        if let Some(d) = self.dialog.as_mut().and_then(|d| d.as_any().downcast_mut::<super::debug_dialogs::Evaluate>()) {
            return d.field.set(e);
        }
        self.dbg.eval.set(e);
        self.debug_focus(Pane::Eval);
    }

    pub fn debug_edit(&mut self, i: usize) {
        let Some(r) = self.debug_row(i) else { return };
        if !self.ide.dap.as_ref().is_some_and(|d| editable(&r, d)) {
            self.flash("This value can't be changed");
            return;
        }
        let mut f = TextField::new(r.value.clone());
        f.anchor = 0;
        self.dbg.sel = Some(r.key.clone());
        self.debug_focus(Pane::Edit);
        self.dbg.edit = Some((r.key, f));
    }

    pub fn debug_key(&mut self, vk: u16, m: &Mods) -> bool {
        if !self.debug_owns_keys() { return false }
        let key = VIRTUAL_KEY(vk);
        if self.dbg.pane == Pane::Edit && self.dbg.edit.is_none() { self.dbg.pane = Pane::Vars }
        let owner = Hit::Dbg(match self.dbg.pane { Pane::Eval => EVAL, Pane::Repl => REPL, _ => EDIT });
        if owner != Hit::Dbg(EDIT) && let Some(mut f) = self.debug_field().map(std::mem::take) {
            let used = self.expr_key(owner, vk, m, &mut f);
            if let Some(slot) = self.debug_field() { *slot = f }
            if used { return true }
        }
        // F-keys (step, resume, stop) always reach the debugger.
        if self.debug_field().is_some() {
            if matches!(key, VK_RETURN | VK_ESCAPE | VK_UP | VK_DOWN) { self.dbg.expr.close() }
            match key {
                VK_RETURN => match self.dbg.pane {
                    Pane::Eval if m.ctrl && m.shift => self.debug_add_watch(),
                    Pane::Eval => {
                        let e = self.dbg.eval.text.trim().to_owned();
                        if !e.is_empty() {
                            self.debug_remember(&e);
                            self.debug_cmd(|d| d.evaluate_field(&e));
                            self.dbg.scroll[1] = 0.0;
                        }
                    }
                    Pane::Repl => {
                        let e = self.dbg.repl.text.trim().to_owned();
                        if !e.is_empty() {
                            self.debug_remember(&e);
                            self.debug_cmd(|d| d.repl(&e));
                            self.dbg.repl.set("");
                            self.console_follow = true;
                        }
                    }
                    _ => {
                        if let Some((k, f)) = self.dbg.edit.take()
                            && let Some(r) = self.debug_rows().into_iter().find(|r| r.key == k)
                            && f.text != r.value
                            && let Some(Err(e)) = self.ide.dap.as_mut().map(|d| d.set_variable(r.parent, &r.name, &f.text))
                        {
                            self.flash(e);
                        }
                        self.dbg.pane = Pane::Vars;
                    }
                },
                VK_ESCAPE if self.dbg.pane == Pane::Edit => self.debug_focus(Pane::Vars),
                VK_ESCAPE => self.focus = Focus::Editor,
                VK_UP | VK_DOWN if self.dbg.pane == Pane::Repl || self.dbg.pane == Pane::Eval => {
                    let n = self.dbg.history.len();
                    let at = self.dbg.recall.unwrap_or(n);
                    let next = if key == VK_UP { at.saturating_sub(1) } else { (at + 1).min(n) };
                    let text = self.dbg.history.get(next).cloned().unwrap_or_default();
                    self.dbg.recall = Some(next);
                    if n > 0 && let Some(f) = self.debug_field() { f.set(text) }
                }
                VK_DOWN => {}
                _ => {
                    let hwnd = self.hwnd;
                    let Some(mut f) = self.debug_field().map(std::mem::take) else { return false };
                    let before = f.text.clone();
                    let used = f.key(vk, m, hwnd);
                    if used && owner != Hit::Dbg(EDIT) { self.expr_after(owner, &f, &before) }
                    if let Some(slot) = self.debug_field() { *slot = f }
                    return used;
                }
            }
            return true;
        }
        if key == VK_ESCAPE {
            self.focus = Focus::Editor;
            return true;
        }
        if self.debug_console { return false }
        if self.dbg.pane == Pane::Frames {
            if !matches!(key, VK_UP | VK_DOWN) || m.alt || m.ctrl { return false }
            let rows: Vec<usize> = self.frame_rows().iter().filter_map(|r| if let FrameRow::Frame(i, _) = r { Some(*i) } else { None }).collect();
            let at = self.ide.dap.as_ref().and_then(|d| rows.iter().position(|i| *i == d.frame)).unwrap_or(0);
            let next = if key == VK_DOWN { at + 1 } else { at.wrapping_sub(1) };
            if let Some(i) = rows.get(next).copied() { self.debug_frame_go(i, false) }
            return true;
        }
        let rows = self.debug_rows();
        let at = self.dbg.sel.as_ref().and_then(|k| rows.iter().position(|r| r.key == *k));
        let Some(cur) = at else {
            if matches!(key, VK_UP | VK_DOWN) && !rows.is_empty() {
                self.dbg.sel = Some(rows[0].key.clone());
                return true;
            }
            return false;
        };
        let r = &rows[cur];
        let k = r.key.clone();
        let watch = watch_index(&k);
        let mut to = cur;
        match key {
            VK_UP | VK_DOWN if m.alt && m.shift => {
                let down = key == VK_DOWN;
                if let Some(w) = watch {
                    let mut moved = false;
                    self.debug_cmd(|d| moved = d.move_watch(w, down));
                    if moved { self.dbg.sel = Some(format!("#watch{}", if down { w + 1 } else { w - 1 })) }
                }
                return true;
            }
            _ if m.alt => return false,
            VK_C if m.ctrl => { self.debug_var_show(cur, true); return true }
            _ if m.ctrl => return false,
            VK_UP => to = cur.saturating_sub(1),
            VK_DOWN => to = (cur + 1).min(rows.len() - 1),
            VK_HOME => to = 0,
            VK_END => to = rows.len() - 1,
            VK_RIGHT if r.has_children && !r.expanded => self.debug_cmd(|d| d.toggle(&k)),
            VK_RIGHT if r.has_children => to = (cur + 1).min(rows.len() - 1),
            VK_LEFT if r.has_children && r.expanded => self.debug_cmd(|d| d.toggle(&k)),
            VK_LEFT => to = rows[..cur].iter().rposition(|p| p.depth < r.depth).unwrap_or(cur),
            VK_RETURN if r.has_children => self.debug_cmd(|d| d.toggle(&k)),
            VK_F2 => { self.debug_edit(cur); return true }
            VK_DELETE | VK_BACK => match watch {
                Some(w) => self.debug_cmd(|d| d.remove_watch(w)),
                None => return false,
            },
            _ => return false,
        }
        self.dbg.sel = Some(rows[to].key.clone());
        let view = self.hit_rect(Hit::Dbg(VARS_AREA)).h;
        if view > ROW {
            let y = to as f32 * ROW;
            self.dbg.scroll[1] = self.dbg.scroll[1].min(y).max(y + ROW + 8.0 - view);
        }
        true
    }

    // ----------------------------------------------------------------- menus

    pub fn debug_var_menu(&mut self, i: usize) -> Vec<MenuItem> {
        let Some(r) = self.debug_row(i).filter(|r| !r.scope) else { return Vec::new() };
        let Some(d) = self.ide.dap.as_ref() else { return Vec::new() };
        let m = |l: &str, c| MenuItem::new(l, Action::Cmd(c));
        let mut v = Vec::new();
        let watch = watch_index(&r.key);
        if let Some(w) = watch {
            v.extend([
                MenuItem::new("Remove Watch", Action::RemoveWatch(w)).key("Delete"),
                m("Remove All Watches", "debugview.removeWatches"),
                m("Move Watch Up", "debugview.watchUp").key("Alt+Shift+Up").enabled(w > 0),
                m("Move Watch Down", "debugview.watchDown").key("Alt+Shift+Down").enabled(w + 1 < d.watches.len()),
                MenuItem::sep(),
            ]);
        }
        if editable(&r, d) { v.push(m("Set Value…", "debugview.setValue").key("F2")) }
        if self.table_for(&r).is_some() { v.push(m("View as Table", "debugview.showValue")) }
        v.push(m("Copy Value", "debugview.copyValue").key("Ctrl+C"));
        v.push(MenuItem::new("Copy Name", Action::CopyText(r.name.clone())));
        v.push(m("Show Full Value", "debugview.fullValue"));
        v.push(MenuItem::sep());
        if let Some(e) = d.expr_for_key(&r.key).filter(|_| watch.is_none()) {
            v.push(MenuItem::new("Evaluate Expression…", Action::DebugEval(e.clone())));
            v.push(MenuItem::new("Add to Watches", Action::AddWatch(e)));
        }
        v.push(m("New Watch…", "debug.watch"));
        v
    }

    pub fn debug_frame_menu(&self, i: usize) -> Vec<MenuItem> {
        let Some(d) = self.ide.dap.as_ref() else { return Vec::new() };
        let Some(f) = d.frames.get(i) else { return Vec::new() };
        let stack = d.frames.iter().map(|f| {
            let file = f.path.as_ref().and_then(|p| p.file_name()).map(|n| format!(":{}, {}", f.line, n.to_string_lossy())).unwrap_or_default();
            format!("{}{file}", f.name)
        }).collect::<Vec<_>>().join("\n");
        let m = |l: &str, c| MenuItem::new(l, Action::Cmd(c));
        vec![
            m("Jump to Source", "debug.showExecutionPoint").enabled(f.path.is_some()),
            m("Reset Frame", "debug.resetFrame").enabled(d.cap("supportsRestartFrame")),
            MenuItem::sep(),
            m(if self.dbg.show_all { "Hide Library Frames" } else { "Show All Frames" }, "debugview.allFrames"),
            MenuItem::new("Copy Stack", Action::CopyText(stack)),
        ]
    }

    pub fn debug_frame_go(&mut self, i: usize, focus_editor: bool) {
        let target = self.ide.dap.as_mut().and_then(|d| d.select_frame(i));
        self.dbg.edit = None;
        self.dbg.reveal = true;
        let keep = self.focus;
        if let Some((Some(p), line)) = target { self.goto(&p, line, 0) }
        if !focus_editor { self.focus = keep }
    }

    fn selected_var(&mut self) -> Option<usize> {
        let k = self.dbg.sel.clone()?;
        self.ide.var_keys.iter().position(|x| *x == k)
    }

    pub fn debug_view_cmd(&mut self, c: &str) {
        match c {
            "debug.rerun" => self.debug_rerun(),
            "debugview.mute" => {
                self.mute_breakpoints(!crate::model::bp::muted());
            }
            "debugview.more" => {
                let paused = self.ide.dap.as_ref().is_some_and(|d| d.state == State::Stopped);
                let m = |l: &str, k: &str, c| MenuItem::new(l, Action::Cmd(c)).key(k).enabled(paused);
                let items = vec![
                    m("Force Step Over", "Alt+Shift+F8", "debug.forceStepOver"),
                    m("Force Step Into", "Alt+Shift+F7", "debug.forceStepInto"),
                    m("Smart Step Into", "Shift+F7", "debug.smartStepInto"),
                    MenuItem::sep(),
                    m("Run to Cursor", "Alt+F9", "debug.runtocursor"),
                    m("Force Run to Cursor", "Ctrl+Alt+F9", "debug.forceRunToCursor"),
                    MenuItem::sep(),
                    m("Show Execution Point", "Alt+F10", "debug.showExecutionPoint"),
                    MenuItem::sep(),
                    m("Evaluate Expression…", "Alt+F8", "debug.evaluate"),
                    m("Reset Frame", "", "debug.resetFrame"),
                ];
                let r = self.hit_rect(Hit::Dbg(B_MORE));
                self.open_menu_below(items, r);
            }
            "debugview.allFrames" => self.dbg.show_all = !self.dbg.show_all,
            "debugview.removeWatches" => self.debug_cmd(|d| while !d.watches.is_empty() { d.remove_watch(0) }),
            "debugview.watchUp" | "debugview.watchDown" => {
                let down = c == "debugview.watchDown";
                if let Some(w) = self.dbg.sel.as_deref().and_then(watch_index) {
                    let mut moved = false;
                    self.debug_cmd(|d| moved = d.move_watch(w, down));
                    if moved { self.dbg.sel = Some(format!("#watch{}", if down { w + 1 } else { w - 1 })) }
                }
            }
            "debugview.setValue" => if let Some(i) = self.selected_var() { self.debug_edit(i) },
            "debugview.fullValue" => if let Some(i) = self.selected_var() && let Some(r) = self.debug_row(i) { self.debug_show_row(&r, false) },
            "debugview.copyValue" | "debugview.showValue" => if let Some(i) = self.selected_var() { self.debug_var_show(i, c == "debugview.copyValue") },
            _ => {}
        }
    }

    /// Stops the shown session and starts its configuration (or file) again.
    fn debug_rerun(&mut self) {
        let Some((title, program)) = self.ide.dap.as_ref().map(|d| (d.title.clone(), d.program())) else { return };
        let config = crate::model::runconfig::load(self.project.as_deref()).iter().position(|c| c.name == title);
        let file = program.filter(|p| p.is_file());
        if config.is_none() && file.is_none() {
            self.flash("Start this session again from its run configuration");
            return;
        }
        self.stop_debug();
        match (config, file) {
            (Some(i), _) => self.run_config(i, true),
            (_, Some(f)) => {
                self.goto(&f, 0, 0);
                self.debug_current();
            }
            _ => {}
        }
    }
}

/// A quoted string shows as its text, line breaks included.
pub(super) fn unquote(v: &str) -> String {
    let t = v.trim();
    let q = t.chars().next().filter(|c| matches!(c, '\'' | '"'));
    match q {
        Some(q) if t.len() >= 2 && t.ends_with(q) => {
            let mut out = String::new();
            let mut it = t[1..t.len() - 1].chars();
            while let Some(c) = it.next() {
                if c != '\\' { out.push(c); continue }
                match it.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => {}
                    Some(c @ ('\\' | '\'' | '"')) => out.push(c),
                    Some(c) => { out.push('\\'); out.push(c) }
                    None => out.push('\\'),
                }
            }
            out
        }
        _ => v.to_owned(),
    }
}

/// The whole value of a variable, wrapped; Ctrl+C copies it.
struct ValueDialog {
    name: String,
    text: String,
    scroll: f32,
    height: f32,
    view: f32,
    done: bool,
}

/// Laying out more than this on every frame would stall the window; Copy still takes all of it.
const SHOWN: usize = 60_000;

impl Dialog for ValueDialog {
    fn title(&self) -> String { self.name.clone() }
    fn size(&self) -> (f32, f32) { (640.0, 420.0) }
    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let view = R::new(r.x + 14.0, r.y, r.w - 28.0, (r.h - 48.0).max(40.0));
        self.view = view.h;
        self.scroll = self.scroll.clamp(0.0, (self.height - view.h).max(0.0));
        let cut = self.text.char_indices().nth(SHOWN).map(|c| c.0);
        app.gfx.clip(view);
        self.height = app.gfx.paragraph(&self.text[..cut.unwrap_or(self.text.len())], R::new(view.x, view.y - self.scroll, view.w - 14.0, view.h), Font::Code12, t.fg);
        app.gfx.unclip();
        app.vscroll(view, self.height, self.scroll, None);
        if cut.is_some() {
            app.gfx.text("The end is not shown. Copy takes the whole value.", R::new(view.x, r.b() - 40.0, view.w - 100.0, 28.0), Font::Ui12, t.fg_muted, Align::Left);
        }
        app.ui_button(R::new(view.r() - 80.0, r.b() - 40.0, 80.0, 28.0), "Copy", false, true, Hit::Dialog(1));
    }
    fn click(&mut self, app: &mut App, id: u32, _: f32, _: f32, _: u32) {
        if id == 1 { super::sys::clipboard_set(app.hwnd, &self.text) }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_C if m.ctrl => super::sys::clipboard_set(app.hwnd, &self.text),
            VK_DOWN => self.scroll += 20.0,
            VK_UP => self.scroll -= 20.0,
            VK_NEXT => self.scroll += self.view - 20.0,
            VK_PRIOR => self.scroll -= self.view - 20.0,
            VK_HOME => self.scroll = 0.0,
            VK_END => self.scroll = self.height,
            _ => return false,
        }
        true
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) { self.scroll += lines * 20.0 }
    fn done(&self) -> bool { self.done }
    fn as_any(&mut self) -> &mut dyn std::any::Any { self }
}

#[cfg(test)]
#[path = "debug_view_tests.rs"]
mod tests;
