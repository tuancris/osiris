//! Inline Markdown: markup stripped from a paragraph, with the UTF-16 ranges it marked. Shared by
//! the preview and by the replies of the Agents window (`agents::md`).

use std::collections::HashMap;

/// A picture in a text; its alt text stands at the range.
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Img {
    pub at: u32,
    pub len: u32,
    pub src: String,
    pub alt: String,
    /// `width` / `height` of an HTML image: pixels, or a negative share of the page (-0.5 = 50%).
    pub w: Option<f32>,
    pub h: Option<f32>,
    pub link: Option<String>,
}

#[derive(Default, Debug, PartialEq, Clone)]
pub struct Inline {
    pub text: String,
    pub bold: Vec<(u32, u32)>,
    pub italic: Vec<(u32, u32)>,
    pub strike: Vec<(u32, u32)>,
    pub code: Vec<(u32, u32)>,
    pub links: Vec<(u32, u32, String)>,
    pub images: Vec<Img>,
}

/// What the text around a paragraph decides about it.
#[derive(Default, Clone)]
pub struct Opts {
    /// `[label]: url` definitions by lower-case label.
    pub refs: HashMap<String, String>,
    /// Footnotes by label: their number.
    pub notes: HashMap<String, usize>,
    /// HTML tags are markup, not text.
    pub html: bool,
    /// A single line end is a space.
    pub join: bool,
}

pub fn len16(s: &str) -> u32 {
    s.chars().map(|c| c.len_utf16() as u32).sum()
}

fn moved(v: &[(u32, u32)], by: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
    v.iter().map(move |&(a, n)| (a + by, n))
}

/// The part of `r` inside `a..b`, relative to `a`.
fn cut(r: (u32, u32), a: u32, b: u32) -> Option<(u32, u32)> {
    let (s, e) = (r.0.max(a), (r.0 + r.1).min(b));
    (e > s).then(|| (s - a, e - s))
}

impl Inline {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }

    fn append(&mut self, o: Inline) {
        let by = len16(&self.text);
        self.text.push_str(&o.text);
        self.bold.extend(moved(&o.bold, by));
        self.italic.extend(moved(&o.italic, by));
        self.strike.extend(moved(&o.strike, by));
        self.code.extend(moved(&o.code, by));
        self.links.extend(o.links.into_iter().map(|(a, n, u)| (a + by, n, u)));
        self.images.extend(o.images.into_iter().map(|i| Img { at: i.at + by, ..i }));
    }

    /// The text in `a..b` (UTF-16) with its marks, without the spaces around it.
    pub fn slice(&self, a: u32, b: u32) -> Inline {
        let u: Vec<u16> = self.text.encode_utf16().collect();
        let (mut a, mut b) = (a as usize, (b as usize).min(u.len()));
        let space = |c: u16| matches!(c, 32 | 9 | 10 | 13);
        while a < b && space(u[a]) {
            a += 1;
        }
        while b > a && space(u[b - 1]) {
            b -= 1;
        }
        let (a32, b32) = (a as u32, b as u32);
        let part = |v: &[(u32, u32)]| v.iter().filter_map(|r| cut(*r, a32, b32)).collect();
        Inline {
            text: String::from_utf16_lossy(&u[a..b]),
            bold: part(&self.bold),
            italic: part(&self.italic),
            strike: part(&self.strike),
            code: part(&self.code),
            links: self.links.iter().filter_map(|(s, n, l)| cut((*s, *n), a32, b32).map(|r| (r.0, r.1, l.clone()))).collect(),
            images: Vec::new(),
        }
    }
}

enum Node {
    Text(Inline),
    /// A run of `*`, `_` or `~`: characters left, and whether it can open and close.
    Delim { ch: char, n: usize, all: usize, open: bool, close: bool },
    Tag { name: String, open: bool, href: String },
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Bold,
    Italic,
    Strike,
}

