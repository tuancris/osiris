//! The diff window, after OpenIDEA's `DiffEditor.tsx` and IntelliJ's diff viewer: two panes with
//! line numbers towards the divider, bands joining the changes, changed words, folded unchanged
//! fragments, and an editable right side when it is the working file.

use super::{
    DiffRequest, DiffSet, algo,
    algo::{Chunk, Ignore, Kind},
    current_text, normal,
    pane::{Band, Outcome, Pane, Tint, follow, ribbon},
    write_text,
};
use crate::icons::{self, Icon};
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::{Mods, mods},
    menu::{Action, MenuItem},
    panel::Dialog,
    vcs::blame::{self, Blame},
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

macro_rules! ic {
    ($p:literal) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, ".svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, "_dark.svg"))),
        }
    };
}
pub(super) use ic;

const LEFT: Icon = ic!("general/left");
const RIGHT: Icon = ic!("general/right");
const SOURCE: Icon = ic!("actions/editSource");
const SIDE: Icon = ic!("diff/sideBySide");
const UNIFIED: Icon = ic!("diff/unified");
const LOCK: Icon = ic!("general/locked");
const SWAP: Icon = ic!("actions/swapPanels");
pub(super) const APPLY_RIGHT: Icon = ic!("diff/arrowRight@14x14");

const B_PREV: u32 = 1;
const B_NEXT: u32 = 2;
const B_PREV_FILE: u32 = 3;
const B_FILES: u32 = 4;
/// Tests and `project_menu` know this one as Apply All.
const B_APPLY: u32 = 5;
const B_NEXT_FILE: u32 = 6;
const B_SOURCE: u32 = 7;
const B_SIDE: u32 = 8;
const B_UNIFIED: u32 = 9;
const B_POLICY: u32 = 10;
const B_MODE: u32 = 11;
const B_COLLAPSE: u32 = 12;
const B_SYNC: u32 = 13;
const B_SWAP: u32 = 14;
const PANE: u32 = 20;
const VBAR: u32 = 24;
const HBAR: u32 = 26;
const DIVIDER: u32 = 29;
const M_POLICY: u32 = 100;
const M_MODE: u32 = 110;
const M_FILE: u32 = 1000;
const M_BLAME: u32 = 200;
const M_ANNOTATE: u32 = 300;
const M_COPY: u32 = 310;
const M_SOURCE: u32 = 311;
const REVERT: u32 = 100_000;
/// Annotations: `BLAME + side * BLAME_SIDE + line`.
const BLAME: u32 = 1_000_000;
const BLAME_SIDE: u32 = 4_000_000;
const FOLD: u32 = 10_000_000;
/// Rows above 10 million do not exist: files that large are never compared.
const FOLD_SIDE: u32 = 100_000_000;

const MODES: [&str; 3] = ["Highlight words", "Highlight lines", "Do not highlight"];
const BAND: f32 = 36.0;

