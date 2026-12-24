//! The test results beside the Run console (OpenIDEA's `TestTreeView`): the tree with its toolbar,
//! the summary line with the progress bar, and the output of the selected test.

use super::app::{App, Drag, Focus, Hit, Tool};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use crate::icons::{self, Icon};
use crate::model::run::{Launch, Stream};
use crate::model::tests::{self, Counts, Kind, Status, TestRun};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

macro_rules! icon {
    ($p:literal) => {
        Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, ".svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, "_dark.svg"))) }
    };
}
pub const RERUN_FAILED: Icon = icon!("osiris/run/rerunFailed");
const PASSED_ICON: Icon = icon!("expui/run/testPassed");
const FAILED_ICON: Icon = icon!("expui/run/testFailed");
const IGNORED_ICON: Icon = icon!("expui/run/testIgnored");
const PENDING_ICON: Icon = icon!("expui/run/testNotRunYet");
const SHOW_PASSED: Icon = icon!("expui/run/showPassed");
const SHOW_IGNORED: Icon = icon!("expui/run/showIgnored");
const SORT: Icon = icon!("expui/runConfigurations/sortByDuration");

/// Ids of [`Hit::Test`]: buttons, then parts, then rows and difference links by test node.
pub const FAILED: u32 = 0;
const B_PASSED: u32 = 1;
const B_IGNORED: u32 = 2;
const B_SORT: u32 = 3;
const B_EXPAND: u32 = 4;
const B_COLLAPSE: u32 = 5;
const B_PREV: u32 = 6;
const B_NEXT: u32 = 7;
pub const SPLIT: u32 = 20;
const BAR: u32 = 21;
const AREA: u32 = 22;
pub const ROW: u32 = 1000;
pub const DIFF: u32 = 1 << 30;

const ROW_H: f32 = 24.0;
const BAR_H: f32 = 32.0;
const STATUS_H: f32 = 31.0;

pub fn tip(id: u32) -> Option<(&'static str, &'static str)> {
    Some(match id {
        FAILED => ("Rerun Failed Tests", ""),
        B_PASSED => ("Show Passed", ""),
        B_IGNORED => ("Show Ignored", ""),
        B_SORT => ("Sorting Options", ""),
        B_EXPAND => ("Expand All", ""),
        B_COLLAPSE => ("Collapse All", ""),
        B_PREV => ("Previous Failed Test", "Ctrl+Alt+Up"),
        B_NEXT => ("Next Failed Test", "Ctrl+Alt+Down"),
        _ => return None,
    })
}

/// Filters and sorting, kept across runs and restarts. Passed tests are hidden at first, as in IDEA.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Filters {
    passed: bool,
    ignored: bool,
    /// 1: alphabetically, 2: by duration.
    sort: u8,
}

impl Filters {
    fn load() -> Self {
        let v = crate::state::get("tests.view").unwrap_or_else(|| "010".into());
        let b = |i: usize| v.as_bytes().get(i).copied().unwrap_or(b'0');
        Filters { passed: b(0) == b'1', ignored: b(1) == b'1', sort: b(2).saturating_sub(b'0').min(2) }
    }
    fn save(self) {
        crate::state::set("tests.view", &format!("{}{}{}", self.passed as u8, self.ignored as u8, self.sort));
    }
}

/// A visible row of the tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub node: usize,
    depth: usize,
    /// Expanded, for a node with children.
    open: Option<bool>,
    status: Option<Status>,
    ms: Option<f64>,
}

/// The output of the selected test, shown in place of the console.
pub struct Output {
    run: usize,
    node: usize,
    version: u64,
    /// Identity for the console's selection and find bar.
    pub id: usize,
    pub lines: Arc<Vec<(Stream, String)>>,
    diffs: Vec<(usize, usize)>,
}

type Key = (usize, u64, u64, Filters, bool);

#[derive(Default)]
pub struct TestUi {
    filters: Option<Filters>,
    key: Option<Key>,
    pub rows: Vec<Row>,
    counts: Counts,
    out: Option<Output>,
    /// Thumb top, thumb height, how far the tree scrolls.
    thumb: (f32, f32, f32),
}

/// Names compared as in IDEA: ignoring case, numbers by value.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| {
        let mut out: Vec<(u64, char)> = Vec::new();
        for c in s.chars().flat_map(char::to_lowercase) {
            match (c.to_digit(10), out.last_mut()) {
                (Some(d), Some((n, '0'))) => *n = n.saturating_mul(10).saturating_add(d as u64),
                (Some(d), _) => out.push((d as u64, '0')),
                (None, _) => out.push((0, c)),
            }
        }
        out.into_iter().map(|(n, c)| (c, n)).collect::<Vec<_>>()
    };
    key(a).cmp(&key(b))
}