/// Tags whose text stays when they are dropped.
fn known_tag(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr" | "b" | "big" | "br" | "cite" | "code" | "del" | "details" | "dfn" | "div" | "em" | "font" | "hr" | "i" | "img" | "ins" | "kbd" | "li" | "mark" | "ol" | "p" | "picture" | "q" | "s" | "samp" | "section" | "small"
            | "source" | "span" | "strike" | "strong" | "sub" | "summary" | "sup" | "table" | "tbody" | "td" | "th" | "thead" | "tr" | "tt" | "u" | "ul" | "var" | "video" | "wbr" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            | "blockquote" | "pre" | "dl" | "dt" | "dd" | "nav" | "header" | "footer" | "main" | "article" | "aside" | "figure" | "figcaption" | "audio" | "iframe"
    )
}

/// A tag at the start of `s`: name, whether it closes, the text between name and `>`, and its length.
pub fn tag(s: &str) -> Option<(String, bool, &str, usize)> {
    let rest = s.strip_prefix('<')?;
    let close = rest.starts_with('/');
    let body = rest.strip_prefix('/').unwrap_or(rest);
    let n = body.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(body.len());
    if n == 0 || !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut quote = None;
    for (i, c) in body[n..].char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '<' => return None,
            None if c == '>' => {
                let at = s.len() - body.len() + n + i + 1;
                return Some((body[..n].to_ascii_lowercase(), close, &body[n..n + i], at));
            }
            None => {}
        }
    }
    None
}

/// The value of an attribute in a tag's text.
pub fn attr(attrs: &str, name: &str) -> Option<String> {
    let low = attrs.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = low[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let rest = attrs[from..].trim_start();
        if (at > 0 && !attrs[..at].ends_with(|c: char| c.is_whitespace() || c == '"' || c == '\'')) || !rest.starts_with('=') {
            continue;
        }
        let v = rest[1..].trim_start();
        let v = match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or(""),
            _ => v.split(|c: char| c.is_whitespace() || c == '/' || c == '>').next().unwrap_or(""),
        };
        return Some(entities(v));
    }
    None
}

pub fn image_of(attrs: &str) -> Option<Img> {
    let size = |k: &str| {
        let v = attr(attrs, k)?;
        match v.strip_suffix('%') {
            Some(p) => p.trim().parse::<f32>().ok().map(|p| -p / 100.0),
            None => v.trim_end_matches("px").trim().parse::<f32>().ok(),
        }
        .filter(|v| v.is_finite() && *v != 0.0)
    };
    Some(Img { src: attr(attrs, "src")?, alt: attr(attrs, "alt").unwrap_or_default(), w: size("width"), h: size("height"), ..Default::default() })
}

fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.char_indices().take(12).find(|(_, c)| *c == ';')?.0;
    let c = match &s[1..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "bull" => '•',
        "middot" => '·',
        "rarr" => '→',
        "larr" => '←',
        "times" => '×',
        "laquo" => '«',
        "raquo" => '»',
        "emsp" | "ensp" => ' ',
        n => {
            let n = n.strip_prefix('#')?;
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(v).filter(|c| !c.is_control())?
        }
    };
    Some((c, end + 1))
}

pub fn entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        let (c, n) = if c == '&' { entity(&s[i..]).unwrap_or((c, 1)) } else { (c, c.len_utf8()) };
        out.push(c);
        i += n;
    }
    out
}

