//! Editing that knows the language: pairs and quotes, Enter, comments, joining and completing
//! statements, growing the selection along the syntax, and cloned carets.

use super::{Caret, Document, EditKind};
use ide_core::LanguageId;

/// What the editing keys need to know about the file's language.
#[derive(Clone, Debug, Default)]
pub struct Lang {
    pub id: String,
    /// Line comment prefix, empty when the language has none.
    pub line: String,
    pub block: Option<(String, String)>,
}

impl Lang {
    pub fn new(id: &LanguageId) -> Self {
        let l = crate::model::highlight::languages();
        Self { id: id.0.clone(), line: l.line_comment(id), block: l.block_comment(id) }
    }
    fn python(&self) -> bool {
        self.id == "python"
    }
    fn prose(&self) -> bool {
        matches!(self.id.as_str(), "" | "plaintext" | "text" | "markdown" | "mdx" | "restructuredtext" | "log")
    }
    fn braces(&self) -> bool {
        self.block.as_ref().is_some_and(|b| b.0 == "/*") || matches!(self.id.as_str(), "json" | "zig")
    }
    fn semicolons(&self) -> bool {
        matches!(self.id.as_str(), "java" | "c" | "cpp" | "csharp" | "objective-c" | "objective-cpp" | "rust" | "php" | "dart" | "typescript" | "typescriptreact" | "javascript" | "javascriptreact" | "zig" | "css" | "scss" | "less")
    }
}

/// Where a line's text up to some column ends: in code, a string or a comment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Inside {
    Code,
    /// The quote, how many of them (3 for `"""`), and the column it starts at.
    Text(char, usize, usize),
    Comment(usize),
}

pub fn inside(s: &[char], lang: &Lang) -> Inside {
    let line: Vec<char> = lang.line.chars().collect();
    let mut i = 0;
    let mut at = Inside::Code;
    while i < s.len() {
        match at {
            Inside::Text(q, n, _) => {
                if s[i] == '\\' {
                    i += 1;
                } else if s[i] == q && (n == 1 || s[i..].iter().take(3).filter(|c| **c == q).count() == 3) {
                    at = Inside::Code;
                    i += n - 1;
                }
            }
            _ => {
                if !line.is_empty() && s[i..].starts_with(&line) {
                    return Inside::Comment(i);
                }
                let quote = matches!(s[i], '"') || s[i] == '\'' && !(lang.id == "rust" && s.get(i + 2) != Some(&'\'') && s.get(i + 1) != Some(&'\\')) || s[i] == '`' && !lang.prose();
                // An apostrophe in a word is no quote.
                if quote && !(s[i] == '\'' && lang.prose()) {
                    let n = if lang.python() && s[i..].iter().take_while(|c| **c == s[i]).count() >= 3 { 3 } else { 1 };
                    at = Inside::Text(s[i], n, i);
                    i += n - 1;
                }
            }
        }
        i += 1;
    }
    at
}

fn close_of(c: char) -> Option<char> {
    Some(match c {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        _ => return None,
    })
}
fn open_of(c: char) -> Option<char> {
    Some(match c {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        _ => return None,
    })
}
fn lead(s: &str) -> String {
    s.chars().take_while(|c| matches!(c, ' ' | '\t')).collect()
}
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The brackets still open at the end of `s`, as (column, bracket), ignoring strings and comments.
fn unclosed(s: &[char], lang: &Lang) -> Vec<(usize, char)> {
    let mut open: Vec<(usize, char)> = Vec::new();
    let mut i = 0;
    while i < s.len() {
        match inside(&s[..=i], lang) {
            Inside::Comment(_) => break,
            Inside::Text(..) => {}
            Inside::Code => {
                if close_of(s[i]).is_some() {
                    open.push((i, s[i]));
                } else if let Some(o) = open_of(s[i]) && open.last().is_some_and(|x| x.1 == o) {
                    open.pop();
                }
            }
        }
        i += 1;
    }
    open
}

impl Document {
    fn at(&self, p: usize) -> Option<char> {
        (p < self.rope.len_chars()).then(|| self.rope.char(p))
    }
    /// The caret line's text before and after the caret.
    fn around(&self) -> (Vec<char>, Vec<char>) {
        let (line, col) = self.line_col(self.caret);
        let t: Vec<char> = self.line_text(line).chars().collect();
        let col = col.min(t.len());
        (t[..col].to_vec(), t[col..].to_vec())
    }
    fn place(&mut self, p: usize) {
        self.caret = p.min(self.rope.len_chars());
        self.anchor = self.caret;
        self.goal_col = None;
    }
    /// Line of the bracket that `close` (a char offset) closes.
    fn opener_line(&self, close: usize) -> Option<usize> {
        let c = self.at(close)?;
        let o = open_of(c)?;
        let mut depth = 0;
        for p in (close.saturating_sub(200_000)..=close).rev() {
            let x = self.rope.char(p);
            if x == c {
                depth += 1;
            } else if x == o {
                depth -= 1;
                if depth == 0 {
                    return Some(self.rope.char_to_line(p));
                }
            }
        }
        None
    }

    // ------------------------------------------------------------ typing

    pub fn type_smart(&mut self, ch: char, lang: &Lang) {
        self.for_each_caret(|d, _| d.type_one(ch, lang));
    }

