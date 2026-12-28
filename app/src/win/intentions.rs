//! Alt+Enter: the quick fixes and intentions of a place, with a preview of what each changes, and
//! the bulb that tells there are some. Most come from the language server; fixes for Python
//! imports are found here, because not every server offers them.

use super::app::{App, Focus, Hit};
use super::chooser::{Chooser, Item, Preview};
use super::diff::algo::{self, Ignore};
use crate::icons::{self, Icon};
use crate::model::lsp::{self, CodeAction, FileEdits, TextEdit};
use std::path::{Path, PathBuf};

pub const TIMER_BULB: usize = 7;
#[cfg_attr(test, allow(dead_code))]
const DELAY_MS: u32 = 500;
/// `Hit::Assist` of the bulb.
pub const BULB: u16 = 5;
pub const QUICKFIX: Icon = crate::icons::icon!("expui/codeInsight/quickfixBulb");

/// The place actions were asked for: file, version, caret.
type Place = (PathBuf, u64, usize);

#[derive(Default)]
pub struct State {
    asked: Option<(Place, &'static str)>,
    /// Where the caret rests, and the bulb it got: `true` for a fix of an error.
    rest: Option<Place>,
    pub bulb: Option<bool>,
}

fn is_name(s: &str) -> bool {
    !s.is_empty() && !s.starts_with(|c: char| c.is_ascii_digit()) && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// A Python import statement: its lines, `from` module, and (name as written, bound name).
#[derive(Debug, PartialEq)]
struct Import {
    first: usize,
    last: usize,
    from: Option<String>,
    names: Vec<(String, String)>,
    indent: String,
}

fn import_at(lines: &[&str], at: usize) -> Option<Import> {
    let starts = |l: &str| l.trim_start().starts_with("import ") || l.trim_start().starts_with("from ") && (l.contains(" import ") || l.trim_end().ends_with(" import("));
    // The line may be inside a parenthesized list.
    let first = (at.saturating_sub(40)..=at).rev().find(|&i| starts(lines[i]))?;
    let mut last = first;
    let bare = |l: &str| l.split('#').next().unwrap_or_default().trim_end().to_owned();
    let mut text = bare(lines[first]);
    if text.contains('(') {
        while !text.contains(')') && last + 1 < lines.len() {
            last += 1;
            text.push(' ');
            text.push_str(&bare(lines[last]));
        }
    } else {
        while text.ends_with('\\') && last + 1 < lines.len() {
            text.pop();
            last += 1;
            text.push_str(&bare(lines[last]));
        }
    }
    if at > last {
        return None;
    }
    let indent: String = text.chars().take_while(|c| c.is_whitespace()).collect();
    let body = text.trim();
    let (from, list) = match body.strip_prefix("from ") {
        Some(r) => {
            let (m, l) = r.split_once(" import")?;
            (Some(m.trim().to_owned()), l.trim().trim_start_matches('(').trim_end_matches(')').to_owned())
        }
        None => (None, body.strip_prefix("import ")?.to_owned()),
    };
    let names = list
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let bound = s.split_once(" as ").map_or_else(|| s.split('.').next().unwrap_or(s), |x| x.1.trim());
            (s.to_owned(), bound.to_owned())
        })
        .collect();
    Some(Import { first, last, from, names, indent })
}

/// Bound names of `imp` that the rest of the file does not mention.
fn unused(lines: &[&str], imp: &Import) -> Vec<String> {
    if imp.from.as_deref() == Some("__future__") {
        return Vec::new();
    }
    imp.names
        .iter()
        .filter(|(w, b)| {
            w != "*" && is_name(b) && !lines.iter().enumerate().any(|(i, l)| (i < imp.first || i > imp.last) && l.contains(b.as_str()) && l.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|x| x == b))
        })
        .map(|(_, b)| b.clone())
        .collect()
}

