//! The Run tool window: session tabs, the console toolbar and the empty state (OpenIDEA's RunView).

use super::app::{App, Focus, Hit, Tool};
use super::gfx::R;
use super::menu::{Action, MenuItem};
use super::paint::HEADER_H;
use super::tool_chrome::TOOLBAR_H;
use crate::icons::{self, Icon};
use crate::model::run::{Console, Runner, Stream};
use parking_lot::Mutex;
use std::sync::Arc;

pub const ERROR: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/error.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/error_dark.svg"))) };
pub const CONSOLE: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/toolwindows/terminal.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/toolwindows/terminal_dark.svg"))) };
pub const SOFT_WRAP: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/softWrap.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/softWrap_dark.svg"))) };
pub const FIND: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/search.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/search_dark.svg"))) };
const PIN: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/pin.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/pin_dark.svg"))) };

/// Ids of [`Hit::RunBar`].
pub const B_FIND: u8 = 0;
pub const B_LEVELS: u8 = 1;
pub const B_WRAP: u8 = 2;
/// "run configuration" in the empty state.
pub const B_CONFIGS: u8 = 3;

/// Whether an ended run failed: its last exit line has a code other than 0.
pub fn failed(lines: &[(Stream, String)]) -> bool {
    lines.iter().rev().take(4).find_map(|(s, t)| {
        matches!(s, Stream::System).then(|| t.rsplit_once("Process finished with exit code ")).flatten().map(|(_, c)| c.trim() != "0")
    }).unwrap_or(false)
}

impl App {
    /// (tab index, title, live, failed, console id) of every Run tab in the order they were opened:
    /// selecting a live session swaps it to the foreground, which must not reorder the tabs.
    pub fn run_tabs(&mut self) -> Vec<(usize, String, bool, bool, usize)> {
        let live = |i: usize, c: &Arc<Mutex<Console>>| {
            let id = Arc::as_ptr(c) as *const u8 as usize;
            let c = c.lock();
            (i, c.title.clone(), c.running, !c.running && failed(&c.lines), id)
        };
        let mut v = vec![live(0, &self.runner.console)];
        v.extend(self.sessions.iter().enumerate().map(|(i, s)| live(i + 1, &s.console)));
        let n = v.len();
        v.extend(self.past_runs.iter().enumerate().map(|(i, (t, l))| (n + i, t.clone(), false, failed(l), Arc::as_ptr(l) as *const u8 as usize)));
        if v.len() > 1 {
            // A fresh foreground runner without output has no tab beside the others.
            v.retain(|t| !t.1.is_empty());
        }
        let order = &mut self.con.order;
        order.retain(|id| v.iter().any(|t| t.4 == *id));
        for t in &v {
            if !order.contains(&t.4) { order.push(t.4) }
        }
        self.con.tests.retain(|id, _| v.iter().any(|t| t.4 == *id));
        v.sort_by_key(|t| order.iter().position(|id| *id == t.4));
        v
    }

    fn run_tab_icon(&mut self, title: &str, live: bool, failed: bool) -> Icon {
        if live { return icons::RUN }
        if failed { return ERROR }
        let name = title.strip_suffix(" (tail)").unwrap_or(title);
        if let Some(ic) = self.con.icons.get(name) { return *ic }
        let ic = crate::model::runconfig::load(self.project.as_deref()).iter().find(|c| c.name == name).map_or(CONSOLE, super::runconfigs::config_icon);
        self.con.icons.insert(name.into(), ic);
        ic
    }

