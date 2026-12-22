//! Search Everywhere (double Shift): how the popup looks and answers the keyboard, and its Text
//! tab. What it lists for the other tabs is built in `App::filter_popup`.

use super::super::app::{App, Focus, Hit, Popup};
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::paint::TITLE_H;
use super::super::tools::Tool;
use super::{Inline, code_line, fuzzy_text, inline_button, match_marks};
use crate::icons;
use crate::model::nav::search::{Query, Session};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Tabs as painted: (label, index into the popup's own numbering).
pub const TABS: [&str; 6] = ["All", "Classes", "Files", "Symbols", "Actions", "Text"];
pub const TEXT: usize = 5;
/// Rows shown at once.
pub const ROWS: usize = 16;
const ROW: f32 = 24.0;
const MAX_TEXT: usize = 500;

// `Hit::SearchOpt` ids.
const DISABLED: u8 = 0;
const CASE: u8 = 1;
const WORD: u8 = 2;
const REGEX: u8 = 3;
const FIND_WINDOW: u8 = 4;
const SPLIT: u8 = 5;

impl Popup {
    fn text_query(&self) -> Query {
        let [case_sensitive, whole_word, regex] = self.options;
        Query { pattern: self.query.clone(), case_sensitive, whole_word, regex, ..Default::default() }
    }
    fn reveal(&mut self) {
        self.scroll = self.scroll.clamp((self.selected + 1).saturating_sub(ROWS), self.selected);
    }
}

impl App {
    /// The Text tab: restarts the project search for the current query.
    pub(crate) fn filter_text(&mut self) {
        let overlay = self.docs.iter().filter(|d| d.doc.dirty()).filter_map(|d| Some((d.doc.path.clone()?, d.doc.rope.to_string()))).collect();
        let (root, notify, excluded) = (self.project.clone(), self.notify(), self.excluded_dirs());
        let Some(p) = self.popup.as_mut() else { return };
        let q = Query { excluded, ..p.text_query() };
        if p.text.as_ref().is_some_and(|s| s.query == q) {
            return;
        }
        (p.text, p.text_error) = (None, None);
        p.text_rows.clear();
        p.results.clear();
        (p.selected, p.scroll) = (0, 0);
        if q.pattern.trim().is_empty() {
            return;
        }
        let Some(root) = root else { return };
        match Session::start(&root, q, overlay, notify) {
            Ok(s) => p.text = Some(s),
            Err(e) => p.text_error = Some(e),
        }
    }

    pub(crate) fn poll_text(&mut self) {
        let Some(p) = self.popup.as_mut().filter(|p| p.tab == TEXT) else { return };
        let Some(s) = p.text.as_mut() else { return };
        if !s.poll() {
            return;
        }
        // The user's row stays selected while files stream in around it.
        let old = p.text_rows.get(p.selected).map(|r| (r.0.clone(), r.2.line)).filter(|_| p.selected > 0);
        p.text_rows = s.files.iter().flat_map(|f| f.lines.iter().map(|l| (f.path.clone(), f.rel.clone(), l.clone()))).take(MAX_TEXT).collect();
        if s.matches > MAX_TEXT * 2 {
            s.cancel();
        }
        p.results = (0..p.text_rows.len()).collect();
        if let Some(i) = old.and_then(|o| p.text_rows.iter().position(|r| (&r.0, r.2.line) == (&o.0, o.1))) {
            p.selected = i;
            p.reveal();
        }
    }

    fn text_in_find_window(&mut self) {
        let excluded = self.excluded_dirs();
        let Some(p) = self.popup.take_if(|p| p.tab == TEXT && !p.query.trim().is_empty()) else { return };
        let q = Query { excluded, ..p.text_query() };
        self.panel::<super::super::panels::Nav, _>(Tool::Find, |n, _| n.preset(q));
        self.show_tool(Tool::Find);
    }

    pub(crate) fn click_search_option(&mut self, id: u8) {
        match id {
            FIND_WINDOW => return self.text_in_find_window(),
            SPLIT => return self.accept_popup_in(true),
            _ => {}
        }
        let Some(p) = self.popup.as_mut() else { return };
        match id {
            DISABLED => p.disabled = !p.disabled,
            CASE | WORD | REGEX => p.options[id as usize - 1] ^= true,
            _ => {}
        }
        self.filter_popup();
    }

    pub(crate) fn click_search_input(&mut self, x: f32, y: f32, clicks: u32) {
        let Some(mut p) = self.popup.take() else { return };
        let r = p.input;
        p.field.click(self, r, x, y, super::super::input::mods().shift, clicks);
        self.popup = Some(p);
    }

    pub(crate) fn key_popup(&mut self, key: VIRTUAL_KEY, m: &Mods) -> bool {
        let hwnd = self.hwnd;
        let Some(p) = self.popup.as_mut() else { return false };
        let n = p.results.len();
        let step = |p: &mut Popup, to: usize| {
            p.selected = to.min(n.saturating_sub(1));
            p.reveal();
        };
        match key {
            VK_ESCAPE => {
                self.popup = None;
                self.focus = if self.docs.is_empty() { Focus::Tree } else { Focus::Editor };
            }
            VK_TAB if p.extra_title.is_none() => {
                p.tab = (p.tab + if m.shift { TABS.len() - 1 } else { 1 }) % TABS.len();
                self.filter_popup();
            }
            VK_RETURN if m.ctrl && p.tab == TEXT => self.text_in_find_window(),
            VK_RETURN => self.accept_popup_in(m.shift),
            VK_DOWN if n > 0 => step(p, (p.selected + 1) % n),
            VK_UP if n > 0 => step(p, (p.selected + n - 1) % n),
            VK_NEXT => step(p, p.selected + ROWS - 1),
            VK_PRIOR => step(p, p.selected.saturating_sub(ROWS - 1)),
            _ => {
                p.sync();
                if !p.field.key(key.0, m, hwnd) {
                    return false;
                }
                self.popup_typed();
            }
        }
        true
    }

    pub(crate) fn char_popup(&mut self, ch: char) {
        if let Some(p) = self.popup.as_mut() {
            p.sync();
            p.field.char(ch);
        }
        self.popup_typed();
    }

    /// Filters again when the field's text changed.
    fn popup_typed(&mut self) {
        let Some(p) = self.popup.as_mut() else { return };
        let one = p.field.text.replace(['\r', '\n'], " ");
        if one != p.field.text {
            p.field.set(one);
        }
        if p.query != p.field.text {
            p.query.clone_from(&p.field.text);
            self.filter_popup();
        }
    }

    pub(crate) fn paint_popup(&mut self) {
        let Some(mut p) = self.popup.take() else { return };
        self.paint_search(&mut p);
        self.popup = Some(p);
    }

    fn paint_search(&mut self, p: &mut Popup) {
        let t = self.theme;
        p.sync();
        let w = 700.0f32.min(self.width - 40.0);
        let x = ((self.width - w) / 2.0).round();
        let top = (TITLE_H + self.height * 0.146).round();
        let recent = p.query.is_empty() && matches!(p.tab, 0 | 2) && p.extra_title.is_none() && !p.results.is_empty();
        let head = if recent { 24.0 } else { 0.0 };
        let room = (((self.height - top - 76.0 - 40.0 - head) / ROW) as usize).clamp(3, ROWS);
        let n = p.results.len().min(room);
        let body = if n == 0 { 88.0 } else { n as f32 * ROW + 8.0 + head };
        let foot = if n == 0 { 0.0 } else { 31.0 };
        let r = R::new(x, top, w, 44.0 + 31.0 + body + foot);
        for i in 1..=6 {
            let s = i as f32 * 2.0;
            self.gfx.fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 3.0, r.w + s, r.h + s), 10.0 + s / 2.0, 0x0000000a);
        }
        self.gfx.fill_round(r, 10.0, t.popup);
        self.gfx.stroke_round(r, 10.0, t.border_popup, 1.0);
        self.push_hit(r, Hit::Popup);
        // Tabs.
        let mut left = x + 9.0;
        for (i, label) in TABS.iter().enumerate() {
            if p.extra_title.is_some() && i != 3 {
                continue;
            }
            let label = p.extra_title.unwrap_or(label);
            let tw = self.gfx.measure(label, Font::Ui13) + 20.0;
            self.session_tab(left, top + 22.0, tw, None, label, "", i == p.tab, true, Hit::SearchTab(i), None);
            left += tw + 2.0;
        }
        if matches!(p.tab, 0 | 4) && p.extra_title.is_none() {
            let lw = self.gfx.measure("Include disabled actions", Font::Ui13) + 26.0;
            let cx = r.r() - 14.0 - lw;
            if cx > left {
                self.ui_checkbox(cx, top + 10.0, "Include disabled actions", p.disabled, Hit::SearchOpt(DISABLED));
            }
        } else if p.tab == TEXT {
            let b = R::new(r.r() - 34.0, top + 10.0, 24.0, 24.0);
            inline_button(self, b, &Inline::new(0, icons::OPEN_IN_TOOL, false), Hit::SearchOpt(FIND_WINDOW));
        }
        self.gfx.fill(R::new(x, top + 43.0, w, 1.0), t.border_popup);
        // Input.
        let y = top + 44.0;
        self.gfx.icon(icons::SEARCH, t.dark, x + 17.0, y + 7.0, 16.0);
        let mut right = r.r() - 14.0;
        if p.tab == TEXT {
            for (id, ic) in [(REGEX, icons::REGEX), (WORD, icons::EXACT_WORDS), (CASE, icons::MATCH_CASE)] {
                right -= 23.0;
                inline_button(self, R::new(right, y + 4.0, 22.0, 22.0), &Inline::new(0, ic, p.options[id as usize - 1]), Hit::SearchOpt(id));
            }
        }
        p.input = R::new(x + 42.0, y, right - x - 48.0, 30.0);
        p.field.placeholder = match (p.extra_title, p.tab) {
            (Some(_), _) => "Type to filter",
            (_, 1) => "Class name",
            (_, 2) => "File name",
            (_, 3) => "Symbol name",
            (_, 4) => "Action name",
            (_, TEXT) => "Text in the project",
            _ => "Type to search files and actions",
        }
        .into();
        p.field.bare = true;
        self.ui_field(&mut p.field, p.input, true, Hit::PopupInput);
        self.gfx.fill(R::new(x + 12.0, y + 29.0, w - 24.0, 1.0), t.accent);
        let mut y = y + 31.0;
        if n == 0 {
            let msg = if let Some(e) = &p.text_error {
                e.clone()
            } else if p.tab == TEXT && p.query.trim().is_empty() {
                "Type to search in files".into()
            } else if p.text.as_ref().is_some_and(|s| !s.done) && p.tab == TEXT {
                "Searching…".into()
            } else if p.symbols.is_some() {
                "Scanning project…".into()
            } else if p.discovery.is_some() {
                "Loading…".into()
            } else if !self.files_ready && self.project.is_some() && matches!(p.tab, 0 | 2) {
                "Indexing…".into()
            } else if p.query.is_empty() && matches!(p.tab, 0 | 2) {
                "No recent files".into()
            } else {
                "Nothing found".to_string()
            };
            self.gfx.text(&msg, R::new(x + 20.0, y, w - 40.0, body), Font::Ui13, if p.text_error.is_some() { t.danger } else { t.fg_faint }, Align::Center);
            return;
        }
        if recent {
            self.gfx.text("Recent Files", R::new(x + 14.0, y, w, head), Font::Ui12, t.fg_muted, Align::Left);
            y += head;
        }
        y += 3.0;
        p.scroll = p.scroll.clamp((p.selected + 1).saturating_sub(room), p.selected.max(p.results.len().saturating_sub(room))).min(p.results.len() - n);
        let files = self.files.clone();
        let files = files.lock();
        let q = p.query.trim().to_owned();
        let mut footer = String::new();
        for i in p.scroll..p.scroll + n {
            let fi = p.results[i];
            let row = R::new(x + 6.0, y + (i - p.scroll) as f32 * ROW, w - 12.0, ROW);
            let hit = Hit::PopupRow(i);
            let sel = i == p.selected;
            if sel {
                self.gfx.fill_round(row, 4.0, t.tree_selected);
            } else if self.hover_is(hit) {
                self.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            let tx = row.x + 30.0;
            if p.tab == TEXT {
                let (path, rel, l) = &p.text_rows[fi];
                let name = rel.rsplit('/').next().unwrap_or(rel);
                let place = format!("{name}:{}", l.line + 1);
                let pw = self.gfx.measure(&place, Font::Ui12);
                self.gfx.text(&place, R::new(row.r() - 8.0 - pw, row.y, pw + 2.0, ROW), Font::Ui12, t.fg_faint, Align::Left);
                self.gfx.icon(icons::for_file(name), t.dark, row.x + 8.0, row.y + 4.0, 16.0);
                let cut = l.text.len() - l.text.trim_start().len();
                let text = &l.text[cut..];
                let marks: Vec<_> = l.ranges.iter().map(|&(a, b)| (a.saturating_sub(cut), b.saturating_sub(cut))).collect();
                let area = R::new(tx, row.y, (row.r() - 20.0 - pw - tx).max(0.0), ROW);
                self.gfx.clip(area);
                let spans = p.colors.get(path, text).to_vec();
                code_line(self, text, &spans, &marks, tx, area, Font::Ui13, super::MATCH_BG, Some(super::MATCH_FG));
                self.gfx.unclip();
                if sel {
                    footer = format!("{rel}:{}", l.line + 1);
                }
            } else if let Some((name, detail, _, dest, class)) = p.extras.get(usize::MAX - fi) {
                let off = p.off.contains(&(usize::MAX - fi));
                let (group, key) = if dest.is_none() { detail.split_once("   ").unwrap_or((detail, "")) } else { (detail.as_str(), "") };
                let icon = match dest {
                    Some(_) if p.extra_title.is_some() => Some(icons::FT_TEXT),
                    Some(_) => Some(if *class { icons::N_CLASS } else { icons::N_FUNCTION }),
                    None => p.icons.get(&(usize::MAX - fi)).copied(),
                };
                if let Some(ic) = icon {
                    self.gfx.icon(ic, t.dark, row.x + 8.0, row.y + 4.0, 16.0);
                }
                let gw = self.gfx.measure(group, Font::Ui12).min(row.w * 0.45);
                self.gfx.text(group, R::new(row.r() - 8.0 - gw, row.y, gw + 2.0, ROW), Font::Ui12, t.fg_faint, Align::Left);
                let color = if off { t.fg_faint } else { t.fg_strong };
                let nw = fuzzy_text(self, name, &match_marks(name, &q).unwrap_or_default(), R::new(tx, row.y, (row.r() - 16.0 - gw - tx).max(0.0), ROW), Font::Ui13, color);
                self.gfx.text(key, R::new(tx + nw + 8.0, row.y, (row.r() - 24.0 - gw - tx - nw).max(0.0), ROW), Font::Ui12, t.fg_faint, Align::Left);
                if sel {
                    footer = if dest.is_some() { detail.clone() } else { format!("{group} | {name}") };
                }
            } else if let Some(path) = files.get(fi) {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.gfx.icon(icons::for_file(&name), t.dark, row.x + 8.0, row.y + 4.0, 16.0);
                let nw = fuzzy_text(self, &name, &match_marks(&name, &q).unwrap_or_default(), R::new(tx, row.y, row.r() - tx - 8.0, ROW), Font::Ui13, t.fg_strong);
                let rel = self.project.as_ref().and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
                let dir = rel.parent().map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                let px = tx + nw + 8.0;
                self.gfx.text(&dir, R::new(px, row.y, (row.r() - 8.0 - px).max(0.0), ROW), Font::Ui12, t.fg_faint, Align::Left);
                if sel {
                    footer = rel.to_string_lossy().replace('\\', "/");
                }
            }
            self.push_hit(row, hit);
        }
        drop(files);
        self.ui_vscroll(R::new(x, y, w - 2.0, n as f32 * ROW), p.results.len() as f32 * ROW, p.scroll as f32 * ROW, None);
        // Footer: what Enter opens, and the split variant.
        let fr = R::new(x, r.b() - 31.0, w, 31.0);
        self.gfx.fill(R::new(fr.x, fr.y, fr.w, 1.0), t.border_popup);
        let action = p.tab != TEXT && p.results.get(p.selected).and_then(|&i| p.extras.get(usize::MAX - i)).is_some_and(|e| e.3.is_none());
        let mut fw = fr.w - 28.0;
        if !action {
            let label = "Open In Right Split";
            let lw = self.gfx.measure(label, Font::Ui12);
            let lr = R::new(fr.r() - 14.0 - lw, fr.y, lw + 2.0, fr.h);
            self.gfx.text(label, lr, Font::Ui12, t.link, Align::Left);
            self.push_hit(lr, Hit::SearchOpt(SPLIT));
            fw -= lw + 12.0;
        }
        self.gfx.text(&footer, R::new(fr.x + 14.0, fr.y, fw, fr.h), Font::Ui12, t.fg_muted, Align::Left);
    }
}
