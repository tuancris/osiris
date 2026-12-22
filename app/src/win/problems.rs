//! Problems (Alt+6): diagnostics of the open file or the whole project, as a tree.

use super::app::{App, Focus, Hit};
use super::gfx::{Align, Font, R};
use super::search::{Inline, inline_button};
use super::tools::Tool;
use crate::icons;
use crate::model::lsp::Diag;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const ROW: f32 = 24.0;

#[derive(Default)]
pub struct Problems {
    project: bool,
    /// Hidden severities: errors, warnings, everything weaker.
    hide: [bool; 3],
    closed: HashSet<PathBuf>,
    selected: usize,
    scroll: f32,
    rows: Vec<Row>,
    view: f32,
}

#[derive(Clone, PartialEq, Debug)]
enum Row {
    File { path: PathBuf, counts: [usize; 3], open: bool },
    Item { path: PathBuf, at: usize },
}

fn level(d: &Diag) -> usize {
    match d.severity {
        1 => 0,
        2 => 1,
        _ => 2,
    }
}

fn count(d: &[Diag]) -> [usize; 3] {
    let mut c = [0; 3];
    for d in d {
        c[level(d)] += 1;
    }
    c
}

/// "1 error, 2 warnings, 1 info"
fn describe(c: [usize; 3]) -> String {
    let one = |n: usize, s: &str| (n > 0).then(|| format!("{n} {s}{}", if n == 1 { "" } else { "s" }));
    [one(c[0], "error"), one(c[1], "warning"), (c[2] > 0).then(|| format!("{} info", c[2]))].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

impl App {
    fn active_path(&self) -> Option<PathBuf> {
        self.doc().filter(|d| d.page.is_none()).and_then(|d| d.doc.path.clone())
    }

    fn problem_rows(&self) -> Vec<Row> {
        let s = &self.problems;
        let mut paths: Vec<&PathBuf> = if s.project {
            self.ide.diags.iter().filter(|(_, d)| count(d)[0] > 0).map(|d| d.0).collect()
        } else {
            let p = self.active_path();
            self.ide.diags.keys().filter(|k| Some(*k) == p.as_ref()).collect()
        };
        paths.sort();
        let mut out = Vec::new();
        for path in paths {
            let list = &self.ide.diags[path];
            let mut items: Vec<usize> = (0..list.len()).filter(|&i| !s.hide[level(&list[i])]).collect();
            if items.is_empty() {
                continue;
            }
            items.sort_by_key(|&i| (level(&list[i]), list[i].line, list[i].col));
            let open = !s.closed.contains(path);
            out.push(Row::File { path: path.clone(), counts: count(list), open });
            if open {
                out.extend(items.into_iter().map(|at| Row::Item { path: path.clone(), at }));
            }
        }
        out
    }

    /// The File and Project Errors tabs after the title.
    pub(super) fn problems_tabs(&mut self, r: R) {
        let focus = matches!(self.focus, Focus::Panel(Tool::Problems));
        let mut x = r.x + 24.0 + self.gfx.measure(Tool::Problems.title(), Font::Ui13Bold);
        let path = self.active_path();
        let name = path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let n = path.and_then(|p| self.ide.diags.get(&p)).map_or(0, Vec::len);
        let file = format!("{name}{}", if n > 0 { format!("  {n}") } else { String::new() });
        let errors: usize = self.ide.diags.values().map(|d| count(d)[0]).sum();
        for (i, label, suffix) in [(0u8, "File", file), (1, "Project Errors", if errors > 0 { errors.to_string() } else { String::new() })] {
            let w = self.session_tab_w(label, &suffix, false, false);
            self.session_tab(x, r.y + 20.5, w, None, label, &suffix, self.problems.project == (i == 1), focus, Hit::ProblemAct(i), None);
            x += w + 2.0;
        }
    }

    pub(super) fn paint_problems(&mut self, body: R) {
        let t = self.theme;
        let rows = self.problem_rows();
        // Toolbar.
        let mut y = body.y + 5.0;
        let hide = self.problems.hide;
        for (id, ic, on) in [
            (2u8, icons::ARROW_UP, false),
            (3, icons::ARROW_DOWN, false),
            (4, icons::EXPAND_ALL, false),
            (5, icons::COLLAPSE_ALL, false),
            (6, icons::ERROR, !hide[0]),
            (7, icons::WARNING, !hide[1]),
            (8, icons::INFO, !hide[2]),
        ] {
            if y + 22.0 > body.b() {
                break;
            }
            inline_button(self, R::new(body.x + 7.0, y, 22.0, 22.0), &Inline::new(0, ic, on), Hit::ProblemAct(id));
            y += 24.0;
        }
        self.gfx.fill(R::new(body.x + 36.0, body.y, 1.0, body.h), t.border);
        let view = R::new(body.x + 37.0, body.y + 4.0, body.w - 37.0, body.h - 4.0);
        self.problems.view = view.h;
        let height = rows.len() as f32 * ROW;
        self.problems.scroll = self.problems.scroll.clamp(0.0, (height - view.h).max(0.0));
        self.problems.selected = self.problems.selected.min(rows.len().saturating_sub(1));
        if rows.is_empty() {
            let msg = if self.problems.project { "No errors found by the IDE" } else if self.active_path().is_none() { "Open a file to see its problems" } else { "No problems in this file" };
            self.ui_empty(view, msg, &[]);
            self.problems.rows = rows;
            return;
        }
        let focus = matches!(self.focus, Focus::Panel(Tool::Problems));
        let scroll = self.problems.scroll;
        self.gfx.clip(view);
        for i in (scroll / ROW) as usize..rows.len() {
            let row = R::new(view.x + 6.0, view.y + i as f32 * ROW - scroll, view.w - 14.0, ROW);
            if row.y > view.b() {
                break;
            }
            let hit = Hit::Problem(i);
            if i == self.problems.selected && focus {
                self.gfx.fill_round(row, 4.0, t.tree_selected);
            } else if self.hover_is(hit) {
                self.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            self.push_hit(row, hit);
            match &rows[i] {
                Row::File { path, counts, open } => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.gfx.icon(if *open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, row.x + 4.0, row.y + 5.0, 14.0);
                    self.gfx.icon(icons::for_file(&name), t.dark, row.x + 22.0, row.y + 4.0, 16.0);
                    let w = self.gfx.measure(&name, Font::Ui13);
                    self.gfx.text(&name, R::new(row.x + 43.0, row.y, w + 2.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                    let dir = self.project.as_ref().and_then(|p| path.strip_prefix(p).ok()).and_then(Path::parent).map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                    let text = if dir.is_empty() { describe(*counts) } else { format!("{dir}   {}", describe(*counts)) };
                    self.gfx.text(&text, R::new(row.x + 51.0 + w, row.y, (row.w - 55.0 - w).max(0.0), ROW), Font::Ui13, t.fg_muted, Align::Left);
                }
                Row::Item { path, at } => {
                    let d = &self.ide.diags[path][*at];
                    let ic = [icons::ERROR, icons::WARNING, icons::INFO][level(d)];
                    self.gfx.icon(ic, t.dark, row.x + 43.0, row.y + 4.0, 16.0);
                    let sw = self.gfx.measure(&d.source, Font::Ui13);
                    let msg = d.message.lines().next().unwrap_or_default();
                    let x = row.x + 65.0;
                    let mw = self.gfx.measure(msg, Font::Ui13).min((row.r() - x - sw - 70.0).max(40.0));
                    self.gfx.text(msg, R::new(x, row.y, mw + 2.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                    self.gfx.text(&format!(":{}", d.line + 1), R::new(x + mw + 5.0, row.y, 60.0, ROW), Font::Ui13, t.fg_muted, Align::Left);
                    self.gfx.text(&d.source, R::new(row.r() - sw - 8.0, row.y, sw + 2.0, ROW), Font::Ui13, t.fg_faint, Align::Left);
                }
            }
        }
        self.gfx.unclip();
        self.ui_vscroll(view, height, scroll, None);
        self.problems.rows = rows;
    }

    fn open_problem(&mut self, i: usize) {
        if let Some(Row::Item { path, at }) = self.problems.rows.get(i).cloned()
            && let Some((l, c)) = self.ide.diags.get(&path).and_then(|d| d.get(at)).map(|d| (d.line as usize, d.col as usize))
        {
            self.goto(&path, l, c);
        }
    }

    pub(super) fn click_problem(&mut self, i: usize) {
        self.problems.selected = i;
        self.focus = Focus::Panel(Tool::Problems);
        if let Some(Row::File { path, open, .. }) = self.problems.rows.get(i).cloned() {
            if open {
                self.problems.closed.insert(path);
            } else {
                self.problems.closed.remove(&path);
            }
        } else {
            self.open_problem(i);
        }
    }

    pub(super) fn problem_action(&mut self, id: u8) {
        self.focus = Focus::Panel(Tool::Problems);
        match id {
            0 | 1 => {
                self.problems.project = id == 1;
                (self.problems.selected, self.problems.scroll) = (0, 0.0);
            }
            2 | 3 => {
                self.problem_step(id == 3, true);
                self.open_problem(self.problems.selected);
            }
            4 => self.problems.closed.clear(),
            5 => self.problems.closed = self.ide.diags.keys().cloned().collect(),
            _ => self.problems.hide[id as usize - 6] ^= true,
        }
    }

    /// Moves the selection; `items` skips the file rows.
    fn problem_step(&mut self, down: bool, items: bool) {
        let s = &mut self.problems;
        let n = s.rows.len();
        let mut i = s.selected;
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if !items || matches!(s.rows[i], Row::Item { .. }) {
                s.selected = i;
                break;
            }
        }
        let y = s.selected as f32 * ROW;
        s.scroll = s.scroll.clamp((y + ROW - s.view).max(0.0), y.max(0.0));
    }

    pub(super) fn problem_key(&mut self, vk: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        match VIRTUAL_KEY(vk) {
            VK_DOWN | VK_UP => self.problem_step(vk == VK_DOWN.0, false),
            VK_RETURN | VK_F4 => {
                let i = self.problems.selected;
                self.open_problem(i)
            }
            VK_LEFT | VK_RIGHT => {
                let Some(Row::File { path, .. } | Row::Item { path, .. }) = self.problems.rows.get(self.problems.selected).cloned() else { return true };
                if vk == VK_LEFT.0 {
                    self.problems.selected = self.problems.rows.iter().position(|r| matches!(r, Row::File { path: p, .. } if *p == path)).unwrap_or(0);
                    self.problems.closed.insert(path);
                } else {
                    self.problems.closed.remove(&path);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn problem_wheel(&mut self, lines: f32) {
        self.problems.scroll = (self.problems.scroll + lines * ROW).max(0.0);
    }
}

#[test]
fn counts_read_like_idea() {
    assert_eq!(describe([1, 2, 1]), "1 error, 2 warnings, 1 info");
    assert_eq!(describe([0, 1, 0]), "1 warning");
}
