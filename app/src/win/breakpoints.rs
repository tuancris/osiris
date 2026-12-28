//! Breakpoints: the properties popover of the gutter, the Breakpoints dialog, and keeping line
//! breakpoints (and bookmarks) on their code while the text changes, as in OpenIDEA's
//! `features/debugger`. The data lives in `model::bp`.

use super::app::{App, Hit};
use super::dialogs::InputDialog;
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::panel::Dialog;
use super::ui::TextField;
use crate::icons::{self, Icon};
use crate::model::bp::{self, Filter};
use crate::model::dap;
use ropey::{Rope, RopeSlice};
use std::any::Any;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

macro_rules! bp_icon {
    ($n:literal) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/breakpoints/", $n, ".svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/breakpoints/", $n, "_dark.svg"))),
        }
    };
}
const MUTED: Icon = bp_icon!("breakpointMuted");
const VALID: Icon = bp_icon!("breakpointValid");
const METHOD: Icon = bp_icon!("breakpointMethod");

// ------------------------------------------------------------ line tracking

fn same(a: RopeSlice, b: RopeSlice) -> bool {
    let trim = |s: RopeSlice| {
        let mut n = s.len_chars();
        while n > 0 && matches!(s.char(n - 1), '\n' | '\r') {
            n -= 1;
        }
        n
    };
    let (x, y) = (trim(a), trim(b));
    x == y && a.slice(..x) == b.slice(..y)
}

/// Where each of `lines` of `old` is in `new`; `None` when it was deleted.
pub fn map_lines(old: &Rope, new: &Rope, lines: &BTreeSet<usize>) -> Vec<(usize, Option<usize>)> {
    let (n, m) = (old.len_lines(), new.len_lines());
    let head = old.lines().zip(new.lines()).take_while(|(a, b)| same(*a, *b)).count();
    let most = n.min(m) - head;
    let tail = (0..most).take_while(|&i| same(old.line(n - 1 - i), new.line(m - 1 - i))).count();
    let (old_end, new_end) = (n - tail, m - tail);
    lines
        .iter()
        .map(|&l| {
            let to = if l < head || l >= n {
                Some(l)
            } else if l >= old_end {
                Some(l + m - n)
            } else {
                // Inside the changed part: the same text nearest to where it was, else the same offset.
                let text = old.line(l).to_string();
                let text = text.trim();
                let moved = (!text.is_empty())
                    .then(|| (head..new_end).filter(|&k| new.line(k).to_string().trim() == text).min_by_key(|k| k.abs_diff(l)))
                    .flatten();
                // Fewer lines are left: lines past the new end were deleted.
                moved.or((l < new_end).then_some(l))
            };
            (l, to)
        })
        .collect()
}

/// Whether a line has anything besides whitespace and comments.
fn has_code(text: &str, spans: &[crate::model::highlight::Span]) -> bool {
    use ide_language::SyntaxHighlightKind as K;
    text.chars().enumerate().any(|(i, c)| {
        !c.is_whitespace() && !spans.iter().any(|s| matches!(s.kind, K::Comment | K::DocComment) && (s.start as usize..s.end as usize).contains(&i))
    })
}

/// How a line breakpoint is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Look {
    Normal,
    Disabled,
    Muted,
    Unverified,
    Verified,
    Conditional,
    Log,
}

fn look_of(p: &bp::Props, verified: Option<bool>, muted: bool) -> Look {
    if !p.enabled {
        Look::Disabled
    } else if muted {
        Look::Muted
    } else if verified == Some(false) {
        Look::Unverified
    } else if !p.suspend {
        Look::Log
    } else if !p.condition.trim().is_empty() || !p.hit.trim().is_empty() {
        Look::Conditional
    } else if verified == Some(true) {
        Look::Verified
    } else {
        Look::Normal
    }
}

impl App {
    /// Moves breakpoints and bookmarks along with the text edited since the last call.
    pub fn track_lines(&mut self) {
        let mut moved = Vec::new();
        for od in &self.docs {
            let Some(path) = &od.doc.path else { continue };
            if !self.ide.breakpoints.contains_key(path) && !self.ide.bookmarks.contains_key(path) {
                self.ide.line_text.remove(path);
                continue;
            }
            match self.ide.line_text.get(path) {
                Some(old) if old.is_instance(&od.doc.rope) => {}
                old => moved.push((path.clone(), old.cloned(), od.doc.rope.clone())),
            }
        }
        for (path, old, new) in moved {
            if let Some(old) = old {
                if let Some(set) = self.ide.breakpoints.get(&path) {
                    let map = map_lines(&old, &new, set);
                    if map.iter().any(|(a, b)| Some(*a) != *b) {
                        bp::remap(&path, &map);
                        let set: BTreeSet<usize> = map.iter().filter_map(|m| m.1).collect();
                        if set.is_empty() { self.ide.breakpoints.remove(&path); } else { self.ide.breakpoints.insert(path.clone(), set); }
                        self.ide.lines_moved = true;
                    }
                }
                if let Some(set) = self.ide.bookmarks.get(&path) {
                    let map = map_lines(&old, &new, set);
                    if map.iter().any(|(a, b)| Some(*a) != *b) {
                        super::navwin::bookmarks::remap(self, &path, &map);
                        let set: BTreeSet<usize> = map.iter().filter_map(|m| m.1).collect();
                        if set.is_empty() { self.ide.bookmarks.remove(&path); } else { self.ide.bookmarks.insert(path.clone(), set); }
                        self.ide.lines_moved = true;
                    }
                }
            }
            self.ide.line_text.insert(path, new);
        }
    }

