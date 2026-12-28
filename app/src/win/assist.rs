//! Code assistance in the editor, as in OpenIDEA's `editor/lsp/completion.ts` and `hover.ts`:
//! the suggestion list with its documentation panel, snippets with tab stops, auto-imports,
//! the card for problems and documentation, and the offer to install a missing language server.

use super::agents::md::{self, Kind, Rendered};
use super::app::{App, Focus, Hit};
use super::gfx::{Align, Font, R};
use super::menu::Action;
use crate::icons::{self, Icon};
use crate::model::editor::{Caret, Document};
use crate::model::highlight::Highlights;
use crate::model::lsp::{self, CodeAction, Completion, Diag};
use crate::model::servers;
use crate::model::snippet::{self, Session};
use std::path::PathBuf;
use windows::Win32::Graphics::DirectWrite::*;

/// Areas: the list itself, its documentation, the footer's toggle, the card's links, list rows.
pub const LIST: u16 = 0;
pub const DOCS: u16 = 1;
pub const SORT: u16 = 2;
pub const FIX: u16 = 3;
pub const MORE: u16 = 4;
pub const ROW: u16 = 100;

const ROWS: usize = 11;
/// From the popup's edge to the names: border, margins, 16px icon and gap.
const LABEL_X: f32 = 33.0;
const FOOTER: f32 = 24.0;
const CARD_W: f32 = 580.0;
const CARD_H: f32 = 380.0;

pub struct Comp {
    pub items: Vec<Completion>,
    pub shown: Vec<usize>,
    pub sel: usize,
    /// Char offset where the identifier being completed starts.
    pub start: usize,
    /// The server cut the list short: typing on asks again.
    pub incomplete: bool,
    /// The user moved the selection.
    pub moved: bool,
    /// Only live templates (Ctrl+J): all of them before a letter is typed.
    pub templates: bool,
    first: usize,
    width: f32,
    doc_scroll: f32,
    doc_h: f32,
    /// The selected item is shown since; its documentation waits.
    since: std::time::Instant,
}

impl Comp {
    pub fn new(items: Vec<Completion>, start: usize) -> Self {
        Self { items, shown: Vec::new(), sel: 0, start, incomplete: false, moved: false, templates: false, first: 0, width: 0.0, doc_scroll: 0.0, doc_h: 0.0, since: std::time::Instant::now() }
    }
}

/// An auto-import that arrives after its item was inserted.
struct Late {
    label: String,
    path: PathBuf,
    /// Only text before the insertion may change.
    limit: usize,
}

