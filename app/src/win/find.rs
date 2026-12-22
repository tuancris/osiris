//! Editor find/replace bar (Ctrl+F / Ctrl+R), Go to Line (Ctrl+G) and
//! Back/Forward navigation (Ctrl+Alt+Left/Right), as in IDEA.

use super::app::{App, Focus, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::search::{Inline, search_field};
use super::ui::TextField;
use crate::icons;
use crate::model::editor::search::{self, Cache, Query};
use crate::model::nav::search::like_case;
use std::path::PathBuf;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const ROW_H: f32 = 36.0;
const NAV_MAX: usize = 64;

#[derive(Default)]
pub struct FindBar {
    pub field: TextField,
    pub replace: Option<TextField>,
    /// Keyboard is in the replace field.
    pub in_replace: bool,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub cache: Cache,
    /// Replacements follow the case of the text they replace.
    pub preserve: bool,
    /// Matches Replace All leaves alone, valid for the document state in `seen`.
    pub excluded: Vec<(usize, usize)>,
    seen: (usize, u64),
    rects: [R; 2],
}

impl FindBar {
    pub fn new(q: &str) -> Self {
        let mut field = TextField::new(q).placeholder("Find");
        field.anchor = 0;
        Self { field, ..Default::default() }
    }
    pub fn query(&self) -> Query {
        Query { text: self.field.text.clone(), case: self.case, word: self.word, regex: self.regex }
    }
    fn replacement(&self, rope: &ropey::Rope, m: (usize, usize), with: &str) -> String {
        let new = search::replacement(rope, &self.query(), m, with);
        if self.preserve { like_case(&rope.slice(m.0..m.1).to_string(), &new) } else { new }
    }
    pub fn height(&self) -> f32 {
        if self.replace.is_some() { ROW_H * 2.0 } else { ROW_H }
    }
    pub fn show_replace(&mut self) {
        if self.replace.is_none() {
            self.replace = Some(TextField::new("").placeholder("Replace"));
        }
        self.in_replace = true;
    }
}

/// Where the caret was before a jump.
#[derive(Clone, Debug, PartialEq)]
pub struct NavPoint {
    pub path: PathBuf,
    pub pos: usize,
}

#[derive(Default)]
pub struct NavHistory {
    back: Vec<NavPoint>,
    fwd: Vec<NavPoint>,
}

impl NavHistory {
    pub fn recent(&self)->Vec<super::menu::MenuItem>{
        self.back.iter().rev().map(|p|super::menu::MenuItem::new(format!("{} @ {}",p.path.display(),p.pos),super::menu::Action::NavPoint(p.path.clone(),p.pos))).collect()
    }
    /// Records `p` as a place to come back to; a new jump clears Forward.
    pub fn push(&mut self, p: NavPoint) {
        if self.back.last() != Some(&p) {
            self.back.push(p);
            if self.back.len() > NAV_MAX {
                self.back.remove(0);
            }
        }
        self.fwd.clear();
    }
    /// Pops the target for Back (or Forward), pushing `here` onto the opposite stack.
    pub fn go(&mut self, back: bool, here: Option<NavPoint>) -> Option<NavPoint> {
        let (from, to) = if back { (&mut self.back, &mut self.fwd) } else { (&mut self.fwd, &mut self.back) };
        let mut target = from.pop()?;
        while Some(&target) == here.as_ref() {
            target = from.pop()?;
        }
        if let Some(h) = here {
            to.push(h);
        }
        Some(target)
    }
    pub fn can(&self, back: bool) -> bool {
        if back { !self.back.is_empty() } else { !self.fwd.is_empty() }
    }
}

impl App {
    pub(super) fn here(&self) -> Option<NavPoint> {
        let d = &self.doc()?.doc;
        Some(NavPoint { path: d.path.clone()?, pos: d.caret })
    }

    /// Remembers the caret before a jump (go to declaration, search result, Go to Line…).
    pub fn nav_mark(&mut self) {
        if let Some(h) = self.here() {
            self.nav.push(h);
        }
    }

    pub fn nav_go(&mut self, back: bool) {
        let here = self.here();
        // Only commit the history change once the destination opens.
        let p = loop {
            let stack = if back { &mut self.nav.back } else { &mut self.nav.fwd };
            let Some(candidate) = stack.last().cloned() else { return };
            if Some(&candidate) == here.as_ref() ||
                (!self.docs.iter().any(|d| d.doc.path.as_ref() == Some(&candidate.path))
                    && !candidate.path.is_file())
            {
                stack.pop();
                continue;
            }
            if self.doc().and_then(|d| d.doc.path.as_ref()) != Some(&candidate.path) {
                self.open_without_history(&candidate.path);
                if self.doc().and_then(|d| d.doc.path.as_ref()) != Some(&candidate.path) {
                    return;
                }
            }
            let Some(target) = self.nav.go(back, here) else { return };
            break target;
        };
        if let Some(od) = self.doc_mut()
            && od.doc.path.as_deref() == Some(p.path.as_path())
        {
            let pos = p.pos.min(od.doc.rope.len_chars());
            od.doc.caret = pos;
            od.doc.anchor = pos;
            od.doc.extra.clear();
        }
        self.focus = Focus::Editor;
        self.ensure_caret_visible();
    }

    // ------------------------------------------------------------ find bar

    pub fn open_find(&mut self, replace: bool) {
        if self.docs.is_empty() {
            return;
        }
        let sel = self.doc().map(|d| d.doc.selected_text()).unwrap_or_default();
        let seed = (!sel.is_empty() && !sel.contains('\n')).then_some(sel);
        let fb = self.find.get_or_insert_with(|| FindBar::new(""));
        if let Some(s) = seed {
            fb.field.set(s);
        }
        fb.field.anchor = 0;
        fb.field.caret = fb.field.text.len();
        fb.in_replace = false;
        if replace {
            fb.show_replace();
            fb.in_replace = false;
        }
        self.focus = Focus::Find;
    }

    pub fn close_find(&mut self) {
        self.find = None;
        self.focus = Focus::Editor;
    }

    /// Refreshes the cached matches for the active document.
    pub fn find_refresh(&mut self) {
        let Some(fb) = self.find.as_mut() else { return };
        let Some(od) = self.docs.get(self.active) else { return };
        let q = fb.query();
        let id = &od.doc as *const _ as usize;
        fb.cache.update(id, od.doc.version, &od.doc.rope, &q);
        // Any edit or another file makes the excluded ranges meaningless.
        let seen = (id, od.doc.version as u64);
        if fb.seen != seen {
            fb.seen = seen;
            fb.excluded.clear();
        }
        fb.excluded.retain(|m| fb.cache.matches.binary_search(m).is_ok());
    }

    /// Selects the next/previous match. `from_start` re-searches from the selection start
    /// (incremental search while typing) instead of moving past the current match.
    pub fn find_step(&mut self, forward: bool, from_start: bool) {
        self.find_refresh();
        let Some(fb) = self.find.as_ref() else { return };
        let Some(od) = self.docs.get(self.active) else { return };
        let (a, b) = od.doc.selection();
        let pos = if from_start || !forward { a } else { b.max(a + 1).min(od.doc.rope.len_chars().max(1)) };
        let hit = if forward { fb.cache.next(pos, true) } else { fb.cache.next(pos, false) };
        if let Some((s, e)) = hit
            && let Some(od) = self.doc_mut()
        {
            od.doc.extra.clear();
            od.doc.anchor = s;
            od.doc.caret = e;
            self.ensure_caret_visible();
        }
    }

    pub fn replace_one(&mut self) {
        self.find_refresh();
        let Some(fb) = self.find.as_ref() else { return };
        let Some(with) = fb.replace.as_ref().map(|r| r.text.clone()) else { return };
        let Some(od) = self.docs.get(self.active) else { return };
        let sel = od.doc.selection();
        if fb.cache.current(sel).is_none() {
            self.find_step(true, true);
            return;
        }
        if fb.excluded.contains(&sel) {
            self.find_step(true, false);
            return;
        }
        let text = fb.replacement(&od.doc.rope, sel, &with);
        // The other excluded matches move with the text.
        let delta = text.chars().count() as isize - (sel.1 - sel.0) as isize;
        let moved: Vec<(usize, usize)> = fb.excluded.iter().map(|&(s, e)| if s >= sel.1 { ((s as isize + delta) as usize, (e as isize + delta) as usize) } else { (s, e) }).collect();
        if let Some(od) = self.doc_mut() {
            od.doc.replace_ranges(&[(sel.0, sel.1, text.clone())]);
            let p = sel.0 + text.chars().count();
            od.doc.caret = p;
            od.doc.anchor = p;
        }
        self.after_find_edit();
        self.find_refresh();
        if let Some(fb) = self.find.as_mut() {
            fb.excluded = moved;
        }
        self.find_step(true, true);
    }

    pub fn replace_all(&mut self) {
        self.find_refresh();
        let Some(fb) = self.find.as_ref() else { return };
        let Some(with) = fb.replace.as_ref().map(|r| r.text.clone()) else { return };
        let Some(od) = self.docs.get(self.active) else { return };
        let edits: Vec<(usize, usize, String)> = fb.cache.matches.iter().filter(|m| !fb.excluded.contains(m)).map(|&m| (m.0, m.1, fb.replacement(&od.doc.rope, m, &with))).collect();
        let n = edits.len();
        if n == 0 {
            return;
        }
        if let Some(od) = self.doc_mut() {
            od.doc.extra.clear();
            od.doc.replace_ranges(&edits);
        }
        self.after_find_edit();
        self.status = Some((format!("{n} occurrence{} replaced", if n == 1 { "" } else { "s" }), Instant::now()));
    }

    /// Excludes the current match from Replace All (or includes it again) and moves on.
    pub fn exclude_match(&mut self) {
        self.find_refresh();
        let Some(sel) = self.doc().map(|d| d.doc.selection()) else { return };
        let Some(fb) = self.find.as_mut() else { return };
        if fb.cache.current(sel).is_none() {
            return self.find_step(true, true);
        }
        match fb.excluded.iter().position(|m| *m == sel) {
            Some(i) => {
                fb.excluded.remove(i);
            }
            None => {
                fb.excluded.push(sel);
                self.find_step(true, false);
            }
        }
    }

    /// Keeps highlighting and the language server in step after a find/replace edit.
    fn after_find_edit(&mut self) {
        self.rehighlight();
        self.lsp_sync();
        self.ensure_caret_visible();
    }

    pub fn key_find(&mut self, vk: VIRTUAL_KEY, m: &Mods) -> bool {
        let Some(fb) = self.find.as_mut() else { return false };
        match vk {
            VK_ESCAPE => {
                self.close_find();
                return true;
            }
            VK_C if m.alt && !m.ctrl => fb.case = !fb.case,
            VK_W if m.alt && !m.ctrl => fb.word = !fb.word,
            VK_X if m.alt && !m.ctrl => fb.regex = !fb.regex,
            VK_R if m.ctrl && !m.alt => {
                fb.show_replace();
                return true;
            }
            VK_F if m.ctrl && !m.alt => {
                fb.in_replace = false;
                return true;
            }
            VK_TAB if fb.replace.is_some() => {
                fb.in_replace = !fb.in_replace;
                return true;
            }
            VK_RETURN if fb.in_replace && m.ctrl && m.alt => {
                self.replace_all();
                return true;
            }
            VK_RETURN if fb.in_replace => {
                self.replace_one();
                return true;
            }
            VK_RETURN | VK_F3 => {
                self.find_step(!m.shift, false);
                return true;
            }
            VK_DOWN => {
                self.find_step(true, false);
                return true;
            }
            VK_UP => {
                self.find_step(false, false);
                return true;
            }
            _ => {
                let hwnd = self.hwnd;
                let fb = self.find.as_mut().unwrap();
                let in_replace = fb.in_replace;
                let f = if in_replace { fb.replace.as_mut().unwrap() } else { &mut fb.field };
                let before = f.text.clone();
                if !f.key(vk.0, m, hwnd) {
                    return false;
                }
                if !in_replace && before != f.text {
                    self.find_step(true, true);
                }
                return true;
            }
        }
        // An option changed: re-run from the selection start.
        self.find_step(true, true);
        true
    }

    pub fn char_find(&mut self, ch: char) -> bool {
        let Some(fb) = self.find.as_mut() else { return false };
        if fb.in_replace {
            return fb.replace.as_mut().is_some_and(|f| f.char(ch));
        }
        fb.field.char(ch);
        self.find_step(true, true);
        true
    }

    pub fn click_find(&mut self, h: Hit, x: f32, y: f32, clicks: u32) {
        let shift = super::input::mods().shift;
        let Some(mut fb) = self.find.take() else { return };
        match h {
            Hit::FindBar => {
                fb.in_replace = false;
                let r = fb.rects[0];
                fb.field.click(self, r, x, y, shift, clicks);
            }
            Hit::FindReplace => {
                fb.in_replace = true;
                let r = fb.rects[1];
                if let Some(f) = fb.replace.as_mut() {
                    f.click(self, r, x, y, shift, clicks);
                }
            }
            Hit::FindOpt(0) => fb.case = !fb.case,
            Hit::FindOpt(1) => fb.word = !fb.word,
            Hit::FindOpt(2) => fb.regex = !fb.regex,
            Hit::FindOpt(4) => fb.preserve = !fb.preserve,
            Hit::FindAct(5) => {
                fb.field.set("");
                fb.in_replace = false;
            }
            Hit::FindOpt(_) => {
                if fb.replace.is_some() {
                    fb.replace = None;
                    fb.in_replace = false;
                } else {
                    fb.show_replace();
                }
            }
            _ => {}
        }
        self.find = Some(fb);
        self.focus = Focus::Find;
        match h {
            Hit::FindOpt(0..=2) => self.find_step(true, true),
            Hit::FindAct(0) => self.find_step(false, false),
            Hit::FindAct(1) => self.find_step(true, false),
            Hit::FindAct(2) => self.replace_one(),
            Hit::FindAct(3) => self.replace_all(),
            Hit::FindAct(4) => self.exclude_match(),
            _ => {}
        }
    }

    pub fn paint_find(&mut self, r: R) {
        let Some(mut fb) = self.find.take() else { return };
        self.find = None;
        let t = self.theme;
        self.gfx.fill(r, t.elev);
        self.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
        let focused = self.focus == Focus::Find;
        // Expand/collapse the replace row.
        let chev = R::new(r.x + 4.0, r.y + 8.0, 20.0, 20.0);
        self.button_bg(chev, Hit::FindOpt(3), 4.0);
        self.gfx.icon(if fb.replace.is_some() { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, chev.x + 2.0, chev.y + 2.0, 16.0);
        self.push_hit(chev, Hit::FindOpt(3));
        let fw = 362.0f32.min(r.w * 0.55).max(200.0);
        let field = R::new(chev.r() + 4.0, r.y + 4.0, fw, 28.0);
        // Hit ids of the field: 0-2 are the toggles, 5 clears, anything else is the text.
        let wrap = |id: u32| match id {
            0..=2 => Hit::FindOpt(id as u8),
            5 => Hit::FindAct(5),
            _ => Hit::FindBar,
        };
        let inline = [Inline::new(0, icons::MATCH_CASE, fb.case), Inline::new(1, icons::EXACT_WORDS, fb.word), Inline::new(2, icons::REGEX, fb.regex)];
        fb.rects[0] = search_field(self, &mut fb.field, field, focused && !fb.in_replace, &wrap, 9, None, Some(5), &inline);
        let mut x = field.r() + 4.0;
        // Counter.
        self.find = Some(fb);
        self.find_refresh();
        let fb = self.find.take().unwrap();
        let sel = self.doc().map(|d| d.doc.selection()).unwrap_or_default();
        let (label, bad) = if fb.field.text.is_empty() {
            (String::new(), false)
        } else if let Some(e) = &fb.cache.error {
            (e.clone(), true)
        } else if fb.cache.matches.is_empty() {
            (if self.doc().is_some_and(|d| d.doc.rope.len_bytes() > search::MAX_LIVE_BYTES) { "Enter to search".into() } else { "0 results".into() }, true)
        } else {
            let n = fb.cache.matches.len();
            let total = if n >= search::MAX_MATCHES { format!("{n}+") } else { n.to_string() };
            match fb.cache.current(sel) {
                Some(i) => (format!("{i}/{total}"), false),
                None => (format!("{total} results"), false),
            }
        };
        let lw = self.gfx.measure(&label, Font::Ui12).min(220.0);
        self.gfx.text(&label, R::new(x + 6.0, r.y, lw + 4.0, ROW_H), Font::Ui12, if bad { t.danger } else { t.fg_muted }, Align::Left);
        x += lw + 14.0;
        for (i, ic) in [(0u8, icons::ARROW_UP), (1, icons::ARROW_DOWN)] {
            let b = R::new(x, r.y + 7.0, 22.0, 22.0);
            self.button_bg(b, Hit::FindAct(i), 4.0);
            self.gfx.icon(ic, t.dark, b.x + 3.0, b.y + 3.0, 16.0);
            self.push_hit(b, Hit::FindAct(i));
            x += 24.0;
        }
        let close = R::new((x + 4.0).min(r.r() - 28.0), r.y + 6.0, 24.0, 24.0);
        self.button_bg(close, Hit::FindClose, 6.0);
        self.gfx.icon(icons::CLOSE, t.dark, close.x + 4.0, close.y + 4.0, 16.0);
        self.push_hit(close, Hit::FindClose);
        let mut fb = fb;
        if let Some(mut rf) = fb.replace.take() {
            let rr = R::new(field.x, r.y + ROW_H + 4.0, fw, 28.0);
            let keep = [Inline::new(4, icons::PRESERVE_CASE, fb.preserve)];
            let wrap = |id: u32| if id == 4 { Hit::FindOpt(4) } else { Hit::FindReplace };
            fb.rects[1] = search_field(self, &mut rf, rr, focused && fb.in_replace, &wrap, 9, None, None, &keep);
            let has = !fb.cache.matches.is_empty();
            let out = fb.excluded.contains(&sel);
            let mut bx = rr.r() + 6.0;
            for (id, label, on) in [(2u8, "Replace", has && !out), (3, "Replace All", fb.excluded.len() < fb.cache.matches.len()), (4, if out { "Include" } else { "Exclude" }, has)] {
                let w = self.button_w(label);
                if bx + w > r.r() - 4.0 {
                    break;
                }
                self.ui_button(R::new(bx, rr.y, w, 28.0), label, false, on, Hit::FindAct(id));
                bx += w + 6.0;
            }
            fb.replace = Some(rf);
        }
        self.find = Some(fb);
    }

    /// Matches of the find bar overlapping the chars `[a, b)`, for the editor painter.
    pub fn find_marks(&self, a: usize, b: usize) -> Vec<(usize, usize)> {
        match &self.find {
            Some(fb) if !fb.field.text.is_empty() => fb.cache.visible(a, b).to_vec(),
            _ => Vec::new(),
        }
    }

    // ------------------------------------------------------------ debugger

    /// Alt+F8 Evaluate Expression (result in the Debug console) or Add to Watches
    /// (value in the Variables tree), seeded with the selection or the word at the caret.
    pub fn evaluate_dialog(&mut self, watch: bool) {
        if self.ide.dap.is_none() {
            self.status = Some(("No debug session".into(), Instant::now()));
            return;
        }
        let seed = self
            .doc()
            .map(|od| {
                let sel = od.doc.selected_text();
                if !sel.is_empty() && !sel.contains('\n') {
                    return sel;
                }
                search::word_at(&od.doc.rope, od.doc.caret).map(|(a, b)| od.doc.rope.slice(a..b).to_string()).unwrap_or_default()
            })
            .unwrap_or_default();
        let (title, label) = if watch { ("Add to Watches", "Expression to watch:") } else { ("Evaluate", "Expression:") };
        self.open_dialog(Box::new(super::dialogs::InputDialog::new(title, label, &seed, move |app, e| {
            let e = e.trim().to_string();
            if e.is_empty() {
                return;
            }
            if watch {
                app.debug_console = false;
                app.debug_cmd(|d| d.add_watch(e));
            } else {
                app.debug_console = true;
                app.debug_cmd(|d| d.repl(&e));
            }
            app.show_tool(super::tools::Tool::Debug);
        })));
    }

    // ------------------------------------------------------------ go to line

    pub fn goto_line_dialog(&mut self) {
        let Some(od) = self.doc() else { return };
        let (l, c) = od.doc.line_col(od.doc.caret);
        let initial = format!("{}:{}", l + 1, c + 1);
        let label = format!("[Line] [:column] (1–{})", od.doc.line_count());
        self.open_dialog(Box::new(super::dialogs::InputDialog::new("Go to Line:Column", &label, &initial, |app, s| {
            let Some((line, col)) = search::parse_line_col(&s) else { return };
            if app.doc().is_some_and(|od| od.doc.pos(line, col) != od.doc.caret) {
                app.nav_mark();
            }
            if let Some(od) = app.doc_mut() {
                let line = line.min(od.doc.line_count().saturating_sub(1));
                let col = col.min(od.doc.line_len(line));
                let p = od.doc.pos(line, col);
                od.doc.extra.clear();
                od.doc.caret = p;
                od.doc.anchor = p;
            }
            app.focus = Focus::Editor;
            app.ensure_caret_visible();
        })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: usize) -> NavPoint {
        NavPoint { path: PathBuf::from("a.py"), pos: n }
    }

    #[test]
    fn back_and_forward_walk_the_stack() {
        let mut h = NavHistory::default();
        h.push(p(1));
        h.push(p(2));
        h.push(p(2)); // duplicates collapse
        assert_eq!(h.go(true, Some(p(3))), Some(p(2)));
        assert_eq!(h.go(true, Some(p(2))), Some(p(1)));
        assert!(!h.can(true));
        assert_eq!(h.go(false, Some(p(1))), Some(p(2)));
        assert_eq!(h.go(false, Some(p(2))), Some(p(3)));
        assert!(!h.can(false));
        // A new jump clears Forward.
        h.go(true, Some(p(3)));
        h.push(p(9));
        assert!(!h.can(false));
    }

    #[test]
    fn back_skips_the_current_position() {
        let mut h = NavHistory::default();
        h.push(p(1));
        h.push(p(5));
        assert_eq!(h.go(true, Some(p(5))), Some(p(1)));
    }
}
