//! Editor tabs: Settings › Editor › General › Editor Tabs. Where the strip is and how it breaks into
//! rows, the preview tab, the tab limit and which tab comes up when one is closed.

use super::app::{App, Focus, Hit};
use super::gfx::{Align, Font, R};
use super::tools::Tool;
use crate::icons;
use std::path::Path;

/// Height of a row of tabs.
const ROW: f32 = super::paint::TABS_H;
/// Height of a tab in a column on the left or right.
const SIDE_ROW: f32 = 31.0;
const SIDE_W: f32 = 190.0;
/// A squeezed tab keeps its icon and a few letters.
const LEAST: f32 = 52.0;

/// What Osiris keeps about an open tab besides its document.
#[derive(Clone, Copy, Default, Debug)]
pub struct TabInfo {
    /// Replaced by the next file that is only looked at.
    pub preview: bool,
    /// Grows with every activation: the smallest is the least recently used.
    pub used: u64,
}

struct Placed {
    /// Tab, its rectangle, and the area it is clipped to.
    tabs: Vec<(usize, R, R)>,
    strip: R,
    body: R,
    /// Room for the buttons at the right of the first row.
    buttons: Option<R>,
    side: bool,
    /// Natural end of the scrolling part.
    end: f32,
    /// The scrolling part.
    view: R,
}

impl App {
    /// Settings › Editor › File Types › "Files opened in associated applications".
    pub(super) fn open_outside(&mut self, path: &Path) -> bool {
        let opt = crate::state::options();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !opt.files.associated_applications.iter().any(|g| super::on_save::glob(g.trim()).is_some_and(|r| r.is_match(&name))) { return false; }
        if !cfg!(test) { super::update::open_url(&path.to_string_lossy()); }
        true
    }

    fn tab_label(&self, i: usize) -> (String, String) {
        let tabs = &crate::state::options().editor.tabs;
        let d = &self.docs[i];
        let original = d.tab_title(self);
        let mut title = original.clone();
        if let Some(path) = &d.doc.path {
            if !tabs.show_extension && let Some(stem) = path.file_stem() { title = stem.to_string_lossy().into_owned(); }
            if tabs.show_directory_for_non_unique
                && self.docs.iter().enumerate().any(|(j, d)| j != i && d.doc.path.as_ref().is_some_and(|p| p.file_name() == path.file_name()))
                && let Some(parent) = path.parent().and_then(|p| p.file_name())
            {
                title.push_str(&format!(" ({})", parent.to_string_lossy()));
            }
        }
        if d.doc.dirty() && tabs.mark_modified { title.insert(0, '*'); }
        (original, title)
    }

