//! Merging conflicted files, after OpenIDEA's `conflictsUi.tsx` and `MergeEditor.tsx`: the
//! Conflicts dialog, and the three-pane merge editor (yours, result, theirs) in which every
//! change of the two sides waits to be accepted, ignored or resolved.

use super::{
    DiffRequest, DiffSet, DiffSide, algo,
    algo::{Chunk, Ignore},
    normal,
    pane::{Band, Outcome, Pane, Tint, follow, ribbon},
    view::ic,
    write_text,
};
use crate::icons::{self, Icon};
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::{Mods, mods},
    menu::{Action, MenuItem},
    panel::Dialog,
    vcs::{form::Ask, git, ops, repo},
};
use ropey::Rope;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

// ------------------------------------------------------------------- three-way comparison

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChangeKind {
    Left,
    Right,
    Both,
    Conflict,
}

/// One stretch the sides changed: line ranges in each version, and where it now is in the result.
#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    pub kind: ChangeKind,
    pub text: [String; 3],
    pub left: (usize, usize),
    pub right: (usize, usize),
    /// Char range in the result; follows its edits.
    pub from: usize,
    pub to: usize,
    /// The word-level merge of a conflict whose sides changed different words.
    pub auto: Option<String>,
    /// Sides accepted or ignored (left, right).
    pub done: [bool; 2],
    /// One side of a conflict was accepted, the other is still to be decided.
    pub oneside: bool,
}

const L: usize = 0;
const B: usize = 1;
const T: usize = 2;

impl Change {
    pub fn resolved(&self) -> bool {
        self.done == [true, true]
    }
    fn conflict(&self) -> bool {
        self.kind == ChangeKind::Conflict
    }
    /// Whether side 0 (yours) or 1 (theirs) differs from the base here.
    fn changes(&self, side: usize) -> bool {
        match self.kind {
            ChangeKind::Both | ChangeKind::Conflict => true,
            ChangeKind::Left => side == 0,
            ChangeKind::Right => side == 1,
        }
    }
    fn side(&self, side: usize) -> &str {
        &self.text[if side == 0 { L } else { T }]
    }
    fn tint(&self) -> Tint {
        let s = if self.changes(0) { &self.text[L] } else { &self.text[T] };
        match self.kind {
            ChangeKind::Conflict => Tint::Conflict,
            _ if self.text[B].is_empty() => Tint::Inserted,
            _ if s.is_empty() => Tint::Deleted,
            _ => Tint::Modified,
        }
    }
}

struct Cluster {
    left: (usize, usize),
    base: (usize, usize),
    right: (usize, usize),
}

/// The stretches of the base either side changed; changes that overlap or touch form one.
fn diff3(l: &[Chunk], r: &[Chunk]) -> Vec<Cluster> {
    let (mut i, mut j) = (0, 0);
    let (mut sl, mut sr) = (0isize, 0isize);
    let grow = |c: &Chunk| (c.r1 - c.r0) as isize - (c.l1 - c.l0) as isize;
    let mut out = vec![];
    while i < l.len() || j < r.len() {
        let from_left = i < l.len() && (j >= r.len() || l[i].l0 <= r[j].l0);
        let start = if from_left { l[i].l0 } else { r[j].l0 };
        let mut end = start;
        let (mut gl, mut gr) = (0, 0);
        let mut first = true;
        loop {
            let before = (i, j);
            while i < l.len() && (l[i].l0 <= end) && (!first || from_left) {
                end = end.max(l[i].l1);
                gl += grow(&l[i]);
                i += 1;
                first = false;
            }
            while j < r.len() && (r[j].l0 <= end) && (!first || !from_left) {
                end = end.max(r[j].l1);
                gr += grow(&r[j]);
                j += 1;
                first = false;
            }
            if (i, j) == before {
                break;
            }
        }
        let at = |p: usize, s: isize| (p as isize + s) as usize;
        out.push(Cluster { base: (start, end), left: (at(start, sl), at(end, sl + gl)), right: (at(start, sr), at(end, sr + gr)) });
        (sl, sr) = (sl + gl, sr + gr);
    }
    out
}

/// `MergeRangeUtil.getMergeType`: which sides changed a stretch; None when neither did.
fn classify(l: &str, b: &str, r: &str) -> Option<ChangeKind> {
    if b.is_empty() {
        return Some(match (l.is_empty(), r.is_empty()) {
            (true, _) => ChangeKind::Right,
            (_, true) => ChangeKind::Left,
            _ if l == r => ChangeKind::Both,
            _ => ChangeKind::Conflict,
        });
    }
    match (l == b, r == b) {
        (true, true) => None,
        (true, false) => Some(ChangeKind::Right),
        (false, true) => Some(ChangeKind::Left),
        _ if l == r => Some(ChangeKind::Both),
        _ => Some(ChangeKind::Conflict),
    }
}

fn split_lines(s: &str) -> Vec<&str> {
    s.split_inclusive('\n').collect()
}

fn split_words(s: &str) -> Vec<&str> {
    let class = |c: char| if c.is_alphanumeric() || c == '_' { 1 } else if c == ' ' || c == '\t' { 2 } else { 0 };
    let mut out = vec![];
    let mut start = 0;
    let mut prev = 0;
    for (i, c) in s.char_indices() {
        let k = class(c);
        if i > start && (k == 0 || k != prev) {
            out.push(&s[start..i]);
            start = i;
        }
        prev = k;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn ids<'a>(all: [&[&'a str]; 3], blanks: bool) -> [Vec<u32>; 3] {
    let mut m: HashMap<&'a str, u32> = HashMap::new();
    all.map(|v| {
        v.iter()
            .map(|t| {
                let key = if blanks && !t.is_empty() && t.trim_matches([' ', '\t']).is_empty() { " " } else { t };
                let n = m.len() as u32;
                *m.entry(key).or_insert(n)
            })
            .collect()
    })
}

/// Merges word by word when no word was changed differently by both sides
/// (`MergeResolveUtil.tryResolve`), exactly first, then ignoring the width of blanks.
fn try_resolve(l: &str, b: &str, r: &str) -> Option<String> {
    let merge = |blanks: bool| -> Option<String> {
        let t = [split_words(l), split_words(b), split_words(r)];
        let id = ids([&t[0], &t[1], &t[2]], blanks);
        let cl = diff3(&algo::diff_ids(&id[1], &id[0]), &algo::diff_ids(&id[1], &id[2]));
        let mut out = String::new();
        let mut p = (0, 0, 0);
        let gap = |out: &mut String, p: (usize, usize, usize), e: (usize, usize, usize)| {
            let (gl, gb, gr) = (t[0][p.0..e.0].concat(), t[1][p.1..e.1].concat(), t[2][p.2..e.2].concat());
            // Equal but for blanks: a side that changed only those keeps its version.
            out.push_str(if gl != gb { &gl } else { &gr });
        };
        for c in cl {
            gap(&mut out, p, (c.left.0, c.base.0, c.right.0));
            let (il, ib, ir) = (&id[0][c.left.0..c.left.1], &id[1][c.base.0..c.base.1], &id[2][c.right.0..c.right.1]);
            let pick_right = if il == ib { true } else if ir == ib || il == ir { false } else { return None };
            out.push_str(&if pick_right { t[2][c.right.0..c.right.1].concat() } else { t[0][c.left.0..c.left.1].concat() });
            p = (c.left.1, c.base.1, c.right.1);
        }
        gap(&mut out, p, (t[0].len(), t[1].len(), t[2].len()));
        Some(out)
    };
    merge(false).or_else(|| merge(true))
}

