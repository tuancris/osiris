//! The popup of a gutter change marker, after OpenIDEA's `HunkPopup.tsx`: the original text with
//! Previous / Next Change, Rollback, Show Diff and Copy, plus the commands behind it.

use super::{
    algo::{self, Chunk, Ignore, Kind},
    pane::{Outcome, Pane},
    view::ic,
};
use crate::icons::{self, Icon};
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    panel::Dialog,
};
use std::path::PathBuf;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const UNDO: Icon = ic!("general/undo");
const BAR: f32 = 30.0;
const PANE: u32 = 20;
const VBAR: u32 = 21;

/// The changes of the active file against HEAD, with both texts.
fn changes(a: &mut App) -> Option<(PathBuf, String, String, Vec<Chunk>)> {
    a.vcs_markers()?;
    let d = &a.doc()?.doc;
    let path = d.path.clone()?;
    let new = d.rope.to_string();
    let old = a.refactor.base(&path)?.to_string();
    let c = algo::diff_lines(&algo::lines(&old), &algo::lines(&new), Ignore::None);
    Some((path, old, new, c))
}

/// Whether `line` carries the change's marker (a deletion is marked at the line after it).
fn covers(c: &Chunk, line: usize, count: usize) -> bool {
    if c.r0 == c.r1 { line == c.r0.min(count.saturating_sub(1)) } else { (c.r0..c.r1).contains(&line) }
}

/// Opens the popup of the change at `line`; false when there is none.
pub fn open_at(a: &mut App, line: usize) -> bool {
    let Some((path, old, new, chunks)) = changes(a) else { return false };
    let count = algo::lines(&new).len();
    let Some(i) = chunks.iter().position(|c| covers(c, line, count)) else { return false };
    let c = chunks[i];
    let text = algo::lines(&old)[c.l0..c.l1].join("\n");
    let lines = c.l1 - c.l0;
    let lh = a.gfx.line_h;
    let h = if lines == 0 { BAR + 2.0 } else { BAR + (lines.min(12) as f32 * lh) + 12.0 };
    let e = a.editor_rect;
    let row = a.doc().map_or(0.0, |d| d.doc.line_to_row(line) as f32 - d.doc.scroll_line);
    let y = e.y + row * lh;
    let y = if y + lh + h + 4.0 > e.b() && y - h - 2.0 >= e.y { y - h - 2.0 } else { y + lh + 2.0 };
    let r = R::new(a.text_x, y, (e.r() - a.text_x - 14.0).max(300.0), h);
    let pane = Pane::new(&path, &text, false);
    a.open_dialog(Box::new(Popup { r, pane, chunk: c, at: (i, chunks.len()), path, grab: None, done: false }));
    true
}

/// Next / Previous Change (Ctrl+Alt+Shift+Down / Up): moves the caret there.
pub fn step(a: &mut App, back: bool) -> Option<usize> {
    let (_, _, new, chunks) = changes(a)?;
    let line = a.doc().map(|d| d.doc.line_col(d.doc.caret).0)?;
    let count = algo::lines(&new).len();
    let to = if back { chunks.iter().rev().find(|c| c.r0 < line && !covers(c, line, count)) } else { chunks.iter().find(|c| c.r0 > line) };
    let Some(c) = to else {
        a.flash(if chunks.is_empty() { "No changes in this file" } else if back { "No previous change" } else { "No next change" });
        return None;
    };
    let line = c.r0.min(count.saturating_sub(1));
    if let Some(d) = a.doc_mut() {
        let p = d.doc.pos(line, 0);
        d.doc.caret = p;
        d.doc.anchor = p;
    }
    a.ensure_caret_visible();
    Some(line)
}

/// Rolls the changes touching lines `from..=to` back to HEAD, as one undo step.
pub fn rollback(a: &mut App, from: usize, to: usize) {
    let Some((_, old, new, chunks)) = changes(a) else { return a.flash("No changes in this file") };
    let (l, r) = (algo::lines(&old), algo::lines(&new));
    let mut out: Vec<&str> = vec![];
    let (mut p, mut hits) = (0, 0);
    for c in &chunks {
        out.extend(&r[p..c.r0]);
        if (from..=to).any(|n| covers(c, n, r.len())) {
            out.extend(&l[c.l0..c.l1]);
            hits += 1;
        } else {
            out.extend(&r[c.r0..c.r1]);
        }
        p = c.r1;
    }
    out.extend(&r[p..]);
    if hits == 0 {
        return a.flash("No changes in the selected lines");
    }
    let edits = crate::win::refactor::line_edits(&new, &out.join("\n"));
    if let Some(d) = a.doc_mut() {
        d.doc.replace_ranges(&edits);
    }
    a.rehighlight();
    a.after_edit();
}