    fn type_one(&mut self, ch: char, lang: &Lang) {
        let keys = &crate::state::options().editor.smart_keys;
        let quote = matches!(ch, '"' | '\'') || ch == '`' && matches!(lang.id.as_str(), "javascript" | "javascriptreact" | "typescript" | "typescriptreact" | "vue" | "svelte" | "markdown" | "mdx" | "go" | "shellscript" | "kotlin");
        let close = close_of(ch).or(quote.then_some(ch));
        let pairing = if quote { keys.pair_quotes } else { keys.pair_brackets };
        if self.has_selection() {
            if let Some(close) = close.filter(|_| keys.surround_selection) {
                let (a, _) = self.selection();
                let text = self.selected_text();
                let inner: Vec<char> = text.chars().collect();
                // Another kind of quotes takes the place of the old ones.
                let quoted = quote && inner.len() >= 2 && inner[0] == inner[inner.len() - 1] && matches!(inner[0], '"' | '\'' | '`') && inner[0] != ch && !inner[1..inner.len() - 1].contains(&inner[0]);
                let body: String = if quoted { inner[1..inner.len() - 1].iter().collect() } else { text };
                self.insert(&format!("{ch}{body}{close}"), EditKind::Other);
                self.anchor = a + 1;
                self.caret = a + 1 + body.chars().count();
                return;
            }
            self.insert(&ch.to_string(), EditKind::Typing);
            return;
        }
        let next = self.at(self.caret);
        let (before, after) = self.around();
        let place = inside(&before, lang);
        let escaped = matches!(place, Inside::Text(..)) && before.iter().rev().take_while(|c| **c == '\\').count() % 2 == 1;
        let plain = |d: &mut Self| d.insert(&ch.to_string(), EditKind::Typing);
        if escaped {
            return plain(self);
        }
        if let Some(o) = open_of(ch) {
            if next == Some(ch) && pairing {
                // A bracket the line is still missing is typed, not stepped over.
                let line: Vec<char> = before.iter().chain(&after).copied().collect();
                let count = |x: char| line.iter().filter(|c| **c == x).count();
                if count(ch) >= count(o) {
                    return self.place(self.caret + 1);
                }
            }
            plain(self);
            if lang.braces() || lang.python() {
                self.dedent_closer();
            }
            return;
        }
        if quote && pairing {
            let run = before.iter().rev().take_while(|c| **c == ch).count();
            let ahead = after.iter().take_while(|c| **c == ch).count();
            let opened = matches!(place, Inside::Text(q, ..) if q == ch);
            if ahead > 0 && (opened || run + ahead >= 3 || run == 1 && ahead == 1) {
                return self.place(self.caret + 1);
            }
            if lang.python() && run == 2 && ahead == 0 && place == Inside::Code && before.get(before.len().wrapping_sub(3)) != Some(&ch) {
                let q = ch.to_string();
                self.insert(&q.repeat(4), EditKind::Typing);
                return self.place(self.caret - 3);
            }
            let word: String = before.iter().rev().take_while(|c| is_word(**c)).collect::<Vec<_>>().into_iter().rev().collect();
            let prefix = lang.python() && matches!(word.to_lowercase().as_str(), "r" | "b" | "f" | "u" | "t" | "rb" | "br" | "fr" | "rf") || lang.id == "rust" && matches!(word.as_str(), "b" | "r" | "br" | "c");
            let lifetime = lang.id == "rust" && ch == '\'' && before.iter().rev().find(|c| !c.is_whitespace()).is_some_and(|c| matches!(c, '&' | '<' | '+' | ':'));
            let ok = next.is_none_or(|c| c.is_whitespace() || ")]},:;>".contains(c)) && (word.is_empty() || prefix) && run == 0 && !lifetime && !matches!(place, Inside::Text(..)) && !(matches!(place, Inside::Comment(_)) && ch == '\'');
            if ok {
                self.insert(&format!("{ch}{ch}"), EditKind::Typing);
                return self.place(self.caret - 1);
            }
            return plain(self);
        }
        if let Some(close) = close.filter(|_| pairing && !quote) {
            if next.is_none_or(|c| c.is_whitespace() || ")]},:;\"'`".contains(c)) {
                self.insert(&format!("{ch}{close}"), EditKind::Typing);
                return self.place(self.caret - 1);
            }
            return plain(self);
        }
        if ch == ';' && keys.semicolon_at_statement_end && lang.semicolons() && place == Inside::Code && !after.is_empty() && after.iter().all(|c| *c == ')') && !before.iter().collect::<String>().trim_start().starts_with("for") {
            self.place(self.caret + after.len());
        }
        plain(self);
        if ch == ':' && lang.python() && place == Inside::Code && after.is_empty() {
            self.dedent_clause();
        }
    }

    fn set_lead(&mut self, line: usize, to: &str) {
        let old = lead(&self.line_text(line));
        if old == to {
            return;
        }
        let at = self.rope.line_to_char(line);
        let n = old.chars().count();
        let caret = (self.caret - n) + to.chars().count();
        self.apply(at, n, to, EditKind::Typing);
        self.place(caret);
    }

    /// A closing bracket alone on its line goes under the line that opened it.
    fn dedent_closer(&mut self) {
        let (line, col) = self.line_col(self.caret);
        let text = self.line_text(line);
        if text.chars().take(col.saturating_sub(1)).any(|c| !c.is_whitespace()) {
            return;
        }
        if let Some(l) = self.opener_line(self.caret - 1).filter(|l| *l < line) {
            let to = lead(&self.line_text(l));
            self.set_lead(line, &to);
        }
    }