/// The changes between the versions, in the order of the base, which is the result to start from.
pub fn changes(left: &str, base: &str, right: &str) -> Vec<Change> {
    let v = [split_lines(left), split_lines(base), split_lines(right)];
    let cl = diff3(&algo::diff_lines(&v[1], &v[0], Ignore::None), &algo::diff_lines(&v[1], &v[2], Ignore::None));
    let mut starts = vec![0];
    for l in &v[1] {
        starts.push(starts.last().unwrap() + l.chars().count());
    }
    cl.into_iter()
        .filter_map(|c| {
            let text = [v[0][c.left.0..c.left.1].concat(), v[1][c.base.0..c.base.1].concat(), v[2][c.right.0..c.right.1].concat()];
            let kind = classify(&text[L], &text[B], &text[T])?;
            let auto = (kind == ChangeKind::Conflict && text.iter().all(|t| !t.is_empty())).then(|| try_resolve(&text[L], &text[B], &text[T])).flatten();
            Some(Change { kind, left: c.left, right: c.right, from: starts[c.base.0], to: starts[c.base.1], auto, done: [false, false], oneside: false, text })
        })
        .collect()
}

// ----------------------------------------------------------------------- the merge

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Accept { side: usize, resolve: bool },
    Ignore { side: usize, resolve: bool },
    /// Takes what fits without a decision, from one side or (None) either.
    Auto(Option<usize>),
}

/// The result and its open changes, after IntelliJ's `MergeConflictModel`.
pub struct Model {
    pub changes: Vec<Change>,
    /// States around every action, so undo and redo bring them back with the text.
    log: Vec<(Rope, Vec<Change>)>,
    seen: Rope,
}

/// Where a position goes when `del` chars at `at` become `ins` (`mapPos` of CodeMirror).
fn map(p: usize, at: usize, del: usize, ins: usize, after: bool) -> usize {
    if p < at {
        p
    } else if at + del > p || at + del == p && !after && del == 0 {
        if p == at || !after { at } else { at + ins }
    } else {
        p + ins - del
    }
}

impl Model {
    pub fn new(left: &str, base: &str, right: &str) -> Self {
        Self { changes: changes(left, base, right), log: vec![], seen: Rope::from_str(base) }
    }

    /// The result was typed in: moves the changes along.
    pub fn follow(&mut self, now: &Rope) {
        if *now == self.seen {
            return;
        }
        let (a, b) = (self.seen.len_chars(), now.len_chars());
        let pre = self.seen.chars().zip(now.chars()).take_while(|(x, y)| x == y).count();
        let max = a.min(b) - pre;
        let suf = self.seen.chars_at(a).reversed().zip(now.chars_at(b).reversed()).take(max).take_while(|(x, y)| x == y).count();
        self.shift(pre, a - suf - pre, b - suf - pre, usize::MAX);
        self.seen = now.clone();
    }

    fn shift(&mut self, at: usize, del: usize, ins: usize, own: usize) {
        for (i, c) in self.changes.iter_mut().enumerate() {
            if i == own {
                continue;
            }
            // Text put in by a neighbour touching this change stays outside it.
            let typed = own == usize::MAX;
            let (f, t) = (map(c.from, at, del, ins, !typed && i > own), map(c.to, at, del, ins, typed || i > own));
            (c.from, c.to) = (f, t.max(f));
        }
    }

    /// Undo and redo bring back only the text; this finds the state that belonged to it.
    pub fn restore(&mut self, now: &Rope) {
        if let Some((_, c)) = self.log.iter().rev().find(|(r, _)| r == now) {
            self.changes = c.clone();
            self.seen = now.clone();
        } else {
            self.follow(now);
        }
    }

    fn edited(&self, doc: &Rope, c: &Change) -> bool {
        doc.slice(c.from..c.to) != c.text[B].as_str()
    }

    pub fn can(&self, doc: &Rope, i: usize, act: Act) -> bool {
        let c = &self.changes[i];
        match act {
            Act::Accept { side, .. } => !c.done[side],
            Act::Ignore { side, resolve } => if resolve { !c.resolved() } else { !c.done[side] },
            Act::Auto(side) => {
                if self.edited(doc, c) {
                    false
                } else if c.conflict() {
                    side.is_none() && c.auto.is_some() && c.done == [false, false]
                } else {
                    !c.resolved() && side.is_none_or(|s| c.changes(s))
                }
            }
        }
    }

    /// Applies `act` to those of `which` it fits, as one undo step.
    pub fn apply(&mut self, doc: &mut crate::model::editor::Document, which: &[usize], act: Act) -> bool {
        self.follow(&doc.rope);
        let which: Vec<usize> = which.iter().copied().filter(|&i| self.can(&doc.rope, i, act)).collect();
        if which.is_empty() {
            return false;
        }
        self.log.push((doc.rope.clone(), self.changes.clone()));
        let mut edits = vec![];
        for &i in &which {
            let c = self.changes[i].clone();
            let mut done = [true, true];
            let mut oneside = c.oneside;
            // (replaces from.., inserts)
            let edit: Option<(usize, String)> = match act {
                Act::Ignore { side, resolve } => {
                    if c.conflict() && !resolve {
                        done = c.done;
                        done[side] = true;
                    }
                    None
                }
                Act::Auto(side) => {
                    let s = side.unwrap_or(if c.changes(0) { 0 } else { 1 });
                    Some((c.from, if c.conflict() { c.auto.clone().unwrap() } else { c.side(s).to_string() }))
                }
                Act::Accept { side, .. } if !c.changes(side) => None,
                Act::Accept { side, .. } if !c.conflict() => Some((c.from, c.side(side).to_string())),
                Act::Accept { side, resolve } if !c.oneside => {
                    if !resolve && !c.side(1 - side).is_empty() {
                        oneside = true;
                        done = c.done;
                        done[side] = true;
                    }
                    Some((c.from, c.side(side).to_string()))
                }
                Act::Accept { side, resolve } => {
                    // The other side's text is already there; this one follows it on its own line.
                    let there = doc.rope.slice(c.from..c.to);
                    let nl = c.to > c.from && there.char(there.len_chars() - 1) != '\n';
                    if !resolve {
                        done = c.done;
                        done[side] = true;
                    }
                    Some((c.to, format!("{}{}", if nl { "\n" } else { "" }, c.side(side))))
                }
            };
            (self.changes[i].done, self.changes[i].oneside) = (done, oneside);
            if let Some((from, text)) = edit {
                edits.push((i, from, c.to, text));
            }
        }
        doc.replace_ranges(&edits.iter().map(|(_, a, b, t)| (*a, *b, t.clone())).collect::<Vec<_>>());
        // From the last to the first, so every range is still where the edit found it.
        for (i, a, b, t) in edits.into_iter().rev() {
            let n = t.chars().count();
            self.changes[i].to = a + n;
            self.shift(a, b - a, n, i);
        }
        self.seen = doc.rope.clone();
        self.log.push((doc.rope.clone(), self.changes.clone()));
        true
    }