/// The byte index of the `]` that closes the `[` at the start of `s`.
fn bracket(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let (mut depth, mut i) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'`' => {
                let n = b[i..].iter().take_while(|c| **c == b'`').count();
                i = code_end(s, i, n).map_or(i + n, |e| e + n);
                continue;
            }
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Where the run of exactly `n` backticks after the one at `i` starts.
fn code_end(s: &str, i: usize, n: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut k = i + n;
    while k < b.len() {
        if b[k] == b'`' {
            let m = b[k..].iter().take_while(|c| **c == b'`').count();
            if m == n {
                return Some(k);
            }
            k += m;
        } else {
            k += 1;
        }
    }
    None
}

/// The destination in `(url "title")` at the start of `s`, and its length.
fn destination(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'(') {
        return None;
    }
    let mut i = 1;
    while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
        i += 1;
    }
    let start = i;
    let url;
    if b.get(i) == Some(&b'<') {
        let e = s[i..].find('>')? + i;
        url = &s[i + 1..e];
        i = e + 1;
    } else {
        let mut depth = 0;
        while let Some(&c) = b.get(i) {
            match c {
                b'\\' => i += 1,
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                c if c.is_ascii_whitespace() => break,
                _ => {}
            }
            i += 1;
        }
        url = s.get(start..i)?;
    }
    while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
        i += 1;
    }
    if let Some(&q @ (b'"' | b'\'' | b'(')) = b.get(i) {
        let q = if q == b'(' { b')' } else { q };
        i += 1;
        while b.get(i).is_some_and(|c| *c != q) {
            i += if b[i] == b'\\' { 2 } else { 1 };
        }
        i += 1;
        while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
            i += 1;
        }
    }
    (b.get(i) == Some(&b')')).then(|| (unescape(url), i + 1))
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match it.peek() {
            Some(n) if c == '\\' && n.is_ascii_punctuation() => out.extend(it.next()),
            _ => out.push(c),
        }
    }
    if out.contains('&') { entities(&out) } else { out }
}

