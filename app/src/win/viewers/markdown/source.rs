//! Colours of Markdown source: headings, emphasis, code, links, list markers and tables, and
//! fenced code in its own language. One pass over the lines, without a syntax tree.

use super::parse::{closes, delimiter, fence, front_matter, heading, indent_of, list_marker, rule, task};
use crate::model::highlight::{Highlights, Span, languages};
use ide_core::LanguageId;
use ide_language::SyntaxHighlightKind as K;
use ropey::Rope;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const STRIKE: u8 = 4;
pub const UNDERLINE: u8 = 8;

/// Fenced code coloured right away; the rest waits until it is on screen (see [`color`]).
const NOW: usize = 48 * 1024;
/// A block longer than this stays plain.
const MOST: usize = 256 * 1024;

/// A fenced block of a known language whose lines have no colours yet.
#[derive(Clone, Debug)]
pub struct Fence {
    lang: LanguageId,
    first: usize,
    end: usize,
}

/// The language a fence's info string names.
pub fn language(info: &str) -> Option<LanguageId> {
    let name = info.split(|c: char| c.is_whitespace() || c == ',' || c == '{').next().unwrap_or("").to_ascii_lowercase();
    let ext = match name.as_str() {
        "" => return None,
        "python" | "python3" | "pycon" => "py",
        "javascript" | "node" => "js",
        "typescript" => "ts",
        "rust" => "rs",
        "bash" | "shell" | "console" | "zsh" | "shell-session" => "sh",
        "powershell" | "pwsh" => "ps1",
        "csharp" | "c#" => "cs",
        "c++" => "cpp",
        "kotlin" => "kt",
        "ruby" => "rb",
        "markdown" => "md",
        "golang" => "go",
        "jsonc" | "json5" => "json",
        "dockerfile" | "docker" => return Some(languages().detect(std::path::Path::new("Dockerfile"), None)),
        "makefile" | "make" => return Some(languages().detect(std::path::Path::new("Makefile"), None)),
        other => other,
    };
    let id = languages().detect(std::path::Path::new(&format!("x.{ext}")), None);
    (languages().name(&id) != "Plain text").then_some(id)
}

type Lines = Rc<Vec<Vec<Span>>>;

thread_local! {
    /// Colours of code blocks by language and text, so that typing elsewhere keeps them.
    static CACHE: RefCell<HashMap<blake3::Hash, Lines>> = RefCell::default();
}

fn code_lines(lang: &LanguageId, text: &str, wait: bool) -> Option<Lines> {
    let mut h = blake3::Hasher::new();
    h.update(format!("{lang:?}\0").as_bytes());
    h.update(text.as_bytes());
    let key = h.finalize();
    if let Some(l) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Some(l);
    }
    if !wait {
        return None;
    }
    let lines = Rc::new(Highlights::compute(lang, &Rope::from_str(text), 0).lines);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 400 {
            c.clear();
        }
        c.insert(key, lines.clone());
    });
    Some(lines)
}

fn body(rope: &Rope, a: usize, b: usize) -> ropey::RopeSlice<'_> {
    let at = |l: usize| if l < rope.len_lines() { rope.line_to_char(l) } else { rope.len_chars() };
    rope.slice(at(a)..at(b))
}

fn put(hl: &mut Highlights, first: usize, lines: &Lines) {
    for (i, l) in lines.iter().enumerate() {
        if let Some(line) = hl.lines.get_mut(first + i) {
            line.extend_from_slice(l);
        }
    }
}

/// Colours the fenced blocks that reach into the lines `a..b`.
pub fn color(hl: &mut Highlights, rope: &Rope, a: usize, b: usize) {
    if hl.fences.is_empty() || hl.lines.len() != rope.len_lines() {
        return;
    }
    let (now, later): (Vec<Fence>, Vec<Fence>) = std::mem::take(&mut hl.fences).into_iter().partition(|f| f.first < b && f.end > a);
    hl.fences = later;
    for f in now {
        if let Some(l) = code_lines(&f.lang, &body(rope, f.first, f.end).to_string(), true) {
            put(hl, f.first, &l);
        }
    }
}

struct Scan {
    spans: Vec<Span>,
    fonts: Vec<(u32, u32, u8)>,
}

