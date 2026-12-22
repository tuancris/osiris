//! The tree of changed files beside a list of commits (Git log details, Push dialog).

use super::pal;
use crate::icons;
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
};
use std::collections::{BTreeMap, HashSet};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const ROW_H: f32 = 24.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Root,
    Dir { path: String, label: String, depth: usize, count: usize },
    File { index: usize, depth: usize },
}

#[derive(Default)]
pub struct FileTree {
    /// (status letter, path)
    pub files: Vec<(char, String)>,
    pub by_dir: bool,
    /// Show "N files" as the root row.
    pub root: bool,
    pub rows: Vec<Row>,
    pub sel: Option<usize>,
    pub(super) closed: HashSet<String>,
    pub(super) scroll: f32,
    pub(super) r: R,
}

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<usize>,
}

impl Dir {
    fn count(&self) -> usize {
        self.files.len() + self.dirs.values().map(Dir::count).sum::<usize>()
    }
}

pub fn count_label(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

impl FileTree {
    pub fn set(&mut self, files: Vec<(char, String)>) {
        self.files = files;
        self.closed.clear();
        self.scroll = 0.0;
        self.sel = None;
        self.rebuild();
        self.sel = self.rows.iter().position(|r| matches!(r, Row::File { .. }));
    }
    pub fn rebuild(&mut self) {
        let mut top = Dir::default();
        for (i, (_, p)) in self.files.iter().enumerate() {
            let mut d = &mut top;
            if self.by_dir {
                let mut parts = p.split('/').peekable();
                while let Some(s) = parts.next() {
                    if parts.peek().is_some() {
                        d = d.dirs.entry(s.to_string()).or_default();
                    }
                }
            }
            d.files.push(i);
        }
        self.rows.clear();
        if self.root && !self.files.is_empty() {
            self.rows.push(Row::Root);
            if self.closed.contains("") {
                return;
            }
        }
        let mut rows = std::mem::take(&mut self.rows);
        self.walk(&top, "", self.root as usize, &mut rows);
        self.rows = rows;
        self.sel = self.sel.filter(|s| *s < self.rows.len());
    }
    fn walk(&self, d: &Dir, path: &str, depth: usize, out: &mut Vec<Row>) {
        for (n, sub) in &d.dirs {
            // Folders with nothing but one folder join it in one row: src/orders.
            let (mut label, mut sub) = (n.clone(), sub);
            while sub.files.is_empty() && sub.dirs.len() == 1 {
                let (k, s) = sub.dirs.iter().next().unwrap();
                label = format!("{label}/{k}");
                sub = s;
            }
            let p = if path.is_empty() { label.clone() } else { format!("{path}/{label}") };
            out.push(Row::Dir { path: p.clone(), label, depth, count: sub.count() });
            if !self.closed.contains(&p) {
                self.walk(sub, &p, depth + 1, out);
            }
        }
        let mut files = d.files.clone();
        files.sort_by_key(|i| self.files[*i].1.to_lowercase());
        out.extend(files.into_iter().map(|index| Row::File { index, depth }));
    }
    pub fn expand_all(&mut self) {
        self.closed.clear();
        self.rebuild();
    }
    pub fn collapse_all(&mut self) {
        self.expand_all();
        self.closed = self.rows.iter().filter_map(|r| if let Row::Dir { path, .. } = r { Some(path.clone()) } else { None }).collect();
        self.rebuild();
    }
    fn toggle(&mut self, i: usize, open: Option<bool>) {
        let key = match self.rows.get(i) {
            Some(Row::Root) => String::new(),
            Some(Row::Dir { path, .. }) => path.clone(),
            _ => return,
        };
        let is_open = !self.closed.contains(&key);
        if open.unwrap_or(!is_open) { self.closed.remove(&key) } else { self.closed.insert(key) };
        self.rebuild();
    }
    /// Files under the selected row.
    pub fn selected(&self) -> Vec<usize> {
        match self.sel.and_then(|s| self.rows.get(s)) {
            Some(Row::File { index, .. }) => vec![*index],
            Some(Row::Dir { path, .. }) => {
                let p = format!("{path}/");
                (0..self.files.len()).filter(|i| self.files[*i].1.starts_with(&p)).collect()
            }
            Some(Row::Root) => (0..self.files.len()).collect(),
            None => vec![],
        }
    }
    pub fn selected_file(&self) -> Option<usize> {
        match self.sel.and_then(|s| self.rows.get(s)) {
            Some(Row::File { index, .. }) => Some(*index),
            _ => None,
        }
    }
    /// Mouse press on row `i`; true when it asks for the diff (a double click on a file).
    pub fn click(&mut self, i: usize, x: f32, n: u32) -> bool {
        self.sel = Some(i);
        match self.rows.get(i) {
            Some(Row::File { .. }) => n == 2,
            Some(r) => {
                let depth = if let Row::Dir { depth, .. } = r { *depth } else { 0 };
                let cx = self.r.x + 6.0 + depth as f32 * 16.0;
                if n == 2 || (x >= cx && x < cx + 18.0) {
                    self.toggle(i, None);
                }
                false
            }
            None => false,
        }
    }
    /// Arrow keys; Some(true) when Enter asks for the diff.
    pub fn key(&mut self, vk: u16) -> Option<bool> {
        let n = self.rows.len();
        let s = self.sel.unwrap_or(0);
        match VIRTUAL_KEY(vk) {
            VK_DOWN => self.sel = Some((s + 1).min(n.saturating_sub(1))),
            VK_UP => self.sel = Some(s.saturating_sub(1)),
            VK_LEFT => match self.rows.get(s) {
                Some(Row::File { depth, .. }) => {
                    let d = *depth;
                    self.sel = self.rows[..s].iter().rposition(|r| matches!(r, Row::Dir { depth, .. } if *depth + 1 == d) || matches!(r, Row::Root)).or(self.sel);
                }
                _ => self.toggle(s, Some(false)),
            },
            VK_RIGHT => self.toggle(s, Some(true)),
            VK_RETURN => return Some(self.selected_file().is_some()),
            _ => return None,
        }
        let y = self.sel.unwrap_or(0) as f32 * ROW_H;
        self.scroll = self.scroll.min(y).max(y + ROW_H - self.r.h.max(ROW_H));
        Some(false)
    }
    pub fn wheel(&mut self, lines: f32) {
        self.scroll = (self.scroll + lines * ROW_H).max(0.0);
    }
    pub fn paint(&mut self, a: &mut App, r: R, focused: bool, hit: impl Fn(u32) -> Hit) {
        let t = a.theme;
        let p = pal(t.dark);
        self.r = r;
        let content = self.rows.len() as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (content - r.h).max(0.0));
        a.gfx.clip(r);
        for (i, row) in self.rows.iter().enumerate().skip((self.scroll / ROW_H) as usize).take((r.h / ROW_H) as usize + 2) {
            let rr = R::new(r.x, r.y + i as f32 * ROW_H - self.scroll, r.w, ROW_H);
            let h = hit(i as u32);
            if self.sel == Some(i) {
                a.gfx.fill_round(rr, 4.0, if focused { t.tree_selected } else { t.tree_selected_inactive });
            } else if a.hover_is(h) {
                a.gfx.fill_round(rr, 4.0, t.tree_hover);
            }
            a.push_hit(R::new(rr.x, rr.y.max(r.y), rr.w, rr.b().min(r.b()) - rr.y.max(r.y)), h);
            let put = |s: &str, x: f32, c: u32| a.gfx.text(s, R::new(x, rr.y, (rr.r() - x - 6.0).max(0.0), ROW_H), Font::Ui13, c, Align::Left);
            match row {
                Row::Root | Row::Dir { .. } => {
                    let (key, label, depth, count) = match row {
                        Row::Dir { path, label, depth, count } => (path.as_str(), label.clone(), *depth, Some(*count)),
                        _ => ("", count_label(self.files.len()), 0, None),
                    };
                    let x = rr.x + 6.0 + depth as f32 * 16.0;
                    a.gfx.icon(if self.closed.contains(key) { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN }, t.dark, x, rr.y + 4.0, 16.0);
                    let mut tx = x + 22.0;
                    if let Some(c) = count {
                        a.gfx.icon(icons::FOLDER, t.dark, x + 19.0, rr.y + 4.0, 16.0);
                        tx = x + 41.0;
                        let w = a.gfx.measure(&label, Font::Ui13);
                        put(&count_label(c), tx + w + 6.0, t.fg_muted);
                    }
                    put(&label, tx, t.fg_strong);
                }
                Row::File { index, depth } => {
                    let (s, path) = &self.files[*index];
                    let name = path.rsplit('/').next().unwrap_or(path);
                    let x = rr.x + if self.root || self.by_dir { 25.0 } else { 8.0 } + depth.saturating_sub(self.root as usize) as f32 * 16.0;
                    a.gfx.icon(icons::for_file(name), t.dark, x, rr.y + 4.0, 16.0);
                    let c = match s {
                        'A' => p.added,
                        'D' => p.deleted,
                        'U' => p.conflict,
                        _ => p.modified,
                    };
                    put(name, x + 22.0, c);
                    if !self.by_dir && let Some((dir, _)) = path.rsplit_once('/') {
                        let w = a.gfx.measure(name, Font::Ui13);
                        put(dir, x + 28.0 + w, p.subtle);
                    }
                }
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(r, content, self.scroll, None);
    }
}

/// `--name-status -z` output.
pub fn parse_status(s: &str) -> Vec<(char, String)> {
    let parts: Vec<&str> = s.split_terminator('\0').collect();
    parts.chunks_exact(2).map(|c| (c[0].trim_start().chars().next().unwrap_or('M'), c[1].to_string())).collect()
}

#[cfg(test)]
#[test]
fn single_folders_join_and_collapse() {
    let mut t = FileTree { by_dir: true, root: true, ..Default::default() };
    t.set(parse_status("M\0src/orders/a.kt\0A\0src/orders/b.kt\0D\0README.md\0"));
    assert_eq!(t.rows.len(), 5);
    assert!(matches!(&t.rows[1], Row::Dir { label, count: 2, .. } if label == "src/orders"));
    t.sel = Some(1);
    assert_eq!(t.selected(), [0, 1]);
    t.key(VK_LEFT.0);
    assert_eq!(t.rows.len(), 3);
    t.collapse_all();
    t.expand_all();
    assert_eq!(t.rows.len(), 5);
}
