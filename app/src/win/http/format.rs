//! Readable forms of HTTP bodies, and coloured read-only text for the console view.

use crate::model::highlight::{Highlights, languages};
use crate::model::run::{AnsiColor, Console, Runner, Stream};
use crate::theme::Theme;
use parking_lot::Mutex;
use std::path::Path;
use std::sync::Arc;

/// Bodies up to this size are laid out and coloured; larger ones are shown as they came.
const MAX_PRETTY: usize = 4 * 1024 * 1024;
/// The painter measures whole lines, so a longer one (minified text) is shown in pieces.
const MAX_LINE: usize = 4000;

/// JSON with one value per line. Numbers, escapes and key order stay as sent.
pub fn json(text: &str) -> Option<String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if !text.starts_with(['{', '[']) {
        return None;
    }
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    let mut it = text.chars().peekable();
    let mut string = false;
    while let Some(c) = it.next() {
        if string {
            out.push(c);
            match c {
                '\\' => out.extend(it.next()),
                '"' => string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                string = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                while it.peek().is_some_and(|c| c.is_whitespace()) {
                    it.next();
                }
                if let Some(e) = it.next_if(|c| matches!(c, '}' | ']')) {
                    out.push(e);
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    Some(out)
}

/// XML or HTML with nested tags indented; the text of `pre`, `script`, … stays as sent.
pub fn markup(text: &str, html: bool) -> Option<String> {
    const VOID: [&str; 13] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];
    const KEEP: [&str; 4] = ["pre", "script", "style", "textarea"];
    let text = text.trim_start_matches('\u{feff}').trim();
    if !text.starts_with('<') {
        return None;
    }
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    // The open tag whose text is still on its own line (`<a>text</a>` stays together).
    let mut inline = false;
    let mut rest = text;
    let line = |out: &mut String, depth: usize| {
        if !out.is_empty() {
            out.push('\n');
        }
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('<') {
            let end = if r.starts_with("!--") { rest.find("-->")? + 3 } else if r.starts_with("![CDATA[") { rest.find("]]>")? + 3 } else {
                // `>` inside an attribute value does not end the tag.
                let mut quote = None;
                rest.char_indices().find(|&(_, c)| match quote {
                    Some(q) => { if c == q { quote = None } false }
                    None => { if matches!(c, '"' | '\'') { quote = Some(c) } c == '>' }
                })?.0 + 1
            };
            let tag = &rest[..end];
            rest = &rest[end..];
            let name = tag.trim_start_matches(['<', '/']).split(|c: char| c.is_whitespace() || matches!(c, '>' | '/')).next().unwrap_or("").to_ascii_lowercase();
            if tag.starts_with("</") {
                depth = depth.saturating_sub(1);
                if !inline {
                    line(&mut out, depth);
                }
                out.push_str(tag);
                inline = false;
            } else if tag.starts_with("<!") || tag.starts_with("<?") || tag.ends_with("/>") || html && VOID.contains(&name.as_str()) {
                line(&mut out, depth);
                out.push_str(tag);
                inline = false;
            } else {
                line(&mut out, depth);
                out.push_str(tag);
                if html && KEEP.contains(&name.as_str()) {
                    let close = format!("</{name}");
                    let at = rest.to_ascii_lowercase().find(&close).unwrap_or(rest.len());
                    out.push_str(&rest[..at]);
                    rest = &rest[at..];
                }
                depth += 1;
                inline = true;
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let t = rest[..end].trim();
            rest = &rest[end..];
            if t.is_empty() {
                continue;
            }
            if !(inline && rest.starts_with("</") && !t.contains('\n')) {
                inline = false;
                line(&mut out, depth);
            }
            out.push_str(t);
        }
    }
    Some(out)
}

/// The text to show for a body and the file extension its colours come from.
pub fn body(text: &str, content_type: &str, raw: bool) -> (String, &'static str) {
    let ct = content_type.to_ascii_lowercase();
    let head = text.trim_start_matches('\u{feff}').trim_start();
    let kind = if ct.contains("json") || head.starts_with(['{', '[']) && !ct.contains("javascript") && !ct.contains("css") { "json" }
        else if ct.contains("html") { "html" }
        else if ct.contains("xml") || head.starts_with("<?xml") { "xml" }
        else if ct.contains("javascript") { "js" }
        else if ct.contains("css") { "css" }
        else { "txt" };
    if raw || text.len() > MAX_PRETTY {
        return (text.to_owned(), if text.len() > MAX_PRETTY { "txt" } else { kind });
    }
    let nice = match kind {
        "json" => json(text),
        "html" => markup(text, true),
        "xml" => markup(text, false),
        _ => None,
    };
    (nice.unwrap_or_else(|| text.to_owned()), kind)
}

pub fn blank() -> Arc<Mutex<Console>> {
    Runner::new().console
}

/// `text` as console lines in the colours of a file ending in `.ext`.
pub fn code(text: &str, ext: &str, theme: &Theme) -> Arc<Mutex<Console>> {
    let console = blank();
    let mut c = console.lock();
    let hl = (ext != "txt" && text.len() <= MAX_PRETTY).then(|| {
        let lang = languages().detect(Path::new(&format!("x.{ext}")), None);
        Highlights::compute(&lang, &ropey::Rope::from_str(text), 0).lines
    });
    for (i, l) in text.split('\n').enumerate() {
        let l = l.strip_suffix('\r').unwrap_or(l);
        let mut spans = Vec::new();
        if let Some(h) = hl.as_ref().and_then(|h| h.get(i)) {
            let mut chars = l.char_indices().map(|(b, _)| b).chain([l.len()]).enumerate().peekable();
            let mut byte = |col: usize| {
                while chars.next_if(|(n, _)| *n < col).is_some() {}
                chars.peek().map_or(l.len(), |(_, b)| *b)
            };
            let mut last = 0;
            for s in h {
                let (a, b) = (byte(s.start as usize), byte(s.end as usize));
                if a >= last && b > a {
                    spans.push((a, b, AnsiColor::Rgb(theme.syntax(s.kind))));
                    last = b;
                }
            }
        }
        push(&mut c, l, spans);
    }
    drop(c);
    console
}

fn push(c: &mut Console, l: &str, spans: Vec<(usize, usize, AnsiColor)>) {
    let mut from = 0;
    loop {
        let mut to = (from + MAX_LINE).min(l.len());
        while !l.is_char_boundary(to) {
            to -= 1;
        }
        let part: Vec<_> = spans.iter().filter(|s| s.0 < to && s.1 > from).map(|s| (s.0.max(from) - from, s.1.min(to) - from, s.2)).collect();
        c.push(Stream::Out, l[from..to].to_owned());
        if !part.is_empty() {
            let id = c.pushed - 1;
            c.colors.insert(id, part);
        }
        from = to;
        if from >= l.len() {
            return;
        }
    }
}

/// Adds a line whose first `head` bytes have their own colour.
pub fn colored(c: &mut Console, l: &str, head: usize, color: u32) {
    push(c, l, if head > 0 { vec![(0, head, AnsiColor::Rgb(color))] } else { vec![] });
}

pub fn size(bytes: f64) -> String {
    if bytes < 1024.0 { format!("{bytes} B") }
    else if bytes < 1048576.0 { format!("{:.1} KB", bytes / 1024.0) }
    else { format!("{:.1} MB", bytes / 1048576.0) }
}

pub fn time(ms: f64) -> String {
    if ms < 1000.0 { format!("{} ms", ms.round()) } else { format!("{:.2} s", ms / 1000.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keeps_numbers_and_escapes() {
        assert_eq!(json(r#"{"a":12345678901234567890,"b":[1.10,{}],"c":"x,\"y\":{"}"#).unwrap(), "{\n  \"a\": 12345678901234567890,\n  \"b\": [\n    1.10,\n    {}\n  ],\n  \"c\": \"x,\\\"y\\\":{\"\n}");
        assert!(json("{oops").is_none());
        assert!(json("12").is_none());
    }

    #[test]
    fn markup_nests() {
        assert_eq!(markup("<a x='>'><b>t</b><c/>é</a>", false).unwrap(), "<a x='>'>\n  <b>t</b>\n  <c/>\n  é\n</a>");
        assert_eq!(markup("<p>x<br>y</p><pre> a\n  b</pre>", true).unwrap(), "<p>\n  x\n  <br>\n  y\n</p>\n<pre> a\n  b</pre>");
        assert!(markup("<a", false).is_none());
    }

    #[test]
    fn long_lines_split_and_keep_colours() {
        let long = format!("{{\"a\": \"{}\"}}", "é".repeat(5000));
        let c = code(&long, "json", &Theme::DARK);
        let c = c.lock();
        assert!(c.lines.len() >= 3);
        assert_eq!(c.lines.iter().map(|l| l.1.as_str()).collect::<String>(), long);
        assert_eq!(c.colors.len(), c.lines.len());
        assert_eq!(size(1536.0), "1.5 KB");
        assert_eq!(time(1234.0), "1.23 s");
    }
}