/// The edit that drops `names` from the import, or the whole statement.
fn without(imp: &Import, names: &[String], total: usize) -> TextEdit {
    let kept: Vec<&str> = imp.names.iter().filter(|n| !names.contains(&n.1)).map(|n| n.0.as_str()).collect();
    if kept.is_empty() {
        // The last line of a file has no line after it to end at.
        return if imp.last + 1 < total {
            TextEdit { start: (imp.first as u32, 0), end: (imp.last as u32 + 1, 0), text: String::new() }
        } else {
            TextEdit { start: (imp.first as u32, 0), end: (imp.last as u32, u32::MAX), text: String::new() }
        };
    }
    let head = match &imp.from {
        Some(m) => format!("{}from {m} import ", imp.indent),
        None => format!("{}import ", imp.indent),
    };
    let one = format!("{head}{}", kept.join(", "));
    let text = if one.chars().count() <= 88 || imp.from.is_none() { one } else { format!("{head}(\n{}{})", kept.iter().map(|k| format!("{}    {k},\n", imp.indent)).collect::<String>(), imp.indent) };
    TextEdit { start: (imp.first as u32, 0), end: (imp.last as u32, u32::MAX), text }
}

/// Modules and names whose origin is not in doubt.
fn known_import(name: &str) -> Vec<String> {
    const MODULES: &[&str] = &[
        "abc", "argparse", "ast", "asyncio", "base64", "bisect", "calendar", "collections", "contextlib", "copy", "csv", "ctypes", "dataclasses", "datetime", "decimal", "enum", "functools", "glob", "gzip", "hashlib", "heapq", "hmac", "html", "http", "importlib", "inspect", "io", "itertools", "json", "locale", "logging", "math", "mimetypes",
        "multiprocessing", "operator", "os", "pathlib", "pickle", "platform", "pprint", "queue", "random", "re", "secrets", "shutil", "signal", "socket", "sqlite3", "statistics", "string", "struct", "subprocess", "sys", "tempfile", "textwrap", "threading", "time", "traceback", "types", "typing", "unittest", "urllib", "uuid", "warnings", "weakref", "zipfile",
    ];
    const NAMES: &[(&str, &str)] = &[
        ("Path", "pathlib"), ("PurePath", "pathlib"), ("defaultdict", "collections"), ("OrderedDict", "collections"), ("Counter", "collections"), ("deque", "collections"), ("namedtuple", "collections"), ("dataclass", "dataclasses"), ("field", "dataclasses"), ("asdict", "dataclasses"), ("datetime", "datetime"), ("timedelta", "datetime"), ("date", "datetime"), ("timezone", "datetime"), ("Decimal", "decimal"), ("Enum", "enum"),
        ("IntEnum", "enum"), ("partial", "functools"), ("wraps", "functools"), ("lru_cache", "functools"), ("cached_property", "functools"), ("reduce", "functools"), ("chain", "itertools"), ("groupby", "itertools"), ("product", "itertools"), ("Any", "typing"), ("Optional", "typing"), ("Union", "typing"), ("Callable", "typing"), ("Iterable", "typing"), ("Iterator", "typing"), ("TypeVar", "typing"), ("Protocol", "typing"),
        ("TYPE_CHECKING", "typing"), ("ABC", "abc"), ("abstractmethod", "abc"), ("contextmanager", "contextlib"), ("suppress", "contextlib"), ("StringIO", "io"), ("BytesIO", "io"), ("deepcopy", "copy"), ("urlparse", "urllib.parse"), ("urlencode", "urllib.parse"), ("Thread", "threading"), ("Lock", "threading"), ("uuid4", "uuid"), ("TestCase", "unittest"), ("NamedTemporaryFile", "tempfile"), ("TemporaryDirectory", "tempfile"),
    ];
    let mut out: Vec<String> = NAMES.iter().filter(|n| n.0 == name).map(|n| format!("from {} import {name}", n.1)).collect();
    if MODULES.contains(&name) {
        out.push(format!("import {name}"));
    }
    out
}

