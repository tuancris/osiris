//! Markdown blocks for the preview: a flat list in document order. Lists and quotes become an
//! indentation, a marker and bars, so that the painter only ever lays out the blocks on screen.
//! Runs on a background thread. Lengths are in ems of the body text.

use super::inline::{Img, Inline, Opts, attr, entities, image_of, label, len16, parse as inline, tag, unescape};
use crate::win::agents::md::{Side, split_row, table_text};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Lines of a code block, and rows of a table, laid out together.
const PART: usize = 120;
/// Indentation of a list level.
const LIST: f32 = 2.0;
/// Text of a quote after its bar.
const QUOTE: f32 = 1.2;

#[derive(Debug)]
pub enum Body {
    Text(Inline),
    Heading(usize, Inline),
    /// One part of a code block; `first` and `last` tell where its box begins and ends.
    Code { lang: String, text: String, first: bool, last: bool },
    Table { cells: Vec<Vec<Inline>>, sides: Vec<Side>, head: bool, chars: Option<Arc<Vec<usize>>> },
    Images(Vec<Img>),
    Rule,
}

#[derive(Debug)]
pub struct Item {
    pub body: Body,
    /// Source lines, from 0: first, and after the last.
    pub line: usize,
    pub end: usize,
    pub x: f32,
    /// Bars of the quotes around it: position and quote.
    pub quotes: Vec<(f32, u32)>,
    /// "•" or "3." left of the text.
    pub marker: String,
    /// The source line and state of its check box.
    pub task: Option<(usize, bool)>,
    /// Margins; those of neighbours overlap.
    pub top: f32,
    pub bottom: f32,
    pub center: bool,
    /// Equal for blocks that look the same.
    pub key: u64,
}

impl Item {
    /// The text that is selected, copied and searched.
    pub fn text(&self) -> String {
        match &self.body {
            Body::Text(i) | Body::Heading(_, i) => i.text.clone(),
            Body::Code { text, .. } => text.clone(),
            Body::Table { cells, .. } => table_text(cells),
            Body::Images(v) => v.iter().map(|i| i.alt.as_str()).collect::<Vec<_>>().join(" "),
            Body::Rule => String::new(),
        }
    }
}

#[derive(Default)]
pub struct Doc {
    pub items: Vec<Item>,
    /// Items by the anchors that lead to them.
    pub anchors: HashMap<String, usize>,
}

/// GitHub's anchor of a heading.
pub fn slug(s: &str) -> String {
    s.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// A line without its number of columns of indentation; tabs stop at every fourth column.
fn outdent(s: &str, columns: usize) -> std::borrow::Cow<'_, str> {
    let mut col = 0;
    for (i, c) in s.char_indices() {
        if col >= columns {
            return if col > columns { format!("{}{}", " ".repeat(col - columns), &s[i..]).into() } else { s[i..].into() };
        }
        match c {
            ' ' => col += 1,
            '\t' => col += 4 - col % 4,
            _ => return s[i..].into(),
        }
    }
    "".into()
}

pub fn indent_of(s: &str) -> usize {
    let mut col = 0;
    for c in s.chars() {
        match c {
            ' ' => col += 1,
            '\t' => col += 4 - col % 4,
            _ => break,
        }
    }
    col
}

/// An opening code fence: its character, length and info string.
pub fn fence(s: &str) -> Option<(char, usize, &str)> {
    let t = s.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|d| *d == c).count();
    let info = t[n..].trim();
    (n >= 3 && indent_of(s) < 4 && !(c == '`' && info.contains('`'))).then_some((c, n, info))
}

pub fn closes(s: &str, (c, n): (char, usize)) -> bool {
    let t = s.trim();
    indent_of(s) < 4 && t.chars().count() >= n && t.chars().all(|d| d == c)
}

pub fn heading(s: &str) -> Option<(usize, &str)> {
    let t = s.trim_start();
    let n = t.bytes().take_while(|b| *b == b'#').count();
    let rest = &t[n..];
    if !(1..=6).contains(&n) || indent_of(s) > 3 || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let r = rest.trim();
    let cut = r.trim_end_matches('#');
    Some((n, if cut.is_empty() || cut.ends_with([' ', '\t']) { cut.trim_end() } else { r }))
}

pub fn rule(s: &str) -> bool {
    let t = s.trim();
    let Some(c) = t.chars().next().filter(|c| matches!(c, '-' | '*' | '_')) else { return false };
    indent_of(s) < 4 && t.chars().filter(|d| *d == c).count() >= 3 && t.chars().all(|d| d == c || d == ' ' || d == '\t')
}