pub fn command(a: &mut App, c: &str) {
    match c {
        "vcs.nextChange" | "vcs.prevChange" => {
            step(a, c == "vcs.prevChange");
        }
        "vcs.rollbackLines" => {
            let Some(d) = a.doc().map(|d| &d.doc) else { return };
            let (s, e) = d.selection();
            let (l0, (l1, col)) = (d.line_col(s).0, d.line_col(e));
            // A selection ending at a line's start does not include that line.
            rollback(a, l0, if l1 > l0 && col == 0 { l1 - 1 } else { l1 });
        }
        _ => {}
    }
}

struct Popup {
    r: R,
    pane: Pane,
    chunk: Chunk,
    at: (usize, usize),
    path: PathBuf,
    grab: Option<f32>,
    done: bool,
}

impl Popup {
    fn step(&mut self, a: &mut App, back: bool) {
        self.done = true;
        // From this change, wherever the caret is.
        let line = self.chunk.r0;
        if let Some(d) = a.doc_mut() {
            let p = d.doc.pos(line, 0);
            d.doc.caret = p;
            d.doc.anchor = p;
        }
        if let Some(l) = step(a, back) {
            crate::win::vcs::ops::later(a, move |a| {
                open_at(a, l);
            });
        }
    }
}

impl Dialog for Popup {
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(self.r)
    }
    fn title(&self) -> String {
        String::new()
    }
    fn size(&self) -> (f32, f32) {
        (self.r.w, self.r.h)
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        let s = |a: &str, k| Some((a.to_string(), k));
        match id {
            1 => s("Previous Change", "Ctrl+Alt+Shift+Up"),
            2 => s("Next Change", "Ctrl+Alt+Shift+Down"),
            3 => s("Rollback", ""),
            4 => s("Show Diff", ""),
            5 => s("Copy Original Text", ""),
            6 => s("Close", "Esc"),
            _ => None,
        }
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let mut x = r.x + 4.0;
        let has = self.chunk.l1 > self.chunk.l0;
        for (id, ic, on) in [(1, icons::ARROW_UP, true), (2, icons::ARROW_DOWN, true), (3, UNDO, true), (4, icons::DIFF, true), (5, icons::COPY, has)] {
            a.ui_icon_button(x, r.y + 3.0, ic, Hit::Dialog(id), on);
            x += 26.0;
        }
        let kind = match self.chunk.kind() {
            Kind::Inserted => "Added lines",
            Kind::Deleted => "Deleted lines",
            Kind::Modified => "Modified lines",
        };
        x += 6.0;
        a.gfx.text(kind, R::new(x, r.y, 200.0, BAR), Font::Ui12, t.fg_secondary, Align::Left);
        x += a.gfx.measure(kind, Font::Ui12) + 10.0;
        if self.at.1 > 1 {
            a.gfx.text(&format!("{} of {}", self.at.0 + 1, self.at.1), R::new(x, r.y, 100.0, BAR), Font::Ui12, t.fg_muted, Align::Left);
        }
        a.ui_icon_button(r.r() - 28.0, r.y + 3.0, icons::CLOSE, Hit::Dialog(6), true);
        if has {
            a.gfx.fill(R::new(r.x + 1.0, r.y + BAR, r.w - 2.0, 1.0), t.border_popup);
            let body = R::new(r.x + 6.0, r.y + BAR + 5.0, r.w - 12.0, r.h - BAR - 11.0);
            // The text alone: these lines have no numbers in the current file.
            self.pane.paint_plain(a, body, PANE);
            self.pane.paint_vbar(a, &[], VBAR);
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.grab = None;
        match id {
            1 | 2 => self.step(a, id == 1),
            3 => {
                self.done = true;
                let c = self.chunk;
                rollback(a, c.r0, c.r1.max(c.r0 + 1) - 1);
            }
            4 => {
                self.done = true;
                let (p, line) = (self.path.clone(), self.chunk.r0);
                crate::win::vcs::ops::later(a, move |a| crate::win::vcs::cmds::diff_head(a, vec![p], Some(line)));
            }
            5 => {
                crate::win::sys::clipboard_set(a.hwnd, &self.pane.doc.rope.to_string());
                a.flash("Original text copied");
            }
            6 => self.done = true,
            PANE => self.pane.press(a, x, y, clicks, false),
            VBAR => {
                let g = self.pane.grab(y);
                self.pane.drag_vbar(y, g);
                self.grab = Some(g);
            }
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        match self.grab {
            Some(g) => self.pane.drag_vbar(y, g),
            None if a.pressed == Some(Hit::Dialog(PANE)) => self.pane.drag(a, x, y),
            None => {}
        }
    }
    fn wheel(&mut self, a: &mut App, _: f32, _: f32, lines: f32) {
        self.pane.top = (self.pane.top + lines).clamp(0.0, self.pane.max_top(self.pane.view_rows(a)));
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_UP | VK_DOWN if m.ctrl && m.alt && m.shift => {
                self.step(a, VIRTUAL_KEY(vk) == VK_UP);
                true
            }
            _ => self.pane.key(a, vk, m) != Outcome::Ignored,
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == PANE
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