    /// Revert Conflict Resolution: settled changes go back to the base.
    pub fn revert(&mut self, doc: &mut crate::model::editor::Document) {
        self.follow(&doc.rope);
        self.log.push((doc.rope.clone(), self.changes.clone()));
        let which: Vec<usize> = (0..self.changes.len()).filter(|&i| self.changes[i].resolved()).collect();
        let edits: Vec<_> = which.iter().map(|&i| (self.changes[i].from, self.changes[i].to, self.changes[i].text[B].clone())).collect();
        doc.replace_ranges(&edits);
        for (&i, (a, b, t)) in which.iter().zip(edits).rev() {
            let n = t.chars().count();
            self.changes[i].to = a + n;
            self.changes[i].done = [false, false];
            self.changes[i].oneside = false;
            self.shift(a, b - a, n, i);
        }
        self.seen = doc.rope.clone();
        self.log.push((doc.rope.clone(), self.changes.clone()));
    }
}

/// The versions of a file that holds conflict markers: ours, base, theirs. None without
/// complete conflicts.
pub fn split_markers(text: &str) -> Option<[String; 3]> {
    let mut out = [String::new(), String::new(), String::new()];
    let (mut state, mut found) = (0, false);
    for line in text.split_inclusive('\n') {
        let l = line.trim_end();
        match state {
            0 if line.starts_with("<<<<<<< ") => state = 1,
            0 if line.starts_with(">>>>>>> ") => return None,
            0 => out.iter_mut().for_each(|o| o.push_str(line)),
            1 if line.starts_with("||||||| ") || l == "|||||||" => state = 2,
            1 | 2 if l == "=======" => state = 3,
            3 if line.starts_with(">>>>>>> ") => {
                state = 0;
                found = true;
            }
            _ if line.starts_with("<<<<<<< ") => return None,
            s => out[[L, L, B, T][s]].push_str(line),
        }
    }
    (state == 0 && found).then_some(out)
}

// ---------------------------------------------------------------------- merge editor

const APPLY_L: Icon = ic!("diff/applyNotConflictsLeft");
const APPLY_ALL: Icon = ic!("diff/applyNotConflicts");
const APPLY_R: Icon = ic!("diff/applyNotConflictsRight");
const MAGIC: Icon = ic!("diff/magicResolveToolbar");
const MAGIC14: Icon = ic!("diff/magicResolve@14x14");
const REVERT: Icon = ic!("diff/revert@14x14");
const REMOVE: Icon = ic!("diff/remove@14x14");
const TO_RIGHT: Icon = ic!("diff/arrowRight@14x14");
const TO_LEFT: Icon = ic!("diff/arrow@14x14");
const TO_RIGHT_DOWN: Icon = ic!("diff/arrowRightDown@14x14");
const TO_LEFT_DOWN: Icon = ic!("diff/arrowLeftDown@14x14");

const B_PREV: u32 = 1;
const B_NEXT: u32 = 2;
const B_LEFT: u32 = 3;
const B_ALL: u32 = 4;
const B_RIGHT: u32 = 5;
const B_MAGIC: u32 = 6;
const B_REVERT: u32 = 7;
const B_COMPARE: u32 = 8;
const B_YOURS: u32 = 10;
const B_THEIRS: u32 = 11;
const B_CANCEL: u32 = 12;
const B_APPLY: u32 = 13;
const B_FINISH: u32 = 14;
const PANE: u32 = 20;
const VBAR: u32 = 24;
const HBAR: u32 = 26;
const M_COMPARE: u32 = 100;
/// `OPS_ID + 8 * change + what`: 0/1 accept left/right, 2/3 ignore left/right, 4 resolve.
const OPS_ID: u32 = 100_000;
const FOLD: u32 = 1_000_000_000;
const BAND: f32 = 30.0;
const TITLES: [&str; 3] = ["Yours", "Result", "Theirs"];
const COMPARE: [(usize, usize); 6] = [(0, 1), (1, 2), (0, 2), (3, 0), (3, 1), (3, 2)];

#[derive(Clone, Copy)]
enum Drag {
    None,
    Select,
    Vert(f32),
    Horz(f32),
}

pub(super) struct Merge {
    pub path: PathBuf,
    /// The repository when the versions came from its index: applying stages the file.
    root: Option<PathBuf>,
    base: String,
    titles: [String; 2],
    pub panes: [Pane; 3],
    pub model: Model,
    side: usize,
    drag: Drag,
    started: bool,
    done: bool,
}

impl Merge {
    pub fn new(path: PathBuf, root: Option<PathBuf>, text: [String; 3], titles: [String; 2]) -> Self {
        let text = text.map(|t| normal(&t));
        let model = Model::new(&text[L], &text[B], &text[T]);
        Self {
            panes: [Pane::new(&path, &text[L], false), Pane::new(&path, &text[B], true), Pane::new(&path, &text[T], false)],
            path,
            root,
            base: text[B].clone(),
            titles,
            model,
            side: 1,
            drag: Drag::None,
            started: false,
            done: false,
        }
    }

    fn pending(&self) -> (usize, usize) {
        let open = self.model.changes.iter().filter(|c| !c.resolved());
        open.fold((0, 0), |n, c| (n.0 + 1, n.1 + c.conflict() as usize))
    }

    /// Lines of change `i` in pane `p`.
    fn lines(&self, p: usize, c: &Change) -> (usize, usize) {
        match p {
            0 => c.left,
            2 => c.right,
            _ => {
                let r = &self.panes[1].doc.rope;
                let (n, a, b) = (r.len_chars(), c.from.min(r.len_chars()), c.to.min(r.len_chars()));
                let (la, lb) = (r.char_to_line(a), r.char_to_line(b));
                // Text up to the end of a file without a final newline fills its last line.
                (la, if b > a && r.line_to_char(lb) != b && b == n { lb + 1 } else { lb })
            }
        }
    }

    fn act(&mut self, app: &mut App, which: &[usize], act: Act) {
        let Self { model, panes, .. } = self;
        if model.apply(&mut panes[1].doc, which, act) {
            self.result_changed(app);
        }
    }

    fn all(&mut self, app: &mut App, act: Act, conflicts: bool) {
        let v: Vec<usize> = (0..self.model.changes.len()).filter(|&i| conflicts || !self.model.changes[i].conflict()).collect();
        self.act(app, &v, act);
    }

    fn result_changed(&mut self, app: &App) {
        self.panes[1].color();
        self.panes[1].plain_rows();
        self.follow(app);
    }

