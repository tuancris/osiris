//! The editor's keys that need the language of the file (`model::editor::smart`), and the caret
//! cloning of a double Ctrl.

use super::app::{App, Focus};
use super::input::Mods;
use crate::model::editor::{Caret, smart::Lang};
use std::path::PathBuf;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Default)]
pub struct State {
    /// Selections before each Extend Selection: file, version, carets before and after.
    grown: Vec<(Option<PathBuf>, u64, Vec<Caret>, Vec<Caret>)>,
    /// Ctrl went down twice and is held; `false` once it cloned a caret.
    ctrl: Option<bool>,
}

fn same(a: &[Caret], b: &[Caret]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.caret, a.anchor) == (b.caret, b.anchor))
}

impl App {
    fn editing_lang(&self) -> Lang {
        self.doc().map(|d| Lang::new(&d.lang)).unwrap_or_default()
    }

    /// A character typed in the editor.
    pub(super) fn type_text(&mut self, ch: char) {
        let lang = self.editing_lang();
        let tags = (ch.is_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.')) && crate::state::options().editor.smart_keys.simultaneous_tag_editing;
        if let Some(d) = self.doc_mut() {
            if tags && d.doc.edit_tags(&lang.id, |d, _| d.insert(&ch.to_string(), crate::model::editor::EditKind::Typing)) { return }
            d.doc.type_smart(ch, &lang);
        }
    }

    /// The second press of a double Ctrl: in the editor it waits, for an arrow may follow.
    pub(super) fn double_ctrl(&mut self) -> bool {
        let wait = self.focus == Focus::Editor && self.doc().is_some_and(|d| d.page.is_none()) && self.popup.is_none() && self.dialog.is_none() && self.menu.is_none();
        if wait {
            self.ide.editing.ctrl = Some(true);
        }
        wait
    }
    /// Ctrl was released: `true` when the double press meant Run Anything after all.
    pub(super) fn double_ctrl_released(&mut self) -> bool {
        self.ide.editing.ctrl.take() == Some(true)
    }

    pub fn grow_selection(&mut self, more: bool) {
        let lang = self.editing_lang();
        let Some(i) = self.docs.get(self.active).map(|_| self.active) else { return };
        let d = &mut self.docs[i].doc;
        let (path, version, now) = (d.path.clone(), d.version, d.all_carets());
        let stack = &mut self.ide.editing.grown;
        // Another place: the history of the last one is of no use.
        if stack.last().is_some_and(|g| g.0 != path || g.1 != version || !same(&g.3, &now)) {
            stack.clear();
        }
        if more {
            d.for_each_caret(|d, _| d.grow_selection(&lang));
            stack.push((path, version, now, d.all_carets()));
        } else if let Some((_, _, before, _)) = stack.pop() {
            (d.caret, d.anchor) = (before[0].caret, before[0].anchor);
            d.extra = before[1..].to_vec();
        } else {
            d.anchor = d.caret;
        }
        self.ensure_caret_visible();
    }

    /// The editor's own keys that depend on the language. `None` leaves the key alone.
    pub(super) fn editing_key(&mut self, key: VIRTUAL_KEY, m: &Mods) -> Option<bool> {
        let (c, s, a) = (m.ctrl, m.shift, m.alt);
        if key != VK_CONTROL && let Some(armed) = self.ide.editing.ctrl {
            if c && !s && !a && matches!(key, VK_UP | VK_DOWN) {
                self.ide.editing.ctrl = Some(false);
                self.doc_mut()?.doc.clone_caret(key == VK_DOWN);
                self.ensure_caret_visible();
                return Some(true);
            }
            self.ide.editing.ctrl = armed.then_some(false);
        }
        let known = match key {
            VK_RETURN => !(c && !s && !a),
            VK_U => s && !(c && a) && (c || a),
            VK_J => c && s && !a,
            VK_W => c && !a,
            VK_OEM_2 | VK_DIVIDE | VK_D | VK_Y => c && !a,
            VK_UP | VK_DOWN => c && s && !a,
            _ => false,
        };
        if !known || (key == VK_D || key == VK_Y) && s {
            return None;
        }
        // Right Alt types a character: Ctrl+Alt+Enter only counts with the left one.
        if key == VK_W {
            self.grow_selection(!s);
            return Some(true);
        }
        let lang = self.editing_lang();
        let d = &mut self.doc_mut()?.doc;
        match key {
            VK_RETURN if c && a && !s => d.start_new_line_before(),
            VK_RETURN if c && s && !a => d.complete_statement(&lang),
            VK_RETURN if s && !c && !a => d.start_new_line(&lang),
            VK_RETURN if !c && !a => d.enter_smart(&lang),
            VK_J => d.join_lines(&lang),
            VK_U if a => d.cycle_case(),
            VK_U => d.toggle_case(),
            VK_OEM_2 | VK_DIVIDE if s => d.comment_block(&lang),
            VK_OEM_2 | VK_DIVIDE => d.comment_lines(&lang),
            VK_D => d.duplicate_all(),
            VK_Y => d.delete_lines(),
            VK_UP => super::actions::more::move_statement(d, false),
            VK_DOWN => super::actions::more::move_statement(d, true),
            _ => return None,
        }
        self.ensure_caret_visible();
        Some(true)
    }
}
