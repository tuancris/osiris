//! The tree every navigation window shows: expand state, selection, speed search, keyboard,
//! mouse and a draggable scrollbar. Only the rows on screen are painted.

use super::super::app::{App, Hit};
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::search::{List, bar_grab, bar_scroll, match_marks};
use super::super::tools::Tool;
use super::{ROWS, TREE_AREA, TREE_BAR};
use crate::icons;
use std::collections::{BTreeSet, HashMap, HashSet};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const ROW: f32 = 24.0;

pub struct Node<T> {
    /// Stable identity: selection and expand state survive a refresh.
    pub key: String,
    pub depth: usize,
    /// Can be expanded (its children follow it, one level deeper).
    pub branch: bool,
    /// What speed search looks at.
    pub label: String,
    pub data: T,
}

impl<T> Node<T> {
    pub fn new(key: impl Into<String>, depth: usize, branch: bool, label: impl Into<String>, data: T) -> Self {
        Self { key: key.into(), depth, branch, label: label.into(), data }
    }
}

/// What a click or key did to the tree.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ev {
    /// Nothing the window has to react to.
    None,
    /// Another node was selected (by the mouse when `true`).
    Select(bool),
    /// Enter, F4 or a double click.
    Open,
}

pub struct Tree<T> {
    pub nodes: Vec<Node<T>>,
    closed: HashSet<String>,
    rows: Vec<usize>,
    /// The node with the keyboard, an index into `nodes`.
    pub lead: Option<usize>,
    /// Every selected node (always holds `lead`).
    pub sel: BTreeSet<usize>,
    anchor: usize,
    pub list: List,
    pub speed: String,
    pub multi: bool,
    /// Enter and a double click open branches too instead of toggling them.
    pub open_branches: bool,
    grab: f32,
    dragging: bool,
}

impl<T> Default for Tree<T> {
    fn default() -> Self {
        Self { nodes: Vec::new(), closed: HashSet::new(), rows: Vec::new(), lead: None, sel: BTreeSet::new(), anchor: 0, list: List::default(), speed: String::new(), multi: false, open_branches: false, grab: 0.0, dragging: false }
    }
}

impl<T> Tree<T> {
    /// Replaces the nodes; the selection and the collapsed nodes stay.
    pub fn set(&mut self, nodes: Vec<Node<T>>) {
        let lead = self.lead.and_then(|i| self.nodes.get(i)).map(|n| n.key.clone());
        let keys: HashSet<String> = self.sel.iter().filter_map(|&i| self.nodes.get(i)).map(|n| n.key.clone()).collect();
        self.nodes = nodes;
        self.lead = None;
        self.sel.clear();
        if lead.is_some() || !keys.is_empty() {
            for (i, n) in self.nodes.iter().enumerate() {
                if lead.as_ref() == Some(&n.key) {
                    self.lead = Some(i);
                }
                if keys.contains(&n.key) {
                    self.sel.insert(i);
                }
            }
        }
        if self.lead.is_none() {
            self.lead = self.sel.first().copied();
        }
        self.sel.extend(self.lead);
        self.layout();
    }

    /// Like `set`, with exactly the branches in `open` expanded (a tree that loads as it opens).
    pub fn set_open_only(&mut self, nodes: Vec<Node<T>>, open: &HashSet<String>) {
        self.closed = nodes.iter().filter(|n| n.branch && !open.contains(&n.key)).map(|n| n.key.clone()).collect();
        self.set(nodes);
    }