#[derive(Default)]
pub struct Assist {
    /// Where the pending request was made, and whether the user asked for it (Ctrl+Space).
    asked: Option<(PathBuf, usize, bool)>,
    late: Option<Late>,
    pub snippet: Option<(PathBuf, Session)>,
    /// The snippet is a live template (Enter goes on too), and which fields ask for completion.
    pub template: Option<Vec<bool>>,
    /// The laid-out card, kept while its text and width stay the same.
    card: Option<(String, f32, Rendered)>,
    problems: Vec<(String, f32, Rendered)>,
    pub card_scroll: f32,
    card_max: f32,
    card_at: (f32, f32),
    offered: Vec<&'static str>,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The icon of an LSP CompletionItemKind; keywords and plain words have none.
pub(super) fn icon(kind: u8) -> Option<Icon> {
    Some(match kind {
        2 => icons::N_METHOD,
        3 => icons::N_FUNCTION,
        4 => icons::N_CONSTRUCTOR,
        5 | 23 => icons::N_FIELD,
        6 | 18 => icons::N_VARIABLE,
        7 | 22 => icons::N_CLASS,
        8 => icons::N_INTERFACE,
        9 | 19 => icons::MODULE,
        10 => icons::N_PROPERTY,
        11 | 12 | 16 | 20 | 21 => icons::N_CONSTANT,
        13 => icons::N_ENUM,
        15 => super::templates::TEMPLATE,
        17 => icons::FT_TEXT,
        25 => icons::N_TYPE,
        _ => return super::panels::database::kind_icon(kind),
    })
}

/// Words of the document for files without a language server, like IDEA's word completion.
pub fn words(d: &Document, start: usize) -> Vec<Completion> {
    if d.rope.len_bytes() > 2 * 1024 * 1024 {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let (mut out, mut word, mut at) = (Vec::new(), String::new(), 0);
    for (i, c) in d.rope.chars().chain(std::iter::once(' ')).enumerate() {
        if is_ident(c) {
            if word.is_empty() {
                at = i;
            }
            word.push(c);
        } else if !word.is_empty() {
            let w = std::mem::take(&mut word);
            if at != start && w.chars().count() > 2 && !w.starts_with(|c: char| c.is_ascii_digit()) && out.len() < 4000 && seen.insert(w.clone()) {
                out.push(Completion { label: w.clone(), insert: w.clone(), filter: w.clone(), sort: w, kind: 1, ..Default::default() });
            }
        }
    }
    out
}

/// What accepting `item` changes, in chars of the document.
#[derive(Debug, PartialEq)]
pub struct Insertion {
    pub edits: Vec<(usize, usize, String)>,
    /// The snippet as inserted and where it starts after the edits.
    pub at: usize,
    pub expanded: snippet::Expanded,
    /// The caret is inside freshly inserted parentheses.
    pub call: bool,
}

pub fn insertion(d: &Document, item: &Completion, start: usize, replace: bool, parens: bool) -> Insertion {
    let caret = d.caret;
    let line = d.rope.char_to_line(caret);
    let from = item
        .edit_start
        .map(|(l, c)| lsp::from_lsp(&d.rope, l, c))
        .filter(|&p| p <= caret && d.rope.char_to_line(p) == line)
        .unwrap_or(start);
    let mut to = caret;
    if replace {
        while to < d.rope.len_chars() && is_ident(d.rope.char(to)) {
            to += 1;
        }
    }
    let text = d.line_text(line);
    let before: String = text.chars().take(from - d.rope.line_to_char(line)).collect();
    let indent: String = text.chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
    let mut expanded = if item.snippet {
        let sel = d.selected_text();
        let name = d.title();
        snippet::expand(&item.insert, &indent, &|v| match v {
            "TM_SELECTED_TEXT" => Some(sel.clone()),
            "TM_FILENAME" => Some(name.clone()),
            "TM_FILENAME_BASE" => Some(name.rsplit_once('.').map_or(name.as_str(), |n| n.0).to_owned()),
            _ => None,
        })
    } else {
        let text = item.insert.replace("\r\n", "\n");
        let n = text.chars().count();
        snippet::Expanded { text, stops: vec![vec![(n, n)]] }
    };
    // `()` after a function name, unless it is followed by one, is an import or a decorator.
    let next = (to < d.rope.len_chars()).then(|| d.rope.char(to));
    let lead = before.trim_start();
    let named_only = ["import ", "from ", "use ", "pub use ", "#include", "export {"].iter().any(|w| lead.starts_with(w)) || lead.starts_with('@');
    let mut call = false;
    if parens && !item.snippet && matches!(item.kind, 2..=4) && !item.insert.contains(['(', '[', '<', '{', ' ']) && !named_only
        && !next.is_some_and(|c| is_ident(c) || matches!(c, '(' | '"' | '\''))
    {
        let n = expanded.text.chars().count();
        expanded.text.push_str("()");
        let sig = if item.params.is_empty() { item.detail.trim_start_matches("def ").trim_start_matches(item.label.as_str()) } else { &item.params };
        let none = sig.trim_start().starts_with("()") || sig.trim_start().starts_with("(self)");
        let c = n + if none { 2 } else { 1 };
        expanded.stops = vec![vec![(c, c)]];
        call = !none;
    }
    let mut edits: Vec<(usize, usize, String)> = item
        .additional
        .iter()
        .map(|e| (lsp::from_lsp(&d.rope, e.start.0, e.start.1), lsp::from_lsp(&d.rope, e.end.0, e.end.1), e.text.replace("\r\n", "\n")))
        .filter(|e| e.0 <= e.1 && e.1 <= from)
        .collect();
    edits.sort_by_key(|e| (e.0, e.1));
    if edits.windows(2).any(|w| w[0].1 > w[1].0) {
        edits.clear();
    }
    let shift: isize = edits.iter().map(|e| e.2.chars().count() as isize - (e.1 - e.0) as isize).sum();
    let at = (from as isize + shift) as usize;
    // The same word typed at the other carets is completed there too.
    let typed = d.rope.slice(from..caret).to_string();
    let n = caret - from;
    edits.push((from, to, expanded.text.clone()));
    if d.anchor == caret {
        for c in &d.extra {
            if c.caret == c.anchor && c.caret >= n && d.rope.slice(c.caret - n..c.caret) == typed.as_str() {
                edits.push((c.caret - n, c.caret, expanded.text.clone()));
            }
        }
        edits.sort_by_key(|e| (e.0, e.1));
        if edits.windows(2).any(|w| w[0].1 > w[1].0) {
            edits.retain(|e| e.1 <= from || e.0 == from);
        }
    }
    let main = edits.iter().position(|e| e.0 == from && e.1 == to && e.2 == expanded.text).unwrap_or(0);
    let at = if main + 1 == edits.len() && d.extra.is_empty() { at } else { (from as isize + edits[..main].iter().map(|e| e.2.chars().count() as isize - (e.1 - e.0) as isize).sum::<isize>()) as usize };
    Insertion { edits, at, expanded, call }
}

/// Width of the longest line, for a card no wider than its text.
fn natural(app: &App, text: &str, max: f32) -> f32 {
    let mut code = false;
    let mut w: f32 = 0.0;
    for l in text.lines().take(60) {
        if l.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        w = w.max(app.gfx.measure(l, if code { Font::Code12 } else { Font::Ui13 }) + if code { 24.0 } else { 4.0 });
        if w >= max {
            return max;
        }
    }
    w
}

impl App {
    fn render_card(&self, text: &str, width: f32, markdown: bool) -> Rendered {
        let mut r = md::render(&self.gfx, text, width, markdown);
        // Signatures get the colours of the file they come from.
        if let Some(lang) = self.docs.get(self.active).map(|d| d.lang.clone()).filter(|_| markdown) {
            for b in r.blocks.iter_mut().filter(|b| b.kind == Kind::Code && b.text.len() < 20_000) {
                b.syntax = crate::model::highlight::utf16_spans(&lang, &b.text);
            }
        }
        r
    }

    // -------------------------------------------------------- suggestions

    /// Char offset where the identifier before the caret starts.
    pub(super) fn ident_start(&self) -> usize {
        let Some(od) = self.doc() else { return 0 };
        let mut p = od.doc.caret;
        while p > 0 && is_ident(od.doc.rope.char(p - 1)) {
            p -= 1;
        }
        p
    }

    /// Asks for suggestions: `explicit` for Ctrl+Space, otherwise while typing.
    pub fn complete(&mut self, trigger: Option<char>, explicit: bool) {
        self.lsp_sync();
        let start = self.ident_start();
        let Some(od) = self.docs.get(self.active).filter(|d| d.page.is_none()) else { return };
        let Some(path) = od.doc.path.clone() else { return };
        let server = lsp::language_id(&path).and_then(|l| self.ide.lsp.get_mut(l)).filter(|l| l.supports("completionProvider") != Some(false));
        if let Some(l) = server {
            self.ide.assist.asked = Some((path.clone(), start, explicit));
            l.completion(&path, &od.doc.rope, od.doc.caret, trigger);
            return;
        }
        if let Some(items) = super::panels::database::completions(self, start, trigger, explicit) {
            self.ide.assist.asked = Some((path.clone(), start, explicit && !items.is_empty()));
            return self.completion_answer(&path, items, false);
        }
        let prose = path.extension().and_then(|e| e.to_str()).is_none_or(|e| matches!(e, "txt" | "md" | "log"));
        if trigger.is_some_and(|c| c != '.') || (prose && !explicit) || (trigger.is_some() && !self.has_postfix()) {
            return;
        }
        // After a dot only the postfix templates fit.
        let items = if trigger.is_some() { Vec::new() } else { words(&od.doc, start) };
        self.ide.assist.asked = Some((path.clone(), start, explicit));
        self.completion_answer(&path, items, false);
    }

    pub fn request_completion(&mut self, trigger: Option<char>) {
        self.complete(trigger, trigger.is_none());
    }

    pub fn completion_answer(&mut self, path: &std::path::Path, items: Vec<Completion>, incomplete: bool) {
        let Some((p, start, explicit)) = self.ide.assist.asked.take() else { return };
        // The caret moved on to another word or file while the server was thinking.
        if p != path || self.focus != Focus::Editor || self.doc().and_then(|d| d.doc.path.as_deref()) != Some(path) || self.ident_start() != start {
            return;
        }
        let keep = self.ide.comp.as_ref().filter(|c| c.start == start && c.sel > 0).and_then(|c| c.items.get(*c.shown.get(c.sel)?)).map(|i| i.label.clone());
        let mut items = items;
        items.extend(self.template_items(start));
        self.ide.comp = Some(Comp { incomplete, ..Comp::new(items, start) });
        self.refilter_completion();
        match self.ide.comp.as_mut() {
            Some(c) => {
                if let Some(k) = keep.and_then(|l| c.shown.iter().position(|&i| c.items[i].label == l)) {
                    c.sel = k;
                }
                if explicit && c.shown.len() == 1 && c.items[c.shown[0]].template.is_empty() && crate::state::options().editor.completion.auto_insert_single {
                    self.accept_completion(false);
                } else {
                    self.mouse_hover = None;
                    self.ide.hover = None;
                    self.selected_changed();
                }
            }
            None if explicit => self.flash("No suggestions"),
            None => {}
        }
    }

    pub fn refilter_completion(&mut self) {
        let start = self.ident_start();
        let Some(od) = self.docs.get(self.active) else { return };
        let caret = od.doc.caret;
        let Some(c) = self.ide.comp.as_mut() else { return };
        if caret < c.start || start != c.start {
            self.ide.comp = None;
            return;
        }
        let prefix: String = od.doc.rope.slice(c.start..caret).to_string();
        c.shown = lsp::filter_completions(&c.items, &prefix);
        // Before the first letter the abbreviations would only bury the names.
        if prefix.is_empty() && !c.templates {
            c.shown.retain(|&i| !c.items[i].template.starts_with("live:"));
        }
        (c.sel, c.first, c.width, c.moved) = (0, 0, 0.0, false);
        // Nothing left to suggest: no match, or the only match is what is typed already.
        let done = matches!(c.shown[..], [i] if c.items[i].template.is_empty() && c.items[i].insert == prefix && c.items[i].additional.is_empty());
        if c.shown.is_empty() || done {
            self.ide.comp = None;
        } else {
            self.selected_changed();
        }
    }

    /// Fetches the selected suggestion's documentation and late edits.
    fn selected_changed(&mut self) {
        let Some(c) = self.ide.comp.as_mut() else { return };
        c.doc_scroll = 0.0;
        c.since = std::time::Instant::now();
        let Some(item) = c.shown.get(c.sel).map(|&i| &c.items[i]) else { return };
        let lang = self.docs.get(self.active).and_then(|d| lsp::language_id(d.doc.path.as_deref()?));
        if let Some(l) = lang.and_then(|l| self.ide.lsp.get_mut(l)) {
            l.resolve(item);
        }
    }

    pub fn resolved(&mut self, label: &str, item: Completion) {
        if let Some(late) = self.ide.assist.late.take_if(|l| l.label == label) {
            if let Some(od) = self.docs.iter_mut().find(|d| d.doc.path.as_ref() == Some(&late.path)) {
                let edits: Vec<_> = item
                    .additional
                    .iter()
                    .map(|e| (lsp::from_lsp(&od.doc.rope, e.start.0, e.start.1), lsp::from_lsp(&od.doc.rope, e.end.0, e.end.1), e.text.replace("\r\n", "\n")))
                    .filter(|e| e.0 <= e.1 && e.1 <= late.limit)
                    .collect();
                od.doc.replace_ranges(&edits);
            }
            self.rehighlight();
            self.lsp_sync();
            return;
        }
        let Some(c) = self.ide.comp.as_mut() else { return };
        if let Some(i) = c.shown.get(c.sel).copied().filter(|&i| c.items[i].label == label) {
            let old = &mut c.items[i];
            old.raw = serde_json::Value::Null;
            old.doc = item.doc;
            if !item.additional.is_empty() {
                old.additional = item.additional;
                old.detail = item.detail;
            }
        }
    }

    pub fn accept_completion(&mut self, replace: bool) {
        let Some(c) = self.ide.comp.take() else { return };
        let Some(&i) = c.shown.get(c.sel) else { return };
        let item = &c.items[i];
        if !item.template.is_empty() {
            self.accept_template(&item.template, c.start);
            return;
        }
        let parens = crate::state::options().editor.completion.insert_parentheses;
        let Some(od) = self.docs.get_mut(self.active) else { return };
        let ins = insertion(&od.doc, item, c.start, replace, parens);
        let extra = !od.doc.extra.is_empty() && ins.edits.len() > item.additional.len() + 1;
        let mark = od.doc.begin_group();
        let before = (od.doc.caret, od.doc.anchor);
        let extra_before = std::mem::take(&mut od.doc.extra);
        od.doc.replace_ranges(&ins.edits);
        let first = ins.expanded.stops[0].clone();
        od.doc.anchor = ins.at + first[0].0;
        od.doc.caret = ins.at + first[0].1;
        od.doc.goal_col = None;
        od.doc.extra = first[1..].iter().map(|&(a, b)| Caret { caret: ins.at + b, anchor: ins.at + a, goal: None }).collect();
        if extra {
            let mut shift = 0isize;
            for (a, b, t) in &ins.edits {
                let n = t.chars().count();
                let p = (*a as isize + shift) as usize;
                shift += n as isize - (b - a) as isize;
                if *t == ins.expanded.text && p != ins.at {
                    od.doc.extra.push(Caret::at(p + first[0].1));
                }
            }
        }
        od.doc.end_group(mark, before, extra_before);
        let path = od.doc.path.clone();
        self.ide.assist.template = None;
        self.ide.assist.snippet = if extra { None } else { path.clone().zip(Session::new(&ins.expanded, ins.at, od.doc.rope.len_chars())) };
        // tsserver and friends only compute the import once asked.
        if item.additional.is_empty() && !item.raw.is_null() && let Some(path) = path {
            if let Some(l) = lsp::language_id(&path).and_then(|l| self.ide.lsp.get_mut(l)) {
                self.ide.assist.late = Some(Late { label: item.label.clone(), path, limit: ins.at });
                l.resolve(item);
            }
        }
        self.rehighlight();
        self.mark_edit();
        self.ensure_caret_visible();
        self.after_edit();
        if item.kind == super::panels::database::SCHEMA_KIND {
            self.complete(Some('.'), false);
        }
        if ins.call && crate::state::options().editor.completion.parameter_info {
            self.parameter_info(Some('('));
        }
    }

    /// Keeps the snippet's fields in step with an edit; called after every change of the buffer.
    pub fn snippet_follow(&mut self) {
        let Some((path, s)) = self.ide.assist.snippet.as_mut() else { return };
        let ok = self.docs.get(self.active).is_some_and(|d| d.doc.path.as_ref() == Some(path) && s.follow(d.doc.caret, d.doc.rope.len_chars()));
        if !ok {
            self.ide.assist.snippet = None;
        }
    }

    /// Tab / Shift+Tab inside a snippet: to the next or previous field.
    pub fn snippet_step(&mut self, back: bool) -> bool {
        self.snippet_follow();
        let Some((_, s)) = self.ide.assist.snippet.as_mut() else { return false };
        let (ranges, done) = s.step(back);
        if done {
            self.ide.assist.snippet = None;
        }
        self.ide.comp = None;
        if let Some(od) = self.doc_mut() {
            (od.doc.anchor, od.doc.caret) = ranges[0];
            od.doc.extra = ranges[1..].iter().map(|&(a, b)| Caret { caret: b, anchor: a, goal: None }).collect();
        }
        self.ensure_caret_visible();
        self.template_field();
        true
    }

    /// Keys of the open list. `false` lets the editor have the key.
    /// "Insert selected suggestion by pressing space, dot…": true when the typed bracket is there already.
    pub(super) fn completion_commit(&mut self, ch: char) -> bool {
        let on = crate::state::options().editor.completion.insert_on_special_keys;
        if !matches!(ch, '.' | ',' | ';' | '=' | ' ' | ':' | '(') || !self.ide.comp.as_ref().is_some_and(|c| !c.shown.is_empty() && !c.templates && (c.moved || on)) { return false; }
        self.accept_completion(false);
        ch == '(' && self.doc().is_some_and(|d| {
            let (a, b) = d.doc.selection();
            let before = |p: usize| p > 0 && d.doc.rope.char(p - 1) == '(';
            before(a) || a == b && a > 1 && d.doc.rope.char(a - 1) == ')' && before(a - 1)
        })
    }

    pub fn completion_key(&mut self, key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        if key == VK_TAB && self.completion_tab() {
            return true;
        }
        let Some(c) = self.ide.comp.as_mut() else { return false };
        let n = c.shown.len().max(1);
        let sel = match key {
            VK_DOWN => (c.sel + 1) % n,
            VK_UP => (c.sel + n - 1) % n,
            VK_NEXT => (c.sel + ROWS - 1).min(n - 1),
            VK_PRIOR => c.sel.saturating_sub(ROWS - 1),
            VK_RETURN | VK_TAB => {
                self.accept_completion(key == VK_TAB);
                return true;
            }
            VK_ESCAPE => {
                self.ide.comp = None;
                return true;
            }
            VK_LEFT | VK_RIGHT | VK_HOME | VK_END => {
                self.ide.comp = None;
                return false;
            }
            _ => return false,
        };
        (c.sel, c.moved) = (sel, true);
        c.first = c.first.clamp(sel.saturating_sub(ROWS - 1), sel);
        self.selected_changed();
        true
    }

    /// Ctrl+Q in the list: its documentation panel on or off.
    pub fn toggle_completion_docs(&mut self) {
        let on = !crate::state::options().editor.completion.show_documentation;
        super::actions::gaps::set_global(self, "editor.completion.showDocumentation", on.into(), |o| o.editor.completion.show_documentation = on);
    }

    pub fn assist_wheel(&mut self, x: f32, y: f32, lines: f32) -> bool {
        match self.hit_at(x, y) {
            Some(Hit::Assist(DOCS)) => {
                if let Some(c) = self.ide.comp.as_mut() {
                    c.doc_scroll = (c.doc_scroll + lines * 20.0).clamp(0.0, c.doc_h);
                }
            }
            Some(Hit::Assist(i)) if i == LIST || i == SORT || i >= ROW => {
                if let Some(c) = self.ide.comp.as_mut() {
                    c.first = (c.first as f32 + lines).clamp(0.0, c.shown.len().saturating_sub(ROWS) as f32) as usize;
                }
            }
            Some(Hit::HoverPopup | Hit::Assist(_)) => {
                let a = &mut self.ide.assist;
                a.card_scroll = (a.card_scroll + lines * 20.0).clamp(0.0, a.card_max);
            }
            _ => return false,
        }
        true
    }

    pub fn assist_click(&mut self, i: u16, x: f32, y: f32) {
        match i {
            SORT => {
                let on = !crate::state::options().editor.completion.sort_alphabetically;
                super::actions::gaps::set_global(self, "editor.completion.sortAlphabetically", on.into(), |o| o.editor.completion.sort_alphabetically = on);
                self.refilter_completion();
            }
            super::intentions::BULB => self.request_code_actions(),
            FIX => self.apply_hover_fix(),
            MORE => {
                let Some(h) = self.mouse_hover.take() else { return };
                self.refactor.caret_xy = Some((x, y - self.gfx.line_h));
                self.set_hover_fixes(&h.path, h.fixes);
            }
            i if i >= ROW => {
                if let Some(c) = self.ide.comp.as_mut() {
                    c.sel = (c.first + (i - ROW) as usize).min(c.shown.len().saturating_sub(1));
                }
                self.accept_completion(false);
            }
            _ => {}
        }
    }

    fn set_hover_fixes(&mut self, path: &std::path::Path, fixes: Vec<CodeAction>) {
        if self.doc().and_then(|d| d.doc.path.as_deref()) == Some(path) {
            self.show_code_actions(fixes);
        }
    }

    /// Alt+Shift+Enter: the first quick fix of the problem card.
    pub fn apply_hover_fix(&mut self) {
        let Some(h) = self.mouse_hover.take() else { return };
        let Some(fix) = h.fixes.into_iter().next() else { return };
        let lang = lsp::language_id(&h.path).unwrap_or_default();
        self.refactor.actions = vec![(lang, fix)];
        self.run_code_action(0);
        self.rehighlight();
    }

    // ------------------------------------------------------------ painting

    /// The suggestion list, or the documentation card at the caret (Ctrl+Q).
    pub fn paint_assist(&mut self) {
        let body = self.editor_rect;
        let Some((cx, cy)) = self.refactor.caret_xy.filter(|_| body.w > 0.0 && self.popup.is_none() && self.dialog.is_none()) else { return };
        if self.ide.rename.is_some() {
            self.paint_rename_hint();
        } else if self.ide.comp.is_some() {
            self.paint_completion(cx, cy);
        } else if let Some(text) = self.ide.hover.clone() {
            self.paint_card(cx, cy, cy + self.gfx.line_h, &[], &[], &text);
        }
    }

    fn paint_completion(&mut self, cx: f32, cy: f32) {
        let t = self.theme;
        let Some(mut c) = self.ide.comp.take() else { return };
        let row_h = (self.gfx.line_h * 1.1).max(24.0).round();
        let n = c.shown.len().min(ROWS);
        c.first = c.first.min(c.shown.len() - n);
        let prefix = self.doc().map(|d| d.doc.rope.slice(c.start..d.doc.caret.max(c.start)).to_string()).unwrap_or_default();
        let opts = &crate::state::options().editor.completion;
        let tip = "Press ↵ to insert, ⇥ to replace";
        let sort_w = self.gfx.measure("Sort by name", Font::Ui12);
        let mut w = c.width.max(self.gfx.measure(tip, Font::Ui12) + sort_w + 40.0);
        for &i in &c.shown[c.first..c.first + n] {
            let it = &c.items[i];
            let d = if it.detail.is_empty() { 0.0 } else { self.gfx.measure(&it.detail, Font::Code).min(300.0) + 28.0 };
            w = w.max(LABEL_X + self.gfx.measure(&it.label, Font::Code) + self.gfx.measure(&it.params, Font::Code).min(320.0) + d + 16.0);
        }
        w = w.clamp(220.0, 720.0).min((self.width - 16.0).max(220.0));
        c.width = w;
        let h = n as f32 * row_h + 8.0 + FOOTER;
        // The names line up with the word being typed.
        let x = (cx - self.gfx.measure(&prefix, Font::Code) - LABEL_X).min(self.width - w - 8.0).max(4.0);
        let below = cy + self.gfx.line_h + 2.0;
        let y = if below + h > self.height - 26.0 && cy - h - 2.0 > 0.0 { cy - h - 2.0 } else { below };
        let r = R::new(x, y, w, h);
        self.surface(r);
        self.hit(r, Hit::Assist(LIST));
        for k in 0..n {
            let index = c.first + k;
            let it = &c.items[c.shown[index]];
            let rr = R::new(x + 5.0, y + 4.0 + k as f32 * row_h, w - 10.0, row_h);
            let hit = Hit::Assist(ROW + k as u16);
            if index == c.sel {
                self.gfx.fill_round(rr, 4.0, t.tree_selected);
            } else if self.is_hover(hit) {
                self.gfx.fill_round(rr, 4.0, t.tree_hover);
            }
            if let Some(ic) = icon(it.kind) {
                self.gfx.icon(ic, t.dark, x + 11.0, rr.y + (row_h - 16.0) / 2.0, 16.0);
            }
            let detail_w = if it.detail.is_empty() { 0.0 } else { self.gfx.measure(&it.detail, Font::Code).min(300.0) };
            let left = x + LABEL_X;
            let room = (rr.r() - 8.0 - detail_w - 12.0 - left).max(40.0);
            self.gfx.clip(R::new(left, rr.y, room, row_h));
            let utf: Vec<u16> = it.label.encode_utf16().collect();
            if let Some(l) = self.gfx.layout(&utf, Font::Code, row_h) {
                let range = |startPosition, length| DWRITE_TEXT_RANGE { startPosition, length };
                if it.kind == 14 {
                    unsafe { let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range(0, utf.len() as u32)); }
                }
                for m in super::search::match_marks(&it.label, &prefix).unwrap_or_default() {
                    let at: usize = it.label.chars().take(m).map(char::len_utf16).sum();
                    unsafe { let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range(at as u32, 1)); }
                    self.gfx.color_range(&l, at as u32, 1, t.link);
                }
                self.gfx.draw_layout(&l, left, rr.y, if it.deprecated { t.fg_muted } else { t.fg_editor });
            }
            let lw = self.gfx.measure(&it.label, Font::Code);
            if it.deprecated {
                self.gfx.fill(R::new(left, rr.y + row_h / 2.0, lw, 1.0), t.fg_muted);
            }
            if !it.params.is_empty() {
                self.gfx.text(&it.params, R::new(left + lw, rr.y, (room - lw).max(0.0), row_h), Font::Code, t.fg_muted, Align::Left);
            }
            self.gfx.unclip();
            if detail_w > 0.0 {
                self.gfx.text(&it.detail, R::new(rr.r() - 8.0 - detail_w, rr.y, detail_w + 1.0, row_h), Font::Code, t.fg_muted, Align::Left);
            }
            self.hit(rr, hit);
        }
        if c.shown.len() > n {
            let track = R::new(x, y + 4.0, w - 1.0, n as f32 * row_h);
            self.ui_vscroll(track, c.shown.len() as f32 * row_h, c.first as f32 * row_h, None);
        }
        let fy = r.b() - FOOTER;
        self.gfx.fill(R::new(x, fy, w, 1.0), t.border_popup);
        self.gfx.text(tip, R::new(x + 12.0, fy, w - sort_w - 36.0, FOOTER), Font::Ui12, t.fg_muted, Align::Left);
        let sr = R::new(r.r() - sort_w - 10.0, fy, sort_w + 2.0, FOOTER);
        let color = if opts.sort_alphabetically { t.link } else if self.is_hover(Hit::Assist(SORT)) { t.fg } else { t.fg_muted };
        self.gfx.text("Sort by name", sr, Font::Ui12, color, Align::Left);
        self.hit(sr, Hit::Assist(SORT));
        let wait = if opts.show_documentation { (opts.documentation_delay as f32 - c.since.elapsed().as_secs_f32() * 1000.0).max(0.0) } else { 0.0 };
        if wait > 0.0 && !cfg!(test) { self.later(super::later::DOCS, wait as u32 + 1); }
        if opts.show_documentation && (wait <= 0.0 || cfg!(test)) && let Some(doc) = c.shown.get(c.sel).map(|&i| c.items[i].doc.clone()).filter(|d| !d.trim().is_empty()) {
            let right = self.width - r.r() - 14.0;
            let (dw, left) = if right >= 220.0 || right >= r.x { (right.clamp(120.0, 440.0), false) } else { ((r.x - 14.0).min(440.0), true) };
            let inner = natural(self, &doc, dw - 24.0).max(196.0f32.min(dw - 24.0));
            if !matches!(&self.ide.assist.card, Some((s, cw, _)) if *s == doc && *cw == inner) {
                self.ide.assist.card = Some((doc.clone(), inner, self.render_card(&doc, inner, true)));
            }
            if let Some((_, _, rendered)) = self.ide.assist.card.take() {
                let dh = (rendered.h + 18.0).min(320.0).min(self.height - 40.0);
                let dr = R::new(if left { r.x - 6.0 - inner - 24.0 } else { r.r() + 6.0 }, r.y.min(self.height - 30.0 - dh).max(4.0), inner + 24.0, dh);
                c.doc_h = (rendered.h + 18.0 - dh).max(0.0);
                c.doc_scroll = c.doc_scroll.min(c.doc_h);
                self.surface(dr);
                self.gfx.clip(R::new(dr.x, dr.y + 1.0, dr.w, dr.h - 2.0));
                md::paint(&self.gfx, &rendered, dr.x + 12.0, dr.y + 9.0 - c.doc_scroll, inner, t.fg_strong, &t);
                self.gfx.unclip();
                self.ui_vscroll(dr, rendered.h + 18.0, c.doc_scroll, None);
                self.hit(dr, Hit::Assist(DOCS));
                self.ide.assist.card = Some((doc, inner, rendered));
            }
        }
        self.ide.comp = Some(c);
    }