/// Line after the last import at the top of the file (else after the docstring and comments).
fn import_line(lines: &[&str]) -> usize {
    let (mut at, mut i) = (0, 0);
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            if at == i && t.starts_with('#') {
                at = i + 1;
            }
        } else if let Some(q) = ["\"\"\"", "'''"].iter().find(|q| t.starts_with(**q)).filter(|_| at == 0 || lines[..i].iter().all(|l| l.trim().is_empty() || l.starts_with('#'))) {
            if !(t.len() >= 6 && t.ends_with(q)) {
                while i + 1 < lines.len() {
                    i += 1;
                    if lines[i].contains(q) {
                        break;
                    }
                }
            }
            at = i + 1;
        } else if let Some(imp) = import_at(lines, i).filter(|_| !l.starts_with([' ', '\t'])) {
            i = imp.last;
            at = i + 1;
        } else {
            break;
        }
        i += 1;
    }
    at
}

/// Whether a problem says that a name is unknown.
pub(super) fn unresolved(message: &str) -> bool {
    let m = message.to_lowercase();
    ["not defined", "undefined", "unresolved", "never defined", "used when not"].iter().any(|w| m.contains(w))
}

/// Adds the import statement `s` to a file.
pub(super) fn import_edit(text: &str, s: &str) -> TextEdit {
    let lines: Vec<&str> = text.split('\n').collect();
    let at = import_line(&lines);
    // A blank line keeps an only import apart from the code.
    let gap = if at >= lines.len() || lines[at].trim().is_empty() || import_at(&lines, at).is_some() { "" } else { "\n" };
    TextEdit { start: (at as u32, 0), end: (at as u32, 0), text: format!("{s}\n{gap}") }
}

fn single(path: &Path, title: String, kind: &str, edit: TextEdit) -> CodeAction {
    CodeAction { title, kind: kind.into(), preferred: false, edits: vec![FileEdits { path: path.to_owned(), edits: vec![edit] }], command: None }
}

impl App {
    /// Import fixes for a Python file at the caret; `others` are import lines of open files.
    fn import_fixes(&self) -> Vec<CodeAction> {
        let Some(od) = self.doc().filter(|d| d.page.is_none() && d.lang.0 == "python" && d.doc.rope.len_bytes() < 1024 * 1024) else { return Vec::new() };
        let Some(path) = od.doc.path.clone() else { return Vec::new() };
        let text = od.doc.rope.to_string();
        let lines: Vec<&str> = text.split('\n').collect();
        let (line, _) = od.doc.line_col(od.doc.caret);
        if let Some(imp) = import_at(&lines, line) {
            let gone = unused(&lines, &imp);
            // An `__init__` re-exports, and a `# noqa` says it is meant.
            if gone.is_empty() || path.file_name().is_some_and(|n| n == "__init__.py") || lines[imp.first].contains("noqa") {
                return Vec::new();
            }
            let title = if gone.len() == 1 { format!("Remove unused import '{}'", gone[0]) } else { format!("Remove {} unused imports of this statement", gone.len()) };
            return vec![single(&path, title, "quickfix", without(&imp, &gone, lines.len()))];
        }
        let Some((a, b)) = crate::model::editor::search::word_at(&od.doc.rope, od.doc.caret) else { return Vec::new() };
        let name = od.doc.rope.slice(a..b).to_string();
        let (l, c) = lsp::to_lsp(&od.doc.rope, a);
        let missing = self.ide.diags.get(&path).is_some_and(|v| {
            v.iter().any(|d| d.line == l && d.col <= c && (d.end_line, d.end_col) > (l, c) && d.message.contains(&name) && unresolved(&d.message))
        });
        if !missing || a > 0 && od.doc.rope.char(a - 1) == '.' {
            return Vec::new();
        }
        self.import_candidates(&name).into_iter().map(|s| single(&path, format!("Import '{s}'"), "quickfix", import_edit(&text, &s))).collect()
    }