    /// Saves lines moved by typing, once it pauses.
    pub fn save_moved_lines(&mut self) {
        self.track_lines();
        if std::mem::take(&mut self.ide.lines_moved) {
            self.save_breakpoints();
            super::actions::gaps::persist_bookmarks(self);
        }
    }

    fn save_breakpoints(&self) {
        if let Some(p) = &self.project {
            bp::save(p, &self.ide.breakpoints);
        }
    }

    /// Tells every debug session about a file's breakpoints and stores them.
    pub fn breakpoints_changed(&mut self, path: &Path) {
        let set = self.ide.breakpoints.get(path).cloned().unwrap_or_default();
        if set.is_empty() {
            self.ide.breakpoints.remove(path);
        }
        for d in self.ide.background.iter_mut().map(|(d, _)| d).chain(self.ide.dap.as_mut()) {
            d.set_breakpoints(path, &set);
        }
        self.save_breakpoints();
    }

    fn resend_all_breakpoints(&mut self) {
        let all = self.ide.breakpoints.clone();
        for d in self.ide.background.iter_mut().map(|(d, _)| d).chain(self.ide.dap.as_mut()) {
            d.resend_breakpoints(&all);
        }
    }

    pub fn mute_breakpoints(&mut self, on: bool) {
        bp::set_muted(on);
        self.resend_all_breakpoints();
    }

    /// Text typed in a breakpoint popup reaches the debugger once that popup is closed.
    pub fn flush_breakpoints(&mut self) {
        if self.dialog.is_none() {
            for p in std::mem::take(&mut self.ide.bp_edited) {
                self.breakpoints_changed(&p);
            }
        }
    }

    fn breakpoint_at(&self, path: &Path, line: usize) -> bool {
        self.ide.breakpoints.get(path).is_some_and(|s| s.contains(&line))
    }

    pub fn add_breakpoint(&mut self, path: &Path, line: usize, f: impl FnOnce(&mut bp::Props)) {
        self.track_lines();
        self.ide.breakpoints.entry(path.to_path_buf()).or_default().insert(line);
        bp::forget(path, line);
        bp::update(path, line, f);
        self.breakpoints_changed(path);
    }

    pub fn remove_breakpoint(&mut self, path: &Path, line: usize) {
        if let Some(s) = self.ide.breakpoints.get_mut(path) {
            s.remove(&line);
        }
        bp::forget(path, line);
        self.breakpoints_changed(path);
    }

    fn line_has_code(&self, line: usize) -> bool {
        let Some(od) = self.doc() else { return false };
        let none = Vec::new();
        let spans = if od.hl.version == od.doc.version { od.hl.lines.get(line).unwrap_or(&none) } else { &none };
        has_code(&od.doc.line_text(line), spans)
    }

    /// Toggle Line Breakpoint. Blank and comment-only lines take none.
    pub fn toggle_breakpoint_at(&mut self, line: usize) {
        let Some(path) = self.doc().and_then(|d| d.doc.path.clone()) else { return };
        self.track_lines();
        if self.breakpoint_at(&path, line) {
            self.remove_breakpoint(&path, line);
        } else if !super::runopts::takes_breakpoints(&path) {
            self.flash("This language has no debugger. Settings › Debugger allows breakpoints in any file");
        } else if self.line_has_code(line) {
            self.add_breakpoint(&path, line, |_| {});
        }
    }

    pub fn toggle_breakpoint_enabled(&mut self, path: &Path, line: usize) {
        if self.breakpoint_at(path, line) {
            bp::update(path, line, |p| p.enabled = !p.enabled);
            self.breakpoints_changed(path);
        }
    }

    pub fn toggle_temporary_breakpoint(&mut self, path: &Path, line: usize) {
        if !self.breakpoint_at(path, line) {
            if self.line_has_code(line) && super::runopts::takes_breakpoints(path) {
                self.add_breakpoint(path, line, |p| p.temporary = true);
            }
        } else if bp::props(path, line).temporary {
            self.remove_breakpoint(path, line);
        } else {
            self.flash("A permanent breakpoint already exists here");
        }
    }

    /// A left click in the breakpoint area. On a free line Shift adds a logging breakpoint and
    /// opens its properties, Alt one that is removed once hit.
    pub fn breakpoint_click(&mut self, line: usize, m: &Mods, x: f32, y: f32) {
        let Some(path) = self.doc().and_then(|d| d.doc.path.clone()) else { return };
        self.track_lines();
        if !m.shift && !m.alt {
            self.toggle_breakpoint_at(line);
        } else if !self.breakpoint_at(&path, line) && self.line_has_code(line) {
            if m.alt {
                self.add_breakpoint(&path, line, |p| p.temporary = true);
            } else {
                self.add_breakpoint(&path, line, |p| {
                    p.suspend = false;
                    p.log_hit = true;
                });
                self.breakpoint_popover(path, line, x, y);
            }
        }
    }

