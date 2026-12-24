//! Shift+F6 in the editor: the symbol and its usages in the file change together as the new name
//! is typed; Enter sends the name to the language server for the whole project. The typing itself
//! never reaches the undo history or the server.

use super::app::{App, Focus};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use crate::model::editor::{Caret, search};
use crate::model::lsp;
use crate::model::snippet::Session;
use std::path::PathBuf;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub struct InPlace {
    path: Option<PathBuf>,
    old: String,
    /// The occurrences, the one at the caret first.
    session: Session,
    /// Undo depth before the first change, and whether the file was saved then.
    mark: usize,
    clean: bool,
}

impl App {
    /// Shift+F6: rename at the caret, or the dialog when it is on already.
    pub fn rename_inline(&mut self) {
        if self.ide.rename.is_some() {
            let name = self.rename_name();
            self.rename_restore();
            self.rename_dialog_with(name);
            return;
        }
        let Some(od) = self.doc().filter(|d| d.page.is_none()) else { return };
        let Some((a, b)) = search::word_at(&od.doc.rope, od.doc.caret) else {
            self.flash("Place the caret on a symbol to rename");
            return;
        };
        let word = od.doc.rope.slice(a..b).to_string();
        if super::paint::is_keyword(&word) || word.starts_with(|c: char| c.is_ascii_digit()) {
            self.flash("Place the caret on a symbol to rename");
            return;
        }
        // Asked twice: the server does not answer, the dialog needs no answer.
        if self.ide.rename_wait.take().is_some() {
            self.rename_dialog_with(None);
            return;
        }
        if let Some(ranges) = self.known_usages((a, b)) {
            self.rename_start((a, b), ranges);
            return;
        }
        if self.ask_usages() {
            self.ide.rename_wait = Some((a, b));
            return;
        }
        let ranges = self.doc().map(|d| search::occurrences(&d.doc.rope, &word, 0, d.doc.rope.len_chars())).unwrap_or_default();
        self.rename_start((a, b), ranges);
    }

    /// The server told where the symbol is used.
    pub(super) fn rename_answer(&mut self) {
        let Some(word) = self.ide.rename_wait.take() else { return };
        let same = self.doc().is_some_and(|d| search::word_at(&d.doc.rope, d.doc.caret) == Some(word));
        if same && self.focus == Focus::Editor {
            let ranges = self.known_usages(word).unwrap_or_default();
            self.rename_start(word, ranges);
        }
    }

    fn rename_start(&mut self, word: (usize, usize), ranges: Vec<(usize, usize)>) {
        let Some(od) = self.docs.get_mut(self.active) else { return };
        let d = &mut od.doc;
        let old = d.rope.slice(word.0..word.1).to_string();
        let mut stops = vec![word];
        // An alias or a string key with another text keeps its text.
        stops.extend(ranges.into_iter().filter(|r| *r != word && r.1 <= d.rope.len_chars() && d.rope.slice(r.0..r.1) == old.as_str()));
        stops[1..].sort_unstable();
        stops.dedup();
        let before = (d.caret, d.anchor);
        let mark = d.begin_group();
        d.end_group(mark, before, Vec::new());
        let clean = !d.dirty();
        (d.anchor, d.caret, d.goal_col) = (word.0, word.1, None);
        d.extra = stops[1..].iter().map(|r| Caret { caret: r.1, anchor: r.0, goal: None }).collect();
        let len = d.rope.len_chars();
        self.ide.comp = None;
        self.ide.hover = None;
        self.ide.signature = None;
        self.ide.assist.snippet = None;
        self.ide.rename = Some(InPlace { path: od.doc.path.clone(), old, session: Session { stops: vec![stops], current: 0, len }, mark, clean });
        self.ensure_caret_visible();
    }