    /// `else:` typed at the depth of the block it follows goes back to its `if`.
    fn dedent_clause(&mut self) {
        let line = self.line_col(self.caret).0;
        let text = self.line_text(line);
        let word: String = text.trim_start().chars().take_while(|c| is_word(*c)).collect();
        let heads: &[&str] = match word.as_str() {
            "else" => &["if", "elif", "for", "while", "except", "async"],
            "elif" => &["if", "elif"],
            "except" => &["try", "except"],
            "finally" => &["try", "except", "else"],
            _ => return,
        };
        let own = lead(&text).chars().count();
        let mut least = usize::MAX;
        for l in (0..line).rev().take(2000) {
            let t = self.line_text(l);
            let n = lead(&t).chars().count();
            if t.trim().is_empty() || n >= least {
                continue;
            }
            least = n;
            let w: String = t.trim_start().chars().take_while(|c| is_word(*c)).collect();
            if n <= own && heads.contains(&w.as_str()) {
                let to = lead(&t);
                self.set_lead(line, &to);
                return;
            }
        }
    }

    // ------------------------------------------------------------ Enter

    pub fn enter_smart(&mut self, lang: &Lang) {
        self.for_each_caret(|d, _| d.enter_one(lang));
    }

    fn enter_one(&mut self, lang: &Lang) {
        let keys = &crate::state::options().editor.smart_keys;
        if !keys.smart_indent {
            return self.insert("\n", EditKind::Other);
        }
        if self.has_selection() {
            self.insert("", EditKind::Other);
        }
        let (line, _) = self.line_col(self.caret);
        let (before, after) = self.around();
        let text: String = before.iter().collect();
        let rest: String = after.iter().collect();
        if text.trim().is_empty() {
            // Nothing before the caret: the text goes down as it is.
            let s = format!("\n{text}");
            return self.insert(&s, EditKind::Other);
        }
        let indent = lead(&text);
        let mut drop = after.iter().take_while(|c| matches!(c, ' ' | '\t')).count();
        let place = inside(&before, lang);
        // A comment goes on with its prefix.
        if let Inside::Comment(col) = place && !rest.trim().is_empty() {
            let pad: String = if text.trim_start().starts_with(&lang.line) { indent.clone() } else { " ".repeat(col) };
            return self.enter_with(&format!("\n{pad}{} ", lang.line), "", drop);
        }
        if lang.braces() && lang.id != "json" {
            let t = text.trim_start();
            let doc = t.starts_with("/*");
            if (doc || t.starts_with('*') && self.in_block_comment(line)) && !t.contains("*/") {
                let pad = if doc { format!("{indent} ") } else { indent.clone() };
                let open = doc && keys.insert_doc_stub && rest.trim().is_empty() && !self.comment_closes(line);
                let tail = if open || doc && rest.trim_start().starts_with("*/") { format!("\n{pad}") } else { String::new() };
                let tail = if open { format!("{tail}*/") } else { tail };
                return self.enter_with(&format!("\n{pad}* "), &tail, drop);
            }
        }
        if lang.python() && let Inside::Text(q, n, start) = place {
            let quotes = q.to_string().repeat(n);
            if n == 3 {
                if rest.starts_with(&quotes) {
                    let stub = if keys.insert_doc_stub && text.trim_start() == quotes { self.doc_stub(line, &indent) } else { String::new() };
                    return self.enter_with(&format!("\n{indent}"), &format!("{stub}\n{indent}"), 0);
                }
                return self.enter_with(&format!("\n{indent}"), "", 0);
            }
            // A string is cut in two, which Python joins again.
            let mut p = start;
            while p > 0 && before[p - 1].is_ascii_alphabetic() {
                p -= 1;
            }
            let prefix: String = before[p..start].iter().collect();
            let held = !unclosed(&before[..start], lang).is_empty() || self.within_brackets(line);
            let next = if held { " ".repeat(p) } else { format!("{indent}{}", self.indent) };
            return self.enter_with(&format!("{q}{}\n{next}{prefix}{q}", if held { "" } else { " \\" }), "", 0);
        }
        if place == Inside::Code && !lang.prose() {
            let next = after.iter().copied().find(|c| !matches!(c, ' ' | '\t'));
            let last = before.iter().rev().find(|c| !c.is_whitespace()).copied();
            let base = self.statement_indent(line, &before, lang);
            // `{|}` opens a line of its own.
            if let Some(o) = last && close_of(o) == next && next.is_some() && close_of(o).is_some() {
                return self.enter_with(&format!("\n{base}{}", self.indent), &format!("\n{base}"), drop);
            }
            let open = unclosed(&before, lang);
            if let Some(&(col, b)) = open.last() {
                let tail: String = before[col + 1..].iter().collect();
                if !tail.trim().is_empty() && b != '{' && !indent.contains('\t') {
                    // Arguments line up under the first one.
                    let pad = tail.len() - tail.trim_start().len();
                    return self.enter_with(&format!("\n{}", " ".repeat(col + 1 + pad)), "", drop);
                }
                let s = format!("\n{base}{}", self.indent);
                return self.enter_with(&s, "", drop);
            }
            let t = text.trim_end();
            let colon = t.ends_with(':') && (matches!(lang.id.as_str(), "python" | "yaml" | "gdscript" | "nim") || lang.braces() && (t.trim_start().starts_with("case ") || t.trim_start().starts_with("default")));
            let lua = lang.id == "lua" && (t.ends_with(" then") || t.ends_with(" do") || t.trim_start() == "else" || t.trim_start().starts_with("function "));
            let shell = lang.id == "shellscript" && (t.ends_with("then") || t.ends_with(" do") || t.trim_start() == "else");
            let step = if colon || lua || shell { self.indent.clone() } else { String::new() };
            return self.enter_with(&format!("\n{base}{step}"), "", drop);
        }
        // A trailing comment does not hide the block it follows.
        if let Inside::Comment(col) = place {
            let code: String = before[..col].iter().collect();
            let block = lang.python() && code.trim_end().ends_with(':') || code.trim_end().ends_with(['{', '(', '[']);
            let step = if block { self.indent.clone() } else { String::new() };
            return self.enter_with(&format!("\n{indent}{step}"), "", drop);
        }
        if place != Inside::Code {
            drop = 0;
        }
        self.enter_with(&format!("\n{indent}"), "", drop);
    }