    /// Lays out the tabs of `group` in `pane`; `mine` is false for a split pane without the caret.
    fn place_tabs(&self, pane: R, group: Option<u64>, mine: bool) -> Placed {
        let opt = crate::state::options();
        let o = &opt.editor.tabs;
        let mut list: Vec<usize> = (0..self.docs.len()).filter(|&i| group.is_none_or(|g| self.docs[i].secondary == g)).collect();
        let place = if self.distraction_free { "none" } else { o.placement.as_str() };
        if place == "none" {
            let empty = R::new(pane.x, pane.y, 0.0, 0.0);
            let body = R::new(pane.x, pane.y + 2.0, pane.w, pane.h - 2.0);
            return Placed { tabs: vec![], strip: empty, body, buttons: None, side: false, end: 0.0, view: empty };
        }
        let scroll = if mine { self.tab_scroll } else { 0.0 };
        let has_buttons = mine && pane.w > 200.0 && self.docs.get(self.active).is_some_and(|d| d.page.is_none());
        let bw = if has_buttons { super::chrome::TAB_BUTTONS + super::viewers::tab_buttons_w(self) } else { 0.0 };
        if matches!(place, "left" | "right") {
            let w = SIDE_W.min((pane.w * 0.35).max(90.0));
            let strip = R::new(if place == "left" { pane.x } else { pane.r() - w }, pane.y, w, pane.h);
            let body = R::new(if place == "left" { pane.x + w + 1.0 } else { pane.x }, pane.y + 2.0, pane.w - w - 1.0, pane.h - 2.0);
            let head = if has_buttons { ROW } else { 5.0 };
            let view = R::new(strip.x, strip.y + head, w, strip.h - head - 6.0);
            if o.pinned_separate_row { list.sort_by_key(|&i| !self.docs[i].pinned); }
            let tabs = list.iter().enumerate().map(|(k, &i)| (i, R::new(strip.x + 5.0, view.y + k as f32 * SIDE_ROW - scroll, w - 10.0, SIDE_ROW - 3.0), view)).collect();
            let buttons = has_buttons.then(|| R::new(strip.x, strip.y, strip.w, ROW));
            return Placed { tabs, strip, body, buttons, side: true, end: view.y + list.len() as f32 * SIDE_ROW - scroll, view };
        }
        let width = |i: usize| 8.0 + if o.show_file_icon { 20.0 } else { 0.0 } + self.gfx.measure(&self.tab_label(i).1, Font::Ui13) + 21.0;
        let (pinned, rest): (Vec<usize>, Vec<usize>) = list.iter().partition(|&&i| self.docs[i].pinned);
        let apart = o.pinned_separate_row && !pinned.is_empty() && !rest.is_empty();
        // Rows of (tab, x, width); the first one leaves room for the buttons.
        let (left, right) = (pane.x + 4.0, pane.r() - 2.0);
        let room = |row: usize| (right - left - if row == 0 { bw } else { 0.0 }).max(40.0);
        let mut rows: Vec<Vec<(usize, f32, f32)>> = Vec::new();
        let mut scrolls = None;
        let mut end = left;
        for part in if apart { vec![pinned, rest] } else { vec![list] } {
            let row = rows.len();
            let sizes: Vec<f32> = part.iter().map(|&i| width(i)).collect();
            let total: f32 = sizes.iter().map(|w| w + 4.0).sum();
            let keep = apart && row == 0;
            let fit = if total > room(row) && (keep || !o.multiple_rows && o.one_row_overflow == "squeeze") { squeeze(&sizes, room(row)) } else { sizes };
            let mut x = left;
            rows.push(vec![]);
            if !keep && !o.multiple_rows { scrolls = Some(row); }
            for (i, w) in part.into_iter().zip(fit) {
                if o.multiple_rows && !keep && x > left && x + w > left + room(rows.len() - 1) {
                    x = left;
                    rows.push(vec![]);
                }
                rows.last_mut().unwrap().push((i, x, w));
                x += w + 4.0;
            }
            end = x;
        }
        let h = rows.len().max(1) as f32 * (ROW - 6.0) + 6.0;
        let top = place != "bottom";
        let strip = R::new(pane.x, if top { pane.y } else { pane.b() - h }, pane.w, h);
        let body = if top { R::new(pane.x, pane.y + h + 1.0, pane.w, pane.h - h - 1.0) } else { R::new(pane.x, pane.y + 2.0, pane.w, pane.h - h - 3.0) };
        let clip = |row: usize| R::new(pane.x + 1.0, strip.y + row as f32 * (ROW - 6.0), pane.w - 2.0 - if row == 0 { bw } else { 0.0 }, ROW);
        let mut tabs = Vec::new();
        for (row, items) in rows.into_iter().enumerate() {
            let shift = if scrolls == Some(row) { scroll } else { 0.0 };
            tabs.extend(items.into_iter().map(|(i, x, w)| (i, R::new(x - shift, clip(row).y + 6.0, w, 28.0), clip(row))));
        }
        let buttons = has_buttons.then(|| R::new(strip.x, strip.y, strip.w, ROW));
        let view = scrolls.map_or(R::new(strip.x, strip.y, strip.w, ROW), clip);
        Placed { tabs, strip, body, buttons, side: false, end: if scrolls.is_some() { end - scroll } else { left }, view }
    }

    /// Paints the tabs of a pane and returns what is left for the text.
    pub(super) fn paint_tabs(&mut self, pane: R, group: Option<u64>) -> R {
        let mine = group.is_none_or(|g| self.doc().is_some_and(|d| d.secondary == g));
        if mine { self.touch_tab(); }
        let mut p = self.place_tabs(pane, group, mine);
        if mine {
            // Keeps the active tab in sight; the axis is y in a column.
            let turn = |r: R| if p.side { R::new(r.y, 0.0, r.h, 1.0) } else { R::new(r.x, 0.0, r.w, 1.0) };
            let shown = p.tabs.iter().find(|t| t.0 == self.active).map(|t| turn(t.1)).map(|r| (r.x, r.r()));
            if self.reveal_tab(turn(p.view), shown, p.end) { p = self.place_tabs(pane, group, mine); }
        }
        for &(i, tr, clip) in &p.tabs {
            if tr.r() > clip.x && tr.x < clip.r() && tr.b() > clip.y && tr.y < clip.b() { self.paint_tab(i, tr, clip, group); }
        }
        if let Some(r) = p.buttons { self.paint_tab_buttons(r); }
        if p.side {
            let x = if p.strip.x > pane.x { p.strip.x } else { p.strip.r() };
            self.gfx.fill(R::new(x, pane.y + 6.0, 1.0, pane.h - 12.0), self.theme.border);
        }
        p.body
    }