/// A list marker after its indentation: the kind (bullet, or `.` / `)` after a number), the
/// number, and the marker's length.
pub fn list_marker(t: &str) -> Option<(char, usize, usize)> {
    let c = t.chars().next()?;
    let (kind, number, n) = if matches!(c, '-' | '*' | '+') {
        (c, 0, 1)
    } else {
        let d = t.bytes().take_while(u8::is_ascii_digit).count();
        let k = t[d..].chars().next().filter(|c| matches!(c, '.' | ')'))?;
        if d == 0 || d > 9 {
            return None;
        }
        (k, t[..d].parse().ok()?, d + 1)
    };
    (t.len() == n || t[n..].starts_with([' ', '\t'])).then_some((kind, number, n))
}

/// `[ ] text` or `[x] text`: the state and the text.
pub fn task(t: &str) -> Option<(bool, &str)> {
    let on = match t.get(..3)? {
        "[ ]" => false,
        "[x]" | "[X]" => true,
        _ => return None,
    };
    let rest = &t[3..];
    rest.starts_with([' ', '\t']).then(|| (on, rest.trim_start()))
}

/// The columns' sides, when `s` is a table's `|---|:-:|` line.
pub fn delimiter(s: &str) -> Option<Vec<Side>> {
    if !s.contains('-') || !s.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t')) || !(s.contains('|') || s.contains(':')) {
        return None;
    }
    split_row(s)
        .iter()
        .map(|c| {
            let dashes = c.trim_matches(':');
            (!dashes.is_empty() && dashes.chars().all(|c| c == '-')).then(|| match (c.starts_with(':'), c.ends_with(':')) {
                (true, true) => 0,
                (false, true) => 1,
                _ => -1,
            })
        })
        .collect()
}

/// The cells of a table row as they are written, `\\|` included.
pub fn split_cells(r: &str) -> Vec<String> {
    split_row(&r.replace("\\|", "\u{2}")).into_iter().map(|c| c.replace('\u{2}', "\\|")).collect()
}

fn html_start(s: &str) -> bool {
    let t = s.trim_start();
    indent_of(s) < 4 && (t.starts_with("<!") || t.starts_with("<?") || tag(t).is_some_and(|(n, ..)| block_tag(&n) || matches!(n.as_str(), "pre" | "script" | "style" | "img" | "a" | "picture" | "br")) || (t.starts_with('<') && !t.contains('>') && t[1..].split(|c: char| !c.is_ascii_alphanumeric()).next().is_some_and(|n| block_tag(&n.to_lowercase()) || matches!(n, "img" | "a"))))
}

fn block_tag(n: &str) -> bool {
    matches!(
        n,
        "p" | "div" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "table" | "thead" | "tbody" | "tr" | "td" | "th" | "details" | "summary" | "blockquote" | "section" | "article" | "header" | "footer" | "main"
            | "nav" | "aside" | "figure" | "figcaption" | "dl" | "dt" | "dd" | "hr" | "iframe" | "video" | "audio"
    )
}

/// Whether a line starts a block that ends the paragraph above it.
fn interrupts(s: &str) -> bool {
    let t = s.trim_start();
    if indent_of(s) > 3 {
        return false;
    }
    fence(s).is_some() || heading(s).is_some() || rule(s) || t.starts_with('>') || list_marker(t).is_some_and(|(k, n, len)| t.len() > len && (n == 1 || matches!(k, '-' | '*' | '+'))) || (html_start(s) && !matches!(tag(t), Some((n, ..)) if matches!(n.as_str(), "a" | "img" | "br")))
}

type Line<'a> = (usize, std::borrow::Cow<'a, str>);

#[derive(Clone, Default)]
struct Ctx {
    x: f32,
    quotes: Vec<(f32, u32)>,
    /// Inside a list without blank lines: no margins.
    tight: bool,
    depth: usize,
}

struct Parser {
    out: Vec<Item>,
    opts: Opts,
    quote: u32,
    slugs: HashMap<String, usize>,
    anchors: HashMap<String, usize>,
    /// Open HTML tags that centre their content.
    centered: Vec<String>,
}

/// The top-level fields of the YAML front matter, and the lines it spans.
pub fn front_matter(text: &str) -> Option<(Vec<(String, String)>, usize)> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut fields: Vec<(String, String)> = Vec::new();
    for (n, l) in lines.enumerate() {
        let l = l.trim_end();
        if l == "---" || l == "..." {
            return (!fields.is_empty()).then_some((fields, n + 2));
        }
        let field = l.split_once(':').filter(|(k, v)| !k.is_empty() && !k.starts_with([' ', '\t', '#', '-', ':']) && (v.is_empty() || v.starts_with([' ', '\t'])));
        if let Some((k, v)) = field {
            fields.push((k.trim().into(), v.trim().into()));
        } else if !l.trim().is_empty() && !l.trim_start().starts_with('#') {
            let last = fields.last_mut().filter(|_| l.starts_with([' ', '\t', '-']))?;
            if !last.1.is_empty() {
                last.1.push('\n');
            }
            last.1.push_str(l);
        }
    }
    None
}