impl Scan {
    fn span(&mut self, a: usize, b: usize, kind: K) {
        if b > a {
            self.spans.push(Span { start: a as u32, end: b as u32, kind });
        }
    }
    fn font(&mut self, a: usize, b: usize, f: u8) {
        if b > a {
            self.fonts.push((a as u32, b as u32, f));
        }
    }

    /// Inline markup in `c[from..to]`.
    fn inline(&mut self, c: &[char], from: usize, to: usize) {
        let find = |from: usize, ch: char| (from..to).find(|&k| c[k] == ch && (k == 0 || c[k - 1] != '\\'));
        let mut open: Vec<(char, usize, usize)> = Vec::new();
        let mut i = from;
        while i < to {
            let ch = c[i];
            match ch {
                '\\' if i + 1 < to && c[i + 1].is_ascii_punctuation() => {
                    self.span(i, i + 2, K::Escape);
                    i += 2;
                    continue;
                }
                '`' => {
                    let n = c[i..to].iter().take_while(|d| **d == '`').count();
                    let mut k = i + n;
                    let mut end = None;
                    while k < to {
                        let m = c[k..to].iter().take_while(|d| **d == '`').count();
                        if m == n {
                            end = Some(k);
                            break;
                        }
                        k += m.max(1);
                    }
                    if let Some(e) = end {
                        self.span(i, i + n, K::Keyword);
                        self.span(i + n, e, K::String);
                        self.span(e, e + n, K::Keyword);
                        i = e + n;
                    } else {
                        i += n;
                    }
                    continue;
                }
                '*' | '_' | '~' => {
                    let n = c[i..to].iter().take_while(|d| **d == ch).count();
                    let before = if i > from { c[i - 1] } else { ' ' };
                    let after = c.get(i + n).copied().filter(|_| i + n < to).unwrap_or(' ');
                    let word = |c: char| c.is_alphanumeric();
                    let can_open = !after.is_whitespace() && !(ch == '_' && word(before)) && !(word(before) && !word(after));
                    let can_close = !before.is_whitespace() && !(ch == '_' && word(after));
                    let mut left = n;
                    if can_close {
                        while left > 0
                            && let Some(at) = open.iter().rposition(|o| o.0 == ch)
                        {
                            let (_, pos, m) = open[at];
                            let used = if ch == '~' { if m == left { m } else { break } } else if left >= 2 && m >= 2 { 2 } else { 1 };
                            let start = pos + m - used;
                            let close = i + n - left;
                            self.span(start, start + used, K::Keyword);
                            self.span(close, close + used, K::Keyword);
                            self.font(start + used, close, if ch == '~' { STRIKE } else if used == 2 { BOLD } else { ITALIC });
                            open.truncate(at);
                            if m > used {
                                open.push((ch, pos, m - used));
                            }
                            left -= used;
                        }
                    }
                    if left > 0 && can_open && open.len() < 64 {
                        open.push((ch, i + n - left, left));
                    }
                    i += n;
                    continue;
                }
                '!' if i + 1 < to && c[i + 1] == '[' => {
                    if self.link(c, i + 1, to).is_some() {
                        self.span(i, i + 1, K::Keyword);
                    }
                    i += 1;
                    continue;
                }
                '[' => {
                    if let Some((close, end)) = self.link(c, i, to) {
                        self.inline(c, i + 1, close);
                        i = end;
                        continue;
                    }
                }
                '<' => {
                    if c[i..to].starts_with(&['<', '!', '-', '-']) {
                        let e = (i + 4..to).find(|&k| c[k] == '>' && c[k - 1] == '-' && c[k - 2] == '-').map_or(to, |k| k + 1);
                        self.span(i, e, K::Comment);
                        i = e;
                        continue;
                    }
                    if let Some(e) = find(i, '>')
                        && c.get(i + 1).is_some_and(|d| d.is_ascii_alphabetic() || *d == '/')
                    {
                        let url = c[i..e].windows(3).any(|w| w == [':', '/', '/']) && !c[i..e].contains(&' ');
                        self.span(i, e + 1, if url { K::Function } else { K::Tag });
                        let mut k = i;
                        while !url && let Some(a) = (k..e).find(|&k| c[k] == '"') && let Some(b) = (a + 1..e).find(|&k| c[k] == '"') {
                            self.span(a, b + 1, K::String);
                            k = b + 1;
                        }
                        i = e + 1;
                        continue;
                    }
                }
                'h' if (i == from || !c[i - 1].is_alphanumeric()) && (c[i..to].starts_with(&['h', 't', 't', 'p', ':', '/', '/']) || c[i..to].starts_with(&['h', 't', 't', 'p', 's', ':', '/', '/'])) => {
                    let mut e = (i..to).find(|&k| c[k].is_whitespace() || matches!(c[k], '<' | '>' | '"' | '`' | '*' | ')')).unwrap_or(to);
                    while e > i && matches!(c[e - 1], '.' | ',' | ';' | ':' | '!' | '?') {
                        e -= 1;
                    }
                    self.span(i, e, K::Function);
                    self.font(i, e, ITALIC);
                    i = e;
                    continue;
                }
                '&' => {
                    if let Some(e) = (i + 1..to.min(i + 12)).find(|&k| c[k] == ';')
                        && e > i + 1
                        && c[i + 1..e].iter().all(|d| d.is_ascii_alphanumeric() || *d == '#')
                    {
                        self.span(i, e + 1, K::Escape);
                        i = e + 1;
                        continue;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// `[text](url "title")`, `[text][label]` or `[ ]`-like text at `i`: where the text closes and the end.
    fn link(&mut self, c: &[char], i: usize, to: usize) -> Option<(usize, usize)> {
        let mut depth = 0;
        let close = (i..to).find(|&k| {
            match c[k] {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            depth == 0
        })?;
        let (open, shut) = match c.get(close + 1).filter(|_| close + 1 < to)? {
            '(' => ('(', ')'),
            '[' => ('[', ']'),
            _ => return None,
        };
        let mut depth = 0;
        let end = (close + 1..to).find(|&k| {
            if c[k] == open {
                depth += 1;
            } else if c[k] == shut {
                depth -= 1;
            }
            depth == 0
        })?;
        self.span(i, i + 1, K::Keyword);
        self.span(i + 1, close, K::Link);
        self.font(i + 1, close, UNDERLINE);
        self.span(close, close + 2, K::Keyword);
        let url = (close + 2..end).find(|&k| c[k].is_whitespace()).unwrap_or(end);
        if open == '(' {
            self.span(close + 2, url, K::Function);
            self.font(close + 2, url, ITALIC);
            self.span(url, end, K::String);
        } else {
            self.span(close + 2, end, K::Constant);
        }
        self.span(end, end + 1, K::Keyword);
        Some((close, end + 1))
    }
}

pub fn highlight(rope: &Rope, version: u64) -> Highlights {
    let count = rope.len_lines();
    let mut hl = Highlights { version, lines: vec![Vec::new(); count], ..Default::default() };
    let mut budget = NOW;
    let line = |i: usize| -> String {
        let mut s = rope.line(i).to_string();
        s.truncate(s.trim_end_matches(['\n', '\r']).len());
        s
    };
    let block = |hl: &mut Highlights, lang: Option<LanguageId>, a: usize, b: usize, budget: &mut usize| {
        let text = body(rope, a, b);
        let size = text.len_bytes();
        if let Some(lang) = lang.filter(|_| size <= MOST) {
            let now = size <= *budget;
            if let Some(l) = code_lines(&lang, &text.to_string(), now) {
                if now {
                    *budget -= size;
                }
                put(hl, a, &l);
            } else {
                hl.fences.push(Fence { lang, first: a, end: b });
            }
        } else {
            for k in a..b.min(count) {
                hl.lines[k].push(Span { start: 0, end: rope.line(k).len_chars() as u32, kind: K::String });
            }
        }
    };
    let mut i = 0;
    if count > 1 && line(0).trim_end() == "---" {
        // The front matter is short: look at the start of the text only.
        let head = body(rope, 0, 200.min(count)).to_string();
        if let Some((_, n)) = front_matter(&head) {
            block(&mut hl, language("yaml"), 1, n - 1, &mut budget);
            for k in [0, n - 1] {
                hl.lines[k].push(Span { start: 0, end: 3, kind: K::Keyword });
            }
            i = n;
        }
    }
    let mut c: Vec<char> = Vec::new();
    let mut text = if i < count { line(i) } else { String::new() };
    let mut para = false;
    let mut comment = false;
    let mut table = false;
    while i < count {
        let this = std::mem::take(&mut text);
        let no = i;
        i += 1;
        text = if i < count { line(i) } else { String::new() };
        let l = this.as_str();
        if l.trim().is_empty() {
            (para, table) = (false, false);
            continue;
        }
        if comment || (l.trim_start().starts_with("<!--") && !l.contains("-->")) {
            comment = !l.contains("-->");
            hl.lines[no].push(Span { start: 0, end: l.chars().count() as u32, kind: K::Comment });
            continue;
        }
        c.clear();
        c.extend(l.chars());
        let mut s = Scan { spans: Vec::new(), fonts: Vec::new() };
        // Quote bars and list markers before the text.
        let mut at = 0;
        let mut quoted = false;
        let mut listed = false;
        loop {
            let rest: &str = &l[l.char_indices().nth(at).map_or(l.len(), |x| x.0)..];
            let ws = rest.chars().take_while(|c| c.is_whitespace()).count();
            let t = rest.trim_start();
            if t.starts_with('>') && indent_of(rest) < 4 {
                s.span(at + ws, at + ws + 1, K::Keyword);
                at += ws + 1;
                quoted = true;
                continue;
            }
            if let Some((_, _, n)) = list_marker(t).filter(|_| !rule(rest) && (indent_of(rest) < 4 || !para)) {
                s.span(at + ws, at + ws + n, K::Keyword);
                at += ws + n;
                listed = true;
                let gap = c[at..].iter().take_while(|c| c.is_whitespace()).count();
                if task(&t[n..].trim_start()).is_some() {
                    s.span(at + gap, at + gap + 3, K::Constant);
                    at += gap + 3;
                    break;
                }
                continue;
            }
            break;
        }
        let rest: &str = &l[l.char_indices().nth(at).map_or(l.len(), |x| x.0)..];
        let ws = rest.chars().take_while(|c| c.is_whitespace()).count();
        let end = c.len();
        if let Some((ch, n, info)) = fence(rest).or_else(|| fence(rest.trim_start()).filter(|_| !quoted)) {
            s.span(at + ws, at + ws + n, K::Keyword);
            let gap = c[at + ws + n..].iter().take_while(|c| c.is_whitespace()).count();
            s.span(at + ws + n + gap, end, K::Constant);
            let mut e = i;
            while e < count {
                let l = rope.line(e).to_string();
                let l = if quoted { l.trim_start().trim_start_matches(['>', ' ']) } else { l.trim_start() };
                if closes(l, (ch, n)) {
                    break;
                }
                e += 1;
            }
            block(&mut hl, language(info).filter(|_| !quoted), i, e, &mut budget);
            if e < count {
                hl.lines[e].push(Span { start: 0, end: rope.line(e).len_chars() as u32, kind: K::Keyword });
            }
            i = e + 1;
            text = if i < count { line(i) } else { String::new() };
            para = false;
        } else if !para && !listed && indent_of(rest) >= 4 {
            s.span(at, end, K::String);
        } else if let Some((n, _)) = heading(rest) {
            s.span(at + ws + n, end, K::Heading);
            s.font(at + ws, end, BOLD);
            s.span(at + ws, at + ws + n, K::Keyword);
            s.inline(&c, at + ws + n, end);
            para = false;
        } else if rule(rest) {
            s.span(at, end, K::Keyword);
            para = false;
        } else {
            let under = text.trim();
            let setext = !under.is_empty() && !quoted && indent_of(&text) < 4 && (under.chars().all(|c| c == '=') || under.chars().all(|c| c == '-')) && !rest.trim().is_empty();
            if setext {
                s.span(at, end, K::Heading);
                s.font(at, end, BOLD);
                hl.lines[i].push(Span { start: 0, end: text.chars().count() as u32, kind: K::Keyword });
                i += 1;
                text = if i < count { line(i) } else { String::new() };
            }
            let head = !table && rest.contains('|') && delimiter(&text).is_some();
            if head {
                s.span(at, end, K::Heading);
                s.font(at, end, BOLD);
            }
            table = head || table && rest.contains('|');
            if table && delimiter(rest).is_some() {
                s.span(at, end, K::Keyword);
            } else {
                if quoted {
                    s.span(at, end, K::String);
                }
                if rest.bytes().any(|b| matches!(b, b'\\' | b'`' | b'*' | b'_' | b'~' | b'[' | b'<' | b'&')) || rest.contains("http") {
                    s.inline(&c, at, end);
                }
                if table {
                    for (k, _) in c.iter().enumerate().skip(at).filter(|(k, d)| **d == '|' && (*k == 0 || c[k - 1] != '\\')) {
                        s.span(k, k + 1, K::Keyword);
                    }
                }
            }
            para = !setext;
        }
        hl.fonts.extend(s.fonts.into_iter().map(|(a, b, f)| (no as u32, a, b, f)));
        hl.lines[no].splice(0..0, s.spans);
    }
    hl
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str, line: usize) -> Vec<(String, K)> {
        let rope = Rope::from_str(src);
        let l: Vec<char> = rope.line(line).chars().collect();
        highlight(&rope, 1).lines[line].iter().map(|s| (l[s.start as usize..s.end as usize].iter().collect(), s.kind)).collect()
    }

    #[test]
    fn source_colours() {
        let src = "# A `b`\n- [x] **bold** and *it*\n> q [t](u.md \"T\")\n\n```python\ndef f(): pass\n```\n1. x_y_z https://a.b/c.\nTitle\n---\n| a | b |\n|---|---|\n    code\n";
        let has = |line: usize, text: &str, kind: K| assert!(kinds(src, line).iter().any(|(t, k)| t == text && *k == kind), "{line} {text}: {:?}", kinds(src, line));
        has(0, "#", K::Keyword);
        has(0, " A `b`", K::Heading);
        has(0, "b", K::String);
        has(1, "-", K::Keyword);
        has(1, "[x]", K::Constant);
        has(1, "**", K::Keyword);
        has(2, "t", K::Link);
        has(2, "u.md", K::Function);
        has(4, "python", K::Constant);
        has(5, "def", K::Keyword);
        has(7, "https://a.b/c", K::Function);
        has(8, "Title", K::Heading);
        has(9, "---", K::Keyword);
        has(11, "|---|---|", K::Keyword);
        let hl = highlight(&Rope::from_str(src), 1);
        assert!(hl.fonts.contains(&(1, 8, 12, BOLD)) && hl.fonts.contains(&(1, 20, 22, ITALIC)), "{:?}", hl.fonts);
        assert!(!hl.fonts.iter().any(|f| f.0 == 7 && f.3 == ITALIC && f.2 < 8), "snake case is no emphasis");
    }

    #[test]
    fn code_past_the_budget_waits_for_the_screen() {
        let one = format!("```py\n{}```\n", "x = 1  # c\n".repeat(3000));
        let rope = Rope::from_str(&format!("{one}\n{one}y\n"));
        let mut hl = highlight(&rope, 1);
        // Equal text is taken from the cache.
        assert!(hl.fences.is_empty() && !hl.lines[5].is_empty());
        let rope = Rope::from_str(&format!("{one}\n{}", one.replace("= 1", "= 2")));
        hl = highlight(&rope, 1);
        assert_eq!(hl.fences.len(), 1);
        assert!(hl.lines[3010].is_empty());
        color(&mut hl, &rope, 3000, 3020);
        assert!(hl.fences.is_empty() && !hl.lines[3010].is_empty());
    }

    #[test]
    fn odd_source_does_not_panic() {
        for s in ["", "---", "---\na: 1\n---", "```", "~~~\n", "> ```\n> x\n> ```", "- ", "[", "[a](", "![", "<", "<!--", "***a**", "|", "`", "\\", "a\n-", "ễ`ê`"] {
            highlight(&Rope::from_str(s), 1);
            highlight(&Rope::from_str(&format!("{s}\r\n{s}\r\n")), 1);
        }
    }
}