    pub fn paint_run(&mut self, r: R) {
        let t = self.theme;
        self.panel_header(r, Tool::Run, &[]);
        let focused = matches!(self.focus, Focus::Console | Focus::Panel(Tool::Run));
        let title_r = self.hit_rect(Hit::PanelHeader(Tool::Run));
        let cy = r.y + 20.5;
        let tabs = self.run_tabs();
        let empty = tabs.len() == 1 && tabs[0].1.is_empty() && self.runner.console.lock().lines.is_empty();
        if !tabs[0].1.is_empty() {
            // Tabs keep their natural width while they fit, then shrink, then page.
            let mut x = title_r.r() + 6.0;
            let mut space = (r.r() - x - 68.0).max(0.0);
            let n = tabs.len();
            let mut widths: Vec<f32> = tabs.iter().map(|b| self.session_tab_w(&b.1, "", true, true).min(260.0)).collect();
            let need: f32 = widths.iter().sum::<f32>() + 4.0 * (n - 1) as f32;
            let (mut start, mut visible) = (0, n);
            if need > space {
                let fit = ((space / 92.0) as usize).clamp(1, n);
                if fit < n {
                    space = (space - 48.0).max(0.0);
                    visible = ((space / 92.0) as usize).max(1);
                    start = self.run_page.min(n - visible);
                }
                let w = (space / visible as f32 - 4.0).max(24.0);
                widths.iter_mut().for_each(|x| *x = x.min(w));
            }
            for (k, (i, title, live, bad, id)) in tabs.iter().enumerate().skip(start).take(visible) {
                let mut ic = self.run_tab_icon(title, *live, *bad);
                if self.con.pinned.contains(id) && !live { ic = PIN }
                self.session_tab(x, cy, widths[k], Some(ic), title, "", self.run_tab == *i, focused, Hit::RunTab(*i), Some(Hit::CloseRun(*i)));
                x += widths[k] + 4.0;
            }
            if visible < n {
                let x = r.r() - 68.0 - 48.0;
                for (off, pos, ic) in [(0.0, start.saturating_sub(visible), icons::CHEVRON_LEFT), (24.0, (start + visible).min(n - visible), icons::CHEVRON_RIGHT)] {
                    let b = R::new(x + off, r.y + 8.5, 24.0, 24.0);
                    if pos != start {
                        self.button_bg(b, Hit::RunPage(pos), 4.0);
                        self.hit(b, Hit::RunPage(pos));
                    }
                    self.gfx.icon(ic, t.dark, b.x + 4.0, b.y + 4.0, 16.0);
                }
            }
        }
        self.gfx.fill(R::new(r.x, r.y + HEADER_H - 1.0, r.w, 1.0), t.border);
        if empty {
            let body = R::new(r.x, r.y + HEADER_H, r.w, (r.h - HEADER_H - 4.0).max(0.0));
            self.hint_lines(body, &[
                ("To run your code, do one of the following:", None, ""),
                ("—  Click the Run icon in the editor gutter", None, ""),
                ("—  Select \"Run…\" in the editor context menu", None, ""),
                ("—  Launch a ", Some(("run configuration", Hit::RunBar(B_CONFIGS))), " (Alt+Shift+F10)"),
            ]);
            return;
        }
        let bar = if r.h > HEADER_H + 48.0 { TOOLBAR_H } else { 0.0 };
        if bar > 0.0 {
            let past = self.run_tab > self.sessions.len();
            let running = !past && self.runner.is_running();
            let follow = self.console_follow;
            let wrap = crate::state::options().console.soft_wrap;
            let find = self.con.find.is_some();
            let filtered = self.con.levels != 31;
            let failed = self.with_tests(|t| !t.tree.failed(0).is_empty() && t.can_rerun());
            let first = [(Hit::BottomRerun, icons::RERUN, true, false), (Hit::Test(super::test_view::FAILED), super::test_view::RERUN_FAILED, failed == Some(true) && !running, false), (Hit::BottomStop, icons::STOP, running, false), (Hit::RunDebug, icons::DEBUG, !past, false)];
            let first: Vec<_> = first.into_iter().filter(|b| failed.is_some() || !matches!(b.0, Hit::Test(_))).collect();
            let groups: [&[(Hit, Icon, bool, bool)]; 3] = [
                &first,
                &[
                    (Hit::RunBar(B_FIND), FIND, true, find),
                    (Hit::RunBar(B_LEVELS), icons::FILTER, true, filtered),
                    (Hit::RunStep(false), icons::ARROW_UP, true, false),
                    (Hit::RunStep(true), icons::ARROW_DOWN, true, false),
                    (Hit::RunFollow, icons::SCROLL_TO_END, true, follow),
                    (Hit::RunBar(B_WRAP), SOFT_WRAP, true, wrap),
                    (Hit::ClearRun, icons::DELETE, true, false),
                ],
                &[(Hit::RunMore, icons::MORE_H, true, false)],
            ];
            let y = r.y + HEADER_H + 3.0;
            let mut x = r.x + 6.0;
            'bar: for (g, group) in groups.iter().enumerate() {
                if g > 0 { x += 6.0 }
                for &(h, ic, on, pressed) in *group {
                    if x + 26.0 > r.r() { break 'bar }
                    x = self.tool_button(x, y, h, ic, on, pressed);
                }
            }
        }
        let body = R::new(r.x, r.y + HEADER_H + bar, r.w, (r.h - HEADER_H - bar - 4.0).max(0.0));
        let body = self.paint_tests(body);
        if let Some(lines) = self.test_lines() {
            self.paint_console(body, &lines, None, None);
            self.paint_diff_links();
        } else if let Some((_, lines)) = self.past_runs.get(self.run_tab.wrapping_sub(1 + self.sessions.len())) {
            let lines = lines.clone();
            self.paint_console(body, &lines, None, None);
        } else {
            let console = self.runner.console.clone();
            let input = self.typing_into_run().then(|| self.run_input.clone());
            let c = console.lock();
            self.paint_console(body, &c.lines, input.as_deref(), Some((&c.colors, c.line_id(0))));
        }
    }