    pub fn breakpoint_popover(&mut self, path: PathBuf, line: usize, x: f32, y: f32) {
        self.open_dialog(Box::new(Popover { fields: Fields::new(path, line, false), at: (x, y), done: false }));
    }

    pub fn view_breakpoints(&mut self) {
        self.track_lines();
        let here = self.doc().and_then(|d| Some((d.doc.path.clone()?, d.doc.line_col(d.doc.caret).0)));
        let mut d = Manager::default();
        if let Some((p, l)) = here.filter(|(p, l)| self.breakpoint_at(p, *l)) {
            d.sel = Some(Row::Line(p, l));
        }
        self.open_dialog(Box::new(d));
    }

    pub fn breakpoint_look(&self, path: &Path, line: usize) -> Look {
        let verified = self.ide.dap.as_ref().filter(|d| d.is_active()).and_then(|d| d.verified.get(&(path.to_path_buf(), line))).map(Result::is_ok);
        look_of(&bp::props(path, line), verified, bp::muted())
    }

    /// The marker centred on (`cx`, `cy`), `d` wide.
    pub fn paint_breakpoint(&self, look: Look, cx: f32, cy: f32, d: f32) {
        let t = self.theme;
        let r = d / 2.0;
        match look {
            Look::Muted => self.gfx.icon(MUTED, t.dark, cx - r, cy - r, d),
            Look::Verified => self.gfx.icon(VALID, t.dark, cx - r, cy - r, d),
            Look::Disabled => self.gfx.stroke_round(R::new(cx - r + 0.75, cy - r + 0.75, d - 1.5, d - 1.5), r - 0.75, t.danger, 1.5),
            Look::Log => {
                let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\"><path d=\"M8 1L15 8L8 15L1 8Z\" fill=\"#{:06x}\"/></svg>", t.danger >> 8);
                self.gfx.catalog_svg(&svg, cx - r, cy - r, d);
            }
            _ => {
                self.gfx.fill_round(R::new(cx - r, cy - r, d, d), r, if look == Look::Unverified { t.line_number } else { t.danger });
                if look == Look::Conditional {
                    self.gfx.ellipse(cx, cy, d * 0.17, t.island);
                }
            }
        }
    }

    /// `file.py:12`, the name cut short when it doesn't fit. Returns the used width.
    fn paint_location(&self, path: &Path, line: usize, r: R, font: Font) -> f32 {
        let c = self.theme.fg_strong;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let num = format!(":{}", line + 1);
        let nw = self.gfx.measure(&num, font);
        let w = self.gfx.measure(&name, font).min((r.w - nw).max(0.0));
        self.gfx.text(&name, R::new(r.x, r.y, w + 1.0, r.h), font, c, Align::Left);
        self.gfx.text(&num, R::new(r.x + w, r.y, nw + 2.0, r.h), font, c, Align::Left);
        w + nw
    }

    fn paint_link(&mut self, label: &str, x: f32, y: f32, hit: Hit) -> f32 {
        let w = self.gfx.measure(label, Font::Ui13);
        let r = R::new(x, y, w, 24.0);
        self.gfx.text(label, r, Font::Ui13, self.theme.link, Align::Left);
        if self.hover_is(hit) {
            self.gfx.fill(R::new(x, y + 20.0, w, 1.0), self.theme.link);
        }
        self.push_hit(r, hit);
        w
    }
}

// --------------------------------------------------------------- properties

const ENABLED: u32 = 1;
const SUSPEND: u32 = 2;
const COND: u32 = 3;
const HIT: u32 = 4;
const LOG_HIT: u32 = 5;
const LOG_ON: u32 = 6;
const LOG: u32 = 7;
const ONCE: u32 = 8;
const REMOVE: u32 = 9;
const DONE: u32 = 10;
const MORE: u32 = 11;
const GO: u32 = 12;
const MUTE: u32 = 13;
const ADD_METHOD: u32 = 14;
const REMOVE_ALL: u32 = 15;
const LIST: u32 = 16;
const ROW: u32 = 1000;
const CHECK: u32 = 100_000;
const FILTER: u32 = 200_000;

/// The editable properties of one line breakpoint, shared by the popover and the dialog.
struct Fields {
    path: PathBuf,
    line: usize,
    cond: TextField,
    hit: TextField,
    log: TextField,
    log_on: bool,
    /// Offer "Remove once hit" (only the dialog does).
    once: bool,
    /// The field with the caret: `COND`, `HIT` or `LOG`; 0 = none.
    focus: u32,
    rects: [R; 3],
}

impl Fields {
    fn new(path: PathBuf, line: usize, once: bool) -> Self {
        let p = bp::props(&path, line);
        let log_on = !p.log.trim().is_empty();
        Fields {
            cond: TextField::new(p.condition).placeholder("e.g. order.total > 100"),
            hit: TextField::new(p.hit).placeholder("e.g. 5 or >= 3"),
            log: TextField::new(p.log).placeholder("Expression"),
            focus: if once { 0 } else { COND },
            rects: [R::default(); 3],
            path,
            line,
            log_on,
            once,
        }
    }