pub fn parse(text: &str, breaks: bool) -> Doc {
    let mut p = Parser { out: Vec::new(), opts: Opts { html: true, join: !breaks, ..Default::default() }, quote: 0, slugs: HashMap::new(), anchors: HashMap::new(), centered: Vec::new() };
    let mut skip = 0;
    if let Some((fields, n)) = front_matter(text) {
        skip = n;
        let cells = fields.into_iter().map(|(k, v)| vec![Inline { bold: vec![(0, len16(&k))], ..Inline::plain(k) }, Inline::plain(v)]).collect();
        p.push(Body::Table { cells, sides: Vec::new(), head: false, chars: None }, 0, n, &Ctx::default(), (0.0, 1.0));
    }
    let all: Vec<&str> = text.lines().collect();
    let (gone, notes) = p.definitions(&all, skip);
    let lines: Vec<Line> = all.iter().enumerate().skip(skip).map(|(i, l)| (i, if gone.contains(&i) { "".into() } else { (*l).into() })).collect();
    p.blocks(&lines, &Ctx::default());
    if !notes.is_empty() {
        p.push(Body::Rule, all.len(), all.len(), &Ctx::default(), (1.5, 1.5));
        for (n, (line, text)) in notes.into_iter().enumerate() {
            let from = p.out.len();
            p.anchors.insert(format!("fn-{}", n + 1), from);
            let lines: Vec<Line> = text.into_iter().map(|l| (line, l.into())).collect();
            p.blocks(&lines, &Ctx { x: LIST, ..Default::default() });
            if let Some(i) = p.out.get_mut(from) {
                i.marker = format!("{}.", n + 1);
            }
        }
    }
    for i in &mut p.out {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", i.body).hash(&mut h);
        (i.x.to_bits(), &i.marker, i.task.map(|t| t.1), i.center).hash(&mut h);
        i.key = h.finish();
    }
    Doc { items: p.out, anchors: p.anchors }
}