/// Labels compare without case and with single spaces.
pub fn label(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

pub fn inline(s: &str) -> Inline {
    parse(s, &Opts::default())
}

pub fn parse(s: &str, o: &Opts) -> Inline {
    level(s, o, 0)
}

fn level(s: &str, o: &Opts, depth: usize) -> Inline {
    let mut nodes: Vec<Node> = Vec::new();
    let mut text = String::new();
    fn flush(text: &mut String, nodes: &mut Vec<Node>) {
        if !text.is_empty() {
            nodes.push(Node::Text(Inline::plain(std::mem::take(text))));
        }
    }
    let mut i = 0;
    let mut before = ' ';
    while let Some(c) = s[i..].chars().next() {
        let rest = &s[i..];
        let next = rest[c.len_utf8()..].chars().next();
        let prev = std::mem::replace(&mut before, c);
        match c {
            '\\' => {
                match next {
                    Some('\n') => text.push('\n'),
                    Some(n) if n.is_ascii_punctuation() => text.push(n),
                    _ => {
                        text.push('\\');
                        i += 1;
                        continue;
                    }
                }
                before = 'x';
                i += 2;
                continue;
            }
            '\n' if o.join => {
                let kept = text.trim_end_matches(' ').len();
                let hard = text.len() - kept >= 2;
                text.truncate(kept);
                text.push(if hard { '\n' } else { ' ' });
                i += 1;
                i += s[i..].len() - s[i..].trim_start_matches([' ', '\t']).len();
                continue;
            }
            '`' => {
                let n = rest.bytes().take_while(|b| *b == b'`').count();
                if let Some(e) = code_end(rest, 0, n) {
                    let mut code = rest[n..e].replace('\n', " ");
                    if code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
                        code = code[1..code.len() - 1].to_string();
                    }
                    flush(&mut text, &mut nodes);
                    let len = len16(&code);
                    nodes.push(Node::Text(Inline { text: code, code: vec![(0, len)], ..Default::default() }));
                    i += e + n;
                } else {
                    text.push_str(&rest[..n]);
                    i += n;
                }
                continue;
            }
            '*' | '_' | '~' => {
                let n = rest.chars().take_while(|d| *d == c).count();
                let after = rest[n..].chars().next().unwrap_or(' ');
                let punct = |c: char| c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace() && !c.is_ascii());
                let left = !after.is_whitespace() && (!punct(after) || prev.is_whitespace() || punct(prev));
                let right = !prev.is_whitespace() && (!punct(prev) || after.is_whitespace() || punct(after));
                let (open, close) = match c {
                    '_' => (left && (!right || punct(prev)), right && (!left || punct(after))),
                    '~' if n > 2 => (false, false),
                    _ => (left, right),
                };
                flush(&mut text, &mut nodes);
                nodes.push(Node::Delim { ch: c, n, all: n, open, close });
                i += n;
                continue;
            }
            '!' if next == Some('[') && depth < 8 => {
                if let Some((alt, url, n)) = link(&rest[1..], o) {
                    flush(&mut text, &mut nodes);
                    let alt = level(alt, o, depth + 1).text;
                    let len = len16(&alt);
                    let mut inl = Inline::plain(alt.clone());
                    if o.html {
                        inl.images.push(Img { len, src: url, alt, ..Default::default() });
                    } else {
                        inl.links.push((0, len, url));
                    }
                    nodes.push(Node::Text(inl));
                    i += n + 1;
                    before = 'x';
                    continue;
                }
            }
            '[' if depth < 8 => {
                if let Some(e) = rest.strip_prefix("[^").and_then(|r| r.find(']'))
                    && let Some(n) = o.notes.get(&label(&rest[2..2 + e]))
                {
                    flush(&mut text, &mut nodes);
                    let t = format!("[{n}]");
                    nodes.push(Node::Text(Inline { links: vec![(0, len16(&t), format!("#fn-{n}"))], ..Inline::plain(t) }));
                    i += e + 3;
                    before = 'x';
                    continue;
                }
                if let Some((inner, url, n)) = link(rest, o) {
                    flush(&mut text, &mut nodes);
                    let mut inl = level(inner, o, depth + 1);
                    // No links within links.
                    inl.links = vec![(0, len16(&inl.text), url.clone())];
                    for im in &mut inl.images {
                        im.link = Some(url.clone());
                    }
                    nodes.push(Node::Text(inl));
                    i += n;
                    before = 'x';
                    continue;
                }
            }
            '<' => {
                if let Some(e) = rest.find('>') {
                    let inner = &rest[1..e];
                    let mail = inner.contains('@') && !inner.contains('/') && inner.contains('.');
                    if !inner.contains(char::is_whitespace) && (mail || ["http://", "https://", "mailto:"].iter().any(|p| inner.starts_with(p))) {
                        flush(&mut text, &mut nodes);
                        let url = if mail && !inner.starts_with("mailto:") { format!("mailto:{inner}") } else { inner.to_string() };
                        nodes.push(Node::Text(Inline { links: vec![(0, len16(inner), url)], ..Inline::plain(inner) }));
                        i += e + 1;
                        before = 'x';
                        continue;
                    }
                }
                if o.html {
                    if rest.starts_with("<!--") {
                        i += rest.find("-->").map_or(rest.len(), |e| e + 3);
                        before = prev;
                        continue;
                    }
                    if let Some((name, close, attrs, n)) = tag(rest)
                        && known_tag(&name)
                    {
                        flush(&mut text, &mut nodes);
                        i += n;
                        before = prev;
                        match name.as_str() {
                            "br" => text.push('\n'),
                            "img" => {
                                if let Some(im) = image_of(attrs) {
                                    let len = len16(&im.alt);
                                    nodes.push(Node::Text(Inline { images: vec![Img { len, ..im.clone() }], ..Inline::plain(im.alt) }));
                                }
                            }
                            _ => nodes.push(Node::Tag { name, open: !close, href: attr(attrs, "href").unwrap_or_default() }),
                        }
                        continue;
                    }
                }
            }
            '&' => {
                if let Some((e, n)) = entity(rest) {
                    text.push(e);
                    i += n;
                    continue;
                }
            }
            'h' | 'w' if !prev.is_alphanumeric() && (rest.starts_with("http://") || rest.starts_with("https://") || rest.starts_with("www.")) => {
                let word = rest.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '*')).next().unwrap_or("");
                let full = if c == 'w' { format!("https://{word}") } else { word.to_string() };
                if let Some((0, url)) = crate::win::web_links::urls(&full).next() {
                    let shown = if c == 'w' { &url[8..] } else { url };
                    flush(&mut text, &mut nodes);
                    nodes.push(Node::Text(Inline { links: vec![(0, len16(shown), url.to_string())], ..Inline::plain(shown) }));
                    i += shown.len();
                    before = 'x';
                    continue;
                }
            }
            _ => {}
        }
        text.push(c);
        i += c.len_utf8();
    }
    flush(&mut text, &mut nodes);
    let spans = pair(&mut nodes);
    flatten(nodes, spans)
}

