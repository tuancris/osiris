//! Live templates and postfix completion in the editor: entries of the completion popup, Tab
//! expansion, Insert Live Template (Ctrl+J), Surround With (Ctrl+Alt+T, Ctrl+Alt+J) and Save as
//! Live Template. The templates themselves are in `model::templates`.

use super::app::{App, Focus};
use super::assist::Comp;
use super::chooser::{Chooser, Item};
use crate::icons::Icon;
use crate::model::editor::{Caret, Document};
use crate::model::lsp::Completion;
use crate::model::snippet::Session;
use crate::model::templates::{self as model, Candidate, Env, LiveTemplate, Postfix, Surrounder, Variable};
use ide_language::SyntaxHighlightKind as K;

pub const TEMPLATE: Icon = crate::icons::icon!("expui/nodes/template");
pub const PAGE: &str = "Live Templates";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Literal {
    No,
    Comment,
    Text,
}

/// What goes where when a template expands.
struct Insert<'a> {
    from: usize,
    to: usize,
    body: &'a str,
    variables: &'a [Variable],
    fixed: &'a [(&'a str, String)],
    selection: &'a str,
    selection_indent: &'a str,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Name of the class or function around `line`: the nearest line above with less indentation
/// that declares one.
fn enclosing(d: &Document, line: usize, class: bool) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<[regex::Regex; 2]> = OnceLock::new();
    let re = &RE.get_or_init(|| {
        [
            regex::Regex::new(r"\b(?:def|fn|func|fun|function)\s+(\w+)|^\s*(?:[\w<>\[\],.]+\s+)+(\w+)\s*\([^;]*\)\s*(?:throws [\w., ]+)?\{?\s*$").unwrap(),
            regex::Regex::new(r"\b(?:class|struct|interface|enum|trait|impl|object|record)\s+(\w+)").unwrap(),
        ]
    })[class as usize];
    let lead = |s: &str| s.len() - s.trim_start().len();
    let mut depth = usize::MAX;
    for l in (0..line).rev().take(4000) {
        let s = d.line_text(l);
        if s.trim().is_empty() || lead(&s) >= depth {
            continue;
        }
        if let Some(c) = re.captures(&s) {
            return c.iter().skip(1).flatten().next().map(|m| m.as_str().to_owned()).unwrap_or_default();
        }
        depth = lead(&s);
        if depth == 0 && !matches!(s.trim(), "{" | ")" | "):" | ") {") {
            break;
        }
    }
    String::new()
}

impl App {
    fn template_lang(&self) -> Option<String> {
        self.doc().filter(|d| d.page.is_none()).map(|d| d.lang.0.clone())
    }

    /// Whether `pos` is inside a comment or a string.
    pub(super) fn literal_at(&mut self, pos: usize) -> Literal {
        if self.doc().is_some_and(|d| d.doc.rope.len_bytes() < 256 * 1024) {
            self.rehighlight();
        }
        let Some(od) = self.doc() else { return Literal::No };
        let line = od.doc.rope.char_to_line(pos.min(od.doc.rope.len_chars()));
        let col = (pos - od.doc.rope.line_to_char(line)) as u32;
        let len = od.doc.line_len(line) as u32;
        let Some(spans) = od.hl.lines.get(line) else { return Literal::No };
        let mut text = Literal::No;
        for s in spans.iter().filter(|s| s.start <= col && col <= s.end) {
            match s.kind {
                K::Comment | K::DocComment | K::DocTag if s.start < col => return Literal::Comment,
                // At the closing quote's right side the caret is out, except in an open string.
                K::String | K::StringSpecial | K::Escape | K::Regexp if s.start < col && (col < s.end || s.end == len && !closed(od, line, s.start, col)) => text = Literal::Text,
                _ => {}
            }
        }
        text
    }

