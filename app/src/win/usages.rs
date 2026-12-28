//! Usages of the symbol at the caret, asked from the language server so only the same symbol is
//! marked (reads and writes in their own colours, also along the scrollbar), and the sticky
//! Highlight Usages in File. Files without such a server match whole words instead.

use super::app::App;
use crate::model::{editor::search, lsp};
use std::path::{Path, PathBuf};

pub const TIMER_USAGES: usize = 6;
#[cfg_attr(test, allow(dead_code))]
const DELAY_MS: u32 = 120;

#[derive(Default)]
pub struct Usages {
    path: PathBuf,
    version: u64,
    /// Char ranges and whether the symbol is written there.
    pub ranges: Vec<(usize, usize, bool)>,
    /// Shown by Highlight Usages in File: stays until Escape.
    pub sticky: bool,
}

/// What the caret is on: file, version, word range.
type Key = (PathBuf, u64, (usize, usize));

#[derive(Default)]
pub struct State {
    shown: Usages,
    asked: Option<Key>,
    sticky: bool,
}

/// Background and scrollbar colours for a read or a write.
pub fn colors(dark: bool, write: bool) -> (u32, u32) {
    match (dark, write) {
        (true, false) => (0x373b39ff, 0x5b786aff),
        (true, true) => (0x402f33ff, 0xba6387ff),
        (false, false) => (0xedebfcff, 0xd0a1ffff),
        (false, true) => (0xfce8f4ff, 0xf0a8d2ff),
    }
}

impl App {
    fn usage_key(&self) -> Option<Key> {
        let d = &self.doc()?.doc;
        if d.has_selection() || d.rope.len_bytes() > 4 * 1024 * 1024 {
            return None;
        }
        let word = search::word_at(&d.rope, d.caret)?;
        if super::paint::is_keyword(&d.rope.slice(word.0..word.1).to_string()) {
            return None;
        }
        Some((d.path.clone()?, d.version, word))
    }

    fn usage_server(&mut self, path: &Path) -> Option<&mut lsp::Lsp> {
        self.ide.lsp.get_mut(lsp::language_id(path)?).filter(|l| l.supports("documentHighlightProvider") == Some(true))
    }