fn rows(run: &TestRun, f: Filters) -> Vec<Row> {
    let (t, agg) = (&run.tree, run.tree.aggregate());
    // Children come after their parent, so one pass from the end marks what stays.
    let mut keep = vec![false; t.nodes.len()];
    for i in (1..t.nodes.len()).rev() {
        let n = &t.nodes[i];
        if n.children.is_empty() {
            keep[i] = match n.own {
                Some(Status::Passed) => f.passed,
                Some(Status::Skipped) => f.ignored,
                _ => true,
            };
        }
        if keep[i] {
            keep[n.parent] = true;
        }
    }
    let mut out = Vec::new();
    let mut stack = vec![(0, 0)];
    while let Some((i, depth)) = stack.pop() {
        let n = &t.nodes[i];
        let status = agg[i].status;
        let default = n.parent == 0 || matches!(status, Some(Status::Failed | Status::Running));
        let open = n.children.iter().any(|&c| keep[c]).then(|| run.view.open.get(&i).copied().unwrap_or(default));
        out.push(Row { node: i, depth, open, status, ms: agg[i].ms });
        if open == Some(true) {
            let mut c: Vec<usize> = n.children.iter().copied().filter(|&c| keep[c]).collect();
            match f.sort {
                1 => c.sort_by(|&a, &b| natural(&t.nodes[a].name, &t.nodes[b].name)),
                // Slowest first, once the run ended: rows do not jump while tests report.
                2 if run.finished => c.sort_by(|&a, &b| agg[b].ms.unwrap_or(-1.0).total_cmp(&agg[a].ms.unwrap_or(-1.0))),
                _ => {}
            }
            stack.extend(c.into_iter().rev().map(|c| (c, depth + 1)));
        }
    }
    out
}

/// `Tests failed: 1, passed: 5 of 6 – 120 ms`
fn summary(c: Counts, finished: bool, ms: Option<f64>) -> String {
    let done = c.failed + c.passed + c.skipped;
    if done == 0 {
        return if finished { "No tests were run" } else { "Waiting for test results…" }.into();
    }
    let parts: Vec<String> = [("failed", c.failed), ("passed", c.passed), ("ignored", c.skipped)]
        .iter()
        .filter(|p| p.1 > 0)
        .map(|(l, n)| format!("{l}: {n}"))
        .collect();
    let stopped = if finished && done < c.total { "Stopped. " } else { "" };
    let time = ms.map(|ms| format!(" – {}", tests::duration(ms))).unwrap_or_default();
    format!("{stopped}Tests {} of {}{time}", parts.join(", "), c.total)
}

/// The 0-based line declaring `names` (classes, then a function) in `text`: as many of them as are there.
fn declaration(text: &str, names: &[&str]) -> usize {
    let lines: Vec<&str> = text.lines().collect();
    let mut at = 0;
    for name in names.iter().flat_map(|n| n.split('.')) {
        let found = lines[at.min(lines.len())..].iter().position(|l| {
            let l = l.trim_start();
            ["class ", "def ", "async def "].iter().filter_map(|k| l.strip_prefix(k)).any(|l| {
                l.trim_start().strip_prefix(name).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
            })
        });
        let Some(i) = found else { break };
        at += i;
    }
    at
}

impl TestRun {
    pub fn can_rerun(&self) -> bool {
        self.finished && self.kind != Kind::Odoo
    }
}

impl App {
    /// Runs `f` on the test results of the selected Run tab, when it has any.
    pub fn with_tests<T>(&mut self, f: impl FnOnce(&mut TestRun) -> T) -> Option<T> {
        if self.run_tab > self.sessions.len() {
            let id = self.run_tab_id();
            return self.con.tests.get_mut(&id).map(|t| f(t));
        }
        self.runner.console.lock().tests.as_deref_mut().filter(|t| t.shown()).map(f)
    }

    pub fn has_tests(&self) -> bool {
        if self.run_tab > self.sessions.len() {
            return self.con.tests.contains_key(&self.run_tab_id());
        }
        self.runner.console.lock().tests.as_ref().is_some_and(|t| t.shown())
    }

    /// The selected test's output, when it replaces the console. Takes no lock.
    pub fn test_output(&self) -> Option<&Output> {
        self.con.test.out.as_ref().filter(|o| o.run == self.run_tab_id())
    }