    /// Follows an edit or a caret move; leaving the name finishes the rename.
    pub(super) fn rename_follow(&mut self) {
        let Some(r) = self.ide.rename.as_mut() else { return };
        let Some(od) = self.docs.get_mut(self.active).filter(|d| d.doc.path == r.path) else {
            self.rename_restore();
            return;
        };
        let d = &mut od.doc;
        let len = d.rope.len_chars();
        let inside = r.session.follow(d.caret, len);
        let stops = &r.session.stops[0];
        // A click or a key can leave the caret on another occurrence, or drop the linked ones.
        let main = stops.iter().position(|s| d.caret >= s.0 && d.caret <= s.1);
        let Some(main) = main.filter(|_| inside) else {
            self.rename_commit();
            return;
        };
        let (s, e) = stops[main];
        let anchor = d.anchor.clamp(s, e);
        d.anchor = anchor;
        let linked: Vec<Caret> = stops.iter().enumerate().filter(|(i, _)| *i != main).map(|(_, r)| Caret { caret: r.0 + (d.caret - s), anchor: r.0 + (anchor - s), goal: None }).collect();
        if d.extra.len() != linked.len() || d.extra.iter().any(|c| !linked.iter().any(|l| (l.caret, l.anchor) == (c.caret, c.anchor))) {
            d.extra = linked;
        }
    }

    fn rename_name(&self) -> Option<String> {
        let r = self.ide.rename.as_ref()?;
        let d = &self.docs.iter().find(|d| d.doc.path == r.path)?.doc;
        let (a, b) = r.session.stops[0][0];
        (b <= d.rope.len_chars()).then(|| d.rope.slice(a..b).to_string())
    }

    /// Puts the old name back, as if nothing had been typed.
    pub(super) fn rename_restore(&mut self) {
        let Some(r) = self.ide.rename.take() else { return };
        let Some(od) = self.docs.iter_mut().find(|d| d.doc.path == r.path) else { return };
        let main = r.session.stops[0][0];
        let before = r.session.stops[0].iter().filter(|s| s.0 < main.0).count() as isize;
        let grown = (main.1 - main.0) as isize - r.old.chars().count() as isize;
        od.doc.rollback(r.mark, r.clean);
        let end = (main.1 as isize - grown * (before + 1)).max(0) as usize;
        od.doc.extra.clear();
        od.doc.caret = end.min(od.doc.rope.len_chars());
        od.doc.anchor = od.doc.caret;
        self.rehighlight();
        self.lsp_sync();
    }

