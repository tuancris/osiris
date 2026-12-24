//! Colours of HTTP request files (`.http`, `.rest`): separators, request lines, headers, bodies,
//! response handlers and `{{variables}}`.

use super::highlight::{Highlights, Span, languages};
use ide_language::SyntaxHighlightKind as K;
use ropey::Rope;
use std::path::Path;

fn n(s: &str) -> usize {
    s.chars().count()
}

/// Puts a span over the ones already there.
fn over(line: &mut Vec<Span>, start: usize, end: usize, kind: K) {
    let (a, b) = (start as u32, end as u32);
    if a >= b {
        return;
    }
    let mut out = Vec::with_capacity(line.len() + 2);
    for s in line.drain(..) {
        if s.end <= a || s.start >= b {
            out.push(s);
            continue;
        }
        if s.start < a {
            out.push(Span { start: s.start, end: a, kind: s.kind });
        }
        if s.end > b {
            out.push(Span { start: b, end: s.end, kind: s.kind });
        }
    }
    out.push(Span { start: a, end: b, kind });
    out.sort_by_key(|s| s.start);
    *line = out;
}

fn variables(text: &str, line: &mut Vec<Span>) {
    let mut at = 0;
    while let Some(i) = text[at..].find("{{") {
        let start = at + i;
        let Some(j) = text[start..].find("}}") else { return };
        let end = start + j + 2;
        over(line, n(&text[..start]), n(&text[..end]), K::Variable);
        at = end;
    }
}

/// Colours `lines[from..to]` as a file of another language.
fn embed(lines: &[&str], out: &mut [Vec<Span>], from: usize, to: usize, file: &str) {
    if from >= to {
        return;
    }
    let rope = Rope::from_str(&lines[from..to].join("\n"));
    let lang = languages().detect(Path::new(file), None);
    for (i, l) in Highlights::compute(&lang, &rope, 0).lines.into_iter().enumerate().take(to - from) {
        out[from + i] = l;
    }
}