    pub fn run_bar(&mut self, id: u8) {
        match id {
            B_FIND => self.console_find_toggle(),
            B_LEVELS => {
                let r = self.hit_rect(Hit::RunBar(B_LEVELS));
                let items = self.console_levels_menu();
                self.open_menu_below(items, r);
            }
            B_WRAP => self.console_soft_wrap(),
            _ => self.open_dialog(Box::new(super::runconfigs::RunConfigsDialog::new(self))),
        }
    }

    pub fn run_tab_menu(&mut self) -> Vec<MenuItem> {
        let n = self.run_tabs().len();
        let id = self.run_tab_id();
        let m = |l: &str, c| MenuItem::new(l, Action::Cmd(c));
        vec![
            m("Close Tab", "output.close"),
            m("Close All Tabs", "output.closeAll"),
            m("Close Other Tabs", "output.closeOthers").enabled(n > 1),
            MenuItem::sep(),
            m(if self.con.pinned.contains(&id) { "Unpin Tab" } else { "Pin Tab" }, "output.pin"),
        ]
    }

    pub fn run_tab_id(&self) -> usize {
        match self.past_runs.get(self.run_tab.wrapping_sub(1 + self.sessions.len())) {
            Some((_, l)) => Arc::as_ptr(l) as *const u8 as usize,
            None => Arc::as_ptr(&self.runner.console) as *const u8 as usize,
        }
    }

    pub fn run_tab_pin(&mut self) {
        let id = self.run_tab_id();
        if !self.con.pinned.remove(&id) { self.con.pinned.insert(id); }
    }

    /// Close All / Close Other Tabs; one question for everything that still runs.
    pub fn close_run_tabs(&mut self, others: bool, confirmed: bool) {
        let keep = others.then(|| self.run_tab_id());
        let tabs: Vec<_> = self.run_tabs().into_iter().filter(|t| Some(t.4) != keep).collect();
        let live = tabs.iter().filter(|t| t.2).count();
        if live > 0 && !confirmed {
            let msg = if live == 1 { "1 process is still running. Stop it and close the tabs?".into() } else { format!("{live} processes are still running. Stop them and close the tabs?") };
            self.open_dialog(Box::new(super::dialogs::ConfirmDialog::new("Close Run", &msg, "Stop and Close", move |a| a.close_run_tabs(others, true))));
            return;
        }
        // The selected session is the foreground runner or a saved log.
        let saved = others.then(|| self.past_runs.get(self.run_tab.wrapping_sub(1 + self.sessions.len())).cloned()).flatten();
        for s in &self.sessions { s.stop() }
        self.sessions.clear();
        self.past_runs.clear();
        if !others || saved.is_some() {
            self.runner.stop();
            self.runner = Runner::new();
        }
        if let Some((title, lines)) = saved {
            let tests = self.con.tests.remove(&(Arc::as_ptr(&lines) as *const u8 as usize));
            let mut c = self.runner.console.lock();
            c.tests = tests;
            c.title = title;
            c.lines = Arc::unwrap_or_clone(lines);
        }
        self.select_run_tab(0);
    }
}