    fn height(&self) -> f32 {
        28.0 * 2.0 + 58.0 * 2.0 + 8.0 + 20.0 + 26.0 * (2.0 + self.once as u8 as f32) + if self.log_on { 36.0 } else { 0.0 }
    }

    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let p = bp::props(&self.path, self.line);
        let mut y = r.y;
        app.ui_checkbox(r.x, y, "Enabled", p.enabled, Hit::Dialog(ENABLED));
        y += 28.0;
        app.ui_checkbox(r.x, y, "Suspend", p.suspend, Hit::Dialog(SUSPEND));
        y += 28.0;
        for (i, (label, id)) in [("Condition", COND), ("Hit count", HIT)].into_iter().enumerate() {
            app.gfx.text(label, R::new(r.x, y, r.w, 22.0), Font::Ui13, t.fg_muted, Align::Left);
            let f = R::new(r.x, y + 22.0, r.w, 28.0);
            self.rects[i] = f;
            let field = if id == COND { &mut self.cond } else { &mut self.hit };
            app.ui_field(field, f, self.focus == id, Hit::Dialog(id));
            y += 58.0;
        }
        // The "Actions" group.
        let top = y + 8.0;
        let h = r.y + self.height() - top;
        app.gfx.stroke_round(R::new(r.x, top, r.w, h), 4.0, t.border_popup, 1.0);
        let lw = app.gfx.measure("Actions", Font::Ui13);
        app.gfx.fill(R::new(r.x + 10.0, top - 1.0, lw + 8.0, 3.0), if t.dark { t.button_bg } else { t.elev });
        app.gfx.text("Actions", R::new(r.x + 14.0, top - 10.0, lw + 2.0, 20.0), Font::Ui13, t.fg_muted, Align::Left);
        let x = r.x + 12.0;
        y = top + 12.0;
        app.ui_checkbox(x, y, "\"Breakpoint hit\" message", p.log_hit, Hit::Dialog(LOG_HIT));
        y += 26.0;
        app.ui_checkbox(x, y, "Evaluate and log", self.log_on, Hit::Dialog(LOG_ON));
        y += 26.0;
        if self.log_on {
            self.rects[2] = R::new(x, y + 2.0, r.w - 24.0, 28.0);
            app.ui_field(&mut self.log, self.rects[2], self.focus == LOG, Hit::Dialog(LOG));
            y += 36.0;
        }
        if self.once {
            app.ui_checkbox(x, y, "Remove once hit", p.temporary, Hit::Dialog(ONCE));
        }
    }

    fn field(&mut self) -> Option<&mut TextField> {
        match self.focus {
            COND => Some(&mut self.cond),
            HIT => Some(&mut self.hit),
            LOG if self.log_on => Some(&mut self.log),
            _ => None,
        }
    }

    /// Stores the typed text; sessions get it from [`App::flush_breakpoints`].
    fn store(&self, app: &mut App) {
        let log = if self.log_on { self.log.text.trim().to_owned() } else { String::new() };
        bp::update(&self.path, self.line, |p| {
            p.condition = self.cond.text.trim().to_owned();
            p.hit = self.hit.text.trim().to_owned();
            p.log = log;
        });
        app.ide.bp_edited.insert(self.path.clone());
    }

    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            COND | HIT | LOG => {
                self.focus = id;
                let r = self.rects[match id { COND => 0, HIT => 1, _ => 2 }];
                if let Some(f) = self.field() {
                    f.click(app, r, x, y, super::input::mods().shift, clicks);
                }
                return;
            }
            LOG_ON => {
                self.log_on = !self.log_on;
                self.focus = if self.log_on { LOG } else { 0 };
                self.store(app);
            }
            ENABLED | SUSPEND | LOG_HIT | ONCE => bp::update(&self.path, self.line, |p| {
                let v = match id {
                    ENABLED => &mut p.enabled,
                    SUSPEND => &mut p.suspend,
                    LOG_HIT => &mut p.log_hit,
                    _ => &mut p.temporary,
                };
                *v = !*v;
            }),
            _ => return,
        }
        app.breakpoints_changed(&self.path.clone());
    }

    /// The condition and the logged expression complete with the language server.
    fn completes(&self) -> bool {
        matches!(self.focus, COND | LOG)
    }

    fn ask(&mut self, app: &mut App, explicit: bool) {
        let (owner, path, line) = (Hit::Dialog(self.focus), self.path.clone(), self.line);
        if let Some(f) = self.field() { app.expr_ask(owner, f, explicit, Some((&path, line))) }
    }

    fn popup_key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if !app.dbg.expr.open() { return false }
        let used = self.field().is_some_and(|f| app.dbg.expr.key(VIRTUAL_KEY(vk), m, f));
        if used { self.store(app) }
        used
    }

    fn popup_click(&mut self, app: &mut App, id: u32) -> bool {
        use super::expr::DIALOG_ROW;
        if app.dbg.expr.open() && (DIALOG_ROW - 1..DIALOG_ROW + 100).contains(&id) {
            if id >= DIALOG_ROW && let Some(f) = self.field() {
                app.dbg.expr.pick((id - DIALOG_ROW) as usize, f);
                self.store(app);
            }
            return true;
        }
        app.dbg.expr.close();
        false
    }

    fn paint_popup(&mut self, app: &mut App) {
        use super::expr::DIALOG_ROW;
        if !self.completes() { return }
        let (owner, r) = (Hit::Dialog(self.focus), self.rects[if self.focus == COND { 0 } else { 2 }]);
        if let Some(f) = self.field() {
            app.paint_expr(owner, f, r, Hit::Dialog(DIALOG_ROW - 1), |k| Hit::Dialog(DIALOG_ROW + k as u32));
        }
    }

    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if self.popup_key(app, vk, m) { return true }
        if self.completes() && VIRTUAL_KEY(vk) == VK_SPACE && m.ctrl && !m.alt && !m.shift {
            self.ask(app, true);
            return true;
        }
        let hwnd = app.hwnd;
        let before = self.field().map(|f| f.text.clone());
        let used = self.field().is_some_and(|f| f.key(vk, m, hwnd));
        if used {
            self.store(app);
            if self.completes() && self.field().map(|f| f.text.clone()) != before { self.ask(app, false) } else { app.dbg.expr.close() }
        }
        used
    }

    fn char(&mut self, app: &mut App, ch: char) -> bool {
        let used = self.field().is_some_and(|f| f.char(ch));
        if used {
            self.store(app);
            if self.completes() { self.ask(app, false) }
        }
        used
    }
}