    fn follow(&mut self, app: &App) {
        let maps: [Vec<Chunk>; 2] = [0, 2].map(|p| {
            self.model
                .changes
                .iter()
                .map(|c| {
                    let ((l0, l1), (r0, r1)) = (self.lines(p, c), self.lines(1, c));
                    Chunk { l0, l1, r0, r1 }
                })
                .collect()
        });
        let view = self.panes[1].view_rows(app);
        let from = self.panes[self.side].top;
        let mid = match self.side {
            0 => follow(&maps[0], from, view, true),
            2 => follow(&maps[1], from, view, true),
            _ => from,
        };
        let x = self.panes[self.side].x;
        for p in (0..3).filter(|&p| p != self.side) {
            let top = match p {
                0 => follow(&maps[0], mid, view, false),
                2 => follow(&maps[1], mid, view, false),
                _ => mid,
            };
            self.panes[p].top = top.clamp(0.0, self.panes[p].max_top(view));
            self.panes[p].x = x;
        }
    }

    /// Goes to change `i`.
    fn go(&mut self, app: &App, i: usize) {
        let Some(c) = self.model.changes.get(i).cloned() else { return };
        for p in 0..3 {
            let l = self.lines(p, &c).0;
            self.panes[p].caret_to(l);
        }
        self.side = 1;
        let p = &mut self.panes[1];
        let view = p.view_rows(app);
        p.top = (p.row(p.caret_line()) - view / 3.0).floor().clamp(0.0, p.max_top(view));
        self.follow(app);
    }

    fn step(&mut self, app: &App, back: bool) {
        let line = self.panes[self.side].caret_line();
        let at: Vec<(usize, usize)> = self.model.changes.iter().enumerate().filter(|(_, c)| !c.resolved()).map(|(i, c)| (i, self.lines(self.side, c).0)).collect();
        let to = if back { at.iter().rev().find(|x| x.1 < line).or(at.last()) } else { at.iter().find(|x| x.1 > line).or(at.first()) };
        if let Some(&(i, _)) = to {
            self.go(app, i);
        }
    }

    fn typed(&mut self, app: &App, restore: bool) {
        let now = self.panes[1].doc.rope.clone();
        if restore { self.model.restore(&now) } else { self.model.follow(&now) }
        self.result_changed(app);
        self.panes[1].reveal_caret(app);
        self.follow(app);
    }

    fn finish(&mut self, app: &mut App, text: String) {
        self.done = true;
        finish(app, self.path.clone(), self.root.clone(), text);
    }

    fn apply(&mut self, app: &mut App) {
        let text = self.panes[1].doc.rope.to_string();
        let n = self.pending().0;
        if n == 0 {
            return self.finish(app, text);
        }
        let q = if n == 1 {
            "1 change is unresolved and keeps the base text. Save and mark the file as resolved anyway?".to_string()
        } else {
            format!("{n} changes are unresolved and keep the base text. Save and mark the file as resolved anyway?")
        };
        app.open_child_dialog(Box::new(Ask::new("Apply Changes", q).button("Save and Mark Resolved", |a| close_with(a, Some(1))).cancel("Continue Merge")));
    }

    /// Accept Yours / Accept Theirs: that version as it is, whatever was done in the result.
    fn whole(&mut self, app: &mut App, side: usize) {
        if self.panes[1].doc.rope == self.base.as_str() {
            let text = self.panes[side * 2].doc.rope.to_string();
            return self.finish(app, text);
        }
        let name = ["Accept Yours", "Accept Theirs"][side];
        app.open_child_dialog(Box::new(Ask::new(name, "The changes made in the result will be lost.").button(name, move |a| close_with(a, Some(side * 2))).cancel("Cancel")));
    }

    fn cancel(&mut self, app: &mut App) {
        if self.panes[1].doc.rope == self.base.as_str() {
            self.done = true;
            return;
        }
        app.open_child_dialog(Box::new(Ask::new("Cancel Merge", "Close the merge editor and discard the changes made in the result?").button("Discard", |a| close_with(a, None)).cancel("Continue Merge")));
    }

    fn status(&self) -> String {
        let (p, c) = self.pending();
        if p == 0 {
            return "All changes processed".into();
        }
        let left = if p == 1 { "1 change left".to_string() } else { format!("{p} changes left") };
        match c {
            0 => left,
            1 => format!("{left}, 1 conflict"),
            n => format!("{left}, {n} conflicts"),
        }
    }

    fn some(&self, act: Act, conflicts: bool) -> bool {
        (0..self.model.changes.len()).any(|i| (conflicts || !self.model.changes[i].conflict()) && self.model.can(&self.panes[1].doc.rope, i, act))
    }
}

/// Answers a question asked over the merge editor: takes the text of a pane, or nothing.
fn close_with(a: &mut App, pane: Option<usize>) {
    ops::later(a, move |a| {
        a.with_dialog(|d, a| {
            if let Some(m) = d.as_any().downcast_mut::<Merge>() {
                match pane {
                    Some(p) => {
                        let text = m.panes[p].doc.rope.to_string();
                        m.finish(a, text)
                    }
                    None => m.done = true,
                }
            }
        });
    });
}