    /// Import statements that would define `name` in the active Python file.
    pub(super) fn import_candidates(&self, name: &str) -> Vec<String> {
        let Some(od) = self.doc() else { return Vec::new() };
        let mut found = known_import(name);
        // The way other open files import it.
        for other in self.docs.iter().filter(|d| d.lang.0 == "python" && d.doc.path != od.doc.path && d.doc.rope.len_bytes() < 512 * 1024) {
            for l in other.doc.rope.lines().take(80) {
                let l = l.to_string();
                if let Some(imp) = import_at(&[l.trim_end()], 0).filter(|i| !i.from.as_deref().is_some_and(|m| m.starts_with('.')))
                    && let Some((w, _)) = imp.names.iter().find(|n| n.1 == name)
                {
                    let s = match imp.from {
                        Some(m) => format!("from {m} import {w}"),
                        None => format!("import {w}"),
                    };
                    if !found.contains(&s) {
                        found.push(s);
                    }
                }
            }
        }
        found
    }

    fn place(&self) -> Option<Place> {
        let d = &self.doc().filter(|d| d.page.is_none())?.doc;
        Some((d.path.clone()?, d.version, d.caret))
    }

    /// Alt+Enter (`id` empty), or one refactoring of the menus.
    pub fn filtered_actions(&mut self, id: &'static str) {
        self.lsp_sync();
        let Some(place) = self.place() else { return };
        self.ide.intentions.asked = Some((place.clone(), id));
        let path = place.0;
        let Some(od) = self.docs.get(self.active) else { return };
        let (a, b) = od.doc.selection();
        let diags = self.ide.diags.get(&path).cloned().unwrap_or_default();
        let server = lsp::language_id(&path).and_then(|l| self.ide.lsp.get_mut(l));
        let why = match server {
            Some(l) if l.supports("codeActionProvider") != Some(false) => return l.actions_for(&path, &od.doc.rope, a, b, &diags, id),
            Some(l) => format!("{} offers no context actions", l.name),
            None => "No language server for this file".into(),
        };
        if id.is_empty() && !self.import_fixes().is_empty() {
            self.actions_answer(Vec::new());
        } else {
            self.flash(why);
        }
    }

    /// The server's answer to [`Self::filtered_actions`].
    pub fn actions_answer(&mut self, mut items: Vec<CodeAction>) {
        let Some((place, id)) = self.ide.intentions.asked.take() else { return };
        // The user moved on while the server was thinking.
        if self.place().as_ref() != Some(&place) || self.dialog.is_some() {
            return;
        }
        if id.is_empty() {
            let has_import = items.iter().any(|a| a.kind.starts_with("quickfix") && a.title.to_lowercase().contains("import"));
            if !has_import {
                items.extend(self.import_fixes());
            }
        } else if items.len() == 1 {
            let lang = lsp::language_id(&place.0).unwrap_or_default();
            self.refactor.actions = vec![(lang, items.remove(0))];
            self.run_code_action(0);
            self.rehighlight();
            return;
        }
        self.show_code_actions(items);
    }

    /// The list of actions: fixes first, then intentions, with what each would change.
    pub fn show_code_actions(&mut self, mut items: Vec<CodeAction>) {
        let mut seen = std::collections::HashSet::new();
        items.retain(|a| seen.insert(a.title.clone()));
        if items.is_empty() {
            self.flash("No intentions available");
            return;
        }
        let rank = |a: &CodeAction| match a.kind.as_str() {
            k if k.starts_with("quickfix") => !a.preferred as u8,
            k if k.starts_with("source") => 3,
            _ => 2,
        };
        items.sort_by_key(rank);
        let lang = self.doc().and_then(|d| d.doc.path.as_deref()).and_then(lsp::language_id).unwrap_or_default();
        let error = self.error_at_caret();
        let mut last = None;
        let list = items
            .iter()
            .map(|a| {
                let r = rank(a);
                let group = r.max(1);
                let icon = match r {
                    0 | 1 if error => QUICKFIX,
                    _ => icons::INTENTION,
                };
                let section = last.is_some_and(|l| l != group).then(String::new);
                last = Some(group);
                Item { icon: Some(icon), bold: a.preferred, section, ..Item::new(a.title.replace('\n', " ")) }
            })
            .collect();
        self.refactor.actions = items.iter().cloned().map(|a| (lang, a)).collect();
        Chooser::new("Intentions", list, |app, i| {
            app.run_code_action(i);
            app.rehighlight();
            app.ensure_caret_visible();
        })
        .preview(move |app, i| app.action_preview(&items[i]))
        .open(self);
    }