/// `[text](url)`, `[text][label]`, `[label][]` or `[label]` at the start of `s`: text, url, length.
fn link<'a>(s: &'a str, o: &Opts) -> Option<(&'a str, String, usize)> {
    let e = bracket(s)?;
    let inner = &s[1..e];
    let rest = &s[e + 1..];
    if let Some((url, n)) = destination(rest) {
        return Some((inner, url, e + 1 + n));
    }
    if o.refs.is_empty() {
        return None;
    }
    if rest.starts_with('[')
        && let Some(k) = rest.find(']')
        && k > 1
    {
        return o.refs.get(&label(&rest[1..k])).map(|u| (inner, u.clone(), e + 1 + k + 1));
    }
    let n = if rest.starts_with("[]") { 2 } else { 0 };
    o.refs.get(&label(inner)).map(|u| (inner, u.clone(), e + 1 + n))
}

/// Matches emphasis runs, CommonMark's way: (opening node, closing node, style).
fn pair(nodes: &mut [Node]) -> Vec<(usize, usize, Style)> {
    let mut out = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for i in 0..nodes.len() {
        let Node::Delim { ch, all, open: can_open, close, .. } = nodes[i] else { continue };
        while close {
            let Node::Delim { n, .. } = nodes[i] else { break };
            if n == 0 {
                break;
            }
            let found = open.iter().rposition(|&k| {
                let Node::Delim { ch: c, n: m, all: a, close: also, .. } = nodes[k] else { return false };
                c == ch && m > 0 && if ch == '~' { a == all } else { !((also || can_open) && (a + all) % 3 == 0 && !(a % 3 == 0 && all % 3 == 0)) }
            });
            let Some(at) = found else { break };
            let k = open[at];
            let Node::Delim { n: m, .. } = nodes[k] else { break };
            let used = if ch == '~' { n } else if n >= 2 && m >= 2 { 2 } else { 1 };
            out.push((k, i, if ch == '~' { Style::Strike } else if used == 2 { Style::Bold } else { Style::Italic }));
            if let Node::Delim { n, .. } = &mut nodes[k] {
                *n -= used;
            }
            if let Node::Delim { n, .. } = &mut nodes[i] {
                *n -= used;
            }
            open.truncate(if m > used { at + 1 } else { at });
        }
        if can_open && matches!(nodes[i], Node::Delim { n, .. } if n > 0) {
            open.push(i);
            // A page of lone asterisks stays linear.
            if open.len() > 200 {
                open.remove(0);
            }
        }
    }
    out
}