    fn layout(&mut self) {
        self.rows.clear();
        let mut skip: Option<usize> = None;
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(d) = skip {
                if n.depth > d {
                    continue;
                }
                skip = None;
            }
            self.rows.push(i);
            if n.branch && self.closed.contains(&n.key) {
                skip = Some(n.depth);
            }
        }
        if let Some(r) = self.lead_row() {
            self.list.sel = r;
        }
    }

    fn lead_row(&self) -> Option<usize> {
        self.lead.and_then(|l| self.rows.binary_search(&l).ok())
    }
    pub fn lead_node(&self) -> Option<&Node<T>> {
        self.nodes.get(self.lead?)
    }
    pub fn is_open(&self, i: usize) -> bool {
        self.nodes[i].branch && !self.closed.contains(&self.nodes[i].key)
    }
    /// The node painted on row `row`.
    #[cfg(test)]
    pub fn at(&self, row: usize) -> Option<&Node<T>> {
        self.nodes.get(*self.rows.get(row)?)
    }
    #[cfg(test)]
    pub fn row_of(&self, i: usize) -> Option<usize> {
        self.rows.binary_search(&i).ok()
    }
    /// The nodes below `i`.
    pub fn below(&self, i: usize) -> std::ops::Range<usize> {
        let d = self.nodes[i].depth;
        i + 1..(i + 1..self.nodes.len()).find(|&j| self.nodes[j].depth <= d).unwrap_or(self.nodes.len())
    }
    pub fn parent(&self, i: usize) -> Option<usize> {
        let d = self.nodes[i].depth;
        (0..i).rev().find(|&j| self.nodes[j].depth < d)
    }

    pub fn select(&mut self, i: usize) {
        self.sel.clear();
        self.sel.insert(i);
        self.anchor = i;
        self.lead = Some(i);
        // A hidden node opens the ones around it.
        let mut p = self.parent(i);
        let mut opened = false;
        while let Some(j) = p {
            opened |= self.closed.remove(&self.nodes[j].key);
            p = self.parent(j);
        }
        if opened {
            self.layout();
        }
        if let Some(r) = self.lead_row() {
            self.list.select(r, self.rows.len());
        }
    }
    pub fn select_key(&mut self, key: &str) -> bool {
        match self.nodes.iter().position(|n| n.key == key) {
            Some(i) => {
                self.select(i);
                true
            }
            None => false,
        }
    }
    pub fn clear_selection(&mut self) {
        self.sel.clear();
        self.lead = None;
    }
    fn extend(&mut self, to: usize) {
        let (a, b) = (self.anchor.min(to), self.anchor.max(to));
        self.sel = self.rows.iter().copied().filter(|i| (a..=b).contains(i)).collect();
        self.lead = Some(to);
        if let Some(r) = self.lead_row() {
            self.list.select(r, self.rows.len());
        }
    }

    pub fn set_open(&mut self, i: usize, open: bool) {
        let key = self.nodes[i].key.clone();
        if open {
            self.closed.remove(&key);
        } else {
            self.closed.insert(key);
            // The selection never hides inside a closed node.
            if self.lead.is_some_and(|l| self.below(i).contains(&l)) {
                self.select(i);
            }
        }
        self.layout();
    }
    pub fn expand_all(&mut self) {
        self.closed.clear();
        self.layout();
        self.list.reveal();
    }
    /// Closes every branch from `depth` on.
    pub fn collapse_all(&mut self, depth: usize) {
        self.closed.extend(self.nodes.iter().filter(|n| n.branch && n.depth >= depth).map(|n| n.key.clone()));
        while let Some(l) = self.lead {
            let hidden = std::iter::successors(self.parent(l), |&p| self.parent(p)).any(|p| self.closed.contains(&self.nodes[p].key));
            if !hidden {
                break;
            }
            self.lead = self.parent(l);
            self.sel = self.lead.into_iter().collect();
        }
        self.layout();
        self.list.reveal();
    }
    /// The next (or previous) node `leaf` accepts, wrapping around; selects it.
    pub fn step(&mut self, forward: bool, leaf: impl Fn(&Node<T>) -> bool) -> bool {
        let n = self.nodes.len();
        if n == 0 {
            return false;
        }
        let at = match (self.lead, forward) {
            (Some(l), _) => l,
            (None, true) => n - 1,
            (None, false) => 0,
        };
        let hit = (1..=n).map(|k| if forward { (at + k) % n } else { (at + n - k % n) % n }).find(|&i| leaf(&self.nodes[i]));
        if let Some(i) = hit {
            self.select(i);
        }
        hit.is_some()
    }

    // --------------------------------------------------------------- input

    pub fn click(&mut self, a: &App, tool: Tool, id: u32, x: f32, y: f32, clicks: u32, m: &Mods) -> Ev {
        self.dragging = id == TREE_BAR;
        if id == TREE_BAR {
            self.grab = bar_grab(self.list.view, self.content(), self.list.scroll, y);
            self.drag(y);
            return Ev::None;
        }
        let Some(i) = id.checked_sub(ROWS).and_then(|r| self.rows.get(r as usize).copied()) else { return Ev::None };
        let r = a.hit_rect(Hit::Panel(tool, id));
        if self.nodes[i].branch && App::tree_chevron_hit(r, self.nodes[i].depth, x) {
            self.set_open(i, !self.is_open(i));
            return Ev::None;
        }
        self.speed.clear();
        if self.multi && m.shift {
            self.extend(i);
            return Ev::Select(false);
        }
        if self.multi && m.ctrl {
            if !self.sel.remove(&i) {
                self.sel.insert(i);
                self.lead = Some(i);
            } else if self.lead == Some(i) {
                self.lead = self.sel.first().copied();
            }
            self.anchor = i;
            return Ev::Select(false);
        }
        if clicks >= 2 {
            if self.nodes[i].branch && !self.open_branches {
                self.set_open(i, !self.is_open(i));
                return Ev::None;
            }
            self.select(i);
            return Ev::Open;
        }
        self.select(i);
        Ev::Select(true)
    }

    /// Right click: the row under the pointer joins or becomes the selection.
    pub fn context(&mut self, id: u32) -> Option<usize> {
        let i = id.checked_sub(ROWS).and_then(|r| self.rows.get(r as usize).copied())?;
        if self.sel.contains(&i) {
            self.lead = Some(i);
        } else {
            self.select(i);
        }
        Some(i)
    }

    fn content(&self) -> f32 {
        self.rows.len() as f32 * ROW
    }
    pub fn drag(&mut self, y: f32) {
        if self.dragging {
            self.list.scroll = bar_scroll(self.list.view, self.content(), y, self.grab);
        }
    }
    pub fn wheel(&mut self, lines: f32) {
        self.list.wheel(lines, self.rows.len());
    }

    fn matches(&self, i: usize) -> bool {
        match_marks(&self.nodes[i].label, &self.speed).is_some()
    }
    /// The next row speed search matches, from the lead on (itself included when `here`).
    fn seek(&mut self, forward: bool, here: bool) -> bool {
        let n = self.rows.len();
        let at = self.lead_row().unwrap_or(0);
        let from = usize::from(!here);
        let hit = (from..n + from).map(|k| if forward { (at + k) % n } else { (at + n - k % n) % n }).find(|&r| self.matches(self.rows[r]));
        if let Some(r) = hit {
            self.select(self.rows[r]);
        }
        hit.is_some()
    }
    pub fn char(&mut self, ch: char) -> Ev {
        if ch.is_control() || ch == ' ' && self.speed.is_empty() || self.rows.is_empty() {
            return Ev::None;
        }
        let before = self.lead;
        self.speed.push(ch);
        self.seek(true, true);
        if self.lead != before { Ev::Select(false) } else { Ev::None }
    }

    /// `None`: not a key of the tree.
    pub fn key(&mut self, vk: u16, m: &Mods) -> Option<Ev> {
        let key = VIRTUAL_KEY(vk);
        let n = self.rows.len();
        if m.ctrl && key == VK_A && self.multi && !m.alt && !m.shift {
            self.sel = self.rows.iter().copied().collect();
            return Some(Ev::Select(false));
        }
        if m.ctrl || m.alt {
            return match key {
                VK_ADD | VK_OEM_PLUS if m.ctrl && !m.alt => {
                    self.expand_all();
                    Some(Ev::None)
                }
                VK_SUBTRACT | VK_OEM_MINUS if m.ctrl && !m.alt => {
                    self.collapse_all(0);
                    Some(Ev::None)
                }
                _ => None,
            };
        }
        if !self.speed.is_empty() {
            match key {
                VK_ESCAPE => {
                    self.speed.clear();
                    return Some(Ev::None);
                }
                VK_BACK => {
                    self.speed.pop();
                    return Some(Ev::None);
                }
                VK_UP | VK_DOWN => {
                    let before = self.lead;
                    self.seek(key == VK_DOWN, false);
                    return Some(if self.lead != before { Ev::Select(false) } else { Ev::None });
                }
                _ => {}
            }
        }
        let row = self.lead_row();
        let to = match key {
            VK_RETURN if row.is_some() => {
                self.speed.clear();
                let i = self.lead?;
                if self.nodes[i].branch && !self.open_branches {
                    self.set_open(i, !self.is_open(i));
                    return Some(Ev::None);
                }
                return Some(Ev::Open);
            }
            VK_F4 if row.is_some() => return Some(Ev::Open),
            VK_RIGHT => {
                let i = self.lead?;
                if self.nodes[i].branch && !self.is_open(i) {
                    self.set_open(i, true);
                    return Some(Ev::None);
                }
                if self.below(i).is_empty() {
                    return Some(Ev::None);
                }
                row? + 1
            }
            VK_LEFT => {
                let i = self.lead?;
                if self.is_open(i) {
                    self.set_open(i, false);
                    return Some(Ev::None);
                }
                let Some(p) = self.parent(i) else { return Some(Ev::None) };
                self.rows.binary_search(&p).ok()?
            }
            _ if n == 0 => return None,
            VK_UP => row.map_or(0, |r| r.saturating_sub(1)),
            VK_DOWN => row.map_or(0, |r| r + 1),
            VK_HOME => 0,
            VK_END => n - 1,
            VK_PRIOR => row.unwrap_or(0).saturating_sub(self.list.page()),
            VK_NEXT => row.unwrap_or(0) + self.list.page(),
            _ => return None,
        };
        if n == 0 {
            return None;
        }
        let i = self.rows[to.min(n - 1)];
        if self.lead == Some(i) && self.sel.len() <= 1 {
            return Some(Ev::None);
        }
        if self.multi && m.shift { self.extend(i) } else { self.select(i) }
        Some(Ev::Select(false))
    }

    // --------------------------------------------------------------- paint

    /// `draw(app, node, index, rect after the chevron, speed search marks in the label)`.
    pub fn paint(&mut self, a: &mut App, tool: Tool, r: R, focused: bool, draw: &mut dyn FnMut(&mut App, &Node<T>, usize, R, &[usize])) {
        a.push_hit(r, Hit::Panel(tool, TREE_AREA));
        let view = R::new(r.x + 4.0, r.y + 2.0, r.w - 8.0, r.h - 4.0);
        a.gfx.clip(view);
        let t = a.theme;
        for (n, row) in self.list.visible(view, ROW, self.rows.len()) {
            let i = self.rows[n];
            let hit = Hit::Panel(tool, ROWS + n as u32);
            // Rows cut off by the view only take clicks where they show.
            let top = row.y.max(view.y);
            let shown = R::new(row.x, top, row.w, (row.b().min(view.b()) - top).max(0.0));
            if self.sel.contains(&i) {
                a.gfx.fill_round(row, 4.0, if focused && a.active_window { t.tree_selected } else { t.tree_selected_inactive });
            } else if a.hover_is(hit) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            a.push_hit(shown, hit);
            let node = &self.nodes[i];
            let x = row.x + 6.0 + node.depth as f32 * crate::win::shell::tree_step();
            if node.branch {
                a.gfx.icon(if self.closed.contains(&node.key) { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN }, t.dark, x, row.y + 4.0, 16.0);
            }
            let marks = if self.speed.is_empty() { Vec::new() } else { match_marks(&node.label, &self.speed).unwrap_or_default() };
            let x = x + 18.0;
            draw(a, node, i, R::new(x, row.y, (row.r() - x - 6.0).max(0.0), row.h), &marks);
        }
        a.gfx.unclip();
        // The view's own rectangle is what the scrollbar maps to.
        a.ui_vscroll(view, self.content(), self.list.scroll, (self.content() > view.h).then_some(Hit::Panel(tool, TREE_BAR)));
        if !self.speed.is_empty() {
            let none = !self.rows.iter().any(|&i| self.matches(i));
            let w = a.gfx.measure(&self.speed, Font::Ui13) + 34.0;
            let b = R::new(r.x + 6.0, r.y + 4.0, w.min(r.w - 12.0), 26.0);
            a.gfx.fill_round(b, 5.0, t.popup);
            a.gfx.stroke_round(b, 5.0, t.border_popup, 1.0);
            a.gfx.icon(icons::SEARCH, t.dark, b.x + 7.0, b.y + 6.0, 14.0);
            a.gfx.text(&self.speed, R::new(b.x + 26.0, b.y, b.w - 30.0, b.h), Font::Ui13, if none { t.danger } else { t.fg_strong }, Align::Left);
        }
    }
}

/// Groups `(path of group names, leaf)` pairs under branches: `make(level, key, first leaf index)`.
pub fn counts<T>(nodes: &[Node<T>], leaf: impl Fn(&Node<T>) -> usize) -> HashMap<usize, usize> {
    let mut out: HashMap<usize, usize> = HashMap::new();
    let mut open: Vec<usize> = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        open.truncate(open.iter().take_while(|&&o| nodes[o].depth < n.depth).count());
        let c = leaf(n);
        for &o in &open {
            *out.entry(o).or_default() += c;
        }
        if n.branch {
            open.push(i);
        }
    }
    out
}