    pub fn test_lines(&self) -> Option<Arc<Vec<(Stream, String)>>> {
        self.test_output().map(|o| o.lines.clone())
    }

    fn test_filters(&mut self) -> Filters {
        *self.con.test.filters.get_or_insert_with(Filters::load)
    }

    fn set_test_filters(&mut self, f: impl FnOnce(&mut Filters)) {
        let mut v = self.test_filters();
        f(&mut v);
        v.save();
        self.con.test.filters = Some(v);
        self.with_tests(|t| t.view.reveal = true);
    }

    /// Brings the rows, the counts and the selected output up to date.
    fn refresh_tests(&mut self) -> bool {
        let (id, filters) = (self.run_tab_id(), self.test_filters());
        let old = self.con.test.key;
        let out = self.con.test.out.take();
        let got = self.with_tests(|t| {
            let key = (id, t.tree.version, t.view.version, filters, t.finished);
            let new = (old != Some(key)).then(|| (rows(t, filters), t.tree.counts()));
            let sel = t.view.sel;
            let out = match out {
                _ if sel == 0 => None,
                Some(o) if (o.run, o.node, o.version) == (id, sel, t.tree.version) => Some(o),
                _ => {
                    let (lines, diffs) = t.tree.output(sel);
                    let lines = if lines.is_empty() { vec![(Stream::System, if t.finished { "The test printed nothing." } else { "" }.into())] } else { lines };
                    Some(Output { run: id, node: sel, version: t.tree.version, id: id ^ sel.rotate_right(16), lines: Arc::new(lines), diffs })
                }
            };
            (key, new, out)
        });
        let Some((key, new, out)) = got else { return false };
        let ui = &mut self.con.test;
        ui.key = Some(key);
        ui.out = out;
        if let Some((rows, counts)) = new {
            (ui.rows, ui.counts) = (rows, counts);
        }
        true
    }