/// The popover of a right click on a breakpoint.
struct Popover {
    fields: Fields,
    at: (f32, f32),
    done: bool,
}

const TITLE: f32 = 36.0;
const FOOT: f32 = 44.0;

impl Dialog for Popover {
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(R::new(self.at.0, self.at.1, 1.0, 1.0))
    }
    fn title(&self) -> String {
        "Breakpoint properties".into()
    }
    fn size(&self) -> (f32, f32) {
        (400.0, TITLE + self.fields.height() + 12.0 + FOOT)
    }
    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        // The "Actions" caption sits on the group's border, on this surface.
        let old = (app.theme.button_bg, app.theme.elev);
        app.theme.button_bg = t.popup;
        app.theme.elev = t.popup;
        let look = if bp::props(&self.fields.path, self.fields.line).enabled { Look::Normal } else { Look::Disabled };
        app.paint_breakpoint(look, r.x + 17.0, r.y + TITLE / 2.0, 9.0);
        app.paint_location(&self.fields.path, self.fields.line, R::new(r.x + 30.0, r.y, r.w - 42.0, TITLE), Font::Ui13Bold);
        self.fields.paint(app, R::new(r.x + 12.0, r.y + TITLE, r.w - 24.0, 0.0));
        (app.theme.button_bg, app.theme.elev) = old;
        let y = r.b() - FOOT;
        app.gfx.fill(R::new(r.x, y, r.w, 1.0), t.border_popup);
        let w = app.paint_link("More", r.x + 12.0, y + 10.0, Hit::Dialog(MORE));
        app.gfx.text(if cfg!(target_os = "macos") { "⇧⌘F8" } else { "Ctrl+Shift+F8" }, R::new(r.x + 20.0 + w, y + 10.0, 110.0, 24.0), Font::Ui12, t.fg_muted, Align::Left);
        let (rw, dw) = (app.button_w("Remove"), app.button_w("Done"));
        app.ui_button(R::new(r.r() - 12.0 - dw - 8.0 - rw, y + 9.0, rw, 26.0), "Remove", false, true, Hit::Dialog(REMOVE));
        app.ui_button(R::new(r.r() - 12.0 - dw, y + 9.0, dw, 26.0), "Done", true, true, Hit::Dialog(DONE));
        self.fields.paint_popup(app);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if self.fields.popup_click(app, id) { return }
        match id {
            DONE => self.done = true,
            REMOVE => {
                app.remove_breakpoint(&self.fields.path.clone(), self.fields.line);
                self.done = true;
            }
            MORE => {
                self.done = true;
                let mut d = Manager::default();
                d.sel = Some(Row::Line(self.fields.path.clone(), self.fields.line));
                app.open_dialog(Box::new(d));
            }
            _ => self.fields.click(app, id, x, y, clicks),
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if self.fields.popup_key(app, vk, m) { return true }
        if VIRTUAL_KEY(vk) == VK_RETURN {
            self.done = true;
            return true;
        }
        self.fields.key(app, vk, m)
    }
    fn char(&mut self, app: &mut App, ch: char) -> bool {
        self.fields.char(app, ch)
    }
    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, COND | HIT | LOG)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

// ------------------------------------------------------------------- dialog

#[derive(Clone, PartialEq, Debug)]
enum Row {
    Section(&'static str),
    Line(PathBuf, usize),
    Method(String),
}

/// Run › View Breakpoints.
#[derive(Default)]
struct Manager {
    sel: Option<Row>,
    rows: Vec<Row>,
    filters: Vec<(String, Filter, bool)>,
    fields: Option<Fields>,
    list: R,
    aux: R,
    scroll: f32,
    aux_scroll: f32,
    /// Bring the selected row into view on the next paint.
    show: bool,
    done: bool,
}

const ROW_H: f32 = 24.0;

impl Manager {
    fn select(&mut self, row: Row) {
        self.fields = None;
        self.sel = Some(row);
        self.show = true;
    }