    fn paint_tab(&mut self, i: usize, tr: R, clip: R, group: Option<u64>) {
        let t = self.theme;
        let opt = crate::state::options();
        let tabs = &opt.editor.tabs;
        let (original, title) = self.tab_label(i);
        let d = &self.docs[i];
        let dirty = d.doc.dirty();
        let left_close = tabs.show_close_button && tabs.close_button_position == "left";
        let inset = if left_close { 18.0 } else { 0.0 };
        let icon_w = if tabs.show_file_icon { 20.0 } else { 0.0 };
        self.gfx.clip(clip);
        let selected = i == self.active || group.is_some_and(|g| self.selected_tabs.get(&g) == d.doc.path.as_ref());
        let hover = self.is_hover(Hit::Tab(i)) || self.is_hover(Hit::TabClose(i));
        if selected {
            let focused = (self.focus == Focus::Editor || d.page.as_deref().is_some_and(|p| self.focus == Focus::Panel(if super::panels::database::is_page(p) { Tool::DatabaseOutput } else { Tool::Agents }))) && self.active_window;
            let (bg, edge) = match (focused, t.dark) {
                (true, false) => (t.tab_selected, 0xa7c5ffff),
                (true, true) => (t.tab_selected, 0x2e4d89ff),
                (false, false) => (t.tab_selected_inactive, 0xd1d3d9ff),
                (false, true) => (t.tab_selected_inactive, 0x393b40ff),
            };
            self.gfx.fill_round(tr, 6.0, bg);
            self.gfx.stroke_round(tr, 6.0, edge, 1.0);
        } else if hover {
            self.gfx.fill_round(tr, 6.0, t.toolbar_hover);
        }
        if let Some(color) = d.doc.path.as_deref().and_then(|p| self.tree_tint(p)) { self.gfx.fill_round(tr, 6., color); }
        if d.pinned { self.gfx.ellipse(tr.x + 4., tr.y + 5., 2.5, t.accent); }
        let ic = match &d.page {
            Some(p) if super::whatsnew::is_page(p) => icons::INFO,
            Some(p) if super::panels::database::is_page(p) => super::panels::database::page_icon(p),
            Some(p) => super::agents::tab_icon(p),
            None => d.doc.path.as_ref().map(|_| icons::for_file(&original)).unwrap_or(icons::FT_TEXT),
        };
        // As in the project tree: modified, new and conflicting files have their colour.
        let color = d.doc.path.as_ref().and_then(|p| self.git_colors.get(p)).copied().unwrap_or(t.fg_strong);
        if tabs.show_file_icon { self.gfx.icon(ic, t.dark, tr.x + 8.0 + inset, tr.y + 7.0, 14.0); }
        let x = tr.x + 8.0 + icon_w + inset;
        let show_close = tabs.show_close_button && (selected || hover);
        let text = R::new(x, tr.y, (tr.r() - x - if left_close { 6.0 } else if show_close || dirty { 20.0 } else { 6.0 }).max(0.0), tr.h);
        // The preview tab's name is in italics.
        let slanted = d.tab.preview.then(|| self.gfx.layout(&super::gfx::wide(&title), Font::Ui13, tr.h)).flatten();
        if let Some(l) = slanted {
            use windows::Win32::Graphics::DirectWrite::{DWRITE_FONT_STYLE_ITALIC, DWRITE_TEXT_RANGE};
            unsafe { let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, DWRITE_TEXT_RANGE { startPosition: 0, length: title.encode_utf16().count() as u32 }); }
            self.gfx.clip(text);
            self.gfx.draw_layout(&l, text.x, text.y, color);
            self.gfx.unclip();
        } else {
            // The measured width can be a fraction short of the painted one.
            self.gfx.text(&title, R::new(text.x, text.y, text.w + 2.0, text.h), Font::Ui13, color, Align::Left);
        }
        let close = R::new(if left_close { tr.x + 4. } else { tr.r() - 20. }, tr.y + 6.0, 16.0, 16.0);
        if show_close {
            if self.is_hover(Hit::TabClose(i)) { self.gfx.fill_round(close, 4.0, t.toolbar_hover); }
            self.gfx.icon(icons::CLOSE, t.dark, close.x + 2.5, close.y + 2.5, 11.0);
        } else if dirty {
            self.gfx.ellipse(close.x + 8.0, close.y + 8.0, 3.0, t.fg_muted);
        }
        self.gfx.unclip();
        let (x0, x1, y0, y1) = (tr.x.max(clip.x), tr.r().min(clip.r()), tr.y.max(clip.y), tr.b().min(clip.b()));
        self.hit(R::new(x0, y0, x1 - x0, y1 - y0), Hit::Tab(i));
        if tabs.show_close_button && close.x >= clip.x && close.r() <= clip.r() && close.y >= clip.y && close.b() <= clip.b() { self.hit(close, Hit::TabClose(i)); }
    }

    // ---------------------------------------------------------------- policy

    /// Notes that the active tab is in use. A preview that was edited or pinned is a normal tab.
    pub(super) fn touch_tab(&mut self) {
        let last = self.docs.iter().map(|d| d.tab.used).max().unwrap_or(0);
        if let Some(d) = self.docs.get_mut(self.active) && (d.tab.used < last || last == 0) { d.tab.used = last + 1; }
        for d in &mut self.docs {
            if d.tab.preview && (d.pinned || d.doc.dirty()) { d.tab.preview = false; }
        }
    }

    pub(super) fn keep_tab(&mut self, i: usize) {
        if let Some(d) = self.docs.get_mut(i) { d.tab.preview = false; }
    }

    /// Opens `path` to look at: in the preview tab, without taking the keyboard.
    pub fn preview_file(&mut self, path: &Path) {
        if self.docs.get(self.active).is_some_and(|d| d.doc.path.as_deref() == Some(path)) { return; }
        let focus = self.focus;
        let known = self.docs.iter().any(|d| d.doc.path.as_deref() == Some(path));
        self.previewing = true;
        self.open_file(path);
        self.previewing = false;
        self.focus = focus;
        if known { return; }
        let group = self.docs.get(self.active).map(|d| d.secondary);
        let old = (0..self.docs.len()).find(|&i| i != self.active && self.docs[i].tab.preview && Some(self.docs[i].secondary) == group && !self.docs[i].doc.dirty());
        if let Some(i) = old {
            let shown = self.docs[self.active].doc.path.clone();
            self.docs[i].tab.used = 0;
            self.close_tab(i);
            if let Some(at) = self.docs.iter().position(|d| d.doc.path == shown) { self.active = at; }
            self.focus = focus;
        }
    }

    /// Closes tabs of the active pane above the limit, never a pinned one or the active one.
    pub(super) fn limit_tabs(&mut self) {
        let opt = crate::state::options();
        let limit = (opt.editor.tabs.tab_limit as usize).max(1);
        let Some(group) = self.docs.get(self.active).map(|d| d.secondary) else { return };
        loop {
            let open: Vec<usize> = (0..self.docs.len()).filter(|&i| {
                let d = &self.docs[i];
                (self.split.is_none() || d.secondary == group) && !d.pinned && d.page.is_none()
            }).collect();
            if open.len() <= limit { return; }
            let clean_first = opt.editor.tabs.closing_policy == "unchanged";
            let Some(i) = open.iter().copied().filter(|&i| i != self.active).min_by_key(|&i| (clean_first && self.docs[i].doc.dirty(), self.docs[i].tab.used)) else { return };
            let (n, shown) = (self.docs.len(), self.docs[self.active].doc.path.clone());
            self.close_tab(i);
            if let Some(at) = self.docs.iter().position(|d| d.doc.path == shown) { self.active = at; }
            // It could not be written, or a database page asks first.
            if self.docs.len() == n { return; }
        }
    }

    /// The tab that comes up when `closed` (the active one) goes, for "Most recently opened tab".
    pub(super) fn recent_tab(&self, closed: usize) -> Option<usize> {
        let group = self.docs.get(closed)?.secondary;
        (0..self.docs.len()).filter(|&i| i != closed && (self.split.is_none() || self.docs[i].secondary == group)).max_by_key(|&i| self.docs[i].tab.used)
    }
}

/// Shrinks the widest tabs until all fit in `room`.
fn squeeze(sizes: &[f32], room: f32) -> Vec<f32> {
    let room = room - 4.0 * sizes.len() as f32;
    let mut order: Vec<f32> = sizes.to_vec();
    order.sort_by(f32::total_cmp);
    let (mut left, mut cap) = (room, f32::MAX);
    for (k, w) in order.iter().enumerate() {
        let share = left / (order.len() - k) as f32;
        if *w > share {
            cap = share;
            break;
        }
        left -= w;
    }
    sizes.iter().map(|w| w.min(cap.max(LEAST))).collect()
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