    pub(super) fn rename_commit(&mut self) {
        let Some(name) = self.rename_name() else {
            self.rename_restore();
            return;
        };
        let old = self.ide.rename.as_ref().map(|r| r.old.clone()).unwrap_or_default();
        // Where the caret went, in the text with the old name.
        let away = self.doc().map(|d| d.doc.caret).zip(self.ide.rename.as_ref()).and_then(|(c, r)| {
            let stops = &r.session.stops[0];
            let grown = name.chars().count() as isize - old.chars().count() as isize;
            (!stops.iter().any(|s| c >= s.0 && c <= s.1)).then(|| (c as isize - grown * stops.iter().filter(|s| s.0 < c).count() as isize).max(0) as usize)
        });
        let at = self.doc().is_some_and(|d| self.ide.rename.as_ref().is_some_and(|r| r.path == d.doc.path));
        self.rename_restore();
        let name = name.trim().to_owned();
        if name == old || !at {
            self.move_back(away);
            return;
        }
        let valid = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '-')) && !name.starts_with(|c: char| c.is_ascii_digit());
        if !valid || super::paint::is_keyword(&name) {
            self.flash(format!("'{name}' is not a valid name"));
            self.move_back(away);
            return;
        }
        self.rename_to(&old, &name);
        self.move_back(away);
    }

    fn move_back(&mut self, to: Option<usize>) {
        if let (Some(p), Some(d)) = (to, self.doc_mut()) {
            d.doc.caret = p.min(d.doc.rope.len_chars());
            d.doc.anchor = d.doc.caret;
        }
    }

    /// Renames the symbol at the caret in the project, or in the file without a server for it.
    pub(super) fn rename_to(&mut self, old: &str, name: &str) {
        self.lsp_sync();
        let Some(od) = self.docs.get(self.active) else { return };
        let pos = search::word_at(&od.doc.rope, od.doc.caret).map_or(od.doc.caret, |w| w.0);
        if let Some(path) = od.doc.path.clone()
            && let Some(l) = lsp::language_id(&path).and_then(|l| self.ide.lsp.get_mut(l))
            && l.supports("renameProvider") != Some(false)
        {
            l.rename(&path, &od.doc.rope, pos, name);
            return;
        }
        let ranges = self.known_usages((pos, pos + old.chars().count())).unwrap_or_else(|| search::occurrences(&od.doc.rope, old, 0, od.doc.rope.len_chars()));
        let edits: Vec<_> = ranges.into_iter().filter(|r| od.doc.rope.slice(r.0..r.1) == old).map(|(a, b)| (a, b, name.to_owned())).collect();
        let n = edits.len();
        if let Some(od) = self.doc_mut() {
            od.doc.replace_ranges(&edits);
        }
        self.rehighlight();
        self.mark_edit();
        self.after_edit();
        self.flash(format!("Renamed {n} {} in this file", if n == 1 { "occurrence" } else { "occurrences" }));
    }

    /// Keys while the name is edited. `false` lets the editor have them.
    pub(super) fn rename_key(&mut self, vk: u16, m: &Mods) -> bool {
        if self.ide.rename.is_none() || self.focus != Focus::Editor {
            return false;
        }
        match VIRTUAL_KEY(vk) {
            VK_RETURN | VK_TAB => self.rename_commit(),
            VK_ESCAPE => self.rename_restore(),
            VK_F6 if m.shift && !m.ctrl && !m.alt => self.rename_inline(),
            // Nothing before the rename is undone from here.
            VK_Z if m.ctrl => {
                let r = self.ide.rename.as_ref().unwrap();
                let (mark, path) = (r.mark, r.path.clone());
                if self.doc().is_some_and(|d| d.doc.path == path && d.doc.undo_depth() > mark) {
                    return false;
                }
            }
            VK_SHIFT | VK_CONTROL | VK_MENU | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_BACK | VK_DELETE => return false,
            VK_A | VK_C | VK_X | VK_V if m.ctrl && !m.alt && !m.shift => {
                if VIRTUAL_KEY(vk) == VK_A {
                    let stop = self.ide.rename.as_ref().unwrap().session.stops[0].clone();
                    if let Some(d) = self.doc_mut()
                        && let Some(&(a, b)) = stop.iter().find(|s| d.doc.caret >= s.0 && d.doc.caret <= s.1)
                    {
                        (d.doc.anchor, d.doc.caret) = (a, b);
                    }
                    return true;
                }
                return false;
            }
            _ if m.ctrl || m.alt => self.rename_commit(),
            _ => return false,
        }
        self.ensure_caret_visible();
        true
    }

    /// The occurrences to frame in the active file.
    pub(super) fn rename_boxes(&self) -> Vec<(usize, usize)> {
        match (&self.ide.rename, self.doc()) {
            (Some(r), Some(d)) if d.doc.path == r.path => r.session.stops[0].clone(),
            _ => Vec::new(),
        }
    }

    pub(super) fn paint_rename_hint(&mut self) {
        if self.ide.rename.is_none() || self.dialog.is_some() || self.popup.is_some() {
            return;
        }
        let Some((x, y)) = self.refactor.caret_xy else { return };
        let t = self.theme;
        let text = "Press Shift+F6 to show the dialog with more options";
        let w = self.gfx.measure(text, Font::Ui12) + 20.0;
        let lh = self.gfx.line_h;
        let below = y + lh + 4.0;
        let y = if below + 26.0 > self.editor_rect.b() { y - 30.0 } else { below };
        let r = R::new(x.min(self.width - w - 8.0).max(4.0), y, w, 26.0);
        self.surface(r);
        self.gfx.text(text, r, Font::Ui12, t.fg_muted, Align::Center);
    }
}