    /// On every paint: notices that the caret moved to another symbol.
    pub fn usages_track(&mut self) {
        let u = &self.ide.usages.shown;
        let current = self.doc().is_some_and(|d| d.doc.path.as_deref() == Some(&u.path) && d.doc.version == u.version);
        if current && u.sticky {
            return;
        }
        let on = crate::state::options().editor.code_editing.highlight_usages;
        let key = self.usage_key().filter(|_| on);
        let within = current && key.as_ref().is_some_and(|k| self.ide.usages.shown.ranges.iter().any(|r| (r.0, r.1) == k.2));
        if within {
            self.ide.usages.asked = key;
            return;
        }
        if !self.ide.usages.shown.ranges.is_empty() {
            self.ide.usages.shown = Usages::default();
        }
        if key == self.ide.usages.asked {
            return;
        }
        self.ide.usages.sticky = false;
        let ask = key.is_some();
        self.ide.usages.asked = key;
        #[cfg(not(test))]
        if ask {
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.hwnd), TIMER_USAGES, DELAY_MS, None);
            }
        }
        #[cfg(test)]
        let _ = ask;
    }

    /// The caret rested: ask the server.
    pub fn usages_fire(&mut self) {
        let Some((path, version, word)) = self.ide.usages.asked.clone() else { return };
        self.lsp_sync();
        let Some(od) = self.docs.get(self.active).filter(|d| d.doc.path.as_ref() == Some(&path) && d.doc.version == version) else { return };
        let rope = od.doc.rope.clone();
        if let Some(l) = self.usage_server(&path) {
            l.document_highlights(&path, &rope, word.0, version);
        }
    }

    /// The usages of the word at `word`, when they are known for this text.
    pub(super) fn known_usages(&self, word: (usize, usize)) -> Option<Vec<(usize, usize)>> {
        let d = &self.doc()?.doc;
        let u = &self.ide.usages.shown;
        let r: Vec<_> = u.ranges.iter().map(|r| (r.0, r.1)).collect();
        (Some(&u.path) == d.path.as_ref() && u.version == d.version && r.contains(&word)).then_some(r)
    }

    /// Asks the server for the usages of the symbol at the caret; `false` without one.
    pub(super) fn ask_usages(&mut self) -> bool {
        let Some(key) = self.usage_key() else { return false };
        if self.usage_server(&key.0).is_none() {
            return false;
        }
        self.ide.usages.asked = Some(key);
        self.usages_fire();
        true
    }

    pub fn usages_answer(&mut self, path: PathBuf, version: u64, items: Vec<([(u32, u32); 2], bool)>) {
        if self.ide.usages.asked.as_ref().is_none_or(|k| k.0 != path || k.1 != version) {
            return;
        }
        let Some(rope) = self.doc().filter(|d| d.doc.path.as_ref() == Some(&path)).map(|d| d.doc.rope.clone()) else { return };
        let mut ranges: Vec<_> = items.into_iter().map(|([a, b], w)| (lsp::from_lsp(&rope, a.0, a.1), lsp::from_lsp(&rope, b.0, b.1), w)).filter(|r| r.1 > r.0).collect();
        ranges.sort_unstable();
        ranges.dedup_by_key(|r| (r.0, r.1));
        self.show_usages(path, version, ranges);
    }

    fn show_usages(&mut self, path: PathBuf, version: u64, ranges: Vec<(usize, usize, bool)>) {
        let sticky = std::mem::take(&mut self.ide.usages.sticky);
        if sticky {
            let name = self.ide.usages.asked.as_ref().and_then(|k| Some(self.doc()?.doc.rope.slice(k.2.0..k.2.1).to_string())).unwrap_or_default();
            let n = ranges.len();
            let key = if cfg!(target_os = "macos") { "⇧⌘F7" } else { "Ctrl+Shift+F7" };
            self.flash(format!("{n} {} of '{name}' found (press {key} again to remove the highlighting, Escape to remove all highlighting)", if n == 1 { "usage" } else { "usages" }));
        }
        let sticky = sticky && !ranges.is_empty();
        self.ide.usages.shown = Usages { path, version, ranges, sticky };
    }

    /// Highlight Usages in File: again on a highlighted usage removes them.
    pub fn highlight_usages(&mut self) {
        let caret = self.doc().map(|d| d.doc.caret).unwrap_or(0);
        let u = &self.ide.usages.shown;
        if u.sticky && u.ranges.iter().any(|r| (r.0..=r.1).contains(&caret)) {
            self.clear_sticky_usages();
            return;
        }
        self.ide.usages.shown = Usages::default();
        let Some(key) = self.usage_key() else {
            self.flash("Place the caret on a symbol to highlight its usages");
            return;
        };
        self.ide.usages.asked = Some(key.clone());
        self.ide.usages.sticky = true;
        if self.usage_server(&key.0).is_some() {
            self.usages_fire();
        } else if let Some(d) = self.doc() {
            let word = d.doc.rope.slice(key.2.0..key.2.1).to_string();
            let ranges = search::occurrences(&d.doc.rope, &word, 0, d.doc.rope.len_chars()).into_iter().map(|(a, b)| (a, b, false)).collect();
            self.show_usages(key.0, key.1, ranges);
        }
    }

    /// Escape. Returns whether there was anything to remove.
    pub fn clear_sticky_usages(&mut self) -> bool {
        let was = self.ide.usages.shown.sticky;
        if was {
            self.ide.usages.shown = Usages::default();
        }
        was
    }

    /// Ranges for the text shown between the chars `[a, b)`.
    pub fn visible_usages(&self, d: &crate::model::editor::Document, a: usize, b: usize) -> Vec<(usize, usize, bool)> {
        // Other places with the selected text.
        if d.has_selection() && !d.has_carets() && crate::state::options().editor.code_editing.highlight_selection {
            let (s, e) = d.selection();
            if e - s <= 200 {
                let word = d.rope.slice(s..e).to_string();
                if !word.trim().is_empty() && !word.contains('\n') {
                    return search::same_text(&d.rope, &word, a, b).into_iter().filter(|r| *r != (s, e)).map(|(a, b)| (a, b, false)).collect();
                }
            }
        }
        if let Some(u) = self.usages_of(d) {
            return u.iter().filter(|r| r.1 > a && r.0 < b).copied().collect();
        }
        if d.has_selection() || !crate::state::options().editor.code_editing.highlight_usages || d.rope.len_bytes() > 4 * 1024 * 1024 {
            return Vec::new();
        }
        let server = d.path.as_deref().and_then(lsp::language_id).and_then(|l| self.ide.lsp.get(l));
        if server.is_some_and(|l| l.supports("documentHighlightProvider") == Some(true)) {
            return Vec::new();
        }
        search::word_at(&d.rope, d.caret)
            .map(|(s, e)| d.rope.slice(s..e).to_string())
            .filter(|w| !super::paint::is_keyword(w))
            .map(|w| search::occurrences(&d.rope, &w, a, b))
            .filter(|v| v.len() > 1)
            .map(|v| v.into_iter().map(|(a, b)| (a, b, false)).collect())
            .unwrap_or_default()
    }

    /// The server's (or sticky) highlights of a document, while they match its text.
    pub fn usages_of(&self, d: &crate::model::editor::Document) -> Option<&[(usize, usize, bool)]> {
        let u = &self.ide.usages.shown;
        (!u.ranges.is_empty() && d.path.as_deref() == Some(&u.path) && d.version == u.version).then_some(&u.ranges)
    }
}