    /// The template contexts of the file besides its language.
    fn template_contexts(&self) -> Vec<String> {
        let Some(od) = self.doc() else { return Vec::new() };
        let ext = od.doc.path.as_deref().and_then(|p| p.extension()?.to_str()).unwrap_or_default();
        let mut out: Vec<&str> = Vec::new();
        match od.lang.0.as_str() {
            "sql" => {
                let line = od.doc.line_text(od.doc.line_col(od.doc.caret).0);
                out.extend(["sql-code", if line.split_whitespace().count() <= 1 { "sql-statement" } else { "sql-query" }]);
            }
            "csharp" if self.project.as_ref().is_some_and(|p| p.join("ProjectSettings/ProjectVersion.txt").exists()) => out.push("unity-csharp"),
            _ => {}
        }
        match ext {
            "asmdef" => out.push("unity-asmdef"),
            "asmref" => out.push("unity-asmref"),
            _ => {}
        }
        out.into_iter().map(str::to_owned).collect()
    }

    fn live_here(&mut self, pos: usize) -> Vec<LiveTemplate> {
        let Some(lang) = self.template_lang() else { return Vec::new() };
        let literal = self.literal_at(pos) != Literal::No;
        model::store().live_for(&lang, &self.template_contexts(), literal)
    }

    /// The postfix templates that fit the expression before the caret.
    fn postfix_here(&mut self) -> Option<(model::Target, Vec<Postfix>)> {
        let lang = self.template_lang()?;
        let all = model::store().postfix_for(&lang);
        if all.is_empty() {
            return None;
        }
        let od = self.doc()?;
        let t = model::target(&od.doc.rope, od.doc.caret, &lang)?;
        if self.literal_at(t.dot) == Literal::Comment || self.literal_at(t.dot + 1) != Literal::No {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let fit: Vec<_> = all.into_iter().filter(|p| !t.candidates_for(p).is_empty() && seen.insert(p.key.clone())).collect();
        (!fit.is_empty()).then_some((t, fit))
    }

    pub(super) fn has_postfix(&self) -> bool {
        self.template_lang().is_some_and(|l| !model::store().postfix_for(&l).is_empty()) && model::store().postfix.show_in_completion
    }

    /// Entries for the completion list whose name starts at `start`, after everything the
    /// language server ranks the same.
    pub(super) fn template_items(&mut self, start: usize) -> Vec<Completion> {
        let store = model::store();
        let dotted = self.doc().is_some_and(|d| start > 0 && start <= d.doc.rope.len_chars() && d.doc.rope.char(start - 1) == '.');
        let entry = |spec: String, name: &str, about: &str| Completion { label: name.into(), filter: name.into(), detail: about.into(), kind: 15, sort: format!("\u{10ffff}{name}"), template: spec, ..Default::default() };
        if dotted {
            if !store.postfix.show_in_completion {
                return Vec::new();
            }
            return self.postfix_here().map(|(_, l)| l.iter().map(|p| entry(format!("postfix:{}", p.id), &p.key, &p.description)).collect()).unwrap_or_default();
        }
        if !store.live.show_in_completion {
            return Vec::new();
        }
        self.live_here(start).iter().map(|t| entry(format!("live:{}", t.id), &t.abbrev, &t.description)).collect()
    }

    /// Accepts a template of the completion list.
    pub(super) fn accept_template(&mut self, spec: &str, start: usize) {
        let caret = self.doc().map_or(0, |d| d.doc.caret);
        if let Some(id) = spec.strip_prefix("live:") {
            if let Some(t) = model::store().templates().into_iter().find(|t| t.id == id) {
                self.expand_live(&t, start.min(caret), caret);
            }
        } else if let Some(id) = spec.strip_prefix("postfix:")
            && let Some((target, all)) = self.postfix_here()
            && let Some(p) = all.into_iter().find(|p| p.id == id)
        {
            self.expand_postfix(target, p);
        }
    }

    /// Tab: the abbreviation or postfix key before the caret. `false` when there is none.
    pub(super) fn template_tab(&mut self) -> bool {
        let store = model::store();
        let Some(od) = self.doc().filter(|d| d.page.is_none() && d.doc.extra.is_empty() && !d.doc.has_selection()) else { return false };
        let caret = od.doc.caret;
        if store.postfix.expand_with_tab && let Some((t, all)) = self.postfix_here()
            && let Some(p) = all.into_iter().find(|p| p.key == t.key)
        {
            self.expand_postfix(t, p);
            return true;
        }
        if !store.live.expand_with_tab {
            return false;
        }
        let Some(od) = self.doc() else { return false };
        let line = od.doc.rope.char_to_line(caret);
        let before: String = od.doc.rope.slice(od.doc.rope.line_to_char(line)..caret).to_string();
        if before.trim().is_empty() {
            return false;
        }
        let fits = |t: &LiveTemplate| {
            before.strip_suffix(t.abbrev.as_str()).is_some_and(|rest| {
                let prev = rest.chars().next_back();
                !t.abbrev.starts_with(is_word) || !prev.is_some_and(|c| is_word(c) || matches!(c, '.' | '@' | '$'))
            })
        };
        let mut found: Vec<_> = model::store().templates().into_iter().filter(|t| fits(t)).collect();
        if found.is_empty() {
            return false;
        }
        let here = self.live_here(caret);
        found.retain(|t| here.iter().any(|h| h.id == t.id));
        let longest = found.iter().map(|t| t.abbrev.chars().count()).max().unwrap_or(0);
        found.retain(|t| t.abbrev.chars().count() == longest);
        match found.len() {
            0 => return false,
            1 => self.expand_live(&found[0], caret - longest, caret),
            _ => {
                let items = found.iter().map(|t| Item { icon: Some(TEMPLATE), detail: t.description.clone(), ..Item::new(t.abbrev.clone()) }).collect();
                Chooser::new("Choose Template", items, move |app, i| app.expand_live(&found[i], caret - longest, caret)).open(self);
            }
        }
        true
    }

    /// The list is open on an exact abbreviation the user has not navigated away from: Tab
    /// expands it even when the server ranks something else first.
    pub(super) fn completion_tab(&mut self) -> bool {
        if self.ide.comp.as_ref().is_none_or(|c| c.moved || c.shown.get(c.sel).is_some_and(|&i| !c.items[i].template.is_empty())) {
            return false;
        }
        let comp = self.ide.comp.take();
        if self.template_tab() {
            return true;
        }
        self.ide.comp = comp;
        false
    }

    pub(super) fn expand_live(&mut self, t: &LiveTemplate, from: usize, to: usize) {
        let sel = self.doc().filter(|d| d.doc.has_selection()).map(|d| (d.doc.selection(), d.doc.selected_text()));
        let ((from, to), text) = sel.unwrap_or(((from, to), String::new()));
        let indent = self.line_indent(from);
        self.insert_template(Insert { from, to, body: &t.body, variables: &t.variables, fixed: &[], selection: &text, selection_indent: &indent });
    }

    fn expand_postfix(&mut self, target: model::Target, p: Postfix) {
        let Some(lang) = self.template_lang() else { return };
        let to = target.dot + 1 + target.key.chars().count();
        let mut found = target.candidates_for(&p);
        let go = move |app: &mut App, c: &Candidate| {
            let indent = app.line_indent(c.from);
            let mut expr = model::dedent(&c.text, &indent).join("\n");
            if p.wrap_compound && model::compound(&expr) {
                expr = format!("({expr})");
            }
            let fixed = [("EXPR", expr.clone())];
            // The name of a new variable comes from the expression.
            let vars: Vec<Variable> = p
                .variables
                .iter()
                .cloned()
                .map(|mut v| {
                    if v.expression.contains("suggestVariableName") {
                        let name = model::suggest_name(&expr, &lang);
                        v.expression = if name.is_empty() { String::new() } else { format!("\"{name}\"") };
                    }
                    v
                })
                .collect();
            let c_to = to.min(app.doc().map_or(to, |d| d.doc.rope.len_chars()));
            app.insert_template(Insert { from: c.from, to: c_to, body: &p.body, variables: &vars, fixed: &fixed, selection: "", selection_indent: "" });
        };
        match found.len() {
            0 => {}
            1 => go(self, &found.remove(0)),
            _ => {
                let items = found.iter().map(|c| Item::new(c.text.split_whitespace().collect::<Vec<_>>().join(" "))).collect();
                Chooser::new("Expressions", items, move |app, i| go(app, &found[i])).open(self);
            }
        }
    }

    fn line_indent(&self, pos: usize) -> String {
        self.doc().map(|d| d.doc.line_text(d.doc.rope.char_to_line(pos.min(d.doc.rope.len_chars()))).chars().take_while(|c| matches!(c, ' ' | '\t')).collect()).unwrap_or_default()
    }

    fn insert_template(&mut self, i: Insert) {
        let indent = self.line_indent(i.from);
        let clip = if i.body.contains('$') && i.variables.iter().any(|v| v.expression.contains("clipboard(")) { super::sys::clipboard_get(self.hwnd).unwrap_or_default() } else { String::new() };
        let commented = self.literal_at(i.from) == Literal::Comment;
        let Some(od) = self.docs.get_mut(self.active) else { return };
        let line = od.doc.rope.char_to_line(i.from);
        let path = od.doc.path.clone();
        let file = od.doc.title();
        let stem = file.rsplit_once('.').filter(|s| !s.0.is_empty()).map_or(file.clone(), |s| s.0.to_owned());
        let prefix = od.comment.trim().to_owned();
        let (enter, unit) = ({
            let d = &od.doc;
            (enclosing(d, line, true), enclosing(d, line, false))
        }, od.doc.indent.clone());
        let f = |name: &str| -> Option<String> {
            Some(match name {
                "className" => enter.0.clone(),
                "methodName" | "functionName" => enter.1.clone(),
                "fileName" => file.clone(),
                "fileNameWithoutExtension" => stem.clone(),
                "filePath" => path.as_ref().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default(),
                "lineNumber" => (line + 1).to_string(),
                "user" => std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default(),
                "clipboard" => clip.clone(),
                "expressionText" => i.fixed.first().map(|f| f.1.clone()).unwrap_or_default(),
                "commentStart" if commented => String::new(),
                "commentStart" => match prefix.as_str() {
                    "" => "// ".into(),
                    p => format!("{p} "),
                },
                "commentEnd" => match prefix.as_str() {
                    "<!--" if !commented => " -->".into(),
                    "/*" if !commented => " */".into(),
                    _ => String::new(),
                },
                "lineCommentStart" => prefix.clone(),
                _ => return None,
            })
        };
        let env = Env { functions: &f, selection: i.selection, selection_indent: i.selection_indent, fixed: i.fixed, indent: &indent, unit: &unit };
        let (expanded, completing) = model::expand(i.body, i.variables, &env);
        let mark = od.doc.begin_group();
        let before = (od.doc.caret, od.doc.anchor);
        let extra_before = std::mem::take(&mut od.doc.extra);
        od.doc.replace_ranges(&[(i.from, i.to, expanded.text.clone())]);
        let first = expanded.stops[0].clone();
        od.doc.anchor = i.from + first[0].0;
        od.doc.caret = i.from + first[0].1;
        od.doc.goal_col = None;
        od.doc.extra = first[1..].iter().map(|&(a, b)| Caret { caret: i.from + b, anchor: i.from + a, goal: None }).collect();
        od.doc.end_group(mark, before, extra_before);
        let session = path.zip(Session::new(&expanded, i.from, od.doc.rope.len_chars()));
        self.ide.comp = None;
        self.ide.assist.template = session.is_some().then_some(completing);
        self.ide.assist.snippet = session;
        self.focus = Focus::Editor;
        self.rehighlight();
        self.mark_edit();
        self.ensure_caret_visible();
        self.after_edit();
        self.template_field();
    }

    /// The caret entered a field: one that asks for completion opens the list.
    pub(super) fn template_field(&mut self) {
        let a = &self.ide.assist;
        let ask = a.snippet.as_ref().zip(a.template.as_ref()).is_some_and(|((_, s), c)| c.get(s.current) == Some(&true));
        if ask {
            self.complete(None, false);
        }
    }

    /// Ctrl+J: the templates of this place, filtered by the word before the caret.
    pub fn insert_live_template(&mut self) {
        let Some(od) = self.doc().filter(|d| d.page.is_none()) else { return };
        if od.doc.has_selection() {
            self.surround_with(true);
            return;
        }
        let caret = od.doc.caret;
        let start = self.ident_start();
        let mut items: Vec<Completion> = self.live_here(caret).iter().map(|t| Completion { label: t.abbrev.clone(), filter: t.abbrev.clone(), detail: t.description.clone(), kind: 15, sort: t.abbrev.clone(), template: format!("live:{}", t.id), ..Default::default() }).collect();
        items.sort_by(|a, b| a.label.cmp(&b.label));
        if items.is_empty() {
            self.flash("No live templates for this context");
            return;
        }
        let mut c = Comp::new(items, start);
        c.templates = true;
        self.ide.comp = Some(c);
        self.refilter_completion();
        if self.ide.comp.is_none() {
            // The word before the caret begins no template: offer all of them after it.
            let items: Vec<Completion> = self.live_here(caret).iter().map(|t| Completion { label: t.abbrev.clone(), filter: t.abbrev.clone(), detail: t.description.clone(), kind: 15, sort: t.abbrev.clone(), template: format!("live:{}", t.id), ..Default::default() }).collect();
            let list = items.iter().map(|t| Item { icon: Some(TEMPLATE), detail: t.detail.clone(), ..Item::new(t.label.clone()) }).collect();
            Chooser::new("Live Templates", list, move |app, i| {
                if let Some(t) = model::store().templates().into_iter().find(|t| items[i].template.ends_with(&format!(":{}", t.id))) {
                    app.expand_live(&t, caret, caret);
                }
            })
            .open(self);
        }
    }

    /// The text Surround With wraps: the selection without its outer blanks, or the statement at
    /// the caret. The flags say whether it covers whole lines, or only part of one.
    fn surround_range(&self) -> Option<(usize, usize, bool, bool)> {
        let d = &self.doc()?.doc;
        let (mut a, mut b) = d.selection();
        if a == b {
            let line = d.rope.char_to_line(a);
            let text = d.line_text(line);
            let lead = text.chars().take_while(|c| c.is_whitespace()).count();
            if text.trim().is_empty() {
                return Some((a, a, true, false));
            }
            // A block's header takes its body along.
            let mut last = line;
            if text.trim_end().ends_with([':', '{']) {
                for l in line + 1..d.line_count() {
                    let t = d.line_text(l);
                    let n = t.chars().take_while(|c| c.is_whitespace()).count();
                    if t.trim().is_empty() {
                        continue;
                    }
                    if n <= lead && !(n == lead && t.trim_start().starts_with('}') && text.trim_end().ends_with('{')) {
                        break;
                    }
                    last = l;
                    if n == lead {
                        break;
                    }
                }
            }
            a = d.rope.line_to_char(line) + lead;
            b = d.rope.line_to_char(last) + d.line_text(last).trim_end().chars().count();
            return Some((a, b, true, false));
        }
        while a < b && d.rope.char(a).is_whitespace() {
            a += 1;
        }
        while b > a && d.rope.char(b - 1).is_whitespace() {
            b -= 1;
        }
        let (la, lb) = (d.rope.char_to_line(a), d.rope.char_to_line(b));
        let from = d.rope.line_to_char(la);
        let whole = d.rope.slice(from..a).chars().all(char::is_whitespace) && d.rope.slice(b..d.rope.line_to_char(lb) + d.line_len(lb)).chars().all(char::is_whitespace);
        Some((a, b, whole, la == lb))
    }

    /// Ctrl+Alt+T: the language's wrappers, then the templates with `$SELECTION$`; `live` only
    /// those (Ctrl+Alt+J).
    pub fn surround_with(&mut self, live: bool) {
        let (Some(lang), Some((a, b, lines, inline))) = (self.template_lang(), self.surround_range()) else { return };
        let mut wrappers = if live { Vec::new() } else { model::surrounders(&lang, lines, inline) };
        if inline && !live {
            let have: Vec<String> = wrappers.iter().map(|w| w.body.clone()).collect();
            for (name, body) in [("(expr)", "($SELECTION$)$END$"), ("[expr]", "[$SELECTION$]$END$"), ("{expr}", "{$SELECTION$}$END$"), ("\"expr\"", "\"$SELECTION$\"$END$"), ("'expr'", "'$SELECTION$'$END$")] {
                if !have.iter().any(|h| h == body) {
                    wrappers.push(Surrounder { description: name.into(), body: body.into(), ..Default::default() });
                }
            }
        }
        let templates: Vec<LiveTemplate> = self.live_here(a).into_iter().filter(|t| model::uses_selection(&t.body)).collect();
        if live && templates.is_empty() {
            self.flash("No live templates with $SELECTION$ for this context");
            return;
        }
        let mut items: Vec<Item> = wrappers.iter().map(|w| Item::new(w.description.clone())).collect();
        for (i, t) in templates.iter().enumerate() {
            let label = if t.description.is_empty() { t.abbrev.clone() } else { format!("{}: {}", t.abbrev, t.description) };
            items.push(Item { section: (i == 0 && !live).then(|| "Live templates".into()), ..Item::new(label) });
        }
        items.push(Item { section: Some(String::new()), icon: None, ..Item::new("Configure Live Templates…") });
        let title = if live { "Surround with Live Template" } else { "Surround With" };
        Chooser::new(title, items, move |app, i| {
            let (body, vars) = if let Some(w) = wrappers.get(i) {
                (w.body.clone(), w.variables.clone())
            } else if let Some(t) = templates.get(i - wrappers.len()) {
                (t.body.clone(), t.variables.clone())
            } else {
                app.open_dialog(Box::new(super::settings::SettingsDialog::new(Some(PAGE.into()), app.project.clone())));
                return;
            };
            let Some(d) = app.doc().map(|d| &d.doc) else { return };
            let b = b.min(d.rope.len_chars());
            let text = d.rope.slice(a.min(b)..b).to_string();
            let indent = app.line_indent(a);
            app.insert_template(Insert { from: a.min(b), to: b, body: &body, variables: &vars, fixed: &[], selection: &text, selection_indent: &indent });
        })
        .mnemonics()
        .open(self);
    }

    /// Save as Live Template: a new template with the selected text, in its settings page.
    pub fn save_as_template(&mut self) {
        let Some(od) = self.doc().filter(|d| d.page.is_none()) else { return };
        if !od.doc.has_selection() {
            self.flash("Select the text of the template first");
            return;
        }
        let (a, _) = od.doc.selection();
        let body = model::body_from(&od.doc.selected_text(), &self.line_indent(a));
        let lang = self.template_lang().unwrap_or_else(|| "any".into());
        let mut d = super::settings::SettingsDialog::new(Some(PAGE.into()), self.project.clone());
        d.new_template(&lang, body);
        self.open_dialog(Box::new(d));
    }
}

/// The string starting at `start` has its closing quote right before `col`.
fn closed(od: &super::app::OpenDoc, line: usize, start: u32, col: u32) -> bool {
    let text: Vec<char> = od.doc.line_text(line).chars().skip(start as usize).take((col - start) as usize).collect();
    let body = text.iter().position(|c| matches!(c, '"' | '\'' | '`'));
    match (body, text.last()) {
        (Some(i), Some(l)) => i + 1 < text.len() && text[i] == *l,
        // The line ends a string that began above.
        (None, _) => false,
        _ => true,
    }
}