impl Parser {
    /// Collects `[label]: url` and `[^label]: note` lines: the lines to leave out, and the notes.
    fn definitions<'a>(&mut self, all: &[&'a str], from: usize) -> (HashSet<usize>, Vec<(usize, Vec<&'a str>)>) {
        let (mut gone, mut notes) = (HashSet::new(), Vec::new());
        let mut open = None;
        let mut i = from;
        while i < all.len() {
            let l = all[i];
            i += 1;
            match open {
                Some(f) => {
                    if closes(l, f) {
                        open = None;
                    }
                    continue;
                }
                None => open = fence(l).map(|(c, n, _)| (c, n)),
            }
            let t = l.trim_start();
            if !t.starts_with('[') || indent_of(l) > 3 {
                continue;
            }
            let Some(e) = t.find("]:") else { continue };
            let rest = t[e + 2..].trim();
            if let Some(name) = t[..e].strip_prefix("[^") {
                let mut body = vec![rest];
                gone.insert(i - 1);
                while let Some(n) = all.get(i)
                    && (indent_of(n) >= 2 && !n.trim().is_empty() || n.trim().is_empty() && all.get(i + 1).is_some_and(|m| indent_of(m) >= 4 && !m.trim().is_empty()))
                {
                    body.push(n.trim_start());
                    gone.insert(i);
                    i += 1;
                }
                notes.push((i - 1, body));
                self.opts.notes.insert(label(name), notes.len());
            } else if !rest.is_empty() && !t[1..e].contains(']') {
                let url = match rest.strip_prefix('<') {
                    Some(r) => r.split('>').next().unwrap_or(""),
                    None => rest.split_whitespace().next().unwrap_or(""),
                };
                let title = rest[rest.find(url).unwrap_or(0) + url.len()..].trim_start_matches('>').trim();
                if title.is_empty() || title.starts_with(['"', '\'', '(']) {
                    self.opts.refs.entry(label(&t[1..e])).or_insert_with(|| unescape(url));
                    gone.insert(i - 1);
                }
            }
        }
        (gone, notes)
    }

    fn push(&mut self, body: Body, line: usize, end: usize, c: &Ctx, (top, bottom): (f32, f32)) {
        let (top, bottom) = if c.tight { (0.0, 0.0) } else { (top, bottom) };
        self.out.push(Item { body, line, end: end.max(line + 1), x: c.x, quotes: c.quotes.clone(), marker: String::new(), task: None, top, bottom, center: !self.centered.is_empty(), key: 0 });
    }

    /// A paragraph, or a heading with `level`; its pictures become blocks of their own.
    fn text(&mut self, src: &str, level: usize, line: usize, end: usize, c: &Ctx) {
        let inl = inline(src, &self.opts);
        self.styled(inl, level, line, end, c);
    }

    fn styled(&mut self, mut inl: Inline, level: usize, line: usize, end: usize, c: &Ctx) {
        if level > 0 {
            let base = slug(&inl.text);
            let n = self.slugs.entry(base.clone()).or_insert(0);
            let id = if *n == 0 { base } else { format!("{base}-{n}") };
            *n += 1;
            let at = self.out.len();
            self.anchors.entry(id).or_insert(at);
        }
        let space = if level > 0 { let k = [1.9, 1.5, 1.25, 1.0, 0.83, 0.67][level - 1]; (1.2 * k, 0.6 * k) } else { (0.0, 1.0) };
        let make = |i: Inline| if level > 0 { Body::Heading(level, i) } else { Body::Text(i) };
        let images = std::mem::take(&mut inl.images);
        if images.is_empty() {
            if !inl.text.trim().is_empty() {
                self.push(make(inl), line, end, c, space);
            }
            return;
        }
        let (mut at, total) = (0, len16(&inl.text));
        let mut row: Vec<Img> = Vec::new();
        for im in images {
            let text = inl.slice(at, im.at);
            at = im.at + im.len;
            if !text.text.is_empty() {
                if !row.is_empty() {
                    self.push(Body::Images(std::mem::take(&mut row)), line, end, c, (0.0, 0.5));
                }
                self.push(make(text), line, end, c, (space.0, 0.5));
            }
            row.push(im);
        }
        let rest = inl.slice(at, total);
        self.push(Body::Images(row), line, end, c, (0.0, if rest.text.is_empty() { 1.0 } else { 0.5 }));
        if !rest.text.is_empty() {
            self.push(make(rest), line, end, c, space);
        }
    }

    fn code(&mut self, lang: &str, code: &[&str], line: usize, end: usize, c: &Ctx) {
        let parts = code.len().div_ceil(PART).max(1);
        for k in 0..parts {
            let (a, b) = (k * PART, ((k + 1) * PART).min(code.len()));
            let (first, last) = (k == 0, k + 1 == parts);
            // The fence lines belong to the first and the last part.
            let (l0, l1) = (if first { line } else { line + 1 + a }, if last { end } else { line + 1 + b });
            let body = Body::Code { lang: lang.to_string(), text: code[a..b].join("\n"), first, last };
            self.push(body, l0, l1, &Ctx { tight: false, ..c.clone() }, (if first && c.tight { 0.4 } else { 0.0 }, if last { if c.tight { 0.4 } else { 1.0 } } else { 0.0 }));
        }
    }

    fn table(&mut self, mut cells: Vec<Vec<Inline>>, sides: Vec<Side>, head: bool, line: usize, end: usize, c: &Ctx) {
        let n = cells.iter().map(Vec::len).max().unwrap_or(0);
        if n == 0 {
            return;
        }
        for r in &mut cells {
            r.resize_with(n, Inline::default);
        }
        if cells.len() <= PART {
            return self.push(Body::Table { cells, sides, head, chars: None }, line, end, c, (0.0, 1.0));
        }
        let mut chars = vec![0; n];
        for r in &cells {
            for (w, i) in chars.iter_mut().zip(r) {
                *w = (*w).max(i.text.lines().map(|l| l.chars().count()).max().unwrap_or(0));
            }
        }
        let chars = Arc::new(chars);
        let mut it = cells.into_iter().peekable();
        let mut at = 0;
        while it.peek().is_some() {
            let part: Vec<_> = it.by_ref().take(PART).collect();
            // The `|---|` line is after the first row.
            let (l0, l1) = (if at == 0 { line } else { line + 1 + at }, line + 1 + at + part.len());
            at += part.len();
            let last = it.peek().is_none();
            self.push(Body::Table { cells: part, sides: sides.clone(), head: head && at <= PART, chars: Some(chars.clone()) }, l0, if last { end } else { l1 }, &Ctx { tight: false, ..c.clone() }, (0.0, if last { 1.0 } else { 0.0 }));
        }
    }

    fn blocks(&mut self, lines: &[Line], c: &Ctx) {
        let mut i = 0;
        while i < lines.len() {
            let (no, l) = (&lines[i].0, lines[i].1.as_ref());
            let no = *no;
            if l.trim().is_empty() {
                i += 1;
                continue;
            }
            let ind = indent_of(l);
            if ind >= 4 {
                let mut e = i;
                while e < lines.len() && (indent_of(&lines[e].1) >= 4 || lines[e].1.trim().is_empty()) {
                    e += 1;
                }
                while lines[e - 1].1.trim().is_empty() {
                    e -= 1;
                }
                let code: Vec<_> = lines[i..e].iter().map(|l| outdent(&l.1, 4)).collect();
                self.code("", &code.iter().map(|c| c.as_ref()).collect::<Vec<_>>(), no, lines[e - 1].0 + 1, c);
                i = e;
                continue;
            }
            if let Some((ch, n, info)) = fence(l) {
                let mut e = i + 1;
                while e < lines.len() && !closes(&lines[e].1, (ch, n)) {
                    e += 1;
                }
                let code: Vec<_> = lines[i + 1..e].iter().map(|l| outdent(&l.1, ind.min(indent_of(&l.1)))).collect();
                let end = lines.get(e).or(lines.last()).map_or(no, |l| l.0) + 1;
                let lang = info.split(|c: char| c.is_whitespace() || c == ',' || c == '{').next().unwrap_or("");
                self.code(lang, &code.iter().map(|c| c.as_ref()).collect::<Vec<_>>(), no, end, c);
                i = e + 1;
                continue;
            }
            if let Some((level, t)) = heading(l) {
                self.text(t, level, no, no + 1, c);
                i += 1;
                continue;
            }
            if rule(l) {
                self.push(Body::Rule, no, no + 1, c, (1.5, 1.5));
                i += 1;
                continue;
            }
            let t = l.trim_start();
            if t.starts_with('>') && c.depth < 16 {
                let mut inner: Vec<Line> = Vec::new();
                let mut e = i;
                let mut para = false;
                while let Some((n, l)) = lines.get(e) {
                    let t = l.trim_start();
                    if let Some(r) = t.strip_prefix('>').filter(|_| indent_of(l) < 4) {
                        let r = r.strip_prefix(' ').unwrap_or(r);
                        para = !r.trim().is_empty() && fence(r).is_none() && heading(r).is_none();
                        inner.push((*n, r.to_string().into()));
                    } else if para && !t.is_empty() && !interrupts(l) {
                        inner.push((*n, l.clone()));
                    } else {
                        break;
                    }
                    e += 1;
                }
                self.quote += 1;
                let mut quotes = c.quotes.clone();
                quotes.push((c.x, self.quote));
                let from = self.out.len();
                self.blocks(&inner, &Ctx { x: c.x + QUOTE, quotes, tight: false, depth: c.depth + 1 });
                // Inside a quote the outer margins are the quote's own.
                if let Some(f) = self.out.get_mut(from) {
                    f.top = 0.0;
                }
                if self.out.len() > from
                    && let Some(f) = self.out.last_mut()
                {
                    f.bottom = if c.tight { 0.0 } else { 1.0 };
                }
                i = e;
                continue;
            }
            if let Some((kind, ..)) = list_marker(t)
                && c.depth < 16
            {
                i = self.list(lines, i, kind, c);
                continue;
            }
            if html_start(l) {
                let until = if t.starts_with("<!--") { Some("-->") } else { ["pre", "script", "style"].iter().find(|n| tag(t).is_some_and(|g| g.0 == **n)).map(|n| match *n { "pre" => "</pre>", "script" => "</script>", _ => "</style>" }) };
                let mut e = i;
                while e < lines.len() && (until.is_some() || !lines[e].1.trim().is_empty()) {
                    e += 1;
                    if until.is_some_and(|u| lines[e - 1].1.contains(u)) {
                        break;
                    }
                }
                let src = lines[i..e].iter().map(|l| l.1.as_ref()).collect::<Vec<_>>().join("\n");
                self.html(&src, no, lines[e - 1].0 + 1, c);
                i = e;
                continue;
            }
            if l.contains('|')
                && let Some(sides) = lines.get(i + 1).and_then(|n| delimiter(&n.1))
                && split_row(l).len() == sides.len()
            {
                let mut e = i + 2;
                while e < lines.len() && !lines[e].1.trim().is_empty() && !(interrupts(&lines[e].1) && !lines[e].1.trim_start().starts_with('|')) {
                    e += 1;
                }
                let n = sides.len();
                let cells = std::iter::once(i)
                    .chain(i + 2..e)
                    .map(|k| split_row(&lines[k].1).into_iter().take(n).map(|s| Inline { images: Vec::new(), ..inline(&s, &self.opts) }).collect())
                    .collect();
                self.table(cells, sides, true, no, lines[e - 1].0 + 1, c);
                i = e;
                continue;
            }
            // A paragraph, up to a blank line or the start of another block.
            let mut e = i + 1;
            let mut level = 0;
            while let Some((_, l)) = lines.get(e) {
                let t = l.trim();
                if t.is_empty() {
                    break;
                }
                if indent_of(l) < 4 && (t.chars().all(|c| c == '=') || t.chars().all(|c| c == '-')) {
                    level = if t.starts_with('=') { 1 } else { 2 };
                    break;
                }
                if interrupts(l) {
                    break;
                }
                e += 1;
            }
            let src = lines[i..e].iter().map(|l| l.1.trim_start()).collect::<Vec<_>>().join("\n");
            let end = lines[e - 1].0 + 1 + usize::from(level > 0);
            self.text(src.trim_end(), level, no, end, c);
            i = e + usize::from(level > 0);
        }
    }

    /// Reads the list that starts at line `i`; returns the line after it.
    fn list(&mut self, lines: &[Line], mut i: usize, kind: char, c: &Ctx) -> usize {
        struct Entry<'a> {
            marker: String,
            line: usize,
            lines: Vec<Line<'a>>,
        }
        let mut items: Vec<Entry> = Vec::new();
        let mut loose = false;
        let mut number = None;
        while let Some((no, l)) = lines.get(i) {
            let ind = indent_of(l);
            let t = l.trim_start();
            let Some((_, n, len)) = list_marker(t).filter(|m| m.0 == kind && !rule(l) && ind < 4) else { break };
            let at = *number.insert(number.map_or(n, |v| v + 1));
            let rest = &t[len..];
            let gap = indent_of(rest);
            let column = ind + len + if rest.trim().is_empty() || gap > 4 { 1 } else { gap };
            let marker = match kind {
                '-' | '*' | '+' => String::from("•"),
                _ => format!("{at}."),
            };
            let mut body: Vec<Line> = vec![(*no, outdent(rest, column - ind - len).into_owned().into())];
            i += 1;
            let mut blank = false;
            let mut open = fence(&body[0].1).map(|(c, n, _)| (c, n));
            while let Some((no, l)) = lines.get(i) {
                if l.trim().is_empty() {
                    blank = true;
                    body.push((*no, "".into()));
                    i += 1;
                    continue;
                }
                let inside = indent_of(l) >= column;
                let lazy = !blank && open.is_none() && !interrupts(l) && list_marker(l.trim_start()).is_none();
                if !inside && !lazy {
                    break;
                }
                if blank && open.is_none() {
                    // A blank line between two blocks of an item.
                    loose |= inside && list_marker(l.trim_start()).is_none();
                }
                let s = outdent(l, column);
                match open {
                    Some(f) if closes(&s, f) => open = None,
                    None => open = fence(&s).map(|(c, n, _)| (c, n)),
                    _ => {}
                }
                blank = false;
                body.push((*no, s.into_owned().into()));
                i += 1;
            }
            // Blank lines between items make the list loose; those after it do not.
            let more = lines.get(i).is_some_and(|(_, l)| indent_of(l) < 4 && !rule(l) && list_marker(l.trim_start()).is_some_and(|m| m.0 == kind));
            loose |= blank && more;
            items.push(Entry { marker, line: *no, lines: body });
        }
        let inner = Ctx { x: c.x + LIST, quotes: c.quotes.clone(), tight: !loose, depth: c.depth + 1 };
        let from = self.out.len();
        for mut e in items {
            let state = task(&e.lines[0].1).map(|(on, r)| (on, r.to_string()));
            if let Some((_, r)) = &state {
                e.lines[0].1 = r.clone().into();
            }
            let at = self.out.len();
            self.blocks(&e.lines, &inner);
            if self.out.len() == at || self.out[at].x != inner.x {
                // An empty item, or one that starts with a list or a quote.
                self.out.insert(at, Item { body: Body::Text(Inline::default()), line: e.line, end: e.line + 1, x: inner.x, quotes: c.quotes.clone(), marker: String::new(), task: None, top: 0.0, bottom: 0.0, center: false, key: 0 });
            }
            let first = &mut self.out[at];
            first.marker = e.marker;
            first.task = state.map(|(on, _)| (e.line, on));
        }
        // The list's own margin, unless it is part of a tight item.
        if !c.tight
            && self.out.len() > from
            && let Some(l) = self.out.last_mut()
        {
            l.bottom = l.bottom.max(1.0);
        }
        i
    }

    /// An HTML block: the text and pictures of the tags GitHub shows, without their styles.
    fn html(&mut self, src: &str, line: usize, end: usize, c: &Ctx) {
        let mut i = 0;
        let mut run = String::new();
        let mut level = 0;
        let mut item = false;
        let mut bold = false;
        let mut table: Option<(Vec<Vec<Inline>>, bool)> = None;
        let flush = |p: &mut Self, run: &mut String, level: usize, item: bool, bold: bool| {
            let s = std::mem::take(run);
            if s.trim().is_empty() {
                return;
            }
            let ctx = Ctx { x: c.x + if item { LIST } else { 0.0 }, tight: item, ..c.clone() };
            let at = p.out.len();
            let mut inl = inline(s.trim(), &p.opts);
            if bold {
                inl.bold = vec![(0, len16(&inl.text))];
            }
            p.styled(inl, level, line, end, &ctx);
            if item && let Some(i) = p.out.get_mut(at) {
                i.marker = "•".into();
            }
        };
        while i < src.len() {
            let rest = &src[i..];
            if rest.starts_with("<!--") {
                i += rest.find("-->").map_or(rest.len(), |e| e + 3);
                continue;
            }
            let Some((name, close, attrs, n)) = tag(rest) else {
                let c = rest.chars().next().unwrap_or(' ');
                run.push(c);
                i += c.len_utf8();
                continue;
            };
            i += n;
            if let Some(id) = attr(attrs, "id").or_else(|| attr(attrs, "name")).filter(|_| !close) {
                let at = self.out.len();
                self.anchors.entry(id).or_insert(at);
            }
            match name.as_str() {
                "script" | "style" => {
                    let e = src[i..].find(&format!("</{name}")).map_or(src.len(), |e| i + e);
                    i = src[e..].find('>').map_or(src.len(), |k| e + k + 1);
                    continue;
                }
                "pre" if !close => {
                    flush(self, &mut run, level, item, bold);
                    let e = src[i..].find("</pre").map_or(src.len(), |e| i + e);
                    let mut code = String::new();
                    let mut k = i;
                    while k < e {
                        match tag(&src[k..e]) {
                            Some((.., n)) => k += n,
                            None => {
                                let c = src[k..].chars().next().unwrap_or(' ');
                                code.push(c);
                                k += c.len_utf8();
                            }
                        }
                    }
                    let code = entities(code.trim_matches('\n'));
                    self.code("", &code.lines().collect::<Vec<_>>(), line, end, c);
                    i = src[e..].find('>').map_or(src.len(), |k| e + k + 1);
                    continue;
                }
                "p" | "div" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "summary" | "ul" | "ol" | "details" | "blockquote" | "section" | "header" | "footer" | "main" | "nav" | "aside" | "figure" | "figcaption" | "dl" | "dt" | "dd"
                | "article" => {
                    flush(self, &mut run, level, item, bold);
                    if close {
                        if let Some(k) = self.centered.iter().rposition(|t| *t == name) {
                            self.centered.truncate(k);
                        }
                        (level, item, bold) = (0, false, false);
                    } else {
                        if name == "center" || attr(attrs, "align").is_some_and(|a| a.eq_ignore_ascii_case("center")) {
                            self.centered.push(name.clone());
                        }
                        level = name.strip_prefix('h').and_then(|n| n.parse().ok()).unwrap_or(0);
                        item = name == "li";
                        bold = name == "summary" || name == "dt";
                    }
                }
                "hr" => {
                    flush(self, &mut run, level, item, bold);
                    self.push(Body::Rule, line, end, c, (1.5, 1.5));
                }
                "table" if !close => {
                    flush(self, &mut run, level, item, bold);
                    table = Some((Vec::new(), false));
                }
                "table" => {
                    if let Some((rows, head)) = table.take() {
                        self.table(rows, Vec::new(), head, line, end, c);
                    }
                }
                "thead" | "tbody" => {}
                "tr" if table.is_some() => {
                    if !close && let Some((rows, _)) = &mut table {
                        rows.push(Vec::new());
                    }
                }
                "td" | "th" if table.is_some() => {
                    let text = std::mem::take(&mut run);
                    if let Some((rows, head)) = &mut table {
                        if close {
                            let cell = Inline { images: Vec::new(), ..inline(text.trim(), &self.opts) };
                            if let Some(r) = rows.last_mut() {
                                r.push(cell);
                            }
                        }
                        *head |= name == "th" && rows.len() == 1;
                    }
                }
                _ => run.push_str(&rest[..n]),
            }
        }
        flush(self, &mut run, level, item, bold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(src: &str) -> Vec<String> {
        parse(src, false)
            .items
            .iter()
            .map(|i| {
                let kind = match &i.body {
                    Body::Text(_) => "p".to_string(),
                    Body::Heading(n, _) => format!("h{n}"),
                    Body::Code { lang, .. } => format!("code:{lang}"),
                    Body::Table { .. } => "table".into(),
                    Body::Images(_) => "img".into(),
                    Body::Rule => "hr".into(),
                };
                let q = ">".repeat(i.quotes.len());
                let task = i.task.map_or("", |t| if t.1 { "[x]" } else { "[ ]" });
                format!("{}-{} {q}{}{task}{kind} {}", i.line, i.end, i.marker, i.text().replace('\n', "/")).trim_end().to_string()
            })
            .collect()
    }

    #[test]
    fn blocks_keep_their_source_lines() {
        let src = "---\ntitle: x\ntags:\n  - a\n---\n# One #\nText\nmore\n\nTwo\n===\n\n***\n    code\n\n```py title\na\n\n b\n```\n| a | b |\n|:-:|--:|\n| 1 | 2 | 3 |\nend\n";
        assert_eq!(
            shown(src),
            ["0-5 table title\tx/tags\t  - a", "5-6 h1 One", "6-8 p Text more", "9-11 h1 Two", "12-13 hr", "13-14 code: code", "15-20 code:py a// b", "20-24 table a\tb/1\t2/end"]
        );
    }

    #[test]
    fn lists_quotes_and_tasks_nest() {
        let src = "- a\n  more\n  - [x] b\n    ```\n    c\n    ```\n- [ ] d\n\n3. e\n4. f\n\n   g\n\n> q\nlazy\n> - r\n>> s\n";
        assert_eq!(
            shown(src),
            ["0-2 •p a more", "2-3 •[x]p b", "3-6 code: c", "6-7 •[ ]p d", "8-9 3.p e", "9-10 4.p f", "11-12 p g", "13-15 >p q lazy", "15-16 >•p r", "16-17 >>p s"]
        );
        let d = parse("1. a\n1. b\n\n- x\n- y\n", false);
        assert_eq!(d.items[1].marker, "2.");
        assert!(d.items[0].bottom == 0.0 && d.items[1].bottom == 1.0, "a tight list has only its own margin");
        assert_eq!(parse("- a\n\n- b", false).items[0].bottom, 1.0);
    }

    #[test]
    fn html_images_anchors_and_notes() {
        let src = "<p align=\"center\">\n  <img src=\"a.png\" width=\"40\">\n  <b>Hi</b> there\n</p>\n\n## Same\n## Same\n\nSee ![x](y.png) and[^1] [r].\n\n[r]: z.md 'T'\n[^1]: The *note*\n";
        assert_eq!(shown(src), ["0-4 img", "0-4 p Hi there", "5-6 h2 Same", "6-7 h2 Same", "8-9 p See", "8-9 img x", "8-9 p and[1] r.", "12-13 hr", "11-12 1.p The note"]);
        let d = parse(src, false);
        assert!(d.items[0].center && d.items[1].center && !d.items[2].center);
        assert_eq!((d.anchors["same"], d.anchors["same-1"], d.anchors["fn-1"]), (2, 3, 8));
        assert_eq!(shown("<table><tr><th>A</th></tr><tr><td>1</td></tr></table>"), ["0-1 table A/1"]);
        assert_eq!(shown("a\n<!-- no -->\nb"), ["0-1 p a", "2-3 p b"]);
        assert_eq!(slug("What's New? 1.2 Ở đây"), "whats-new-12-ở-đây");
    }

    #[test]
    fn long_code_and_tables_are_split() {
        let src = format!("```\n{}```\n\n|a|\n|-|\n{}", "x\n".repeat(300), "|1|\n".repeat(200));
        let d = parse(&src, false);
        let lines: Vec<_> = d.items.iter().map(|i| (i.line, i.end)).collect();
        assert_eq!(lines, [(0, 121), (121, 241), (241, 302), (303, 424), (424, 505)]);
        assert!(matches!(d.items[1].body, Body::Code { first: false, last: false, .. }));
    }

    #[test]
    fn odd_input_does_not_panic() {
        for s in ["", "\n\n", "[", "![", "[a](", "[a]: ", "[^a]:", "- ", "-", ">", "> >", "```", "|", "|-", "<", "</", "<p", "<!--", "&#0;", "1.", "\t\t", "- \n\n  - \n", "***", "**", "[]()", "<pre>", "<table><td>", "\\", "---\na", "ễ\u{300}`ễ"] {
            parse(s, false);
            parse(&format!("{s}\n{s}"), true);
        }
    }
}