    fn refresh(&mut self, app: &App) {
        self.rows.clear();
        let lines: Vec<Row> = app.ide.breakpoints.iter().flat_map(|(p, s)| s.iter().map(|&l| Row::Line(p.clone(), l))).collect();
        let methods: Vec<Row> = dap::function_breakpoints().into_iter().map(Row::Method).collect();
        for (title, list) in [("Line Breakpoints", lines), ("Method Breakpoints", methods)] {
            if !list.is_empty() {
                self.rows.push(Row::Section(title));
                self.rows.extend(list);
            }
        }
        if self.sel.as_ref().is_none_or(|s| !self.rows.contains(s)) {
            self.sel = self.rows.get(1).cloned();
            self.fields = None;
        }
        match &self.sel {
            Some(Row::Line(p, l)) => {
                if self.fields.is_none() {
                    self.fields = Some(Fields::new(p.clone(), *l, true));
                }
            }
            _ => self.fields = None,
        }
        self.filters = bp::exception_groups().into_iter().flat_map(|(a, l)| l.into_iter().map(move |(f, on)| (a.clone(), f, on))).collect();
    }

    fn go(&mut self, app: &mut App) {
        if let Some(Row::Line(p, l)) = self.sel.clone() {
            app.goto(&p, l, 0);
            app.ensure_caret_visible();
            app.focus_before_dialog = Some(super::app::Focus::Editor);
            self.done = true;
        }
    }

    fn remove(&mut self, app: &mut App) {
        let at = self.rows.iter().position(|r| Some(r) == self.sel.as_ref());
        match self.sel.take() {
            Some(Row::Line(p, l)) => app.remove_breakpoint(&p, l),
            Some(Row::Method(n)) => {
                dap::toggle_function_breakpoint(&n);
                app.resend_all_breakpoints();
            }
            _ => return,
        }
        self.fields = None;
        // The neighbour is selected next, so several can be removed in a row.
        let next = at.and_then(|i| self.rows.get(i + 1).filter(|r| !matches!(r, Row::Section(_))).or_else(|| self.rows.get(i.checked_sub(1)?)));
        self.sel = next.filter(|r| !matches!(r, Row::Section(_))).cloned();
    }

    fn step(&mut self, down: bool) {
        let at = self.rows.iter().position(|r| Some(r) == self.sel.as_ref()).unwrap_or(0);
        let pick = |r: &&Row| !matches!(r, Row::Section(_));
        let to = if down { self.rows[(at + 1).min(self.rows.len())..].iter().find(pick) } else { self.rows[..at].iter().rfind(pick) };
        if let Some(r) = to.cloned() {
            self.select(r);
        }
    }

    fn paint_list(&mut self, app: &mut App) {
        let t = app.theme;
        let (r, n) = (self.list, self.rows.len());
        if n == 0 {
            app.gfx.paragraph("No breakpoints. Click a line number to add one.", R::new(r.x + 16.0, r.y + 14.0, r.w - 32.0, 20.0), Font::Ui13, t.fg_faint);
            return;
        }
        if std::mem::take(&mut self.show)
            && let Some(i) = self.rows.iter().position(|r| Some(r) == self.sel.as_ref())
        {
            let y = i as f32 * ROW_H;
            self.scroll = self.scroll.min(y).max(y + ROW_H - r.h);
        }
        self.scroll = self.scroll.clamp(0.0, (n as f32 * ROW_H - r.h).max(0.0));
        app.push_hit(r, Hit::Dialog(LIST));
        app.gfx.clip(r);
        let root = app.project.clone().unwrap_or_default();
        let muted = bp::muted();
        for (i, row) in self.rows.iter().enumerate() {
            let y = r.y + i as f32 * ROW_H - self.scroll;
            // Partly covered rows are painted but take no clicks outside the list.
            if y + ROW_H <= r.y || y >= r.b() {
                continue;
            }
            let rr = R::new(r.x + 4.0, y, r.w - 8.0, ROW_H);
            if let Row::Section(s) = row {
                app.gfx.text(s, R::new(r.x + 10.0, y, r.w - 20.0, ROW_H), Font::Ui12, t.fg_muted, Align::Left);
                continue;
            }
            app.ui_row_bg(rr, Some(row) == self.sel.as_ref(), true, Hit::Dialog(ROW + i as u32));
            match row {
                Row::Line(p, l) => {
                    let props = bp::props(p, *l);
                    app.ui_checkbox(rr.x + 6.0, y, "", props.enabled, Hit::Dialog(CHECK + i as u32));
                    app.paint_breakpoint(if !props.enabled || muted { Look::Disabled } else { app.breakpoint_look(p, *l) }, rr.x + 38.0, y + 12.0, 9.0);
                    let mut right = rr.r() - 8.0;
                    for tag in [
                        props.temporary.then_some("temp"),
                        if !props.suspend { Some("log") } else if !props.condition.is_empty() || !props.hit.is_empty() { Some("if") } else { None },
                    ].into_iter().flatten() {
                        let w = app.gfx.measure(tag, Font::Code12);
                        right -= w;
                        app.gfx.text(tag, R::new(right, y, w + 1.0, ROW_H), Font::Code12, t.syntax(ide_language::SyntaxHighlightKind::Keyword), Align::Left);
                        right -= 8.0;
                    }
                    let x = rr.x + 50.0;
                    let w = app.paint_location(p, *l, R::new(x, y, right - x, ROW_H), Font::Ui13);
                    let rel = p.strip_prefix(&root).unwrap_or(p);
                    let dir = rel.parent().map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                    if right - x - w > 30.0 {
                        app.gfx.text(&dir, R::new(x + w + 8.0, y, right - x - w - 8.0, ROW_H), Font::Ui12, t.fg_muted, Align::Right);
                    }
                }
                Row::Method(n) => {
                    app.gfx.icon(METHOD, t.dark, rr.x + 6.0, y + 5.0, 14.0);
                    app.gfx.text(n, R::new(rr.x + 28.0, y, rr.w - 36.0, ROW_H), Font::Ui13, t.fg_strong, Align::Left);
                }
                Row::Section(_) => {}
            }
        }
        app.gfx.unclip();
        app.ui_vscroll(r, n as f32 * ROW_H, self.scroll, None);
    }