    /// What an action changes in the active file, as a small diff.
    fn action_preview(&self, a: &CodeAction) -> Preview {
        if a.edits.is_empty() {
            return vec![('@', "Preview isn't available for this action".into())];
        }
        let path = self.doc().and_then(|d| d.doc.path.clone());
        let mut out = Preview::new();
        let here = a.edits.iter().find(|f| Some(&f.path) == path.as_ref());
        if let (Some(f), Some(od)) = (here, self.doc())
            && od.doc.rope.len_bytes() < 1024 * 1024
        {
            let mut rope = od.doc.rope.clone();
            if lsp::apply_text_edits(&mut rope, &f.edits) {
                let (old, new) = (od.doc.rope.to_string(), rope.to_string());
                out = diff(&old, &new);
            }
        }
        let others = a.edits.iter().filter(|f| Some(&f.path) != path.as_ref() && !f.edits.is_empty()).count();
        if out.is_empty() {
            out.push(('@', "No changes in this file".into()));
        }
        if others > 0 {
            out.push(('@', format!("Also changes {others} other {}", if others == 1 { "file" } else { "files" })));
        }
        out
    }

    fn error_at_caret(&self) -> bool {
        let Some(od) = self.doc() else { return false };
        let line = od.doc.line_col(od.doc.caret).0 as u32;
        od.doc.path.as_ref().and_then(|p| self.ide.diags.get(p)).is_some_and(|v| v.iter().any(|d| d.severity == 1 && d.line <= line && d.end_line >= line))
    }

    // ------------------------------------------------------------ bulb

    /// On every paint: the bulb goes when the caret moves, and a rest asks for a new one.
    pub fn bulb_track(&mut self) {
        let on = crate::state::options().editor.appearance.intention_bulb && self.focus == Focus::Editor && self.ide.comp.is_none() && self.ide.rename.is_none();
        let place = self.place().filter(|_| on);
        if place == self.ide.intentions.rest {
            return;
        }
        self.ide.intentions.bulb = None;
        let ask = place.is_some();
        self.ide.intentions.rest = place;
        #[cfg(not(test))]
        if ask {
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.hwnd), TIMER_BULB, DELAY_MS, None);
            }
        }
        #[cfg(test)]
        let _ = ask;
    }

    /// The caret rested: are there actions?
    pub fn bulb_fire(&mut self) {
        let Some(place) = self.ide.intentions.rest.clone().filter(|p| self.place().as_ref() == Some(p)) else { return };
        if !self.import_fixes().is_empty() {
            self.ide.intentions.bulb = Some(self.error_at_caret());
            return;
        }
        let Some(od) = self.docs.get(self.active) else { return };
        let (a, b) = od.doc.selection();
        let diags = self.ide.diags.get(&place.0).cloned().unwrap_or_default();
        if let Some(l) = lsp::language_id(&place.0).and_then(|l| self.ide.lsp.get_mut(l)).filter(|l| l.supports("codeActionProvider") == Some(true)) {
            l.bulb_actions(&place.0, &od.doc.rope, a, b, &diags, place.1, place.2);
        }
    }

    pub fn bulb_answer(&mut self, path: PathBuf, version: u64, pos: usize, items: Vec<CodeAction>) {
        if self.ide.intentions.rest.as_ref() != Some(&(path, version, pos)) {
            return;
        }
        let fix = items.iter().any(|a| a.kind.starts_with("quickfix"));
        let lit = fix || items.iter().any(|a| a.kind.is_empty() || a.kind.starts_with("refactor"));
        self.ide.intentions.bulb = lit.then(|| fix && self.error_at_caret());
    }

    /// The bulb at the start of the caret's line, or of a neighbour with room for it; else in
    /// the gutter.
    pub fn paint_bulb(&mut self) {
        let Some(red) = self.ide.intentions.bulb else { return };
        let (Some((_, cy)), Some(od)) = (self.refactor.caret_xy, self.doc()) else { return };
        let body = self.editor_rect;
        let d = &od.doc;
        let (line, col) = d.line_col(d.caret);
        let room = |l: usize| {
            let t = d.line_text(l);
            t.trim().is_empty() || t.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>() >= 3
        };
        let lh = self.gfx.line_h;
        let y = if room(line) && col >= 3 && d.scroll_x == 0.0 {
            Some(cy)
        } else if line > 0 && room(line - 1) && cy - lh >= body.y {
            Some(cy - lh)
        } else if line + 1 < d.line_count() && room(line + 1) && cy + 2.0 * lh <= body.b() {
            Some(cy + lh)
        } else {
            None
        };
        let (x, y) = match y {
            Some(y) if d.scroll_x == 0.0 => (self.text_x, y),
            _ => (body.x + 2.0, cy),
        };
        let r = super::gfx::R::new(x, y + (lh - 18.0) / 2.0, 20.0, 18.0);
        let hit = Hit::Assist(BULB);
        if self.is_hover(hit) {
            self.gfx.fill_round(r, 4.0, self.theme.toolbar_hover);
        }
        self.gfx.icon(if red { QUICKFIX } else { icons::INTENTION }, self.theme.dark, r.x + 2.0, r.y + 1.0, 16.0);
        self.hit(r, hit);
    }
}