    pub(super) fn surface(&self, r: R) {
        for i in 1..=4 {
            let s = i as f32 * 2.0;
            self.gfx.fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 2.0, r.w + s, r.h + s), 8.0 + s / 2.0, 0x00000010);
        }
        self.gfx.fill_round(r, 8.0, self.theme.popup);
        self.gfx.stroke_round(r, 8.0, self.theme.border_popup, 1.0);
    }

    /// The hover card: problems with their fixes, then documentation. Opens under `bottom`, or
    /// above `top` when there is no room.
    pub fn paint_card(&mut self, x: f32, top: f32, bottom: f32, diags: &[Diag], fixes: &[CodeAction], text: &str) -> R {
        let t = self.theme;
        let max = CARD_W.min(self.width - 24.0) - 28.0;
        let mut inner = natural(self, text, max);
        for d in diags {
            inner = inner.max((natural(self, &d.message, max) + 24.0).min(max));
        }
        if let Some(f) = fixes.first() {
            inner = inner.max((self.gfx.measure(&f.title, Font::Ui13) + 270.0).min(max));
        }
        let inner = inner.max(120.0).ceil();
        if !matches!(&self.ide.assist.card, Some((s, w, _)) if s == text && *w == inner) {
            self.ide.assist.card = Some((text.to_owned(), inner, self.render_card(text, inner, true)));
            self.ide.assist.card_scroll = 0.0;
        }
        let same = self.ide.assist.problems.len() == diags.len() && self.ide.assist.problems.iter().zip(diags).all(|(p, d)| p.0 == d.message && p.1 == inner);
        if !same {
            self.ide.assist.problems = diags.iter().map(|d| (d.message.clone(), inner, self.render_card(&d.message, inner - 24.0, false))).collect();
        }
        let has_text = !text.trim().is_empty();
        let problems = std::mem::take(&mut self.ide.assist.problems);
        let by = crate::state::options().editor.code_editing.show_diagnostic_source_on_hover;
        let origin_of = |d: &Diag| if by { d.origin() } else { String::new() };
        let mut full = 0.0;
        for (p, d) in problems.iter().zip(diags) {
            full += p.2.h + 4.0 + if origin_of(d).is_empty() { 0.0 } else { 18.0 } + 8.0;
        }
        if !diags.is_empty() && !fixes.is_empty() {
            full += 22.0;
        }
        let doc_h = self.ide.assist.card.as_ref().filter(|_| has_text).map_or(0.0, |c| c.2.h);
        if !diags.is_empty() && has_text {
            full += 10.0;
        }
        full += doc_h + 20.0;
        let below = self.height - 28.0 - bottom;
        let up = below < full.min(CARD_H) && top > below;
        let h = full.min(CARD_H).min(if up { top - 6.0 } else { below - 4.0 }).max(28.0);
        let r = R::new((x - 14.0).min(self.width - inner - 36.0).max(4.0), if up { top - h - 2.0 } else { bottom + 2.0 }, inner + 28.0, h);
        self.ide.assist.card_max = (full - h).max(0.0);
        let scroll = self.ide.assist.card_scroll.min(self.ide.assist.card_max);
        self.surface(r);
        self.hit(r, Hit::HoverPopup);
        self.gfx.clip(R::new(r.x, r.y + 1.0, r.w, r.h - 2.0));
        let (lx, mut y) = (r.x + 14.0, r.y + 10.0 - scroll);
        let mut card_at = None;
        for (p, d) in problems.iter().zip(diags) {
            let ic = match d.severity {
                1 => icons::ERROR,
                2 => icons::WARNING,
                _ => icons::INFO,
            };
            self.gfx.icon(ic, t.dark, lx, y + 1.0, 16.0);
            md::paint(&self.gfx, &p.2, lx + 24.0, y, inner - 24.0, t.fg_strong, &t);
            y += p.2.h + 4.0;
            let origin = origin_of(d);
            if !origin.is_empty() {
                self.gfx.text(&origin, R::new(lx + 24.0, y, inner - 24.0, 16.0), Font::Ui12, t.fg_muted, Align::Left);
                y += 18.0;
            }
            y += 8.0;
        }
        if !diags.is_empty() && let Some(fix) = fixes.first() {
            let mut fx = lx + 24.0;
            let room = r.r() - 14.0;
            for (label, key, id) in [(fix.title.as_str(), "Alt+Shift+Enter", FIX), ("More actions…", "", MORE)] {
                let key = &super::settings::shortcut_text(key);
                let w = self.gfx.measure(label, Font::Ui13).min(room - fx);
                let lr = R::new(fx, y - 2.0, w, 20.0);
                self.gfx.text(label, lr, Font::Ui13, t.link, Align::Left);
                if self.is_hover(Hit::Assist(id)) {
                    self.gfx.fill(R::new(lr.x, lr.b() - 2.0, w, 1.0), t.link);
                }
                if lr.y >= r.y && lr.b() <= r.b() {
                    self.hit(lr, Hit::Assist(id));
                }
                self.gfx.text(key, R::new(lr.r() + 6.0, lr.y, 130.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
                fx = lr.r() + 6.0 + self.gfx.measure(key, Font::Ui12) + 16.0;
            }
            y += 22.0;
        }
        if has_text {
            if !diags.is_empty() {
                self.gfx.fill(R::new(r.x + 1.0, y, r.w - 2.0, 1.0), t.border_popup);
                y += 10.0;
            }
            if let Some((_, _, rendered)) = &self.ide.assist.card {
                md::paint(&self.gfx, rendered, lx, y, inner, t.fg_strong, &t);
                card_at = Some((lx, y));
            }
        }
        self.gfx.unclip();
        self.ui_vscroll(r, full, scroll, None);
        self.ide.assist.problems = problems;
        self.ide.assist.card_at = card_at.unwrap_or_default();
        r
    }

    /// A link in the documentation card under the pointer.
    pub fn card_link(&self, x: f32, y: f32) -> Option<String> {
        let (_, _, r) = self.ide.assist.card.as_ref()?;
        md::link_at(r, self.ide.assist.card_at.0, self.ide.assist.card_at.1, x, y).filter(|u| u.starts_with("https://") || u.starts_with("http://") || u.starts_with("commit:"))
    }

    // ---------------------------------------------------- language servers

    /// No server for `lang`: offer the managed one, once per language and session.
    pub fn offer_server(&mut self, lang: &'static str) {
        let Some((tool, name)) = lsp::installable(lang) else { return };
        if servers::busy(tool) || !servers::enabled(tool) || self.ide.assist.offered.contains(&tool) || crate::state::get(&format!("lsp.skip.{tool}")).as_deref() == Some("1") {
            return;
        }
        self.ide.assist.offered.push(tool);
        self.notice(
            format!("{name} code assistance is not installed"),
            format!("Osiris needs {tool} for {name} suggestions, documentation and error checking.\nIt runs as its own process and stays in Osiris's tools folder."),
            1,
            vec![("Install".into(), Action::InstallServer(lang, true)), ("Don't show again".into(), Action::InstallServer(lang, false))],
        );
    }

    pub fn install_server(&mut self, lang: &'static str, yes: bool) {
        let Some((tool, _)) = lsp::installable(lang) else { return };
        if yes {
            self.tool_job(tool, false);
        } else {
            crate::state::set(&format!("lsp.skip.{tool}"), "1");
        }
    }

    /// Installs, reinstalls or removes a language server or debugger in the background.
    pub fn tool_job(&mut self, tool: &'static str, remove: bool) {
        if servers::busy(tool) {
            return;
        }
        // A removed server is not offered again; Settings still has it.
        crate::state::set(&format!("lsp.skip.{tool}"), if remove { "1" } else { "" });
        let stopped = self.stop_server(tool);
        servers::start(tool, remove, stopped, self.notify());
        self.flash(if remove { format!("Uninstalling {tool}…") } else { format!("Installing {tool}…") });
    }

    /// Stops the running copies of a server and takes its problems out of the editor.
    pub fn stop_server(&mut self, server: &str) -> bool {
        let langs: Vec<&'static str> = self.ide.lsp.iter().filter(|(_, l)| l.name == server).map(|(k, _)| *k).collect();
        for lang in &langs {
            self.ide.lsp.remove(lang);
            self.ide.diags.retain(|p, _| lsp::language_id(p) != Some(lang));
        }
        self.ide.comp = None;
        self.mouse_hover = None;
        !langs.is_empty()
    }

    /// After a change in Settings › Language Servers: every file gets the server it should have.
    pub fn restart_servers(&mut self) {
        self.ide.lsp.clear();
        self.ide.lsp_failed.clear();
        self.ide.diags.clear();
        self.lsp_sync();
    }

    pub fn poll_servers(&mut self) {
        for d in servers::take_done() {
            // A debugger is not a language's server: `None`.
            let lang = servers::LANGUAGES.iter().find(|l| l.servers().iter().any(|s| s.0 == d.tool));
            let manage = vec![("Language Servers…".to_owned(), Action::Settings(Some("Language Servers".into())))];
            match (d.result, lang) {
                _ if d.cancelled => self.flash(format!("Installing {} was cancelled", d.tool)),
                (Err(e), _) => {
                    let verb = if d.removed { "uninstall" } else { "install" };
                    self.notice(format!("Could not {verb} {}", d.tool), e, 2, manage);
                }
                (Ok(()), _) if d.removed => self.notice(format!("{} was uninstalled", d.tool), "You can install it again in Settings.", 0, manage),
                (Ok(()), Some(l)) => {
                    // The offer it answers has nothing left to click.
                    for n in &mut self.notices {
                        if n.actions.iter().any(|(_, a)| matches!(a, Action::InstallServer(id, _) if l.ids.contains(id))) {
                            n.actions.clear();
                        }
                    }
                    self.notice(format!("{} code assistance is ready", l.name), super::settings::shortcut_text("Suggestions appear as you type. Ctrl+Space opens them, Ctrl+Q shows documentation."), 0, manage);
                }
                (Ok(()), None) => self.notice(format!("{} installed", d.tool), "Ready for debugging.", 0, manage),
            }
            self.ide.lsp_failed.clear();
            self.lsp_sync();
        }
    }
}

#[cfg(test)]
#[path = "assist_tests.rs"]
mod tests;