fn saved(key: &str) -> usize {
    crate::state::get(key).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn save(key: &str, v: usize) {
    crate::state::set(key, &v.to_string());
}

pub fn open_diff(app: &mut App, set: DiffSet) {
    open_view(app, set, false)
}

/// Opens at the difference on (or after) `line` of the right side.
pub fn open_diff_at(app: &mut App, set: DiffSet, line: Option<usize>) {
    match Viewer::new(app, set, false) {
        Some(mut v) => {
            if let Some(i) = line.and_then(|l| v.chunks.iter().position(|c| c.r1.max(c.r0 + 1) > l)) {
                v.go(app, i);
            }
            app.open_dialog(Box::new(v));
        }
        None => app.flash("No differences"),
    }
}

/// Opens over the dialog the request came from, which comes back afterwards. `at` is a side and a
/// line of it to show; `annotate` adds the annotations of the left side.
pub fn open_over(app: &mut App, set: DiffSet, at: Option<(usize, usize)>, annotate: bool) {
    let Some(mut v) = Viewer::new(app, set, false) else { return app.flash("No differences") };
    if annotate {
        // Only a side of its own has room for them.
        if v.unified {
            v.unified = false;
            v.rebuild();
            v.go(app, 0);
        }
        v.annotate(app, 0);
    }
    match at {
        Some((1, l)) => {
            if let Some(i) = v.chunks.iter().position(|c| c.r1.max(c.r0 + 1) > l) {
                v.go(app, i);
            }
        }
        Some((_, l)) => v.show_left(app, l),
        None => {}
    }
    open_on_top(app, Box::new(v));
}

pub fn open_on_top(app: &mut App, d: Box<dyn Dialog>) {
    if app.dialog.is_some() {
        app.with_dialog(|_, a| a.open_child_dialog(d));
    } else {
        app.open_dialog(d);
    }
}

pub fn open_preview(app: &mut App, set: DiffSet) {
    open_view(app, set, true)
}

fn open_view(app: &mut App, set: DiffSet, preview: bool) {
    match Viewer::new(app, set, preview) {
        Some(v) => app.open_dialog(Box::new(v)),
        None => app.flash("No differences"),
    }
}

#[derive(Clone, Copy)]
enum Drag {
    None,
    Select(usize),
    Vert(f32),
    Horz(usize, f32),
    Divider,
}

pub(in crate::win) struct Viewer {
    pub(in crate::win) set: DiffSet,
    preview: bool,
    pub panes: [Pane; 2],
    uni: Option<Pane>,
    /// Lines of the unified pane: a changed stretch's start, first inserted line and end.
    uchunks: Vec<(usize, usize, usize)>,
    pub chunks: Vec<Chunk>,
    row_chunks: Vec<Chunk>,
    words: HashMap<usize, (super::pane::Words, super::pane::Words)>,
    expanded: HashSet<usize>,
    side: usize,
    policy: usize,
    mode: usize,
    pub unified: bool,
    collapse: bool,
    sync: bool,
    split: f32,
    /// The pointer may still revert it; the text on the right as last handed to the file.
    editable: bool,
    synced: String,
    dirty: bool,
    drag: Drag,
    hint: Option<(bool, &'static str)>,
    done: bool,
    /// Loaded annotations: side, the load they belong to, and the blame.
    slot: Slot,
    load: u64,
    blames: u64,
    /// The annotated line a menu was opened on.
    menu: (usize, Option<blame::Commit>),
}

type Slot = Rc<RefCell<Vec<(usize, u64, Result<Blame, String>)>>>;

impl Viewer {
    pub fn new(app: &App, set: DiffSet, preview: bool) -> Option<Self> {
        let f = set.files.get(set.selected)?.clone();
        let mut v = Self {
            set,
            preview,
            panes: [Pane::new(&f.path, "", false), Pane::new(&f.path, "", false)],
            uni: None,
            uchunks: vec![],
            chunks: vec![],
            row_chunks: vec![],
            words: HashMap::new(),
            expanded: HashSet::new(),
            side: 1,
            policy: saved("diff.policy").min(3),
            mode: saved("diff.mode").min(2),
            unified: saved("diff.unified") == 1,
            collapse: crate::state::get("diff.collapse").as_deref() != Some("0"),
            sync: crate::state::get("diff.sync").as_deref() != Some("0"),
            split: 0.5,
            editable: false,
            synced: String::new(),
            dirty: false,
            drag: Drag::None,
            hint: None,
            done: false,
            slot: Slot::default(),
            load: 0,
            blames: blame::generation(),
            menu: (0, None),
        };
        v.load(app, false);
        Some(v)
    }

    fn file(&self) -> &DiffRequest {
        &self.set.files[self.set.selected]
    }

    /// Shows the selected file at its first (or last) difference.
    fn load(&mut self, app: &App, last: bool) {
        let f = self.file().clone();
        let right = normal(&f.right.text);
        self.editable = f.right_editable && !self.preview && current_text(app, &f.path).is_some_and(|t| t == right);
        self.panes = [Pane::new(&f.path, &normal(&f.left.text), false), Pane::new(&f.path, &right, self.editable)];
        for (s, p) in self.panes.iter_mut().enumerate() {
            p.blame_hit = BLAME + s as u32 * BLAME_SIDE;
        }
        self.load += 1;
        self.synced = right;
        self.expanded.clear();
        self.hint = None;
        self.side = if f.right.text.is_empty() { 0 } else { 1 };
        self.rebuild();
        self.go(app, if last { self.chunks.len().wrapping_sub(1) } else { 0 });
    }

    /// Compares the two texts again.
    fn rebuild(&mut self) {
        let texts = [self.panes[0].doc.rope.to_string(), self.panes[1].doc.rope.to_string()];
        let (a, b) = (algo::lines(&texts[0]), algo::lines(&texts[1]));
        self.chunks = algo::diff_lines(&a, &b, Ignore::ALL[self.policy]);
        self.words.clear();
        self.uni = None;
        if self.unified && !self.one_sided() {
            self.build_unified(&a, &b);
        }
        self.arrange();
    }

    /// An added or deleted file shows only its text, over the whole width.
    fn one_sided(&self) -> bool {
        self.panes.iter().any(|p| p.doc.rope.len_chars() == 0)
    }

    fn build_unified(&mut self, a: &[&str], b: &[&str]) {
        let mut lines: Vec<(usize, bool, (Option<u32>, Option<u32>))> = vec![];
        self.uchunks.clear();
        let (mut l, mut r) = (0, 0);
        let end = Chunk { l0: a.len(), l1: a.len(), r0: b.len(), r1: b.len() };
        for (i, c) in self.chunks.iter().chain([&end]).enumerate() {
            while l < c.l0 && r < c.r0 {
                lines.push((r, true, (Some(l as u32), Some(r as u32))));
                (l, r) = (l + 1, r + 1);
            }
            // Blank lines a whitespace policy ignores exist on one side only.
            lines.extend((l..c.l0).map(|n| (n, false, (Some(n as u32), None))));
            lines.extend((r..c.r0).map(|n| (n, true, (None, Some(n as u32)))));
            if i < self.chunks.len() {
                let start = lines.len();
                lines.extend((c.l0..c.l1).map(|n| (n, false, (Some(n as u32), None))));
                let mid = lines.len();
                lines.extend((c.r0..c.r1).map(|n| (n, true, (None, Some(n as u32)))));
                self.uchunks.push((start, mid, lines.len()));
            }
            (l, r) = (c.l1, c.r1);
        }
        let text: Vec<&str> = lines.iter().map(|&(n, right, _)| if right { b[n] } else { a[n] }).collect();
        let mut p = Pane::new(std::path::Path::new("diff.txt"), &text.join("\n"), false);
        p.color_from(lines.iter().map(|&(n, right, _)| (n, right)), &self.panes[0], &self.panes[1]);
        p.numbers = Some(lines.iter().map(|l| l.2).collect());
        self.uni = Some(p);
    }

    /// Lays out the rows: unchanged fragments fold to one row on both sides.
    fn arrange(&mut self) {
        const CONTEXT: usize = 4;
        let n = [self.panes[0].doc.line_count(), self.panes[1].doc.line_count()];
        let fold = self.collapse && !self.chunks.is_empty() && !self.one_sided();
        let expand = |l: Vec<algo::VRow>, r: Vec<algo::VRow>, open: &HashSet<usize>| {
            // The same folds in the same order on both sides, named by their first left line.
            let keys: Vec<usize> = l.iter().filter_map(|v| v.err()).map(|f| f.0).collect();
            let apply = |rows: Vec<algo::VRow>| {
                let mut k = 0;
                let mut out = Vec::with_capacity(rows.len());
                for v in rows {
                    match v {
                        Ok(_) => out.push(v),
                        Err((a, n)) => {
                            if keys.get(k).is_some_and(|f| open.contains(f)) {
                                out.extend((a..a + n).map(Ok));
                            } else {
                                out.push(v);
                            }
                            k += 1;
                        }
                    }
                }
                out
            };
            (apply(l), apply(r))
        };
        let whole = |n: usize| (0..n).map(Ok).collect::<Vec<algo::VRow>>();
        let (l, r) = if fold {
            let (l, r) = algo::collapse(&self.chunks, n[0], n[1], CONTEXT);
            expand(l, r, &self.expanded)
        } else {
            (whole(n[0]), whole(n[1]))
        };
        self.panes[0].set_rows(l);
        self.panes[1].set_rows(r);
        let row = |p: &Pane, l: usize| p.row(l) as usize;
        self.row_chunks = self
            .chunks
            .iter()
            .map(|c| Chunk { l0: row(&self.panes[0], c.l0), l1: row(&self.panes[0], c.l1), r0: row(&self.panes[1], c.r0), r1: row(&self.panes[1], c.r1) })
            .collect();
        if let Some(u) = &mut self.uni {
            let n = u.doc.line_count();
            let rows = if fold {
                let c: Vec<Chunk> = self.uchunks.iter().map(|&(a, _, b)| Chunk { l0: a, l1: b, r0: a, r1: b }).collect();
                let (l, r) = algo::collapse(&c, n, n, CONTEXT);
                expand(l, r, &self.expanded).0
            } else {
                whole(n)
            };
            u.set_rows(rows);
        }
    }

    fn tint(c: &Chunk) -> Tint {
        match c.kind() {
            Kind::Inserted => Tint::Inserted,
            Kind::Deleted => Tint::Deleted,
            Kind::Modified => Tint::Modified,
        }
    }

    fn words(&mut self, i: usize) -> Option<(super::pane::Words, super::pane::Words)> {
        let c = self.chunks[i];
        if self.mode != 0 || c.kind() != Kind::Modified || (c.l1 - c.l0).max(c.r1 - c.r0) > 2000 {
            return None;
        }
        if let Some(w) = self.words.get(&i) {
            return Some(w.clone());
        }
        let block = |p: &Pane, a: usize, b: usize| (a..b).map(|l| p.doc.line_text(l)).collect::<Vec<_>>().join("\n");
        let (l, r) = (block(&self.panes[0], c.l0, c.l1), block(&self.panes[1], c.r0, c.r1));
        let (wl, wr) = algo::word_diff(&l, &r, self.policy != 0);
        let w = (Rc::new(algo::split_ranges_by_line(&l, &wl)), Rc::new(algo::split_ranges_by_line(&r, &wr)));
        self.words.insert(i, w.clone());
        Some(w)
    }

    /// The bands of a pane: 0 left, 1 right, 2 unified. Words only for those near the view.
    fn bands(&mut self, which: usize, view: f32) -> Vec<Band> {
        if self.mode == 2 {
            return vec![];
        }
        let mut out = Vec::with_capacity(self.chunks.len());
        for i in 0..self.chunks.len() {
            let c = self.chunks[i];
            let p = if which == 2 { self.uni.as_ref().unwrap() } else { &self.panes[which] };
            let (a, b) = match which {
                0 => (c.l0, c.l1),
                1 => (c.r0, c.r1),
                _ => (self.uchunks[i].0, self.uchunks[i].2),
            };
            let near = p.row(b) + 1.0 >= p.top && p.row(a) <= p.top + view + 1.0;
            let w = if near { self.words(i) } else { None };
            let tint = Self::tint(&c);
            if which == 2 {
                let (s, m, e) = self.uchunks[i];
                let (wl, wr) = w.unzip();
                if m > s {
                    out.push(Band { l0: s, l1: m, tint: Tint::Deleted, words: wl });
                }
                if e > m {
                    out.push(Band { l0: m, l1: e, tint: Tint::Inserted, words: wr });
                }
            } else {
                let words = w.map(|w| if which == 0 { w.0 } else { w.1 });
                out.push(Band { l0: a, l1: b, tint, words });
            }
        }
        out
    }

    fn active(&mut self) -> &mut Pane {
        match &mut self.uni {
            Some(u) => u,
            None => &mut self.panes[self.side],
        }
    }

    /// The change at or before the caret, to continue from it.
    fn starts(&self) -> Vec<usize> {
        if self.uni.is_some() {
            return self.uchunks.iter().map(|c| c.0).collect();
        }
        self.chunks.iter().map(|c| if self.side == 0 { c.l0 } else { c.r0 }).collect()
    }

    /// Puts the carets on difference `i` and brings it into view.
    fn go(&mut self, app: &App, i: usize) {
        let Some(c) = self.chunks.get(i).copied() else { return };
        self.panes[0].caret_to(c.l0);
        self.panes[1].caret_to(c.r0);
        if let Some(u) = &mut self.uni {
            u.caret_to(self.uchunks[i].0);
        }
        let p = self.active();
        // Before the first paint the window's height is a good guess.
        if p.area.h <= 0.0 {
            p.area.h = app.height * 0.7;
        }
        let view = p.view_rows(app);
        p.top = (p.row(p.caret_line()) - view / 3.0).floor().clamp(0.0, p.max_top(view));
        p.x = 0.0;
        self.follow(app);
    }

    /// Puts the caret on a line of the left side and shows it.
    fn show_left(&mut self, app: &App, line: usize) {
        if self.panes[0].doc.rope.len_chars() == 0 {
            return;
        }
        let line = line.min(self.panes[0].doc.line_count() - 1);
        if let Some(Err((first, _))) = self.panes[0].rows.get(self.panes[0].row(line) as usize).copied() {
            self.expanded.insert(first);
            self.arrange();
        }
        self.side = 0;
        let p = &mut self.panes[0];
        p.caret_to(line);
        if p.area.h <= 0.0 {
            p.area.h = app.height * 0.7;
        }
        let view = p.view_rows(app);
        p.top = (p.row(line) - view / 3.0).floor().clamp(0.0, p.max_top(view));
        self.follow(app);
    }

    /// Annotate with Git Blame on one side, or closes its annotations.
    pub fn annotate(&mut self, app: &App, side: usize) {
        if self.panes[side].blame.take().is_none() {
            self.load_blame(app, side);
        }
    }

    fn load_blame(&mut self, app: &App, side: usize) {
        let Some(rev) = self.file().revs[side].clone() else { return };
        let (d, slot, load) = (&self.panes[side].doc, self.slot.clone(), self.load);
        blame::load_rev(app, rev, d.rope.clone(), d.version, move |_, r| slot.borrow_mut().push((side, load, r)));
    }

    fn poll_blame(&mut self, app: &mut App) {
        for (side, load, r) in std::mem::take(&mut *self.slot.borrow_mut()) {
            match r {
                _ if load != self.load => {}
                Ok(b) => self.panes[side].blame = Some(Box::new(b)),
                Err(e) => app.notice("Cannot annotate", e, 1, vec![]),
            }
        }
        if self.blames != blame::generation() {
            self.blames = blame::generation();
            for s in 0..2 {
                if self.panes[s].blame.is_some() {
                    self.load_blame(app, s);
                }
            }
        }
    }

    /// The annotated commit under a hit.
    fn blamed(&self, id: u32) -> Option<(usize, blame::Commit)> {
        let id = Some(id).filter(|i| (BLAME..FOLD).contains(i))? - BLAME;
        let side = (id / BLAME_SIDE) as usize;
        Some((side, self.panes.get(side)?.blame.as_ref()?.commit((id % BLAME_SIDE) as usize)?))
    }

    /// Closes the viewer and the dialogs below it: the reader goes on in the workbench.
    fn leave(&mut self, app: &mut App) {
        for (mut d, _) in std::mem::take(&mut app.dialog_stack) {
            d.flush(app);
        }
        self.done = true;
    }

    /// Next / Previous Difference; past the last one a second press goes to the next file.
    fn step(&mut self, app: &mut App, back: bool) {
        let line = self.active().caret_line();
        let starts = self.starts();
        let to = if back { starts.iter().rposition(|&s| s < line) } else { starts.iter().position(|&s| s > line) };
        if let Some(i) = to {
            self.hint = None;
            return self.go(app, i);
        }
        let n = self.set.files.len();
        let more = if back { self.set.selected > 0 } else { self.set.selected + 1 < n };
        if !more {
            self.hint = Some((back, if back { "This is the first difference" } else { "This is the last difference" }));
        } else if self.hint.is_some_and(|h| h.0 == back) {
            self.select(app, if back { self.set.selected - 1 } else { self.set.selected + 1 }, back);
        } else {
            self.hint = Some((back, if back { "Press again to go to the previous file" } else { "Press again to go to the next file" }));
        }
    }

    fn select(&mut self, app: &mut App, i: usize, last: bool) {
        if i < self.set.files.len() {
            self.commit(app);
            self.set.selected = i;
            self.load(app, last);
        }
    }

    /// Lines up the other side with the one being scrolled.
    fn follow(&mut self, app: &App) {
        if !self.sync || self.uni.is_some() || self.one_sided() {
            return;
        }
        let (s, o) = (self.side, 1 - self.side);
        if self.panes[o].area.h <= 0.0 {
            self.panes[o].area.h = self.panes[s].area.h;
        }
        let view = self.panes[s].view_rows(app);
        self.panes[o].top = follow(&self.row_chunks, self.panes[s].top, view, s == 0).clamp(0.0, self.panes[o].max_top(view));
        self.panes[o].x = self.panes[s].x;
    }

    /// The right text changed: an open document follows at once, a file on disk when the viewer
    /// leaves it.
    fn edited(&mut self, app: &mut App) {
        self.dirty = true;
        self.panes[1].color();
        let path = self.file().path.clone();
        if app.docs.iter().any(|d| d.doc.path.as_deref() == Some(&path)) {
            self.commit(app);
        }
        let i = self.set.selected;
        self.set.files[i].right.text = self.panes[1].doc.rope.to_string();
        self.rebuild();
        self.panes[1].reveal_caret(app);
        self.follow(app);
    }

    fn commit(&mut self, app: &mut App) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let path = self.file().path.clone();
        let text = self.panes[1].doc.rope.to_string();
        // Someone else changed the file meanwhile: never overwrite that.
        let r = if current_text(app, &path).is_some_and(|t| t != self.synced) { Err("The file was changed outside the diff.".into()) } else { write_text(app, &path, &text) };
        match r {
            Ok(()) => self.synced = text,
            Err(e) => app.notice("Could not save the diff", e, 2, vec![]),
        }
    }

    /// Takes the left text for difference `i`.
    fn revert(&mut self, app: &mut App, i: usize) {
        let Some(c) = self.chunks.get(i).copied().filter(|_| self.editable) else { return };
        let old = self.panes[1].doc.rope.to_string();
        let left = self.panes[0].doc.rope.to_string();
        let (a, b) = (algo::lines(&left), algo::lines(&old));
        let new = [&b[..c.r0], &a[c.l0..c.l1], &b[c.r1..]].concat().join("\n");
        self.panes[1].doc.replace_ranges(&crate::win::refactor::line_edits(&old, &new));
        self.panes[1].caret_to(c.r0);
        self.edited(app);
    }

    fn source(&mut self, app: &mut App) {
        self.commit(app);
        let path = self.file().path.clone();
        if !path.is_file() {
            return;
        }
        let line = if self.uni.is_some() {
            let u = self.uni.as_ref().unwrap();
            let at = u.caret_line();
            u.numbers.as_ref().unwrap()[at..].iter().find_map(|n| n.1).unwrap_or(0) as usize
        } else if self.side == 1 {
            self.panes[1].caret_line()
        } else {
            algo::map_line(&self.chunks, self.panes[0].caret_line() as f32, true) as usize
        };
        let col = self.panes[1].doc.line_col(self.panes[1].doc.caret).1;
        self.leave(app);
        app.goto(&path, line, if self.uni.is_none() && self.side == 1 { col } else { 0 });
    }

    fn status(&self) -> String {
        if let Some((_, h)) = self.hint {
            return h.into();
        }
        match self.chunks.len() {
            0 if self.panes[0].doc.rope == self.panes[1].doc.rope => "Contents are identical".into(),
            0 => "No differences with the ignored whitespace".into(),
            1 => "1 difference".into(),
            n => format!("{n} differences"),
        }
    }

    fn toolbar(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let y = b.y + 2.0;
        let mut x = b.x + 8.0;
        let n = self.set.files.len();
        let some = !self.chunks.is_empty();
        let btn = |a: &mut App, x: &mut f32, ic: Icon, id: u32, on: bool, enabled: bool| {
            if on {
                a.gfx.fill_round(R::new(*x, y, 24.0, 24.0), 4.0, t.toolbar_pressed);
            }
            a.ui_icon_button(*x, y, ic, Hit::Dialog(id), enabled);
            *x += 26.0;
        };
        let sep = |a: &mut App, x: &mut f32| {
            a.gfx.fill(R::new(*x + 4.0, y + 5.0, 1.0, 14.0), t.border_popup);
            *x += 9.0;
        };
        btn(a, &mut x, icons::ARROW_UP, B_PREV, false, some);
        btn(a, &mut x, icons::ARROW_DOWN, B_NEXT, false, some || n > 1);
        sep(a, &mut x);
        if n > 1 {
            btn(a, &mut x, LEFT, B_PREV_FILE, false, self.set.selected > 0);
            let label = format!("{} of {n} files", self.set.selected + 1);
            let w = a.gfx.measure(&label, Font::Ui13) + 30.0;
            let r = R::new(x, y, w, 24.0);
            a.button_bg(r, Hit::Dialog(B_FILES), 4.0);
            a.gfx.text(&label, R::new(x + 8.0, y, w - 24.0, 24.0), Font::Ui13, t.fg, Align::Left);
            a.gfx.icon(icons::CHEVRON_DOWN, t.dark, x + w - 18.0, y + 6.0, 12.0);
            a.hit(r, Hit::Dialog(B_FILES));
            x += w + 2.0;
            btn(a, &mut x, RIGHT, B_NEXT_FILE, false, self.set.selected + 1 < n);
        }
        btn(a, &mut x, SOURCE, B_SOURCE, false, self.file().path.is_file());
        if !self.preview {
            btn(a, &mut x, SWAP, B_SWAP, false, !self.one_sided());
        }
        sep(a, &mut x);
        btn(a, &mut x, SIDE, B_SIDE, !self.unified, true);
        btn(a, &mut x, UNIFIED, B_UNIFIED, self.unified, true);
        sep(a, &mut x);
        let right = if self.preview { b.r() - 130.0 } else { b.r() - 12.0 };
        let status = self.status();
        let sw = a.gfx.measure(&status, Font::Ui12) + 8.0;
        let room = right - sw - x;
        if room > 420.0 {
            a.ui_combo(R::new(x, y, 176.0, 24.0), Ignore::ALL[self.policy].label(), Hit::Dialog(B_POLICY));
            a.ui_combo(R::new(x + 182.0, y, 136.0, 24.0), MODES[self.mode], Hit::Dialog(B_MODE));
            x += 324.0;
        }
        btn(a, &mut x, icons::COLLAPSE_ALL, B_COLLAPSE, self.collapse, true);
        if self.uni.is_none() {
            btn(a, &mut x, LOCK, B_SYNC, self.sync, !self.one_sided());
        }
        a.gfx.text(&status, R::new(right - sw, y, sw, 24.0), Font::Ui12, if self.hint.is_some() { t.fg } else { t.fg_muted }, Align::Right);
        if self.preview {
            a.ui_button(R::new(b.r() - 120.0, y - 1.0, 110.0, 26.0), "Apply All", true, true, Hit::Dialog(B_APPLY));
        }
    }

    fn set_view(&mut self, app: &App) {
        save("diff.policy", self.policy);
        save("diff.mode", self.mode);
        save("diff.collapse", self.collapse as usize);
        save("diff.sync", self.sync as usize);
        // Stay at the change the reader is on.
        let line = self.active().caret_line();
        let at = self.starts().iter().rposition(|&s| s <= line).unwrap_or(0);
        self.rebuild();
        self.go(app, at.min(self.chunks.len().saturating_sub(1)));
    }

    pub fn labels(&self) -> [String; 2] {
        let f = self.file();
        [f.left.title.clone(), f.right.title.clone()]
    }
}

impl Dialog for Viewer {
    fn title(&self) -> String {
        format!("{} — {}", self.set.title, self.file().path.display())
    }
    fn size(&self) -> (f32, f32) {
        (1480.0, 920.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (620.0, 320.0)
    }
    fn takes_tab(&self) -> bool {
        self.editable && self.uni.is_none() && self.side == 1
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        let s = |a: &str, k| Some((a.to_string(), k));
        match id {
            B_PREV => s("Previous Difference", "Shift+F7"),
            B_NEXT => s("Next Difference", "F7"),
            B_PREV_FILE => s("Compare Previous File", "Alt+Left"),
            B_NEXT_FILE => s("Compare Next File", "Alt+Right"),
            B_FILES => s("Go to Changed File", ""),
            B_SOURCE => s("Jump to Source", "F4"),
            B_SWAP => s("Swap Sides", ""),
            B_SIDE => s("Side-by-side Viewer", ""),
            B_UNIFIED => s("Unified Viewer", ""),
            B_COLLAPSE => s("Collapse Unchanged Fragments", ""),
            B_SYNC => s("Synchronize Scrolling", ""),
            i if (REVERT..BLAME).contains(&i) => s("Revert Change", ""),
            i if (BLAME..FOLD).contains(&i) => self.blamed(i).map(|(_, c)| (format!("{}  {}, {}  {}", c.id.chars().take(8).collect::<String>(), c.author, blame::time(c.time_ms), c.summary), "")),
            _ => None,
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        self.poll_blame(a);
        let t = a.theme;
        // The dialog leaves 12px above its content; the toolbar takes them.
        let b = R::new(b.x + 1.0, b.y - 10.0, b.w - 2.0, b.h + 4.0);
        self.toolbar(a, R::new(b.x, b.y, b.w, 28.0));
        a.gfx.fill(R::new(b.x, b.y + 31.0, b.w, 1.0), t.border_popup);
        let labels = R::new(b.x, b.y + 32.0, b.w, 24.0);
        let body = R::new(b.x, labels.b() + 1.0, b.w, (b.b() - labels.b() - 1.0).max(40.0));
        a.gfx.fill(R::new(b.x, labels.b(), b.w, 1.0), t.border_popup);
        let focused = a.dlg.focus.is_none() && a.active_window;
        let view = body.h / a.gfx.line_h;
        let title = |a: &App, x: f32, w: f32, s: &str| a.gfx.text(s, R::new(x + 12.0, labels.y, w - 20.0, 24.0), Font::Ui12, t.fg_secondary, Align::Left);
        let names = self.labels();
        if self.uni.is_some() {
            title(a, b.x, b.w, &format!("{} → {}", names[0], names[1]));
            let bands = self.bands(2, view);
            let u = self.uni.as_mut().unwrap();
            u.paint(a, body, false, false, &bands, focused, PANE + 2, FOLD);
            u.paint_vbar(a, &bands, VBAR);
            u.paint_hbar(a, HBAR + 2);
            return;
        }
        if self.one_sided() {
            let s = if self.panes[1].doc.rope.len_chars() == 0 { 0 } else { 1 };
            self.side = s;
            title(a, b.x, b.w, &names[s]);
            let bands = self.bands(s, view);
            let p = &mut self.panes[s];
            p.paint(a, body, false, false, &bands, focused, PANE + s as u32, FOLD);
            p.paint_vbar(a, &bands, VBAR);
            p.paint_hbar(a, HBAR + s as u32);
            return;
        }
        let lw = ((body.w - BAND) * self.split).round();
        let (l, band) = (R::new(body.x, body.y, lw, body.h), R::new(body.x + lw, body.y, BAND, body.h));
        let r = R::new(band.r(), body.y, body.r() - band.r(), body.h);
        title(a, l.x, l.w, &names[0]);
        title(a, r.x, r.w, &names[1]);
        let (bl, br) = (self.bands(0, view), self.bands(1, view));
        self.panes[0].paint(a, l, true, self.editable, &bl, focused && self.side == 0, PANE, FOLD);
        self.panes[1].paint(a, r, false, false, &br, focused && self.side == 1, PANE + 1, FOLD + FOLD_SIDE);
        a.gfx.fill(band, t.frame);
        a.hit(band, Hit::Dialog(DIVIDER));
        a.gfx.clip(body);
        for (i, c) in self.chunks.iter().enumerate() {
            let (yl, yr) = (self.panes[0].span_y(a, c.l0, c.l1), self.panes[1].span_y(a, c.r0, c.r1));
            if yl.1.max(yr.1) < body.y || yl.0.min(yr.0) > body.b() {
                continue;
            }
            if self.mode != 2 {
                ribbon(a, band.x, BAND, yl, yr, Self::tint(c).color(t.dark));
            }
            if self.editable {
                let lh = a.gfx.line_h;
                let g = R::new(l.r() - super::pane::OPS - self.panes[0].gutter_w(a, false), yl.0, super::pane::OPS, lh);
                let g = R::new(g.x.max(l.x), g.y + (lh - 16.0) / 2.0, 16.0, 16.0);
                let h = Hit::Dialog(REVERT + i as u32);
                a.button_bg(g, h, 4.0);
                a.gfx.icon(APPLY_RIGHT, t.dark, g.x + 1.0, g.y + 1.0, 14.0);
                a.hit(g, h);
            }
        }
        a.gfx.unclip();
        self.panes[1].paint_vbar(a, &br, VBAR);
        self.panes[0].paint_hbar(a, HBAR);
        self.panes[1].paint_hbar(a, HBAR + 1);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.drag = Drag::None;
        match id {
            B_APPLY if self.preview => {
                crate::win::actions::project_menu::apply_preview(app, &self.set);
                self.done = true;
            }
            B_PREV => self.step(app, true),
            B_NEXT => self.step(app, false),
            B_PREV_FILE => self.select(app, self.set.selected.wrapping_sub(1), false),
            B_NEXT_FILE => self.select(app, self.set.selected + 1, false),
            B_FILES => {
                let items = self.set.files.iter().enumerate().map(|(i, f)| {
                    let name = f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    MenuItem::new(name, Action::Dialog(M_FILE + i as u32)).checked(i == self.set.selected).icon(icons::for_file(&f.path.to_string_lossy()))
                });
                let items = items.collect();
                app.open_menu_below(items, app.hit_rect(Hit::Dialog(id)));
            }
            B_SOURCE => self.source(app),
            B_SWAP => {
                self.commit(app);
                for f in &mut self.set.files {
                    std::mem::swap(&mut f.left, &mut f.right);
                    f.revs.swap(0, 1);
                    f.right_editable = false;
                }
                self.load(app, false);
            }
            B_SIDE | B_UNIFIED => {
                self.unified = id == B_UNIFIED;
                save("diff.unified", self.unified as usize);
                self.expanded.clear();
                self.set_view(app);
            }
            B_POLICY => {
                let items = Ignore::ALL.iter().enumerate().map(|(i, p)| MenuItem::new(p.label(), Action::Dialog(M_POLICY + i as u32)).checked(i == self.policy)).collect();
                app.open_menu_below(items, app.hit_rect(Hit::Dialog(id)));
            }
            B_MODE => {
                let items = MODES.iter().enumerate().map(|(i, p)| MenuItem::new(*p, Action::Dialog(M_MODE + i as u32)).checked(i == self.mode)).collect();
                app.open_menu_below(items, app.hit_rect(Hit::Dialog(id)));
            }
            B_COLLAPSE => {
                self.collapse = !self.collapse;
                self.expanded.clear();
                self.set_view(app);
            }
            B_SYNC => {
                self.sync = !self.sync;
                save("diff.sync", self.sync as usize);
                self.follow(app);
            }
            DIVIDER => self.drag = Drag::Divider,
            i if (PANE..PANE + 3).contains(&i) => {
                let s = (i - PANE) as usize;
                if s < 2 {
                    self.side = s;
                }
                self.hint = None;
                self.active().press(app, x, y, clicks, mods().shift);
                self.drag = Drag::Select(s);
            }
            VBAR => {
                // The bar belongs to the right side; the left one follows.
                if !self.one_sided() {
                    self.side = 1;
                }
                let p = self.active();
                let g = p.grab(y);
                p.drag_vbar(y, g);
                self.drag = Drag::Vert(g);
                self.follow(app);
            }
            i if (HBAR..HBAR + 3).contains(&i) => {
                let s = (i - HBAR) as usize;
                if s < 2 {
                    self.side = s;
                }
                let p = self.active();
                let g = p.hgrab(x);
                p.drag_hbar(x, g);
                self.drag = Drag::Horz(s, g);
                self.follow(app);
            }
            i if (REVERT..BLAME).contains(&i) => self.revert(app, (i - REVERT) as usize),
            // As in the editor: a click on an annotation opens its commit.
            i if (BLAME..FOLD).contains(&i) => {
                if let Some((_, c)) = self.blamed(i) {
                    self.commit(app);
                    self.leave(app);
                    blame::show_commit(app, &c);
                }
            }
            i if i >= FOLD => {
                let i = i - FOLD;
                let (right, row) = (i >= FOLD_SIDE, i % FOLD_SIDE);
                // Folds are named by their first line on the left (or in the unified text).
                let nth = |p: &Pane, row: u32| p.rows[..(row as usize).min(p.rows.len())].iter().filter(|r| r.is_err()).count();
                let p = self.uni.as_ref().unwrap_or(&self.panes[right as usize]);
                let k = nth(p, row);
                let names = self.uni.as_ref().unwrap_or(&self.panes[0]);
                if let Some((first, _)) = names.rows.iter().filter_map(|r| r.err()).nth(k) {
                    let top = self.active().top;
                    self.expanded.insert(first);
                    self.arrange();
                    self.active().top = top;
                    self.follow(app);
                }
            }
            _ => {}
        }
    }
    fn context(&mut self, app: &mut App, id: u32, x: f32, y: f32) {
        self.drag = Drag::None;
        let m = |l: &str, id: u32| MenuItem::new(l, Action::Dialog(id));
        let items = match id {
            i if (BLAME..FOLD).contains(&i) => {
                let Some((side, c)) = self.blamed(i) else { return };
                self.menu = (side, Some(c));
                blame::menu(true, |i| Action::Dialog(M_BLAME + i))
            }
            i if (PANE..PANE + 3).contains(&i) => {
                let s = (i - PANE) as usize;
                if s < 2 {
                    self.side = s;
                }
                let mut v = vec![m("Copy", M_COPY).icon(icons::COPY).key("Ctrl+C").enabled(self.active().doc.has_selection())];
                if s < 2 && self.file().revs[s].is_some() {
                    let label = if self.panes[s].blame.is_some() { "Close Annotations" } else { "Annotate with Git Blame" };
                    v.extend([MenuItem::sep(), m(label, M_ANNOTATE + s as u32)]);
                }
                v.extend([MenuItem::sep(), m("Jump to Source", M_SOURCE).icon(SOURCE).key("F4").enabled(self.file().path.is_file())]);
                v
            }
            _ => return,
        };
        app.open_menu(items, x, y);
    }
    fn action(&mut self, app: &mut App, id: u32) {
        match id {
            i if (M_BLAME..M_ANNOTATE).contains(&i) => {
                let (side, c) = self.menu.clone();
                if i - M_BLAME == blame::CLOSE {
                    self.panes[side].blame = None;
                    return;
                }
                let path = self.file().path.clone();
                if i - M_BLAME == blame::IN_LOG {
                    self.commit(app);
                    self.leave(app);
                }
                return blame::run(app, i - M_BLAME, c, &path);
            }
            i if (M_ANNOTATE..M_ANNOTATE + 2).contains(&i) => return self.annotate(app, (i - M_ANNOTATE) as usize),
            M_COPY => {
                let s = self.active().doc.selected_text();
                return crate::win::sys::clipboard_set(app.hwnd, &s);
            }
            M_SOURCE => return self.source(app),
            i if (M_POLICY..M_POLICY + 4).contains(&i) => self.policy = (i - M_POLICY) as usize,
            i if (M_MODE..M_MODE + 3).contains(&i) => self.mode = (i - M_MODE) as usize,
            i if i >= M_FILE => return self.select(app, (i - M_FILE) as usize, false),
            _ => return,
        }
        self.set_view(app);
    }
    fn drag(&mut self, app: &mut App, x: f32, y: f32) {
        match self.drag {
            Drag::None => return,
            Drag::Select(_) => self.active().drag(app, x, y),
            Drag::Vert(g) => self.active().drag_vbar(y, g),
            Drag::Horz(_, g) => self.active().drag_hbar(x, g),
            Drag::Divider => {
                let (l, r) = (self.panes[0].area, self.panes[1].area);
                let w = r.r() - l.x - BAND;
                self.split = ((x - l.x - BAND / 2.0) / w.max(1.0)).clamp(0.15, 0.85);
                return;
            }
        }
        self.follow(app);
    }
    fn key(&mut self, app: &mut App, v: u16, m: &Mods) -> bool {
        match (m.ctrl, m.alt, VIRTUAL_KEY(v)) {
            (false, false, VK_F7) => self.step(app, m.shift),
            (false, true, VK_LEFT) => self.select(app, self.set.selected.wrapping_sub(1), false),
            (false, true, VK_RIGHT) => self.select(app, self.set.selected + 1, false),
            (false, false, VK_F4) => self.source(app),
            (true, false, VK_S) => self.commit(app),
            // Ctrl+Tab moves between the sides.
            (true, false, VK_TAB) if self.uni.is_none() && !self.one_sided() => {
                self.side = 1 - self.side;
                self.active().reveal_caret(app);
            }
            (true, false, VK_UP | VK_DOWN) => {
                let p = self.active();
                p.top += if VIRTUAL_KEY(v) == VK_UP { -1.0 } else { 1.0 };
                p.top = p.top.clamp(0.0, p.max_top(p.view_rows(app)));
                self.follow(app);
            }
            _ => {
                app.caret_on = true;
                match self.active().key(app, v, m) {
                    Outcome::Ignored => return false,
                    Outcome::Used => self.follow(app),
                    Outcome::Edited => self.edited(app),
                }
                self.hint = None;
            }
        }
        true
    }
    fn char(&mut self, app: &mut App, ch: char) -> bool {
        if self.uni.is_some() || self.side == 0 || !self.panes[1].char(ch) {
            return false;
        }
        self.edited(app);
        true
    }
    fn wheel(&mut self, app: &mut App, x: f32, _: f32, lines: f32) {
        if self.uni.is_none() && !self.one_sided() {
            self.side = (x >= self.panes[1].area.x) as usize;
        }
        let cw = app.gfx.char_w;
        let p = self.active();
        if mods().shift {
            p.x = (p.x + lines * cw * 3.0).clamp(0.0, p.max_x(app));
        } else {
            p.top = (p.top + lines).clamp(0.0, p.max_top(p.view_rows(app)));
        }
        self.follow(app);
    }
    fn split_cursor(&self, id: u32) -> bool {
        id == DIVIDER
    }
    fn text_cursor(&self, id: u32) -> bool {
        (PANE..PANE + 3).contains(&id)
    }
    fn flush(&mut self, app: &mut App) {
        self.commit(app);
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