    fn aux_height(&self) -> f32 {
        let mut names: Vec<_> = self.filters.iter().map(|f| &f.0).collect();
        names.dedup();
        26.0 + (self.filters.len() + names.len()) as f32 * ROW_H + 6.0
    }

    fn paint_filters(&mut self, app: &mut App) {
        let t = app.theme;
        let r = self.aux;
        app.gfx.fill(R::new(r.x, r.y, r.w, 1.0), t.border_popup);
        self.aux_scroll = self.aux_scroll.clamp(0.0, (self.aux_height() - r.h).max(0.0));
        let clip = R::new(r.x, r.y + 1.0, r.w, r.h - 1.0);
        app.gfx.clip(clip);
        let mut y = r.y + 2.0 - self.aux_scroll;
        app.gfx.text("Exception Breakpoints", R::new(r.x + 10.0, y, r.w - 20.0, ROW_H), Font::Ui13Bold, t.fg_strong, Align::Left);
        y += 26.0;
        let mut last = "";
        for (i, (adapter, f, on)) in self.filters.iter().enumerate() {
            if adapter != last {
                app.gfx.text(adapter, R::new(r.x + 10.0, y, r.w - 20.0, ROW_H), Font::Ui12, t.fg_muted, Align::Left);
                last = adapter;
                y += ROW_H;
            }
            if y >= clip.y - 4.0 && y + ROW_H <= clip.b() + 4.0 {
                app.ui_checkbox(r.x + 10.0, y, &f.label, *on, Hit::Dialog(FILTER + i as u32));
            }
            y += ROW_H;
        }
        app.gfx.unclip();
        app.ui_vscroll(clip, self.aux_height(), self.aux_scroll, None);
    }