    /// Inserts `head` + caret + `tail` over the next `drop` chars.
    fn enter_with(&mut self, head: &str, tail: &str, drop: usize) {
        let at = self.caret;
        self.apply(at, drop, &format!("{head}{tail}"), EditKind::Other);
        self.place(at + head.chars().count());
    }

    /// Indentation of the statement ending on `line`: a call spread over lines goes back to
    /// where it began.
    fn statement_indent(&self, line: usize, before: &[char], lang: &Lang) -> String {
        let start = self.rope.line_to_char(line);
        let mut depth = 0i32;
        let mut first = None;
        for (i, c) in before.iter().enumerate() {
            if inside(&before[..=i], lang) != Inside::Code {
                continue;
            }
            if close_of(*c).is_some() {
                depth += 1;
            } else if open_of(*c).is_some() {
                depth -= 1;
                if depth < 0 {
                    depth = 0;
                    first = Some(i);
                }
            }
        }
        let l = first.and_then(|i| self.opener_line(start + i)).unwrap_or(line);
        lead(&self.line_text(l))
    }

    /// The line continues a bracket opened above.
    fn within_brackets(&self, line: usize) -> bool {
        let mut depth = 0i32;
        for l in (line.saturating_sub(60)..line).rev() {
            for c in self.line_text(l).chars() {
                depth += if close_of(c).is_some() { 1 } else if open_of(c).is_some() { -1 } else { 0 };
            }
            if depth > 0 {
                return true;
            }
        }
        false
    }
    fn in_block_comment(&self, line: usize) -> bool {
        (line.saturating_sub(400)..line).rev().map(|l| self.line_text(l)).find_map(|t| if t.contains("*/") { Some(false) } else if t.contains("/*") { Some(true) } else { None }).unwrap_or(false)
    }
    /// The comment opened on `line` already has its end.
    fn comment_closes(&self, line: usize) -> bool {
        for l in line..self.line_count().min(line + 400) {
            let t = self.line_text(l);
            let t = if l == line { t.split_once("/*").map_or(String::new(), |x| x.1.to_owned()) } else { t };
            match (t.find("*/"), t.find("/*")) {
                (Some(e), s) if s.is_none_or(|s| e < s) => return true,
                (_, Some(_)) => return false,
                _ => {}
            }
        }
        false
    }