    /// Paints the results left of the console and above it; returns what is left for the console.
    pub fn paint_tests(&mut self, body: R) -> R {
        if !self.refresh_tests() || body.w < 360.0 || body.h < BAR_H + ROW_H {
            return body;
        }
        let t = self.theme;
        let f = self.test_filters();
        let rows = std::mem::take(&mut self.con.test.rows);
        let ratio: f32 = crate::state::get("tests.split").and_then(|s| s.parse().ok()).unwrap_or(0.32);
        let w = (body.w * ratio).clamp(150.0, body.w - 180.0).round();
        let failures = rows.first().is_some_and(|r| r.status == Some(Status::Failed));
        let suites = rows.len() > 1;

        // Toolbar.
        let y = body.y + 3.0;
        let mut x = body.x + 6.0;
        let groups: [&[(u32, Icon, bool, bool)]; 3] = [
            &[(B_PASSED, SHOW_PASSED, true, f.passed), (B_IGNORED, SHOW_IGNORED, true, f.ignored), (B_SORT, SORT, true, f.sort != 0)],
            &[(B_EXPAND, icons::EXPAND_ALL, suites, false), (B_COLLAPSE, icons::COLLAPSE_ALL, suites, false)],
            &[(B_PREV, icons::ARROW_UP, failures, false), (B_NEXT, icons::ARROW_DOWN, failures, false)],
        ];
        self.gfx.clip(R::new(body.x, body.y, w, body.h));
        for (i, g) in groups.iter().enumerate() {
            if x + g.len() as f32 * 28.0 + 8.0 > body.x + w { break }
            if i > 0 { x = self.tool_rule(x, y) }
            for &(id, ic, on, pressed) in *g {
                x = self.tool_button(x, y, Hit::Test(id), ic, on, pressed);
            }
        }
        self.gfx.unclip();
        self.gfx.fill(R::new(body.x, body.y + BAR_H - 1.0, w, 1.0), t.border);

        // Rows.
        let area = R::new(body.x, body.y + BAR_H, w, body.h - BAR_H);
        self.hit(area, Hit::Test(AREA));
        let content = rows.len() as f32 * ROW_H + 8.0;
        let max = (content - area.h).max(0.0);
        let first_row = |scroll: f32| ((scroll - 4.0).max(0.0) / ROW_H) as usize;
        let got = self.with_tests(|run| {
            let v = &mut run.view;
            let target = if std::mem::take(&mut v.reveal) {
                rows.iter().position(|r| r.node == v.sel)
            } else if !run.finished && !v.touched {
                rows.iter().rposition(|r| r.open.is_none() && r.status == Some(Status::Running))
            } else {
                None
            };
            if let Some(i) = target {
                let top = 4.0 + i as f32 * ROW_H;
                v.scroll = v.scroll.clamp((top + ROW_H + 4.0 - area.h).min(top), top);
            }
            v.scroll = v.scroll.clamp(0.0, max);
            let visible: Vec<(Row, String)> = rows.iter().skip(first_row(v.scroll)).take((area.h / ROW_H) as usize + 2).map(|r| (*r, run.tree.nodes[r.node].name.clone())).collect();
            (v.scroll, v.sel, visible, run.finished)
        });
        let Some((scroll, sel, visible, finished)) = got else { return body };
        let focused = self.focus == Focus::Panel(Tool::Run);
        self.gfx.clip(area);
        for (i, (row, name)) in visible.iter().enumerate() {
            let y = area.y + 4.0 + (first_row(scroll) + i) as f32 * ROW_H - scroll;
            let r = R::new(area.x + 6.0, y, w - 12.0, ROW_H);
            let hit = Hit::Test(ROW + row.node as u32);
            // Only the part inside the area takes clicks.
            let (top, bottom) = (y.max(area.y), r.b().min(area.b()));
            if bottom <= top { continue }
            let hot = self.is_hover(hit);
            if row.node == sel {
                self.gfx.fill_round(r, 4.0, if focused && self.active_window { t.tree_selected } else { t.tree_selected_inactive });
            } else if hot {
                self.gfx.fill_round(r, 4.0, t.tree_hover);
            }
            self.hit(R::new(r.x, top, r.w, bottom - top), hit);
            let mut x = r.x + 4.0 + row.depth as f32 * 16.0;
            if let Some(open) = row.open {
                self.gfx.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, y + 4.0, 16.0);
            }
            x += 18.0;
            self.gfx.icon(status_icon(row.status), t.dark, x, y + 4.0, 16.0);
            x += 22.0;
            let time = row.ms.map(tests::duration).unwrap_or_default();
            let tw = self.gfx.measure(&time, Font::Ui12);
            let right = r.r() - 8.0 - tw;
            let room = right - x - 8.0;
            if room > 40.0 || time.is_empty() {
                self.gfx.text(&time, R::new(right, y, tw + 4.0, ROW_H), Font::Ui12, if row.node == sel { t.fg_strong } else { t.fg_muted }, Align::Left);
            }
            let room = if room > 40.0 { room } else { (r.r() - x - 4.0).max(0.0) };
            let name = self.fit_name(name, room);
            self.gfx.text(&name, R::new(x, y, room + 2.0, ROW_H), Font::Ui13, if row.status == Some(Status::Skipped) { t.fg_muted } else { t.fg_strong }, Align::Left);
        }
        if rows.len() == 1 && self.con.test.counts.total > 0 && finished {
            let text = if f.passed { "Ignored tests are hidden" } else { "Passed tests are hidden" };
            self.gfx.text(text, R::new(area.x + 32.0, area.y + 4.0 + ROW_H, w - 40.0, ROW_H), Font::Ui13, t.fg_muted, Align::Left);
        }
        self.gfx.unclip();
        if max > 0.0 {
            let h = (area.h * area.h / content).max(24.0).min(area.h * 0.95);
            self.con.test.thumb = (area.y + (area.h - h) * scroll / max, h, max);
            self.vscroll(area, content, scroll, Some(Hit::Test(BAR)));
        }