/// Writes the merged text, stages it, and goes on with the files that still conflict.
fn finish(app: &mut App, path: PathBuf, root: Option<PathBuf>, text: String) {
    if let Err(e) = write_text(app, &path, &text) {
        app.notice("Could not save the merge", e, 2, vec![]);
        return;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(root) = root else {
        app.notice(format!("{name}: conflicts resolved"), "", 0, vec![]);
        return;
    };
    let p = path.clone();
    ops::change(app, &format!("Resolve {name}"), move || ops::exec(&root, &["add", "--", &p.to_string_lossy()]), move |a, r| match r {
        Ok(_) => {
            RESOLVED.with(|v| v.borrow_mut().push(path.clone()));
            open_conflicts(a, true);
        }
        Err(e) => ops::failed(a, "Resolve", &e),
    });
}

impl Dialog for Merge {
    fn title(&self) -> String {
        format!("Merge Revisions for {}", self.path.display())
    }
    fn size(&self) -> (f32, f32) {
        (1560.0, 940.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (820.0, 380.0)
    }
    fn takes_tab(&self) -> bool {
        self.side == 1
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        let s = |a: &str, k| Some((a.to_string(), k));
        match id {
            B_PREV => s("Previous Change", "Shift+F7"),
            B_NEXT => s("Next Change", "F7"),
            B_LEFT => s("Apply Non-Conflicting Changes from the Left Side", ""),
            B_ALL => s("Apply All Non-Conflicting Changes", ""),
            B_RIGHT => s("Apply Non-Conflicting Changes from the Right Side", ""),
            B_MAGIC => s("Resolve Simple Conflicts", ""),
            B_REVERT => s("Revert Conflict Resolution", ""),
            B_COMPARE => s("Compare Contents", ""),
            i if (OPS_ID..FOLD).contains(&i) => match (i - OPS_ID) % 8 {
                0 | 1 => s("Accept", "Ctrl: resolve using this side"),
                2 | 3 => s("Ignore", "Ctrl: ignore both sides"),
                _ => s("Resolve Automatically", ""),
            },
            _ => None,
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let b = R::new(b.x + 1.0, b.y - 10.0, b.w - 2.0, b.h + 9.0);
        let y = b.y + 2.0;
        let mut x = b.x + 8.0;
        let (pending, conflicts) = self.pending();
        let auto = |s| Act::Auto(s);
        let buttons = [
            (icons::ARROW_UP, B_PREV, pending > 0),
            (icons::ARROW_DOWN, B_NEXT, pending > 0),
            (APPLY_L, B_LEFT, self.some(auto(Some(0)), false)),
            (APPLY_ALL, B_ALL, self.some(auto(None), false)),
            (APPLY_R, B_RIGHT, self.some(auto(Some(1)), false)),
            (MAGIC, B_MAGIC, self.some(auto(None), true)),
            (REVERT, B_REVERT, self.model.changes.iter().any(|c| c.resolved())),
            (icons::DIFF, B_COMPARE, true),
        ];
        for (i, (ic, id, on)) in buttons.into_iter().enumerate() {
            if i == 2 || i == 7 {
                a.gfx.fill(R::new(x + 4.0, y + 5.0, 1.0, 14.0), t.border_popup);
                x += 9.0;
            }
            a.ui_icon_button(x, y, ic, Hit::Dialog(id), on);
            x += 27.0;
        }
        let c = if conflicts > 0 { if t.dark { 0xde6a66ff } else { 0xde1b2eff } } else { t.fg_muted };
        a.gfx.text(&self.status(), R::new(b.r() - 312.0, y, 300.0, 24.0), Font::Ui12, c, Align::Right);
        a.gfx.fill(R::new(b.x, b.y + 31.0, b.w, 1.0), t.border_popup);
        let mut top = b.y + 32.0;
        if pending == 0 {
            let r = R::new(b.x, top, b.w, 30.0);
            a.gfx.fill(r, if t.dark { 0x253627ff } else { 0xeff9efff });
            let s = "All changes have been processed.";
            a.gfx.text(s, R::new(r.x + 12.0, r.y, 400.0, r.h), Font::Ui13, t.fg_strong, Align::Left);
            let lx = r.x + 28.0 + a.gfx.measure(s, Font::Ui13);
            let link = "Save changes and finish merging";
            let lr = R::new(lx, r.y, a.gfx.measure(link, Font::Ui13) + 4.0, r.h);
            a.gfx.text(link, lr, Font::Ui13, t.link, Align::Left);
            a.hit(lr, Hit::Dialog(B_FINISH));
            top += 31.0;
        }
        let foot = 46.0;
        let body = R::new(b.x, top + 25.0, b.w, (b.b() - foot - top - 25.0).max(60.0));
        let w = body.w - 2.0 * BAND;
        let sw = (w * 0.3).round();
        let rs = [R::new(body.x, body.y, sw, body.h), R::new(body.x + sw + BAND, body.y, w - 2.0 * sw, body.h), R::new(body.r() - sw, body.y, sw, body.h)];
        for (i, r) in rs.iter().enumerate() {
            let s = match i {
                0 => self.titles[0].as_str(),
                1 => TITLES[1],
                _ => self.titles[1].as_str(),
            };
            a.gfx.text(s, R::new(r.x + 8.0, top, r.w - 16.0, 24.0), if i == 1 { Font::Ui13Bold } else { Font::Ui12 }, if i == 1 { t.fg_strong } else { t.fg_secondary }, if i == 1 { Align::Center } else { Align::Left });
        }
        a.gfx.fill(R::new(b.x, body.y - 1.0, b.w, 1.0), t.border_popup);
        if !self.started {
            self.started = true;
            self.panes.iter_mut().for_each(|p| p.area = body);
            self.go(a, self.model.changes.iter().position(|c| !c.resolved()).unwrap_or(usize::MAX));
        }
        let focused = a.dlg.focus.is_none() && a.active_window;
        let open = |c: &Change, side: usize| !c.done[side] && c.changes(side);
        let mut bands: [Vec<Band>; 3] = Default::default();
        for c in self.model.changes.iter().filter(|c| !c.resolved()) {
            for p in 0..3 {
                if p == 1 || open(c, p / 2) {
                    let (l0, l1) = self.lines(p, c);
                    bands[p].push(Band { l0, l1, tint: c.tint(), words: None });
                }
            }
        }
        for p in 0..3 {
            self.panes[p].paint(a, rs[p], p == 0, p == 1, &bands[p], focused && self.side == p, PANE + p as u32, FOLD);
        }
        for g in [rs[0].r(), rs[1].r()] {
            let r = R::new(g, body.y, BAND, body.h);
            a.gfx.fill(r, t.frame);
        }
        a.gfx.clip(body);
        let lh = a.gfx.line_h;
        let ctrl = mods().ctrl;
        for (i, c) in self.model.changes.iter().enumerate().filter(|(_, c)| !c.resolved()) {
            let spans: Vec<(f32, f32)> = (0..3).map(|p| { let (x, y) = self.lines(p, c); self.panes[p].span_y(a, x, y) }).collect();
            if spans.iter().all(|s| s.1 < body.y) || spans.iter().all(|s| s.0 > body.b()) {
                continue;
            }
            let id = OPS_ID + 8 * i as u32;
            let op = |a: &mut App, x: f32, y: f32, ic: Icon, what: u32| {
                let g = R::new(x, y + (lh - 16.0) / 2.0, 16.0, 16.0);
                a.button_bg(g, Hit::Dialog(id + what), 4.0);
                a.gfx.icon(ic, t.dark, g.x + 1.0, g.y + 1.0, 14.0);
                a.hit(g, Hit::Dialog(id + what));
            };
            let color = c.tint().color(t.dark);
            if open(c, 0) {
                ribbon(a, rs[0].r(), BAND, spans[0], spans[1], color);
                let down = c.oneside && !ctrl;
                op(a, rs[0].r() + BAND - 16.0, spans[0].0, if down { TO_RIGHT_DOWN } else { TO_RIGHT }, 0);
                op(a, rs[0].r(), spans[0].0, REMOVE, 2);
            }
            if open(c, 1) {
                ribbon(a, rs[1].r(), BAND, spans[1], spans[2], color);
                let down = c.oneside && !ctrl;
                op(a, rs[1].r(), spans[2].0, if down { TO_LEFT_DOWN } else { TO_LEFT }, 1);
                op(a, rs[1].r() + BAND - 16.0, spans[2].0, REMOVE, 3);
            }
            if c.conflict() && self.model.can(&self.panes[1].doc.rope, i, Act::Auto(None)) {
                op(a, rs[1].x + self.panes[1].gutter_w(a, false), spans[1].0, MAGIC14, 4);
            }
        }
        a.gfx.unclip();
        self.panes[2].paint_vbar(a, &bands[2], VBAR);
        for p in 0..3 {
            self.panes[p].paint_hbar(a, HBAR + p as u32);
        }
        a.gfx.fill(R::new(b.x, body.b(), b.w, 1.0), t.border_popup);
        let by = body.b() + 9.0;
        let mut x = b.x + 12.0;
        for (id, l) in [(B_YOURS, "Accept Yours"), (B_THEIRS, "Accept Theirs")] {
            let w = a.button_w(l);
            a.ui_button(R::new(x, by, w, 28.0), l, false, true, Hit::Dialog(id));
            x += w + 8.0;
        }
        let (wa, wc) = (a.button_w("Apply"), a.button_w("Cancel"));
        let ax = b.r() - 20.0 - wa;
        a.ui_button(R::new(ax - 8.0 - wc, by, wc, 28.0), "Cancel", false, true, Hit::Dialog(B_CANCEL));
        a.ui_button(R::new(ax, by, wa, 28.0), "Apply", true, true, Hit::Dialog(B_APPLY));
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.drag = Drag::None;
        match id {
            B_PREV | B_NEXT => self.step(app, id == B_PREV),
            B_LEFT => self.all(app, Act::Auto(Some(0)), false),
            B_ALL => self.all(app, Act::Auto(None), false),
            B_RIGHT => self.all(app, Act::Auto(Some(1)), false),
            B_MAGIC => self.all(app, Act::Auto(None), true),
            B_REVERT => {
                let Self { model, panes, .. } = self;
                model.revert(&mut panes[1].doc);
                self.result_changed(app);
            }
            B_COMPARE => {
                let name = |i: usize| ["Yours", "Result", "Theirs", "Base"][i];
                let mut items: Vec<MenuItem> = COMPARE.iter().enumerate().map(|(i, &(l, r))| MenuItem::new(format!("Compare {} and {}", name(l), name(r)), Action::Dialog(M_COMPARE + i as u32))).collect();
                items.insert(3, MenuItem::sep());
                app.open_menu_below(items, app.hit_rect(Hit::Dialog(id)));
            }
            B_YOURS => self.whole(app, 0),
            B_THEIRS => self.whole(app, 1),
            B_CANCEL => self.cancel(app),
            B_APPLY | B_FINISH => self.apply(app),
            i if (PANE..PANE + 3).contains(&i) => {
                self.side = (i - PANE) as usize;
                self.panes[self.side].press(app, x, y, clicks, mods().shift);
                self.drag = Drag::Select;
            }
            VBAR => {
                self.side = 2;
                let g = self.panes[2].grab(y);
                self.panes[2].drag_vbar(y, g);
                self.drag = Drag::Vert(g);
                self.follow(app);
            }
            i if (HBAR..HBAR + 3).contains(&i) => {
                self.side = (i - HBAR) as usize;
                let g = self.panes[self.side].hgrab(x);
                self.panes[self.side].drag_hbar(x, g);
                self.drag = Drag::Horz(g);
                self.follow(app);
            }
            i if (OPS_ID..FOLD).contains(&i) => {
                let (n, what) = (((i - OPS_ID) / 8) as usize, (i - OPS_ID) % 8);
                if n >= self.model.changes.len() {
                    return;
                }
                let resolve = mods().ctrl;
                let act = match what {
                    0 | 1 => Act::Accept { side: what as usize, resolve },
                    2 | 3 => Act::Ignore { side: what as usize - 2, resolve },
                    _ => Act::Auto(None),
                };
                self.act(app, &[n], act);
            }
            _ => {}
        }
    }
    fn action(&mut self, app: &mut App, id: u32) {
        let Some(&(l, r)) = COMPARE.get(id.wrapping_sub(M_COMPARE) as usize) else { return };
        let side = |i: usize| match i {
            3 => DiffSide { title: "Base".into(), text: self.base.clone() },
            i => DiffSide { title: TITLES[i].into(), text: self.panes[i].doc.rope.to_string() },
        };
        let f = DiffRequest { path: self.path.clone(), left: side(l), right: side(r), right_editable: false, revs: Default::default() };
        if let Some(v) = super::view::Viewer::new(app, DiffSet { title: "Compare Contents".into(), files: vec![f], selected: 0 }, false) {
            app.open_child_dialog(Box::new(v));
        }
    }
    fn drag(&mut self, app: &mut App, x: f32, y: f32) {
        let p = &mut self.panes[self.side];
        match self.drag {
            Drag::None => return,
            Drag::Select => p.drag(app, x, y),
            Drag::Vert(g) => p.drag_vbar(y, g),
            Drag::Horz(g) => p.drag_hbar(x, g),
        }
        self.follow(app);
    }
    fn key(&mut self, app: &mut App, v: u16, m: &Mods) -> bool {
        match (m.ctrl, m.alt, VIRTUAL_KEY(v)) {
            (false, false, VK_ESCAPE) => self.cancel(app),
            (false, false, VK_F7) => self.step(app, m.shift),
            (true, false, VK_RETURN) => self.apply(app),
            (true, false, VK_TAB) => self.side = (self.side + if m.shift { 2 } else { 1 }) % 3,
            _ => {
                app.caret_on = true;
                match self.panes[self.side].key(app, v, m) {
                    Outcome::Ignored => return false,
                    Outcome::Used => self.follow(app),
                    Outcome::Edited => self.typed(app, m.ctrl && VIRTUAL_KEY(v) == VK_Z),
                }
            }
        }
        true
    }
    fn char(&mut self, app: &mut App, ch: char) -> bool {
        if self.side != 1 || !self.panes[1].char(ch) {
            return false;
        }
        self.typed(app, false);
        true
    }
    fn wheel(&mut self, app: &mut App, x: f32, _: f32, lines: f32) {
        self.side = if x < self.panes[1].area.x { 0 } else if x < self.panes[2].area.x { 1 } else { 2 };
        let cw = app.gfx.char_w;
        let p = &mut self.panes[self.side];
        if mods().shift {
            p.x = (p.x + lines * cw * 3.0).clamp(0.0, p.max_x(app));
        } else {
            p.top = (p.top + lines).clamp(0.0, p.max_top(p.view_rows(app)));
        }
        self.follow(app);
    }
    fn text_cursor(&self, id: u32) -> bool {
        (PANE..PANE + 3).contains(&id)
    }
    fn closing(&mut self, app: &mut App) -> bool {
        // `cancel` closes it itself, or asks first.
        self.cancel(app);
        false
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

// ------------------------------------------------------------------ Conflicts dialog

thread_local! {
    /// Files resolved since the last time there were none, listed under "Resolved".
    static RESOLVED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(vec![]) };
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Conflicted {
    pub root: PathBuf,
    pub path: String,
    /// Stages present in the index: base, ours, theirs.
    pub stages: [bool; 3],
}

impl Conflicted {
    fn note(&self) -> &'static str {
        match self.stages {
            [_, true, true] => "",
            [_, false, true] => "Deleted by you",
            [_, true, false] => "Deleted by them",
            _ => "Deleted by both",
        }
    }
}

/// What stopped in a repository, with the names of the two sides.
#[derive(Clone, Default, Debug)]
struct Stop {
    text: String,
    yours: String,
    theirs: String,
}

pub(super) fn unmerged(root: &Path) -> Result<Vec<Conflicted>, String> {
    let mut out: Vec<Conflicted> = vec![];
    // `<mode> <object> <stage>\t<path>`
    for e in git::git(root, &["ls-files", "-u", "-z", "--full-name"])?.split_terminator('\0') {
        let Some((head, path)) = e.split_once('\t') else { continue };
        let Some(n) = head.rsplit(' ').next().and_then(|s| s.parse::<usize>().ok()).filter(|n| (1..=3).contains(n)) else { continue };
        if out.last().is_none_or(|c| c.path != path) {
            out.push(Conflicted { root: root.into(), path: path.into(), stages: [false; 3] });
        }
        out.last_mut().unwrap().stages[n - 1] = true;
    }
    Ok(out)
}

fn stop_of(root: &Path) -> Stop {
    let name = |rev: &str| {
        let s = git::git(root, &["name-rev", "--name-only", "--no-undefined", rev]).unwrap_or_default().trim().to_string();
        let s = s.trim_start_matches("remotes/").to_string();
        // `main~3^2` says less than the commit itself.
        if s.is_empty() || s.contains(['~', '^']) { git::git(root, &["rev-parse", "--short", rev]).unwrap_or_default().trim().to_string() } else { s }
    };
    let branch = git::head(root).0.unwrap_or_else(|| "HEAD".into());
    use repo::Stopped as S;
    let (text, theirs) = match repo::stopped(root) {
        Some(S::Merge) => {
            let t = name("MERGE_HEAD");
            (format!("Merging {t} into {branch}"), t)
        }
        Some(S::Rebase) => {
            let t = name("REBASE_HEAD");
            return Stop { text: "Rebasing".into(), yours: "Rebased commits and upstream".into(), theirs: format!("Commit being rebased ({t})") };
        }
        Some(S::CherryPick) => {
            let t = name("CHERRY_PICK_HEAD");
            (format!("Cherry-picking {t} into {branch}"), t)
        }
        Some(S::Revert) => {
            let t = name("REVERT_HEAD");
            (format!("Reverting {t} in {branch}"), format!("parent of {t}"))
        }
        None => (String::new(), "Stashed changes".into()),
    };
    Stop { text, yours: branch, theirs }
}

/// Resolve Conflicts…: the Conflicts dialog, or the markers of the open file when Git knows of
/// no conflict.
pub fn open(a: &mut App) {
    open_conflicts(a, false);
}

fn open_conflicts(a: &mut App, after: bool) {
    a.save_all();
    let roots: Vec<PathBuf> = repo::roots(a).into_iter().map(|r| r.0).collect();
    ops::run(
        a,
        move || {
            let mut files = vec![];
            let mut stops = HashMap::new();
            for r in roots {
                let v = unmerged(&r).unwrap_or_default();
                if !v.is_empty() || repo::stopped(&r).is_some() {
                    stops.insert(r.clone(), stop_of(&r));
                }
                files.extend(v);
            }
            (files, stops)
        },
        move |a, (files, stops)| {
            if a.dialog.is_some() {
                // A dialog opened meanwhile keeps its place.
                return;
            }
            if files.is_empty() {
                if after {
                    RESOLVED.with(|v| v.borrow_mut().clear());
                    if let Some((root, s)) = stops.into_iter().next() {
                        conclude(a, root, s);
                    } else {
                        a.notice("All conflicts resolved", "", 0, vec![]);
                    }
                } else if !open_markers(a) {
                    a.notice("No merge conflicts", "", 0, vec![]);
                }
                return;
            }
            if !after {
                RESOLVED.with(|v| v.borrow_mut().clear());
            }
            a.open_dialog(Box::new(Conflicts { files, stops, sel: vec![0], anchor: 0, top: 0.0, busy: false, done: false }));
        },
    );
}

/// Every conflict of a stopped merge or rebase is resolved: offers its next step.
fn conclude(a: &mut App, root: PathBuf, s: Stop) {
    match repo::stopped(&root) {
        Some(repo::Stopped::Merge) => a.notice("All conflicts resolved", format!("{}. Commit to finish the merge.", s.text), 0, vec![("Commit…".into(), Action::Tool(crate::win::tools::Tool::Commit))]),
        Some(op) => {
            let cmd = op.command();
            Ask::new("All Conflicts Resolved", s.text.clone())
                .button("Continue", move |a| {
                    let c = cmd.to_string();
                    ops::op(a, "Continue", "Continued", move || ops::exec_with(&root, &[&c, "--continue"], &[("GIT_EDITOR", "true")], None));
                })
                .cancel("Later")
                .open(a);
        }
        None => a.notice("All conflicts resolved", "", 0, vec![]),
    }
}

/// The merge editor over the conflict markers of the open file, for conflicts Git's index does
/// not know.
fn open_markers(a: &mut App) -> bool {
    let Some(d) = a.doc() else { return false };
    let Some(path) = d.doc.path.clone() else { return false };
    let Some(text) = split_markers(&d.doc.rope.to_string()) else { return false };
    a.open_dialog(Box::new(Merge::new(path, None, text, ["Your version".into(), "Their version".into()])));
    true
}

const C_YOURS: u32 = 1;
const C_THEIRS: u32 = 2;
const C_MERGE: u32 = 3;
const C_CLOSE: u32 = 4;
const C_LIST: u32 = 10;
const C_ROW: u32 = 100;

pub(super) struct Conflicts {
    pub files: Vec<Conflicted>,
    stops: HashMap<PathBuf, Stop>,
    pub sel: Vec<usize>,
    anchor: usize,
    top: f32,
    busy: bool,
    done: bool,
}

impl Conflicts {
    fn merge(&mut self, app: &mut App, i: usize) {
        let Some(c) = self.files.get(i).cloned() else { return };
        if self.busy || !(c.stages[1] && c.stages[2]) {
            return;
        }
        self.busy = true;
        let stop = self.stops.get(&c.root).cloned().unwrap_or_default();
        let c2 = c.clone();
        ops::run(
            app,
            move || git::blobs(&c2.root, &[format!(":2:{}", c2.path), format!(":1:{}", c2.path), format!(":3:{}", c2.path)]),
            move |a, r| {
                let mut text: [String; 3] = Default::default();
                let bad = match r {
                    Ok(v) => v.into_iter().enumerate().any(|(i, b)| match crate::win::vcs::cmds::text_of(b) {
                        Some(t) => {
                            text[i] = t;
                            false
                        }
                        None => true,
                    }),
                    Err(e) => {
                        a.notice("Cannot open the merge editor", e, 2, vec![]);
                        true
                    }
                };
                a.with_dialog(|d, a| {
                    let Some(d) = d.as_any().downcast_mut::<Conflicts>() else { return };
                    d.busy = false;
                    if bad {
                        a.flash("Binary file. Choose which version to keep.");
                        return;
                    }
                    d.done = true;
                    let titles = [format!("Your version, {}", stop.yours), format!("Their version, {}", stop.theirs)];
                    let m = Merge::new(c.root.join(&c.path), Some(c.root.clone()), text, titles);
                    // Once this dialog is gone.
                    ops::later(a, move |a| a.open_dialog(Box::new(m)));
                });
            },
        );
    }

    /// Accept Yours / Accept Theirs for whole files; a side that deleted the file deletes it.
    fn accept(&mut self, app: &mut App, side: usize) {
        let files: Vec<Conflicted> = self.sel.iter().filter_map(|&i| self.files.get(i).cloned()).collect();
        if files.is_empty() || self.busy {
            return;
        }
        self.done = true;
        let what = if files.len() == 1 { Path::new(&files[0].path).file_name().unwrap_or_default().to_string_lossy().into_owned() } else { format!("{} files", files.len()) };
        let title = format!("Accept {} for {what}", ["yours", "theirs"][side]);
        let paths: Vec<PathBuf> = files.iter().map(|f| f.root.join(&f.path)).collect();
        ops::change(
            app,
            &title.clone(),
            move || {
                for f in &files {
                    if f.stages[side + 1] {
                        ops::exec(&f.root, &["checkout", ["--ours", "--theirs"][side], "--", &f.path])?;
                        ops::exec(&f.root, &["add", "--", &f.path])?;
                    } else {
                        ops::exec(&f.root, &["rm", "--quiet", "--", &f.path])?;
                    }
                }
                Ok(String::new())
            },
            move |a, r| match r {
                Ok(_) => {
                    RESOLVED.with(|v| v.borrow_mut().extend(paths));
                    open_conflicts(a, true);
                }
                Err(e) => ops::failed(a, &title, &e),
            },
        );
    }

    fn pick(&mut self, i: usize, m: &Mods) {
        if m.shift {
            self.sel = (self.anchor.min(i)..=self.anchor.max(i)).collect();
        } else if m.ctrl {
            match self.sel.iter().position(|&s| s == i) {
                Some(p) if self.sel.len() > 1 => {
                    self.sel.remove(p);
                }
                Some(_) => {}
                None => self.sel.push(i),
            }
            self.anchor = i;
        } else {
            self.sel = vec![i];
            self.anchor = i;
        }
    }
}

impl Dialog for Conflicts {
    fn title(&self) -> String {
        "Conflicts".into()
    }
    fn size(&self) -> (f32, f32) {
        (720.0, 440.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (460.0, 320.0)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let (x, w) = (b.x + 16.0, b.w - 32.0);
        let stops: Vec<&str> = self.stops.values().map(|s| s.text.as_str()).filter(|s| !s.is_empty()).collect();
        let n = self.files.len();
        let count = if n == 1 { "1 file with conflicts".to_string() } else { format!("{n} files with conflicts") };
        a.gfx.text(&stops.join("; "), R::new(x, b.y, w - 170.0, 22.0), Font::Ui13, t.fg, Align::Left);
        a.gfx.text(&count, R::new(x + w - 170.0, b.y, 170.0, 22.0), Font::Ui12, t.fg_muted, Align::Right);
        let bw = 130.0;
        let list = R::new(x, b.y + 28.0, w - bw - 12.0, b.h - 28.0 - 56.0);
        a.gfx.fill_round(list, 4.0, if t.dark { t.island } else { 0xffffffff });
        a.gfx.stroke_round(list, 4.0, t.border_popup, 1.0);
        let inner = list.inset(1.0, 1.0);
        a.hit(inner, Hit::Dialog(C_LIST));
        a.gfx.clip(inner);
        let resolved = RESOLVED.with(|v| v.borrow().clone());
        let rows = n + 1 + if resolved.is_empty() { 0 } else { resolved.len() + 1 };
        self.top = self.top.clamp(0.0, (rows as f32 * 24.0 - inner.h).max(0.0));
        let mut y = inner.y - self.top;
        let head = |a: &mut App, y: &mut f32, s: &str| {
            a.gfx.text(s, R::new(inner.x + 10.0, *y, 300.0, 24.0), Font::Ui12, t.fg_muted, Align::Left);
            *y += 24.0;
        };
        let row = |a: &mut App, y: f32, p: &Path, note: &str| {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            a.gfx.icon(icons::for_file(&name), t.dark, inner.x + 12.0, y + 4.0, 16.0);
            let nw = a.gfx.measure(&name, Font::Ui13);
            a.gfx.text(&name, R::new(inner.x + 34.0, y, nw + 4.0, 24.0), Font::Ui13, if note.is_empty() || note == "Resolved" { t.fg } else { t.fg_secondary }, Align::Left);
            let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let left = inner.x + 42.0 + nw;
            let nr = if note.is_empty() { 0.0 } else { a.gfx.measure(note, Font::Ui12) + 16.0 };
            a.gfx.text(&dir, R::new(left, y, (inner.r() - left - nr - 8.0).max(0.0), 24.0), Font::Ui12, t.fg_muted, Align::Left);
            a.gfx.text(note, R::new(inner.r() - nr, y, nr - 10.0, 24.0), Font::Ui12, t.fg_muted, Align::Right);
        };
        head(a, &mut y, "Unresolved");
        for (i, f) in self.files.iter().enumerate() {
            let r = R::new(inner.x + 4.0, y, inner.w - 8.0, 24.0);
            a.ui_row_bg(r, self.sel.contains(&i), true, Hit::Dialog(C_ROW + i as u32));
            a.hit(r, Hit::Dialog(C_ROW + i as u32));
            row(a, y, Path::new(&f.path), f.note());
            y += 24.0;
        }
        if !resolved.is_empty() {
            head(a, &mut y, "Resolved");
            for p in &resolved {
                let rel = self.stops.keys().find_map(|r| p.strip_prefix(r).ok()).unwrap_or(p);
                row(a, y, rel, "");
                y += 24.0;
            }
        }
        a.gfx.unclip();
        let one = self.sel.len() == 1 && self.files.get(self.sel[0]).is_some_and(|c| c.stages[1] && c.stages[2]);
        let bx = list.r() + 12.0;
        for (i, (id, l, on)) in [(C_YOURS, "Accept Yours", true), (C_THEIRS, "Accept Theirs", true), (C_MERGE, "Merge…", one)].into_iter().enumerate() {
            a.ui_button(R::new(bx, list.y + i as f32 * 36.0, bw, 28.0), l, id == C_MERGE, on && !self.sel.is_empty() && !self.busy, Hit::Dialog(id));
        }
        let cw = a.button_w("Close");
        a.ui_button(R::new(x + w - cw, b.b() - 44.0, cw, 28.0), "Close", false, true, Hit::Dialog(C_CLOSE));
    }
    fn click(&mut self, app: &mut App, id: u32, _: f32, _: f32, clicks: u32) {
        match id {
            C_YOURS => self.accept(app, 0),
            C_THEIRS => self.accept(app, 1),
            C_MERGE => self.merge(app, self.sel.first().copied().unwrap_or(0)),
            C_CLOSE => self.done = true,
            i if i >= C_ROW => {
                let i = (i - C_ROW) as usize;
                if clicks >= 2 { self.merge(app, i) } else { self.pick(i, &mods()) }
            }
            _ => {}
        }
    }
    fn key(&mut self, app: &mut App, v: u16, m: &Mods) -> bool {
        let n = self.files.len();
        let at = self.sel.last().copied().unwrap_or(0);
        match VIRTUAL_KEY(v) {
            VK_UP if n > 0 => self.pick(at.saturating_sub(1), &Mods { ctrl: false, ..*m }),
            VK_DOWN if n > 0 => self.pick((at + 1).min(n - 1), &Mods { ctrl: false, ..*m }),
            VK_A if m.ctrl => self.sel = (0..n).collect(),
            VK_RETURN if self.sel.len() == 1 => self.merge(app, at),
            _ => return false,
        }
        true
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.top += lines * 24.0;
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