pub fn spans(text: &str) -> Vec<Vec<Span>> {
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut out: Vec<Vec<Span>> = vec![Vec::new(); lines.len()];
    #[derive(PartialEq)]
    enum At {
        Head,
        Headers,
        Body,
    }
    let mut at = At::Head;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim_start();
        let lead = n(l) - n(t);
        if t.starts_with("###") {
            over(&mut out[i], lead, n(l), K::Heading);
            at = At::Head;
            i += 1;
            continue;
        }
        match at {
            At::Head | At::Headers if t.starts_with('#') || t.starts_with("//") => {
                over(&mut out[i], lead, n(l), K::Comment);
                let tag = t.trim_start_matches(['#', '/']).trim_start();
                if tag.starts_with('@') {
                    let s = n(l) - n(tag);
                    over(&mut out[i], s, s + n(tag.split([' ', '=']).next().unwrap_or(tag)), K::Attribute);
                }
            }
            At::Head if t.starts_with('@') && t.contains('=') => {
                let (name, value) = t.split_once('=').unwrap();
                over(&mut out[i], lead, lead + n(name.trim_end()), K::Property);
                over(&mut out[i], lead + n(name), lead + n(name) + 1, K::Operator);
                over(&mut out[i], lead + n(name) + 1, lead + n(name) + 1 + n(value), K::String);
            }
            At::Head if !t.is_empty() => {
                let mut x = lead;
                let mut rest = t;
                if let Some((m, r)) = t.split_once(char::is_whitespace)
                    && ide_http::parse::METHODS.contains(&m)
                {
                    over(&mut out[i], x, x + n(m), K::Keyword);
                    x += n(m) + 1;
                    rest = r;
                }
                let url = rest.rsplit_once(" HTTP/").map_or(rest, |(u, _)| u);
                over(&mut out[i], x, x + n(url.trim_end()), K::Link);
                if url.len() < rest.len() {
                    over(&mut out[i], x + n(url) + 1, x + n(rest), K::Keyword);
                }
                at = At::Headers;
            }
            At::Headers if t.is_empty() => {
                at = At::Body;
                // The body runs to the next separator, a handler or a redirect.
                let end = (i + 1..lines.len()).find(|&k| { let t = lines[k].trim_start(); t.starts_with("###") || t.starts_with("> ") || t.starts_with(">>") || t.starts_with("<>") || t.starts_with("< ") }).unwrap_or(lines.len());
                match lines[i + 1..end].iter().map(|l| l.trim_start()).find(|l| !l.is_empty()).and_then(|l| l.chars().next()) {
                    Some('{' | '[') => embed(&lines, &mut out, i + 1, end, "x.json"),
                    Some('<') => embed(&lines, &mut out, i + 1, end, "x.xml"),
                    _ => {}
                }
                for k in i + 1..end {
                    variables(lines[k], &mut out[k]);
                }
                i = end;
                continue;
            }
            At::Headers => {
                if l.starts_with([' ', '\t']) {
                    over(&mut out[i], lead, n(l), K::Link);
                } else if let Some((name, value)) = l.split_once(':') {
                    over(&mut out[i], 0, n(name), K::Property);
                    over(&mut out[i], n(name), n(name) + 1, K::Punctuation);
                    over(&mut out[i], n(name) + 1, n(name) + 1 + n(value), K::String);
                }
            }
            At::Body if t.starts_with("> {%") => {
                over(&mut out[i], lead, lead + 4, K::Punctuation);
                let end = (i..lines.len()).find(|&k| lines[k].contains("%}")).unwrap_or(lines.len() - 1);
                embed(&lines, &mut out, i + 1, end, "x.js");
                if end > i || t[4..].contains("%}") {
                    let l = lines[end];
                    if let Some(p) = l.find("%}") {
                        over(&mut out[end], n(&l[..p]), n(&l[..p]) + 2, K::Punctuation);
                    }
                }
                i = end + 1;
                continue;
            }
            At::Body if t.starts_with('>') || t.starts_with('<') => {
                let mark = t.chars().take_while(|c| matches!(c, '<' | '>')).count();
                over(&mut out[i], lead, lead + mark, K::Punctuation);
                over(&mut out[i], lead + mark, n(l), K::String);
            }
            _ => {}
        }
        variables(l, &mut out[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_every_part_of_a_request() {
        let text = "@host = localhost\n### List users\n# @name users\nGET http://{{host}}/users?é=1 HTTP/1.1\nAccept: application/json\n\n###\nPOST {{host}}\nX: {{a}}\n\n{\"a\": [1, \"{{b}}\"]}\n\n> {%\n  client.test(\"x\", function() {});\n%}\n";
        let s = spans(text);
        let lines: Vec<&str> = text.split('\n').collect();
        let get = |l: usize, k: K| -> Vec<String> { s[l].iter().filter(|s| s.kind == k).map(|s| lines[l].chars().skip(s.start as usize).take((s.end - s.start) as usize).collect()).collect() };
        assert_eq!(get(0, K::Property), ["@host"]);
        assert_eq!(get(1, K::Heading), ["### List users"]);
        assert_eq!(get(2, K::Attribute), ["@name"]);
        assert_eq!(get(3, K::Keyword), ["GET", "HTTP/1.1"]);
        assert_eq!(get(3, K::Variable), ["{{host}}"]);
        assert_eq!(get(3, K::Link), ["http://", "/users?é=1"]);
        assert_eq!(get(4, K::Property), ["Accept"]);
        assert_eq!(get(7, K::Keyword), ["POST"]);
        assert_eq!(get(10, K::Variable), ["{{b}}"]);
        assert!(!get(10, K::Number).is_empty(), "the body is JSON");
        assert_eq!(get(12, K::Punctuation), ["> {%"]);
        assert!(!s[13].is_empty(), "the handler is JavaScript");
        assert_eq!(get(14, K::Punctuation), ["%}"]);
        for l in &s {
            assert!(l.windows(2).all(|w| w[0].end <= w[1].start), "no overlaps");
        }
        // Unfinished input never panics.
        for i in 0..text.len() {
            if text.is_char_boundary(i) { spans(&text[..i]); }
        }
    }
}