    fn paint_detail(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let Some(sel) = self.sel.clone() else { return };
        let (gw, rw) = (app.button_w("Go to Source"), app.button_w("Remove"));
        let mut right = r.r() - rw;
        app.ui_button(R::new(right, r.y, rw, 26.0), "Remove", false, true, Hit::Dialog(REMOVE));
        match sel {
            Row::Line(p, l) => {
                right -= gw + 8.0;
                app.ui_button(R::new(right, r.y, gw, 26.0), "Go to Source", false, true, Hit::Dialog(GO));
                app.paint_location(&p, l, R::new(r.x, r.y, right - r.x - 8.0, 26.0), Font::Ui13Bold);
                let mut y = r.y + 34.0;
                let state = app.ide.dap.as_ref().filter(|d| d.is_active()).and_then(|d| d.verified.get(&(p, l))).cloned();
                if let Some(s) = state {
                    app.gfx.text(&s.err().unwrap_or_else(|| "Verified".into()), R::new(r.x, y, r.w, 18.0), Font::Ui12, t.fg_muted, Align::Left);
                    y += 22.0;
                }
                if let Some(f) = &mut self.fields {
                    f.paint(app, R::new(r.x, y, r.w, 0.0));
                }
            }
            Row::Method(n) => {
                app.gfx.icon(METHOD, t.dark, r.x, r.y + 6.0, 14.0);
                app.gfx.text(&n, R::new(r.x + 22.0, r.y, right - r.x - 30.0, 26.0), Font::Ui13Bold, t.fg_strong, Align::Left);
                app.gfx.paragraph("The program stops when it enters a function with this name.", R::new(r.x, r.y + 36.0, r.w, 20.0), Font::Ui13, t.fg_muted);
            }
            Row::Section(_) => {}
        }
    }
}

impl Dialog for Manager {
    fn title(&self) -> String {
        "Breakpoints".into()
    }
    fn size(&self) -> (f32, f32) {
        (760.0, 520.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (560.0, 500.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        self.refresh(app);
        // Content starts right below the title bar, as the list header has its own border.
        let body = R::new(body.x, body.y - 12.0, body.w, body.h + 12.0);
        let foot = body.b() - 44.0;
        app.gfx.fill(R::new(body.x, body.y, body.w, 1.0), t.border_popup);
        app.gfx.fill(R::new(body.x, foot, body.w, 1.0), t.border_popup);
        let lw = (body.w * 0.38).max(216.0).round();
        app.gfx.fill(R::new(body.x + lw, body.y, 1.0, foot - body.y), t.border_popup);
        app.ui_checkbox(body.x + 10.0, body.y + 7.0, "Mute breakpoints", bp::muted(), Hit::Dialog(MUTE));
        app.ui_icon_button(body.x + lw - 60.0, body.y + 7.0, icons::ADD, Hit::Dialog(ADD_METHOD), true);
        app.ui_icon_button(body.x + lw - 32.0, body.y + 7.0, icons::DELETE, Hit::Dialog(REMOVE_ALL), !self.rows.is_empty());
        app.gfx.fill(R::new(body.x, body.y + 38.0, lw, 1.0), t.border_popup);
        let area = R::new(body.x, body.y + 39.0, lw, foot - body.y - 39.0);
        let ah = self.aux_height().min((area.h * 0.42).floor());
        self.list = R::new(area.x, area.y + 2.0, area.w, area.h - ah - 2.0);
        self.aux = R::new(area.x, area.b() - ah, area.w, ah);
        self.paint_list(app);
        self.paint_filters(app);
        self.paint_detail(app, R::new(body.x + lw + 13.0, body.y + 12.0, body.w - lw - 25.0, foot - body.y - 12.0));
        let dw = app.button_w("Done");
        app.ui_button(R::new(body.r() - 16.0 - dw, foot + 8.0, dw, 28.0), "Done", true, true, Hit::Dialog(DONE));
        if let Some(f) = &mut self.fields { f.paint_popup(app) }
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if self.fields.as_mut().is_some_and(|f| f.popup_click(app, id)) { return }
        match id {
            DONE => self.done = true,
            GO => self.go(app),
            REMOVE => self.remove(app),
            MUTE => app.mute_breakpoints(!bp::muted()),
            LIST => {}
            ADD_METHOD => app.open_child_dialog(Box::new(InputDialog::new("Add Method Breakpoint", "Method name, e.g. main.run or parse:", "", |app, name| {
                let name = name.trim();
                if !dap::function_breakpoints().iter().any(|n| n == name) {
                    dap::toggle_function_breakpoint(name);
                    app.resend_all_breakpoints();
                }
            }))),
            REMOVE_ALL => {
                for (p, set) in std::mem::take(&mut app.ide.breakpoints) {
                    for l in set {
                        bp::forget(&p, l);
                    }
                }
                for n in dap::function_breakpoints() {
                    dap::toggle_function_breakpoint(&n);
                }
                app.resend_all_breakpoints();
                app.save_breakpoints();
                self.sel = None;
            }
            i if i >= FILTER => {
                if let Some((a, f, on)) = self.filters.get((i - FILTER) as usize) {
                    bp::set_exception(a, &f.filter, !on);
                    app.resend_all_breakpoints();
                }
            }
            i if i >= CHECK => {
                if y < self.list.y || y > self.list.b() { return }
                if let Some(Row::Line(p, l)) = self.rows.get((i - CHECK) as usize).cloned() {
                    app.toggle_breakpoint_enabled(&p, l);
                }
            }
            i if i >= ROW => {
                if y < self.list.y || y > self.list.b() { return }
                if let Some(r) = self.rows.get((i - ROW) as usize).cloned() {
                    if self.sel.as_ref() != Some(&r) {
                        self.select(r);
                    }
                    if let Some(f) = &mut self.fields { f.focus = 0 }
                    if clicks == 2 {
                        self.go(app);
                    }
                }
            }
            _ => {
                if let Some(f) = &mut self.fields {
                    f.click(app, id, x, y, clicks);
                }
            }
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if self.fields.as_mut().is_some_and(|f| f.popup_key(app, vk, m)) { return true }
        let typing = self.fields.as_ref().is_some_and(|f| f.focus != 0);
        match VIRTUAL_KEY(vk) {
            VK_UP | VK_DOWN => {
                self.step(VIRTUAL_KEY(vk) == VK_DOWN);
                true
            }
            VK_DELETE if !typing => {
                self.remove(app);
                true
            }
            VK_RETURN if !typing && matches!(self.sel, Some(Row::Line(..))) => {
                self.go(app);
                true
            }
            _ => self.fields.as_mut().is_some_and(|f| f.key(app, vk, m)),
        }
    }
    fn char(&mut self, app: &mut App, ch: char) -> bool {
        self.fields.as_mut().is_some_and(|f| f.char(app, ch))
    }
    fn wheel(&mut self, app: &mut App, x: f32, y: f32, lines: f32) {
        if app.dbg.expr.open() { return app.dbg.expr.wheel(lines) }
        if self.list.contains(x, y) {
            self.scroll += lines * ROW_H;
        } else if self.aux.contains(x, y) {
            self.aux_scroll += lines * ROW_H;
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, COND | HIT | LOG)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
#[path = "breakpoints_tests.rs"]
mod tests;