/// Changed lines with one line around each change.
fn diff(old: &str, new: &str) -> Preview {
    let (a, b) = (algo::lines(old), algo::lines(new));
    let mut out = Preview::new();
    let mut shown = 0;
    for c in algo::diff_lines(&a, &b, Ignore::None) {
        if out.len() > 40 {
            out.push(('@', "…".into()));
            break;
        }
        let from = c.l0.saturating_sub(1).max(shown);
        if from > shown && !out.is_empty() {
            out.push(('@', "…".into()));
        }
        out.extend(a[from..c.l0].iter().map(|l| (' ', l.to_string())));
        out.extend(a[c.l0..c.l1].iter().map(|l| ('-', l.to_string())));
        out.extend(b[c.r0..c.r1].iter().map(|l| ('+', l.to_string())));
        shown = (c.l1 + 1).min(a.len());
        out.extend(a[c.l1..shown].iter().map(|l| (' ', l.to_string())));
    }
    // The common indentation says nothing here.
    let lead = out.iter().filter(|l| l.0 != '@' && !l.1.trim().is_empty()).map(|l| l.1.len() - l.1.trim_start_matches(' ').len()).min().unwrap_or(0);
    for l in out.iter_mut().filter(|l| l.0 != '@' && l.1.len() >= lead) {
        l.1 = l.1[lead.min(l.1.len() - l.1.trim_start_matches(' ').len())..].replace('\t', "    ");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unused_imports_are_found_and_dropped() {
        let text = "import os, sys\nfrom odoo import (\n    api,\n    fields,  # x\n    models,\n)\n\nclass A(models.Model):\n    n = fields.Char(sys.path)\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let imp = import_at(&lines, 0).unwrap();
        assert_eq!(unused(&lines, &imp), ["os"]);
        assert_eq!(without(&imp, &["os".into()], lines.len()).text, "import sys");
        let imp = import_at(&lines, 3).unwrap();
        assert_eq!((imp.first, imp.last, unused(&lines, &imp)), (1, 5, vec!["api".to_string()]));
        assert_eq!(without(&imp, &["api".into()], lines.len()).text, "from odoo import fields, models");
        assert!(import_at(&lines, 7).is_none());
        assert_eq!(import_line(&lines), 6);
        assert_eq!(import_line(&["# -*- coding: utf-8 -*-", "\"\"\"Doc", "more\"\"\"", "", "x = 1"]), 3);
    }

    #[test]
    fn a_preview_shows_changes_with_context() {
        let d = diff("a\nb\nc\nd\ne\nf\ng", "a\nB\nc\nd\ne\nf\nG");
        let s: Vec<String> = d.iter().map(|(k, t)| format!("{k}{t}")).collect();
        assert_eq!(s, [" a", "-b", "+B", " c", "@…", " f", "-g", "+G"]);
    }
}
