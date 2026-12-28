//! Settings › Editor › General › Auto Import for Python: names with only one possible import are
//! imported once typing pauses, pasted names on request, and unused imports go on the fly.

use super::app::App;
use super::menu::Action;
use super::on_save::{self, Step};
use crate::model::lsp;
use ide_core::settings::ImportsOnPaste;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;

const PAUSE_MS: u32 = 1500;

#[derive(Default)]
struct State {
    /// Names of the last paste, and their file.
    pasted: Option<(PathBuf, HashSet<String>)>,
    /// Import lines "Add imports" would add.
    offered: Option<(PathBuf, Vec<String>)>,
    /// The version whose imports were tidied last.
    tidied: Option<(PathBuf, u64)>,
}

thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| w.starts_with(|c: char| c.is_alphabetic() || c == '_')).map(str::to_owned).collect()
}

impl App {
    fn python_path(&self) -> Option<PathBuf> {
        self.doc().filter(|d| d.page.is_none() && d.view.is_none() && !d.doc.locked).and_then(|d| d.doc.path.clone()).filter(|p| on_save::python(p))
    }

    /// After an edit: look again when typing pauses.
    pub(super) fn imports_later(&self) {
        let opt = crate::state::options();
        let o = &opt.editor.auto_import;
        if (o.add_unambiguous || o.optimize_on_the_fly) && self.python_path().is_some() { self.later(super::later::IMPORTS, PAUSE_MS); }
    }

    pub(super) fn imports_pasted(&mut self, text: &str) {
        let Some(path) = self.python_path() else { return };
        if crate::state::options().editor.auto_import.imports_on_paste == ImportsOnPaste::Never { return; }
        STATE.with(|s| s.borrow_mut().pasted = Some((path, words(text))));
        self.later(super::later::IMPORTS, PAUSE_MS);
    }

    /// Unresolved names of the active file with exactly one import to choose, as (line, name, import).
    fn missing_imports(&self) -> Vec<(usize, String, String)> {
        let Some(path) = self.python_path() else { return Vec::new() };
        let Some(od) = self.doc() else { return Vec::new() };
        let mut out: Vec<(usize, String, String)> = Vec::new();
        for g in self.ide.diags.get(&path).into_iter().flatten().filter(|g| super::intentions::unresolved(&g.message)) {
            let line = g.line as usize;
            if line >= od.doc.rope.len_lines() { continue; }
            let at = lsp::from_lsp(&od.doc.rope, g.line, g.col);
            let Some((a, b)) = crate::model::editor::search::word_at(&od.doc.rope, at) else { continue };
            let name = od.doc.rope.slice(a..b).to_string();
            if !g.message.contains(&name) || a > 0 && od.doc.rope.char(a - 1) == '.' || out.iter().any(|o| o.1 == name) { continue; }
            if let [one] = &self.import_candidates(&name)[..] { out.push((line, name, one.clone())); }
        }
        out
    }

    /// The pause after an edit is over.
    pub(super) fn imports_fire(&mut self) {
        let Some(path) = self.python_path() else { return };
        let opt = crate::state::options();
        let o = &opt.editor.auto_import;
        let caret = self.doc().map_or(0, |d| d.doc.line_col(d.doc.caret).0);
        let missing = self.missing_imports();
        let pasted = STATE.with(|s| s.borrow_mut().pasted.take()).filter(|p| p.0 == path).map(|p| p.1).unwrap_or_default();
        let ask = o.imports_on_paste == ImportsOnPaste::Ask;
        let (mut add, mut offer) = (Vec::new(), Vec::new());
        for (line, name, import) in missing {
            let fresh = pasted.contains(&name);
            // The name being typed is not finished yet.
            if fresh && !ask || o.add_unambiguous && (fresh || line != caret) { add.push(import) } else if fresh { offer.push(import) }
        }
        if !offer.is_empty() {
            let list = offer.join("\n");
            STATE.with(|s| s.borrow_mut().offered = Some((path.clone(), offer)));
            self.notice("The pasted code uses names that are not imported", list, 0, vec![("Add imports".into(), Action::Cmd("imports.add"))]);
        }
        if !add.is_empty() { return self.add_imports(&add); }
        if o.optimize_on_the_fly { self.tidy_imports(path, caret); }
    }

    /// "Add imports" of the notification.
    pub(super) fn imports_accept(&mut self) {
        let Some((path, list)) = STATE.with(|s| s.borrow_mut().offered.take()) else { return };
        if self.python_path().as_ref() == Some(&path) { self.add_imports(&list); }
    }

    fn add_imports(&mut self, list: &[String]) {
        let Some(od) = self.doc_mut() else { return };
        for s in list {
            let e = super::intentions::import_edit(&od.doc.rope.to_string(), s);
            let at = lsp::from_lsp(&od.doc.rope, e.start.0, e.start.1);
            let row = od.doc.line_to_row(od.doc.line_col(od.doc.caret).0);
            od.doc.replace_ranges(&[(at, at, e.text)]);
            // The code stays where it is on the screen.
            if at <= od.doc.caret { od.doc.scroll_line += od.doc.line_to_row(od.doc.line_col(od.doc.caret).0) as f32 - row as f32; }
        }
        self.after_edit();
        self.rehighlight();
        self.flash(if let [one] = list { format!("Added: {one}") } else { format!("Added {} imports", list.len()) });
    }

    /// Removes unused imports and sorts the rest, while the caret is elsewhere and the file has no errors.
    fn tidy_imports(&mut self, path: PathBuf, caret: usize) {
        let Some(od) = self.doc() else { return };
        let version = od.doc.version;
        let near = (caret.saturating_sub(1)..=caret).any(|l| {
            let t = od.doc.line_text(l);
            t.trim_start().starts_with("import ") || t.trim_start().starts_with("from ")
        });
        let errors = self.ide.diags.get(&path).is_some_and(|v| v.iter().any(|d| d.severity == 1));
        let done = STATE.with(|s| s.borrow().tidied.as_ref() == Some(&(path.clone(), version)));
        if near || errors || done || !od.doc.dirty() || !self.can_tidy() { return; }
        STATE.with(|s| s.borrow_mut().tidied = Some((path.clone(), version)));
        self.run_steps(path, vec![Step::Imports], false, None);
    }
}

#[cfg(test)]
#[path = "auto_import_tests.rs"]
mod tests;