fn flatten(nodes: Vec<Node>, spans: Vec<(usize, usize, Style)>) -> Inline {
    let mut out = Inline::default();
    let mut tags: Vec<(String, u32, String)> = Vec::new();
    // Start and end of what each node put into the text.
    let mut at: Vec<(u32, u32)> = Vec::with_capacity(nodes.len());
    let mut pos = 0;
    for n in nodes {
        let start = pos;
        match n {
            Node::Text(t) => {
                pos += len16(&t.text);
                out.append(t);
            }
            Node::Delim { ch, n, .. } => {
                pos += n as u32;
                out.text.extend(std::iter::repeat_n(ch, n));
            }
            Node::Tag { name, open: true, href } => tags.push((name, pos, href)),
            Node::Tag { name, .. } => {
                if let Some(k) = tags.iter().rposition(|t| t.0 == name) {
                    let (_, from, href) = tags.remove(k);
                    let r = (from, pos - from);
                    match name.as_str() {
                        "b" | "strong" | "th" | "summary" => out.bold.push(r),
                        "i" | "em" | "cite" | "var" | "dfn" => out.italic.push(r),
                        "s" | "del" | "strike" => out.strike.push(r),
                        "code" | "kbd" | "samp" | "tt" => out.code.push(r),
                        "a" if !href.is_empty() => {
                            for im in out.images.iter_mut().filter(|i| i.at >= from) {
                                im.link = Some(href.clone());
                            }
                            out.links.push((r.0, r.1, href));
                        }
                        _ => {}
                    }
                }
            }
        }
        at.push((start, pos));
    }
    for (a, b, style) in spans {
        let r = (at[a].1, at[b].0 - at[a].1);
        if r.1 == 0 {
            continue;
        }
        match style {
            Style::Bold => out.bold.push(r),
            Style::Italic => out.italic.push(r),
            Style::Strike => out.strike.push(r),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rich(s: &str) -> Inline {
        let mut o = Opts { html: true, join: true, ..Default::default() };
        o.refs.insert("docs".into(), "https://d.x".into());
        o.notes.insert("n".into(), 1);
        parse(s, &o)
    }

    #[test]
    fn emphasis_nests() {
        let i = inline("***a** b* c");
        assert_eq!((i.text.as_str(), &i.bold, &i.italic), ("a b c", &vec![(0, 1)], &vec![(0, 3)]));
        let i = inline("**bold *both* ~~gone~~**");
        assert_eq!(i.text, "bold both gone");
        assert_eq!((&i.bold, &i.italic, &i.strike), (&vec![(0, 14)], &vec![(5, 4)], &vec![(10, 4)]));
        assert_eq!(inline("2 * 3 * 4").text, "2 * 3 * 4");
        assert_eq!(inline("a_b_c __init__").bold.len(), 1);
        assert_eq!(inline(r"\*no\* `` a`b ``").text, "*no* a`b");
        assert!(inline(&"*a ".repeat(20_000)).text.len() > 20_000);
    }

    #[test]
    fn links_images_html_and_references() {
        let i = rich("[**a** b](x.md \"t\") [docs] [here][docs] <https://q.w> https://e.r/t. note[^n]");
        assert_eq!(i.text, "a b docs here https://q.w https://e.r/t. note[1]");
        let urls: Vec<&str> = i.links.iter().map(|l| l.2.as_str()).collect();
        assert_eq!(urls, ["x.md", "https://d.x", "https://d.x", "https://q.w", "https://e.r/t", "#fn-1"]);
        assert_eq!(i.bold, [(0, 1)]);
        let i = rich("[![CI](b.svg)](u) <img src='p.png' width=\"50%\" alt=pic><br>x<b>y</b> &amp; Vec<String>");
        assert_eq!(i.images[0].link.as_deref(), Some("u"));
        assert_eq!((i.images[1].src.as_str(), i.images[1].w), ("p.png", Some(-0.5)));
        assert!(i.text.ends_with("\nxy & Vec<String>"), "{}", i.text);
        assert_eq!(rich("one\ntwo  \nthree\\\nfour").text, "one two\nthree\nfour");
        assert_eq!(inline("Vec<b> &lt;").text, "Vec<b> <");
        let p = rich("see *this* one").slice(4, 14);
        assert_eq!((p.text.as_str(), p.italic), ("this one", vec![(0, 4)]));
    }
}