        // Summary line and progress bar over the console.
        let right = R::new(body.x + w + 1.0, body.y, body.w - w - 1.0, body.h);
        self.gfx.fill(R::new(body.x + w, body.y, 1.0, body.h), t.border);
        self.hit(R::new(body.x + w - 3.0, body.y, 7.0, body.h), Hit::Test(SPLIT));
        let c = self.con.test.counts;
        let status = match () {
            _ if c.failed > 0 => Some(Status::Failed),
            _ if !finished => Some(Status::Running),
            _ if c.passed > 0 => Some(Status::Passed),
            _ if c.skipped > 0 => Some(Status::Skipped),
            _ => None,
        };
        self.gfx.icon(status_icon(status), t.dark, right.x + 10.0, right.y + 6.0, 16.0);
        let text = summary(c, finished, rows.first().and_then(|r| r.ms));
        self.gfx.text(&text, R::new(right.x + 32.0, right.y, right.w - 40.0, STATUS_H - 3.0), Font::Ui13, t.fg, Align::Left);
        let track = R::new(right.x, right.y + STATUS_H - 3.0, right.w, 3.0);
        self.gfx.fill(track, t.border);
        let done = (c.failed + c.passed + c.skipped) as f32 / c.total.max(1) as f32;
        let color = match status {
            Some(Status::Failed) => t.danger,
            Some(Status::Skipped) => t.warning,
            None => t.border,
            _ => t.success,
        };
        self.gfx.fill(R::new(track.x, track.y, (track.w * done).round(), track.h), color);
        self.con.test.rows = rows;
        R::new(right.x, right.y + STATUS_H, right.w, right.h - STATUS_H)
    }

    /// `name`, cut with an ellipsis where it does not fit `w`.
    fn fit_name(&self, name: &str, w: f32) -> String {
        if self.gfx.measure(name, Font::Ui13) <= w {
            return name.into();
        }
        let ends: Vec<usize> = name.char_indices().map(|c| c.0).collect();
        let n = ends.partition_point(|&e| self.gfx.measure(&format!("{}…", &name[..e]), Font::Ui13) <= w);
        format!("{}…", &name[..ends[n.saturating_sub(1)]])
    }

    /// Draws the difference links of the shown output over their lines.
    pub fn paint_diff_links(&mut self) {
        let (Some(v), Some(o)) = (self.console_view, self.test_output()) else { return };
        let diffs = o.diffs.clone();
        for (line, node) in diffs {
            let row = self.console_row_of(line, 0);
            // The level filter or the console's scroll may hide it.
            let y = v.body.y + super::console_sel::PAD_Y + row as f32 * v.lh - v.scroll;
            if y + v.lh <= v.body.y || y >= v.body.b() { continue }
            let w = self.gfx.measure(tests::DIFF_LINE, Font::Code);
            let r = R::new(v.body.x + super::console_sel::PAD_X - v.dx, y, w, v.lh);
            self.gfx.clip(v.body);
            self.gfx.text(tests::DIFF_LINE, R::new(r.x, y, w + 20.0, v.lh), Font::Code, self.theme.link, Align::Left);
            self.gfx.fill(R::new(r.x, r.b() - 3.0, w, 1.0), self.theme.link);
            self.gfx.unclip();
            let top = r.y.max(v.body.y);
            self.hit(R::new(r.x, top, w, r.b().min(v.body.b()) - top), Hit::Test(DIFF + node as u32));
        }
    }

    // ----------------------------------------------------------------- input

    pub fn test_press(&mut self, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            SPLIT => {
                let split = self.hit_rect(Hit::Test(SPLIT)).x + 3.0;
                let left = self.hit_rect(Hit::Test(AREA)).x;
                self.drag = Drag::TestSplit { x0: x, w0: split - left };
            }
            BAR => {
                let (top, h, _) = self.con.test.thumb;
                let inside = (top..=top + h).contains(&y);
                self.drag = Drag::TestThumb { grab: if inside { (y - top) / h.max(1.0) } else { 0.5 } };
                if !inside { self.test_drag(x, y) }
            }
            AREA => self.focus = Focus::Panel(Tool::Run),
            DIFF.. => {}
            ROW.. => {
                self.focus = Focus::Panel(Tool::Run);
                let node = (id - ROW) as usize;
                let Some(row) = self.con.test.rows.iter().find(|r| r.node == node).copied() else { return };
                let cx = self.hit_rect(Hit::Test(id)).x + 4.0 + row.depth as f32 * 16.0;
                if row.open.is_some() && (cx - 2.0..cx + 18.0).contains(&x) {
                    self.test_open(row, !row.open.unwrap());
                } else {
                    self.test_select(node);
                    if clicks == 2 { self.test_source() }
                }
            }
            _ => {}
        }
    }

    /// The button was released over the control it was pressed on.
    pub fn test_release(&mut self, id: u32) {
        match id {
            FAILED => self.rerun_failed_tests(),
            B_PASSED => self.set_test_filters(|f| f.passed = !f.passed),
            B_IGNORED => self.set_test_filters(|f| f.ignored = !f.ignored),
            B_SORT => {
                let sort = self.test_filters().sort;
                let finished = self.with_tests(|t| t.finished) == Some(true);
                let r = self.hit_rect(Hit::Test(B_SORT));
                self.open_menu_below(vec![
                    MenuItem::new("Sort Alphabetically", Action::Cmd("output.testSort1")).checked(sort == 1),
                    MenuItem::new("Sort by Duration", Action::Cmd("output.testSort2")).checked(sort == 2).enabled(finished),
                ], r);
            }
            B_EXPAND | B_COLLAPSE => {
                self.with_tests(|t| {
                    let open = id == B_EXPAND;
                    // The root stays open: collapsing leaves the top level in view.
                    t.view.open = (1..t.tree.nodes.len()).filter(|&n| !t.tree.nodes[n].children.is_empty()).map(|n| (n, open)).collect();
                    let mut top = t.view.sel;
                    while !open && top != 0 && t.tree.nodes[top].parent != 0 { top = t.tree.nodes[top].parent }
                    t.view.sel = top;
                    t.view.version += 1;
                    t.view.reveal = true;
                });
            }
            B_PREV | B_NEXT => self.step_failed_test(id == B_NEXT),
            DIFF.. => self.test_diff((id - DIFF) as usize),
            _ => {}
        }
    }

    pub fn test_drag(&mut self, x: f32, y: f32) {
        let area = self.hit_rect(Hit::Test(AREA));
        match self.drag {
            Drag::TestSplit { x0, w0 } => {
                let body = self.layout().bottom.map_or(1.0, |r| r.w.max(1.0));
                crate::state::set("tests.split", &format!("{:.3}", ((w0 + x - x0) / body).clamp(0.1, 0.85)));
            }
            Drag::TestThumb { grab } => {
                let (_, h, max) = self.con.test.thumb;
                if area.h > h {
                    let to = max * ((y - area.y - grab * h) / (area.h - h)).clamp(0.0, 1.0);
                    self.with_tests(|t| (t.view.scroll, t.view.touched) = (to, true));
                }
            }
            _ => {}
        }
    }

    pub fn test_wheel(&mut self, x: f32, lines: f32) -> bool {
        let area = self.hit_rect(Hit::Test(AREA));
        if area.w == 0.0 || x >= area.r() { return false }
        self.with_tests(|t| (t.view.scroll, t.view.touched) = ((t.view.scroll + lines * ROW_H).max(0.0), true));
        true
    }

    /// Keys of the focused tree; Previous / Next Failed Test also work from its console.
    pub fn test_key(&mut self, vk: u16, m: &Mods) -> bool {
        let tree = self.focus == Focus::Panel(Tool::Run);
        if !tree && self.focus != Focus::Console || self.bottom_tool != Some(Tool::Run) || self.menu.is_some() || self.dialog.is_some() || self.popup.is_some() || !self.has_tests() {
            return false;
        }
        let key = VIRTUAL_KEY(vk);
        if m.ctrl && m.alt && !m.shift && matches!(key, VK_UP | VK_DOWN) {
            self.step_failed_test(key == VK_DOWN);
            return true;
        }
        if !tree || m.ctrl || m.alt || m.shift { return false }
        self.refresh_tests();
        let sel = self.with_tests(|t| t.view.sel).unwrap_or(0);
        let rows = &self.con.test.rows;
        let Some(last) = rows.len().checked_sub(1) else { return false };
        let at = rows.iter().position(|r| r.node == sel);
        let i = at.unwrap_or(0);
        let page = ((self.hit_rect(Hit::Test(AREA)).h / ROW_H) as usize).max(2) - 1;
        let to = match key {
            VK_UP => i.saturating_sub(1),
            VK_DOWN => if at.is_none() { 0 } else { (i + 1).min(last) },
            VK_PRIOR => i.saturating_sub(page),
            VK_NEXT => (i + page).min(last),
            VK_HOME => 0,
            VK_END => last,
            VK_LEFT if rows[i].open == Some(true) => { let r = rows[i]; self.test_open(r, false); return true }
            VK_LEFT => (0..i).rev().find(|&k| rows[k].depth < rows[i].depth).unwrap_or(0),
            VK_RIGHT if rows[i].open == Some(false) => { let r = rows[i]; self.test_open(r, true); return true }
            VK_RIGHT => if rows[i].open == Some(true) { (i + 1).min(last) } else { i },
            VK_RETURN | VK_F4 => { self.test_source(); return true }
            _ => return false,
        };
        let node = rows[to].node;
        self.test_select(node);
        true
    }

    fn test_open(&mut self, row: Row, open: bool) {
        self.with_tests(|t| {
            t.view.open.insert(row.node, open);
            t.view.version += 1;
            t.view.touched = true;
        });
    }

    /// Selects a test: the console shows its output, or everything for the root.
    pub fn test_select(&mut self, node: usize) {
        let changed = self.with_tests(|t| {
            let v = &mut t.view;
            v.reveal = true;
            v.touched = true;
            std::mem::replace(&mut v.sel, node) != node
        });
        if changed == Some(true) {
            self.console_sel = None;
            self.console_scroll = 0.0;
            self.run_horizontal = 0.0;
            self.console_follow = node == 0;
            self.refresh_tests();
        }
    }

    /// The failed test above or below the selected one; stops at the ends as IDEA does.
    fn step_failed_test(&mut self, down: bool) {
        let found = self.with_tests(|t| {
            let failed = t.tree.failed(0);
            // Tree order, by the path of child positions.
            let place = |mut n: usize| {
                let mut p = Vec::new();
                while n != 0 {
                    let up = t.tree.nodes[n].parent;
                    p.push(t.tree.nodes[up].children.iter().position(|&c| c == n));
                    n = up;
                }
                p.reverse();
                p
            };
            let now = place(t.view.sel);
            let to = if down { failed.iter().find(|&&n| place(n) > now) } else { failed.iter().rev().find(|&&n| place(n) < now) }.copied()?;
            let mut up = t.tree.nodes[to].parent;
            while up != 0 {
                t.view.open.insert(up, true);
                up = t.tree.nodes[up].parent;
            }
            t.view.version += 1;
            Some(to)
        }).flatten();
        match found {
            Some(n) => self.test_select(n),
            None => self.flash(if down { "No next failed test" } else { "No previous failed test" }),
        }
    }

    /// Opens the selected test: the line it failed on, else its declaration.
    fn test_source(&mut self) {
        let found = self.with_tests(|t| {
            let n = t.view.sel;
            let names: Vec<String> = t.tree.path(n).into_iter().filter(|p| !p.starts_with(['[', '('])).map(str::to_owned).collect();
            let own = t.tree.nodes[n].loc.clone();
            let near = t.tree.locate(n).map(|l| l.1.clone());
            let near = near.or_else(|| (t.kind == Kind::Pytest).then(|| tests::Loc { path: names.first().cloned().unwrap_or_default(), module: false, line: None }));
            (own, near, names, t.root.clone())
        });
        let Some((own, near, names, root)) = found else { return };
        let Some(first) = names.first() else { return };
        // A suite is looked up by name in the file of its tests.
        let Some(loc) = own.or(near.map(|l| tests::Loc { line: None, ..l })) else { return self.flash("The test's source is unknown") };
        let path = if loc.module { self.module_file(first) } else { Some(root.join(&loc.path)) };
        let Some(path) = path.filter(|p| p.is_file()) else { return self.flash(format!("Cannot find the file of {}", names.join("."))) };
        let line = loc.line.map(|l| l.saturating_sub(1)).unwrap_or_else(|| {
            let names: Vec<&str> = names[1..].iter().map(String::as_str).collect();
            super::diff::current_text(self, &path).map_or(0, |t| declaration(&t, &names))
        });
        self.goto(&path, line, 0);
        self.ensure_caret_visible();
        self.focus = Focus::Editor;
    }

    /// The project's file of an Odoo test module (`sale.tests.test_sale`).
    fn module_file(&self, module: &str) -> Option<PathBuf> {
        let tail = PathBuf::from(format!("{}.py", module.replace('.', "/")));
        self.files.lock().iter().find(|f| f.ends_with(&tail)).cloned().map(|f| match &self.project {
            Some(p) if f.is_relative() => p.join(f),
            _ => f,
        })
    }

    fn test_diff(&mut self, node: usize) {
        let Some((name, (expected, actual))) = self.with_tests(|t| Some((t.tree.nodes[node].name.clone(), t.tree.nodes[node].cmp.clone()?))).flatten() else { return };
        let side = |title: &str, text: String| super::diff::DiffSide { title: title.into(), text };
        super::diff::open_diff(self, super::diff::DiffSet {
            title: "Comparison Failure".into(),
            files: vec![super::diff::DiffRequest { path: name.into(), left: side("Expected", expected), right: side("Actual", actual), right_editable: false, revs: [None, None] }],
            selected: 0,
        });
    }

    pub fn test_context(&mut self, id: u32, x: f32, y: f32) {
        if !(ROW..DIFF).contains(&id) { return }
        self.focus = Focus::Panel(Tool::Run);
        self.test_select((id - ROW) as usize);
        let Some((name, can, diff, source)) = self.with_tests(|t| {
            let n = t.view.sel;
            (t.tree.nodes[n].name.clone(), t.can_rerun(), t.tree.nodes[n].cmp.is_some(), n != 0 && t.tree.locate(n).is_some())
        }) else { return };
        let mut v = vec![MenuItem::new(format!("Run '{name}'"), Action::Cmd("output.testRun")).icon(icons::RUN).enabled(can), MenuItem::sep()];
        if diff { v.push(MenuItem::new("Show Diff", Action::Cmd("output.testDiff"))) }
        v.push(MenuItem::new("Jump to Source", Action::Cmd("output.testSource")).key("F4").enabled(source));
        self.open_menu(v, x, y);
    }

    /// `output.test…` commands.
    pub fn test_command(&mut self, c: &str) {
        let sel = self.with_tests(|t| t.view.sel).unwrap_or(0);
        match c {
            "output.testSort1" | "output.testSort2" => {
                let to = c.as_bytes()[c.len() - 1] - b'0';
                self.set_test_filters(|f| f.sort = if f.sort == to { 0 } else { to });
            }
            "output.testFailed" => self.rerun_failed_tests(),
            "output.testRun" if sel == 0 => self.rerun_console(),
            "output.testRun" => self.run_tests_of(|_| vec![sel]),
            "output.testDiff" => self.test_diff(sel),
            "output.testSource" => self.test_source(),
            _ => {}
        }
    }

    // ------------------------------------------------------------------- run

    fn rerun_failed_tests(&mut self) {
        if self.with_tests(|t| t.can_rerun() && !t.tree.failed(0).is_empty()) != Some(true) {
            return self.flash("No failed tests to rerun");
        }
        self.run_tests_of(|t| t.tree.failed(0));
    }

    fn run_tests_of(&mut self, nodes: impl FnOnce(&TestRun) -> Vec<usize>) {
        let got = self.with_tests(|t| tests::select(t, &nodes(t)).map(|l| (l, t.base.clone()))).flatten();
        match got {
            Some((launch, base)) => self.start_tests(launch, base),
            None => self.flash("These tests cannot be run on their own"),
        }
    }

    /// Runs the command of a test run that belongs to no saved configuration again.
    pub fn rerun_tests(&mut self, debug: bool) -> bool {
        let Some(base) = self.with_tests(|t| t.base.clone()) else { return false };
        if !debug {
            self.start_tests(base.clone(), base);
            return true;
        }
        let (python, args, cwd, env) = base;
        let Some(m) = args.iter().position(|a| a == "-m").filter(|m| m + 1 < args.len()) else { return false };
        self.save_all();
        let skip = crate::state::options().debugger.skip_library_code;
        match crate::model::dap::Dap::configured(&python, Path::new(&args[m + 1]), &args[m + 2..], &cwd, self.ide.breakpoints.clone(), self.notify(), &env, true, skip, None) {
            Ok(d) => {
                let title = self.run_title_of_tab();
                self.install_debug_as(d, &title);
                self.bottom_tool = Some(Tool::Debug);
            }
            Err(e) => self.debug_failed(e, super::debugtools::Retry::Current),
        }
        true
    }

    fn run_title_of_tab(&self) -> String {
        let title = match self.past_runs.get(self.run_tab.wrapping_sub(1 + self.sessions.len())) {
            Some((t, _)) => t.clone(),
            None => self.runner.console.lock().title.clone(),
        };
        title.strip_suffix(" (tail)").map(str::to_owned).unwrap_or(title)
    }

    fn start_tests(&mut self, launch: Launch, base: Launch) {
        self.save_all();
        let title = self.run_title_of_tab();
        if self.run_tab == 0 && self.runner.is_running() {
            self.runner.stop();
            self.runner = crate::model::run::Runner::new();
        }
        let root = self.project.clone().unwrap_or_else(|| base.2.clone());
        let configs: Vec<_> = crate::model::runconfig::load(self.project.as_deref()).into_iter().filter(|c| c.name == title).take(1).collect();
        // Named only for its configuration's settings: a name without one is printed before every line.
        let name = if configs.is_empty() { String::new() } else { title.clone() };
        self.archive_run();
        self.runner.configured(title, vec![(name, launch)], true, self.notify(), &configs, &root);
        // Narrowing starts from the whole command again next time.
        if let Some(t) = self.runner.console.lock().tests.as_mut() { t.base = base }
        self.bottom_tool = Some(Tool::Run);
        self.console_follow = true;
    }
}

fn status_icon(s: Option<Status>) -> Icon {
    match s {
        Some(Status::Passed) => PASSED_ICON,
        Some(Status::Failed) => FAILED_ICON,
        Some(Status::Skipped) => IGNORED_ICON,
        Some(Status::Running) => icons::RUN,
        None => PENDING_ICON,
    }
}

#[cfg(test)]
#[path = "test_view_tests.rs"]
mod view_tests;