    /// The fields of a docstring for the function above `line`.
    fn doc_stub(&self, line: usize, indent: &str) -> String {
        let mut head = String::new();
        for l in (line.saturating_sub(40)..line).rev() {
            let t = self.line_text(l);
            head = format!("{}\n{head}", t.trim());
            if t.trim_start().starts_with("def ") || t.trim_start().starts_with("async def ") {
                break;
            }
            if t.trim().is_empty() {
                return String::new();
            }
        }
        let Some((_, rest)) = head.split_once("def ").filter(|_| head.trim_end().ends_with(':')) else { return String::new() };
        let Some(a) = rest.find('(') else { return String::new() };
        let mut depth = 0;
        let (mut params, mut cur) = (Vec::new(), String::new());
        for c in rest[a..].chars() {
            match c {
                '(' | '[' | '{' => {
                    depth += 1;
                    if depth > 1 {
                        cur.push(c);
                    }
                }
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    cur.push(c);
                }
                ',' if depth == 1 => params.push(std::mem::take(&mut cur)),
                c => cur.push(c),
            }
        }
        params.push(cur);
        let mut out = String::from("\n");
        for p in params {
            let name: String = p.trim().trim_start_matches('*').chars().take_while(|c| is_word(*c)).collect();
            if !name.is_empty() && name != "self" && name != "cls" {
                out.push_str(&format!("\n{indent}:param {name}:"));
            }
        }
        out.push_str(&format!("\n{indent}:return:"));
        // The first line stays with the caret.
        out[1..].to_owned()
    }

    /// Shift+Enter: a new line after this one, wherever the caret is.
    pub fn start_new_line(&mut self, lang: &Lang) {
        self.for_each_caret(|d, _| {
            d.end(false);
            d.enter_one(lang);
        });
    }
    /// Ctrl+Alt+Enter: a new line above this one.
    pub fn start_new_line_before(&mut self) {
        self.for_each_caret(|d, _| {
            let line = d.line_col(d.caret).0;
            let pad = lead(&d.line_text(line));
            let at = d.rope.line_to_char(line);
            d.apply(at, 0, &format!("{pad}\n"), EditKind::Other);
            d.place(at + pad.chars().count());
        });
    }

    // ------------------------------------------------------------ comments

    pub fn comment_lines(&mut self, lang: &Lang) {
        let many = self.has_carets();
        if lang.line.is_empty() {
            let Some((open, close)) = lang.block.clone() else { return };
            return self.for_each_caret(|d, _| d.comment_line_blocks(&open, &close, !many));
        }
        if many {
            self.one_caret_a_line();
        }
        let selected = self.has_selection();
        let prefix = lang.line.clone();
        self.for_each_caret(|d, _| {
            let was = (d.caret, d.line_col(d.caret));
            let sel = d.has_selection();
            d.toggle_comment(&prefix);
            // `toggle_comment` goes down a line after a single one; only a lone caret does.
            if (many || selected || sel) && d.line_col(d.caret).0 != was.1.0 {
                let line = was.1.0;
                let n = d.line_len(line);
                d.place(d.pos(line, was.1.1.min(n)));
            }
        });
    }

    /// Languages without a line comment wrap each line: `<!-- … -->`.
    fn comment_line_blocks(&mut self, open: &str, close: &str, down: bool) {
        let (first, last) = self.selected_lines();
        let lines: Vec<String> = (first..=last).map(|l| self.line_text(l)).collect();
        let wrapped = |l: &str| l.trim().len() >= open.len() + close.len() && l.trim().starts_with(open) && l.trim().ends_with(close);
        let all = lines.iter().any(|l| !l.trim().is_empty()) && lines.iter().filter(|l| !l.trim().is_empty()).all(|l| wrapped(l));
        let selected = self.has_selection();
        let (o, c) = (open.to_owned(), close.to_owned());
        self.edit_lines(move |l| {
            let t = l.trim();
            if t.is_empty() {
                return l.to_owned();
            }
            let pad = lead(l);
            if all { format!("{pad}{}", t[o.len()..t.len() - c.len()].trim()) } else { format!("{pad}{o}{t}{c}") }
        });
        if !selected && down {
            self.move_vertical(1, false);
        }
    }

    pub fn comment_block(&mut self, lang: &Lang) {
        let Some((open, close)) = lang.block.clone().filter(|_| !lang.python()) else { return self.comment_lines(lang) };
        self.for_each_caret(|d, _| {
            let (on, cn) = (open.chars().count(), close.chars().count());
            let (a, b) = d.selection();
            let text = d.selected_text();
            if a != b {
                if let Some(t) = text.trim().strip_prefix(open.as_str()).and_then(|t| t.strip_suffix(close.as_str())) {
                    d.insert(t, EditKind::Other);
                    d.anchor = a;
                } else {
                    d.insert(&format!("{open}{text}{close}"), EditKind::Other);
                    (d.anchor, d.caret) = (a + on, b + on);
                }
                return;
            }
            // Inside a comment: its marks go.
            let from = a.saturating_sub(20_000);
            let before = d.rope.slice(from..a).to_string();
            if let Some(s) = before.rfind(open.as_str()).filter(|s| !before[*s..].contains(close.as_str())) {
                let after = d.rope.slice(a..d.rope.len_chars().min(a + 20_000)).to_string();
                if let Some(e) = after.find(close.as_str()) {
                    let s = from + before[..s].chars().count();
                    let e = a + after[..e].chars().count();
                    d.replace_ranges(&[(s, s + on, String::new()), (e, e + cn, String::new())]);
                    return;
                }
            }
            d.insert(&format!("{open}{close}"), EditKind::Other);
            d.place(a + on);
        });
    }

    // ------------------------------------------------------------ lines

    /// Line commands act once per line however many carets it has.
    fn one_caret_a_line(&mut self) {
        let mut seen = std::collections::HashSet::from([self.rope.char_to_line(self.caret)]);
        let rope = self.rope.clone();
        self.extra.retain(|c| seen.insert(rope.char_to_line(c.caret.min(rope.len_chars()))));
    }
    pub fn duplicate_all(&mut self) {
        if !self.has_selection() {
            self.one_caret_a_line();
        }
        self.for_each_caret(|d, _| d.duplicate());
    }
    pub fn delete_lines(&mut self) {
        self.one_caret_a_line();
        self.for_each_caret(|d, _| d.delete_line());
        self.normalize_carets();
    }

    /// Ctrl+Shift+J: the next line comes up to this one; with a selection, all its lines.
    pub fn join_lines(&mut self, lang: &Lang) {
        self.for_each_caret(|d, _| {
            let (first, last) = d.selected_lines();
            let times = (last - first).max(1);
            for _ in 0..times {
                if first + 1 >= d.line_count() {
                    break;
                }
                let (a, b) = (d.line_text(first), d.line_text(first + 1));
                let mut head: String = a.trim_end().to_owned();
                let mut tail = b.trim_start().to_owned();
                let hc: Vec<char> = head.chars().collect();
                let state = inside(&hc, lang);
                if matches!(state, Inside::Comment(_)) && !lang.line.is_empty() && let Some(t) = tail.strip_prefix(lang.line.as_str()) {
                    tail = t.trim_start().to_owned();
                } else if state == Inside::Code && head.ends_with('\\') {
                    head = head.trim_end_matches('\\').trim_end().to_owned();
                }
                // Two halves of one string become one again.
                let q = head.chars().last().filter(|q| matches!(q, '"' | '\''));
                let mut gap = " ";
                if state == Inside::Code && lang.python() && let Some(q) = q && tail.starts_with(q) && !tail.starts_with(&q.to_string().repeat(3)) && !head.ends_with(&q.to_string().repeat(2)) {
                    head.pop();
                    tail.remove(0);
                    gap = "";
                } else if head.trim().is_empty() || tail.is_empty() || head.ends_with(['(', '[']) || tail.starts_with([')', ']', '.', ',', ';']) {
                    gap = "";
                }
                let start = d.rope.line_to_char(first);
                let end = d.rope.line_to_char(first + 1) + d.line_len(first + 1);
                let at = start + head.chars().count();
                // Only the seam changes, so other carets keep their place.
                let keep = tail.chars().count();
                d.apply(at, end - keep - at, gap, EditKind::Other);
                d.place(at + gap.chars().count());
            }
        });
    }

    /// Ctrl+Shift+Enter: closes what is open, adds the `:`, `{}` or `;` and goes on.
    pub fn complete_statement(&mut self, lang: &Lang) {
        let line = self.line_col(self.caret).0;
        self.anchor = self.caret;
        let text = self.line_text(line);
        let chars: Vec<char> = text.chars().collect();
        let place = inside(&chars, lang);
        let code_end = match place {
            Inside::Comment(c) => c,
            _ => chars.len(),
        };
        let code: String = chars[..code_end].iter().collect::<String>().trim_end().to_owned();
        if code.trim().is_empty() || lang.prose() {
            self.end(false);
            return self.enter_one(lang);
        }
        let mut add = String::new();
        if let Inside::Text(q, n, _) = place {
            add.push_str(&q.to_string().repeat(n));
        }
        let cc: Vec<char> = code.chars().collect();
        let open = unclosed(&cc, lang);
        let block_open = open.last().is_some_and(|o| o.1 == '{' && code.ends_with('{'));
        if !block_open {
            add.extend(open.iter().rev().filter_map(|o| close_of(o.1)));
        }
        let word: String = code.trim_start().chars().take_while(|c| is_word(*c)).collect();
        let mut enter = false;
        let mut body = false;
        if lang.python() {
            if matches!(word.as_str(), "if" | "elif" | "else" | "for" | "while" | "def" | "class" | "try" | "except" | "finally" | "with" | "async" | "match" | "case") {
                if word == "def" && !code.contains('(') {
                    add.push_str("()");
                }
                if !(code.ends_with(':') && add.is_empty()) {
                    add.push(':');
                }
                enter = true;
            }
        } else if lang.braces() {
            const HEADS: &[&str] = &["if", "for", "while", "do", "else", "switch", "try", "catch", "finally", "class", "interface", "enum", "struct", "fn", "func", "fun", "function", "impl", "trait", "match", "loop", "namespace", "unsafe", "mod"];
            let head = HEADS.contains(&word.as_str()) || ["class", "interface", "enum", "struct", "fn", "func", "fun", "function"].iter().any(|k| code.split(|c: char| !is_word(c)).any(|w| w == *k)) && !code.contains('=');
            if head && !code.ends_with([';', '}']) {
                enter = true;
                if !block_open {
                    add.push_str(" {");
                    body = true;
                }
            } else if lang.semicolons() && !code.ends_with([';', '{', '}', ',']) {
                add.push(';');
            }
        }
        let at = self.rope.line_to_char(line) + cc.len();
        if add.is_empty() && !enter {
            self.end(false);
            return self.enter_one(lang);
        }
        if !add.is_empty() {
            self.apply(at, 0, &add, EditKind::Other);
        }
        self.place(at + add.chars().count());
        if body {
            let pad = lead(&text);
            let s = format!("\n{pad}{}", self.indent);
            self.enter_with(&s, &format!("\n{pad}}}"), 0);
        } else if enter {
            self.end(false);
            self.enter_one(lang);
        }
    }

    /// Ctrl+Shift+U: the selection or the word at the caret.
    pub fn toggle_case(&mut self) {
        self.for_each_caret(|d, _| {
            let keep = (d.caret, d.anchor);
            let sel = d.has_selection();
            if !sel {
                match super::search::word_at(&d.rope, d.caret) {
                    Some((a, b)) => (d.anchor, d.caret) = (a, b),
                    None => return,
                }
            }
            let t = d.selected_text();
            let new = if t.chars().any(char::is_lowercase) { t.to_uppercase() } else { t.to_lowercase() };
            d.insert(&new, EditKind::Other);
            if new.chars().count() == t.chars().count() {
                (d.caret, d.anchor) = keep;
            }
        });
    }

    // ------------------------------------------------------------ selection

    /// The next bigger piece of code around the selection: word, string, expression, list of
    /// arguments, statement, block…
    pub fn grow_selection(&mut self, lang: &Lang) {
        let ranges = self.syntax_ranges(lang);
        let (a, b) = self.selection();
        let mut all = ranges;
        if let Some(w) = super::search::word_at(&self.rope, self.caret) {
            all.push(w);
        }
        for r in all.clone() {
            // The inside of quotes and brackets comes before they do.
            if r.1 - r.0 >= 2 {
                let (f, l) = (self.rope.char(r.0), self.rope.char(r.1 - 1));
                if close_of(f) == Some(l) || f == l && matches!(f, '"' | '\'' | '`') {
                    let (mut x, mut y) = (r.0 + 1, r.1 - 1);
                    while x < y && self.rope.char(x).is_whitespace() {
                        x += 1;
                    }
                    while y > x && self.rope.char(y - 1).is_whitespace() {
                        y -= 1;
                    }
                    all.push((x, y));
                }
            }
        }
        let (la, lb) = (self.rope.char_to_line(a), self.rope.char_to_line(b));
        let trimmed = self.rope.line_to_char(la) + lead(&self.line_text(la)).chars().count();
        all.push((trimmed, self.rope.line_to_char(lb) + self.line_text(lb).trim_end().chars().count()));
        all.push((0, self.rope.len_chars()));
        let next = all.into_iter().filter(|r| r.0 <= a && r.1 >= b && r.1 - r.0 > b - a).min_by_key(|r| r.1 - r.0);
        if let Some((x, y)) = next {
            (self.anchor, self.caret, self.goal_col) = (x, y, None);
        }
    }

    fn syntax_ranges(&self, lang: &Lang) -> Vec<(usize, usize)> {
        if self.rope.len_bytes() > 1024 * 1024 {
            return Vec::new();
        }
        let text = self.rope.to_string();
        let at = self.rope.char_to_utf16_cu(self.selection().0) as u32;
        let pos = |p: ide_core::Pos| {
            let base = self.rope.char_to_utf16_cu(self.rope.line_to_char((p.line as usize).min(self.rope.len_lines() - 1)));
            self.rope.utf16_cu_to_char((base + p.col as usize).min(self.rope.len_utf16_cu()))
        };
        crate::model::highlight::languages().syntax.selection_ranges(&LanguageId::new(lang.id.as_str()), &text, at).into_iter().map(|r| (pos(r.start), pos(r.end))).collect()
    }

    // ------------------------------------------------------------ carets

    /// Ctrl pressed twice and held, then an arrow: another caret above or below.
    pub fn clone_caret(&mut self, down: bool) {
        let all = self.all_carets();
        let line = |p: usize| self.rope.char_to_line(p);
        let edge = if down { all.iter().max_by_key(|c| line(c.caret)) } else { all.iter().min_by_key(|c| line(c.caret)) };
        let Some(c) = edge.copied() else { return };
        let (l, col) = self.line_col(c.caret);
        let goal = c.goal.unwrap_or(col);
        let to = if down { l + 1 } else { l.wrapping_sub(1) };
        if to >= self.line_count() {
            return;
        }
        let p = self.pos(to, goal);
        self.push_caret(Caret { caret: p, anchor: p, goal: Some(goal) });
    }

    // ------------------------------------------------------------ in-place rename

    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }
    /// Takes back every edit made since the undo history had `mark` entries, leaving no trace.
    pub fn rollback(&mut self, mark: usize, clean: bool) {
        while self.undo.len() > mark {
            self.undo();
        }
        self.redo.clear();
        if clean {
            self.mark_saved();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn py() -> Lang {
        Lang { id: "python".into(), line: "#".into(), block: None }
    }
    fn java() -> Lang {
        Lang { id: "java".into(), line: "//".into(), block: Some(("/*".into(), "*/".into())) }
    }
    /// `|` is the caret, `<`…`|` a selection.
    fn doc(s: &str) -> Document {
        let mut d = Document::from_text(None, &s.replace(['|', '\u{ab}'], ""));
        let find = |c: char| s.chars().filter(|x| *x == c || !matches!(x, '|' | '\u{ab}')).position(|x| x == c);
        d.caret = find('|').unwrap();
        d.anchor = find('\u{ab}').unwrap_or(d.caret);
        d.indent = "    ".into();
        d
    }
    fn show(d: &Document) -> String {
        let mut s: Vec<char> = d.rope.chars().collect();
        s.insert(d.caret, '|');
        s.into_iter().collect()
    }
    fn typed(s: &str, keys: &str, l: &Lang) -> String {
        let mut d = doc(s);
        for c in keys.chars() {
            if c == '\n' { d.enter_smart(l) } else { d.type_smart(c, l) }
        }
        show(&d)
    }

    #[test]
    fn quotes_and_brackets_pair_as_expected() {
        assert_eq!(typed("|", "f(\"a\")", &py()), "f(\"a\")|");
        assert_eq!(typed("|", "\"\"\"doc\"\"\"", &py()), "\"\"\"doc\"\"\"|");
        assert_eq!(typed("|", "f\"{x", &py()), "f\"{x|}\"");
        assert_eq!(typed("|", "don't", &py()), "don't|");
        assert_eq!(typed("|x", "(", &py()), "(|x");
        assert_eq!(typed("|", "'\\''", &py()), "'\\''|");
        // One parenthesis is missing: it is typed.
        assert_eq!(typed("f((a|)", ")", &py()), "f((a)|)");
        assert_eq!(typed("f(a|)", ")", &py()), "f(a)|");
        // Another quote inside a string stays alone.
        assert_eq!(typed("\"a |\"", "'", &py()), "\"a '|\"");
        let mut d = doc("x = \u{ab}abc|");
        d.type_smart('"', &py());
        assert_eq!((show(&d).as_str(), d.selected_text().as_str()), ("x = \"abc|\"", "abc"));
        let mut d = doc("x = \u{ab}'abc'|");
        d.type_smart('"', &py());
        assert_eq!(d.rope.to_string(), "x = \"abc\"");
    }

    #[test]
    fn enter_in_python() {
        let l = py();
        assert_eq!(typed("def f():  # x|", "\n", &l), "def f():  # x\n    |");
        assert_eq!(typed("call(a,|)", "\n", &l), "call(a,\n     |)");
        assert_eq!(typed("call(|)", "\n", &l), "call(\n    |\n)");
        assert_eq!(typed("    call(\n        a,\n        b)|", "\n", &l), "    call(\n        a,\n        b)\n    |");
        assert_eq!(typed("def f(a,\n      b):|", "\n", &l), "def f(a,\n      b):\n    |");
        assert_eq!(typed("x = 1|   + 2", "\n", &l), "x = 1\n|+ 2");
        assert_eq!(typed("# one |two", "\n", &l), "# one \n# |two");
        assert_eq!(typed("|    x", "\n", &l), "\n|    x");
        assert_eq!(typed("x = \"ab|cd\"", "\n", &l), "x = \"ab\" \\\n    \"|cd\"");
        assert_eq!(typed("f(\"ab|cd\")", "\n", &l), "f(\"ab\"\n  \"|cd\")");
        assert_eq!(typed("def f(self, a: int = 1, *b):\n    \"\"\"|\"\"\"", "\n", &l), "def f(self, a: int = 1, *b):\n    \"\"\"\n    |\n    :param a:\n    :param b:\n    :return:\n    \"\"\"");
    }

    #[test]
    fn python_clauses_and_closers_find_their_depth() {
        let l = py();
        assert_eq!(typed("if a:\n    b\n    else|", ":", &l), "if a:\n    b\nelse:|");
        assert_eq!(typed("if a:\n    if b:\n        c\n    else|", ":", &l), "if a:\n    if b:\n        c\n    else:|");
        assert_eq!(typed("if (a) {\n    b;\n    |", "}", &java()), "if (a) {\n    b;\n}|");
    }

    #[test]
    fn enter_in_braces_and_doc_comments() {
        let l = java();
        assert_eq!(typed("if (a) {|}", "\n", &l), "if (a) {\n    |\n}");
        assert_eq!(typed("  /**|", "\n", &l), "  /**\n   * |\n   */");
        assert_eq!(typed("/**\n * a|\n */", "\n", &l), "/**\n * a\n * |\n */");
        assert_eq!(typed("case 1:|", "\n", &l), "case 1:\n    |");
    }

    #[test]
    fn statements_are_completed_and_joined() {
        let run = |s: &str, l: &Lang, f: fn(&mut Document, &Lang)| {
            let mut d = doc(s);
            f(&mut d, l);
            show(&d)
        };
        let c = Document::complete_statement;
        assert_eq!(run("if foo(a|", &py(), c), "if foo(a):\n    |");
        assert_eq!(run("print(\"a|", &py(), c), "print(\"a\")|");
        assert_eq!(run("x = 1|", &py(), c), "x = 1\n|");
        assert_eq!(run("if (a|)", &java(), c), "if (a) {\n    |\n}");
        assert_eq!(run("foo(a|", &java(), c), "foo(a);|");
        let j = Document::join_lines;
        assert_eq!(run("x = [|\n    1,\n]", &py(), j), "x = [|1,\n]");
        assert_eq!(run("a|\n    + b", &py(), j), "a |+ b");
        assert_eq!(run("# a|\n# b", &py(), j), "# a |b");
        assert_eq!(run("\u{ab}a\nb\nc|", &py(), j), "a b |c");
    }

    #[test]
    fn comments_toggle_in_every_language() {
        let xml = Lang { id: "xml".into(), line: String::new(), block: Some(("<!--".into(), "-->".into())) };
        let mut d = doc("  <a|/>\n<b/>");
        d.comment_lines(&xml);
        assert_eq!(d.rope.to_string(), "  <!--<a/>-->\n<b/>");
        assert_eq!(d.line_col(d.caret).0, 1);
        d.place(3);
        d.comment_lines(&xml);
        assert_eq!(d.rope.to_string(), "  <a/>\n<b/>");
        let mut d = doc("a + \u{ab}b|;");
        d.comment_block(&java());
        assert_eq!((d.rope.to_string().as_str(), d.selected_text().as_str()), ("a + /*b*/;", "b"));
        d.anchor = d.caret;
        d.comment_block(&java());
        assert_eq!(d.rope.to_string(), "a + b;");
        // A selection within one line stays where it is.
        let mut d = doc("\u{ab}ab|c\nd");
        d.comment_lines(&py());
        assert_eq!((d.rope.to_string().as_str(), d.line_col(d.caret).0), ("# abc\nd", 0));
    }

    #[test]
    fn selection_grows_along_the_syntax() {
        let mut d = doc("def f():\n    call(\"one tw|o\", b)\n");
        let mut seen = Vec::new();
        for _ in 0..8 {
            d.grow_selection(&py());
            seen.push(d.selected_text());
        }
        assert_eq!(seen[..5], ["two", "one two", "\"one two\"", "\"one two\", b", "(\"one two\", b)"]);
        assert_eq!(seen[5], "call(\"one two\", b)");
        assert!(seen[6].starts_with("def f()"), "{seen:?}");
    }

    #[test]
    fn carets_are_cloned_and_a_rollback_leaves_no_trace() {
        let mut d = doc("ab|c\na\nabc");
        d.clone_caret(true);
        d.clone_caret(true);
        d.type_smart('x', &py());
        assert_eq!(d.rope.to_string(), "abxc\nax\nabxc");
        let mut d = doc("ab|c");
        d.type_smart('1', &py());
        let mark = {
            let m = d.begin_group();
            d.end_group(m, (0, 0), Vec::new());
            m
        };
        d.type_smart('2', &py());
        d.type_smart('3', &py());
        d.rollback(mark, false);
        assert_eq!((d.rope.to_string().as_str(), d.undo_depth()), ("ab1c", mark));
    }
}
