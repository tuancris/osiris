//! Agent replies as laid-out Markdown, painted with DirectWrite: paragraphs that wrap,
//! headings, bullet and numbered lists, quotes, fenced code blocks and tables (monospace), and
//! inline `code`, **bold**, *italic* and [links](…). Layouts are built once per text and width
//! and kept by the page while the entry is on screen.

use crate::win::gfx::{Font, Gfx};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::PCWSTR;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Para,
    Heading,
    Bullet,
    Quote,
    Code,
    Rule,
}

pub struct Block {
    pub kind: Kind,
    pub layout: Option<IDWriteTextLayout>,
    /// Left indent of the text (lists, quotes, code padding).
    pub indent: f32,
    pub h: f32,
    /// "•" or "3." for list items.
    pub marker: String,
    /// Ranges (UTF-16) of inline code, to tint.
    pub code: Vec<(u32, u32)>,
    pub links: Vec<(u32, u32, String)>,
    pub text: String,
    /// Syntax colours of a code block (UTF-16 start, length). Applied on every paint, because
    /// brushes die with the render target.
    pub syntax: Vec<(u32, u32, ide_language::SyntaxHighlightKind)>,
}

pub struct Rendered {
    pub blocks: Vec<Block>,
    pub h: f32,
}

const GAP: f32 = 8.0;

thread_local! {
    static FORMATS: std::cell::RefCell<Option<Formats>> = const { std::cell::RefCell::new(None) };
}

struct Formats {
    body: IDWriteTextFormat,
    h1: IDWriteTextFormat,
    h2: IDWriteTextFormat,
    code: IDWriteTextFormat,
    code_family: Vec<u16>,
}

fn family(f: &IDWriteTextFormat) -> Vec<u16> {
    unsafe {
        let n = f.GetFontFamilyNameLength() as usize + 1;
        let mut buf = vec![0u16; n];
        let _ = f.GetFontFamilyName(&mut buf);
        buf
    }
}

fn formats(gfx: &Gfx) -> Option<Formats> {
    let ui = family(gfx.format(Font::Ui13));
    let code = family(gfx.format(Font::Code));
    let mk = |fam: &[u16], size: f32, weight: DWRITE_FONT_WEIGHT| -> Option<IDWriteTextFormat> {
        unsafe {
            let f = gfx
                .dwrite
                .CreateTextFormat(
                    PCWSTR(fam.as_ptr()),
                    super::super::gfx::font_collection(&gfx.dwrite).as_ref(),
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    windows::core::w!("en-us"),
                )
                .ok()?;
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, size * 1.5, size * 1.15);
            Some(f)
        }
    };
    Some(Formats {
        body: mk(&ui, 13.0, DWRITE_FONT_WEIGHT_NORMAL)?,
        h1: mk(&ui, 16.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
        h2: mk(&ui, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
        code: mk(&code, 12.0, DWRITE_FONT_WEIGHT_NORMAL)?,
        code_family: code,
    })
}

/// Inline markup stripped from `s`, with the ranges (UTF-16) it marked.
#[derive(Default, Debug, PartialEq)]
pub struct Inline {
    pub text: String,
    pub bold: Vec<(u32, u32)>,
    pub italic: Vec<(u32, u32)>,
    pub code: Vec<(u32, u32)>,
    pub links: Vec<(u32, u32, String)>,
}

pub fn inline(s: &str) -> Inline {
    let mut out = Inline::default();
    let chars: Vec<char> = s.chars().collect();
    let mut units = 0u32;
    let mut i = 0;
    let mut bold_at: Option<u32> = None;
    let mut italic_at: Option<u32> = None;
    let push = |out: &mut Inline, units: &mut u32, c: char| {
        out.text.push(c);
        *units += c.len_utf16() as u32;
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '`'
            && let Some(end) = chars[i + 1..].iter().position(|&d| d == '`')
        {
            let start = units;
            for &d in &chars[i + 1..i + 1 + end] {
                push(&mut out, &mut units, d);
            }
            out.code.push((start, units - start));
            i += end + 2;
            continue;
        }
        if c == '*' && chars.get(i + 1) == Some(&'*') {
            match bold_at.take() {
                Some(start) => out.bold.push((start, units - start)),
                None if chars[i + 2..].windows(2).any(|w| w == ['*', '*']) => bold_at = Some(units),
                None => {
                    push(&mut out, &mut units, '*');
                    push(&mut out, &mut units, '*');
                }
            }
            i += 2;
            continue;
        }
        if (c == '*' || c == '_')
            && (italic_at.is_some() || chars.get(i + 1).is_some_and(|n| !n.is_whitespace()))
            && (i == 0 || !chars[i - 1].is_alphanumeric() || italic_at.is_some())
        {
            match italic_at.take() {
                Some(start) => {
                    out.italic.push((start, units - start));
                    i += 1;
                    continue;
                }
                None if chars[i + 1..].contains(&c) => {
                    italic_at = Some(units);
                    i += 1;
                    continue;
                }
                None => {}
            }
        }
        if c == '['
            && let Some(close) = chars[i + 1..].iter().position(|&d| d == ']')
            && chars.get(i + close + 2) == Some(&'(')
            && let Some(paren) = chars[i + close + 3..].iter().position(|&d| d == ')')
        {
            let label: String = chars[i + 1..i + 1 + close].iter().collect();
            let url: String = chars[i + close + 3..i + close + 3 + paren].iter().collect();
            let start = units;
            for d in label.chars() {
                push(&mut out, &mut units, d);
            }
            out.links.push((start, units - start, url));
            i += close + 3 + paren + 1;
            continue;
        }
        push(&mut out, &mut units, c);
        i += 1;
    }
    out
}

/// Splits Markdown into blocks: (kind, text, marker).
pub fn blocks(src: &str) -> Vec<(Kind, String, String)> {
    let mut out: Vec<(Kind, String, String)> = Vec::new();
    let mut lines = src.lines().peekable();
    let mut para = String::new();
    let flush = |para: &mut String, out: &mut Vec<(Kind, String, String)>| {
        if !para.trim().is_empty() {
            out.push((Kind::Para, para.trim_end().to_string(), String::new()));
        }
        para.clear();
    };
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut para, &mut out);
            let fence = &t[..3];
            let mut code = String::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with(fence) {
                    break;
                }
                code.push_str(l);
                code.push('\n');
            }
            out.push((Kind::Code, code.trim_end_matches('\n').to_string(), String::new()));
            continue;
        }
        if t.starts_with('|') {
            flush(&mut para, &mut out);
            let mut table = vec![line.trim().to_string()];
            while let Some(n) = lines.peek()
                && n.trim_start().starts_with('|')
            {
                table.push(lines.next().unwrap_or_default().trim().to_string());
            }
            out.push((Kind::Code, format_table(&table), String::new()));
            continue;
        }
        if t.is_empty() {
            flush(&mut para, &mut out);
            continue;
        }
        if let Some(h) = t.strip_prefix('#') {
            flush(&mut para, &mut out);
            let level = 1 + h.chars().take_while(|c| *c == '#').count();
            out.push((Kind::Heading, h.trim_start_matches('#').trim().to_string(), level.to_string()));
            continue;
        }
        if matches!(t, "---" | "***" | "___") {
            flush(&mut para, &mut out);
            out.push((Kind::Rule, String::new(), String::new()));
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            flush(&mut para, &mut out);
            out.push((Kind::Quote, q.trim().to_string(), String::new()));
            continue;
        }
        let indent = (line.len() - t.len()) / 2;
        let bullet = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ "));
        if let Some(b) = bullet {
            flush(&mut para, &mut out);
            let (mark, b) =
                match b.strip_prefix("[ ] ").map(|r| ("☐", r)).or_else(|| b.strip_prefix("[x] ").map(|r| ("☑", r)))
                {
                    Some(x) => x,
                    None => (if indent > 0 { "◦" } else { "•" }, b),
                };
            out.push((Kind::Bullet, b.to_string(), format!("{}{mark}", " ".repeat(indent))));
            continue;
        }
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && digits < 4 && t[digits..].starts_with(". ") {
            flush(&mut para, &mut out);
            out.push((Kind::Bullet, t[digits + 2..].to_string(), format!("{}{}.", " ".repeat(indent), &t[..digits])));
            continue;
        }
        if !para.is_empty() {
            // A soft break joins lines; two trailing spaces keep the break.
            if para.ends_with("  ") {
                para.truncate(para.trim_end().len());
                para.push('\n');
            } else {
                para.push(' ');
            }
        }
        para.push_str(t);
    }
    flush(&mut para, &mut out);
    out
}

fn format_table(rows: &[String]) -> String {
    let cells: Vec<Vec<String>> = rows
        .iter()
        .filter(|r| !r.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')))
        .map(|r| r.trim_matches('|').split('|').map(|c| inline(c.trim()).text).collect())
        .collect();
    let n = cells.iter().map(|r| r.len()).max().unwrap_or(0);
    let widths: Vec<usize> =
        (0..n).map(|i| cells.iter().filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or(0)).collect();
    let mut out = String::new();
    for (k, r) in cells.iter().enumerate() {
        let line: Vec<String> =
            (0..n).map(|i| format!("{:w$}", r.get(i).map(String::as_str).unwrap_or(""), w = widths[i])).collect();
        out.push_str(line.join("  │  ").trim_end());
        out.push('\n');
        if k == 0 && cells.len() > 1 {
            out.push_str(&widths.iter().map(|w| "─".repeat(*w)).collect::<Vec<_>>().join("──┼──"));
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn range(a: u32, n: u32) -> DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE { startPosition: a, length: n }
}

/// Lays out `src` (Markdown when `markdown`, else plain text) to `width`.
pub fn render(gfx: &Gfx, src: &str, width: f32, markdown: bool) -> Rendered {
    let fm = FORMATS.with(|f| {
        if f.borrow().is_none() {
            *f.borrow_mut() = formats(gfx);
        }
        f.borrow().as_ref().map(|f| (f.body.clone(), f.h1.clone(), f.h2.clone(), f.code.clone(), f.code_family.clone()))
    });
    let Some((body, h1, h2, code_fmt, code_family)) = fm else { return Rendered { blocks: Vec::new(), h: 0.0 } };
    let parts = if markdown { blocks(src) } else { vec![(Kind::Para, src.trim_end().to_string(), String::new())] };
    let mut out = Vec::new();
    let mut h = 0.0;
    for (i, (kind, text, marker)) in parts.into_iter().enumerate() {
        if i > 0 {
            h += if kind == Kind::Bullet && matches!(out.last(), Some(Block { kind: Kind::Bullet, .. })) {
                2.0
            } else {
                GAP
            };
        }
        if kind == Kind::Rule {
            out.push(Block {
                kind,
                layout: None,
                indent: 0.0,
                h: 9.0,
                marker,
                code: Vec::new(),
                links: Vec::new(),
                text,
                syntax: Vec::new(),
            });
            h += 9.0;
            continue;
        }
        let (indent, fmt, inl) = match kind {
            Kind::Code => (10.0, &code_fmt, Inline { text: text.clone(), ..Default::default() }),
            Kind::Heading => (0.0, if marker == "1" || marker == "2" { &h1 } else { &h2 }, inline(&text)),
            Kind::Bullet => (
                8.0 + 8.0 * marker.chars().take_while(|c| *c == ' ').count() as f32
                    + gfx.measure(marker.trim_start(), Font::Ui13).max(8.0)
                    + 6.0,
                &body,
                inline(&text),
            ),
            Kind::Quote => (12.0, &body, inline(&text)),
            _ => {
                (0.0, &body, if markdown { inline(&text) } else { Inline { text: text.clone(), ..Default::default() } })
            }
        };
        let pad = if kind == Kind::Code { 8.0 } else { 0.0 };
        let w = (width - indent - if kind == Kind::Code { 10.0 } else { 0.0 }).max(40.0);
        let t16 = wide(&inl.text);
        let layout = unsafe { gfx.dwrite.CreateTextLayout(&t16, fmt, w, 100000.0).ok() };
        let mut lh = 18.0;
        if let Some(l) = &layout {
            // The macOS fonts come without ligatures already.
            #[cfg(windows)]
            {
                if kind == Kind::Code {
                    gfx.plain_range(l, 0, u32::MAX);
                }
                for &(a, n) in &inl.code {
                    gfx.plain_range(l, a, n);
                }
            }
            unsafe {
                for &(a, n) in &inl.bold {
                    let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range(a, n));
                }
                for &(a, n) in &inl.italic {
                    let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range(a, n));
                }
                for &(a, n) in &inl.code {
                    let _ = l.SetFontFamilyName(PCWSTR(code_family.as_ptr()), range(a, n));
                    let _ = l.SetFontSize(12.0, range(a, n));
                }
                for (a, n, _) in &inl.links {
                    let _ = l.SetUnderline(true, range(*a, *n));
                }
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                lh = m.height.ceil();
            }
        }
        let bh = lh + 2.0 * pad;
        out.push(Block { kind, layout, indent, h: bh, marker, code: inl.code, links: inl.links, text: inl.text, syntax: Vec::new() });
        h += bh;
    }
    Rendered { blocks: out, h }
}

/// Paints `r` at (`x`, `y`). Returns the height painted.
pub fn paint(gfx: &Gfx, r: &Rendered, x: f32, y: f32, width: f32, fg: u32, theme: &crate::theme::Theme) -> f32 {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        if i > 0 {
            cy += if b.kind == Kind::Bullet && r.blocks[i - 1].kind == Kind::Bullet { 2.0 } else { GAP };
        }
        match b.kind {
            Kind::Rule => {
                gfx.fill(crate::win::gfx::R::new(x, cy + 4.0, width, 1.0), theme.border);
            }
            Kind::Code => {
                gfx.fill_round(crate::win::gfx::R::new(x, cy, width, b.h), 6.0, theme.elev);
                gfx.stroke_round(crate::win::gfx::R::new(x, cy, width, b.h), 6.0, theme.border, 1.0);
                if let Some(l) = &b.layout {
                    for &(a, n, k) in &b.syntax {
                        gfx.color_range(l, a, n, theme.syntax(k));
                    }
                    gfx.draw_layout(l, x + b.indent, cy + 8.0, theme.fg_editor);
                }
            }
            Kind::Quote => {
                gfx.fill(crate::win::gfx::R::new(x + 2.0, cy, 3.0, b.h), theme.border_popup);
                if let Some(l) = &b.layout {
                    gfx.draw_layout(l, x + b.indent, cy, theme.fg_muted);
                }
            }
            _ => {
                if b.kind == Kind::Bullet {
                    let depth = b.marker.chars().take_while(|c| *c == ' ').count() as f32;
                    gfx.text(
                        b.marker.trim_start(),
                        crate::win::gfx::R::new(x + 8.0 * depth, cy, b.indent - 8.0 * depth, 20.0),
                        Font::Ui13,
                        theme.fg_muted,
                        crate::win::gfx::Align::Left,
                    );
                }
                if let Some(l) = &b.layout {
                    for &(a, n) in &b.code {
                        gfx.color_range(l, a, n, if theme.dark { 0xd5b778ff } else { 0x9e6a03ff });
                    }
                    for (a, n, _) in &b.links {
                        gfx.color_range(l, *a, *n, theme.link);
                    }
                    gfx.draw_layout(l, x + b.indent, cy, fg);
                }
            }
        }
        cy += b.h;
    }
    cy - y
}

/// The link under (`px`, `py`) when `r` is painted at (`x`, `y`).
pub fn link_at(r: &Rendered, x: f32, y: f32, px: f32, py: f32) -> Option<String> {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        if i > 0 {
            cy += if b.kind == Kind::Bullet && r.blocks[i - 1].kind == Kind::Bullet { 2.0 } else { GAP };
        }
        if py >= cy
            && py < cy + b.h
            && !b.links.is_empty()
            && let Some(l) = &b.layout
        {
            unsafe {
                let mut trailing = windows::core::BOOL(0);
                let mut inside = windows::core::BOOL(0);
                let mut m = DWRITE_HIT_TEST_METRICS::default();
                if l.HitTestPoint(px - x - b.indent, py - cy, &mut trailing, &mut inside, &mut m).is_ok()
                    && inside.as_bool()
                {
                    let pos = m.textPosition;
                    if let Some((_, _, url)) = b.links.iter().find(|(a, n, _)| pos >= *a && pos < a + n) {
                        return Some(url.clone());
                    }
                }
            }
        }
        cy += b.h;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_marks_code_bold_italic_and_links() {
        let i = inline("Run `cargo test` **now**, see [docs](https://x.y) and *this*");
        assert_eq!(i.text, "Run cargo test now, see docs and this");
        assert_eq!(i.code, vec![(4, 10)]);
        assert_eq!(i.bold, vec![(15, 3)]);
        assert_eq!(i.links, vec![(24, 4, "https://x.y".to_string())]);
        assert_eq!(i.italic, vec![(33, 4)]);
        // Unbalanced markers stay as text; snake_case is not italic.
        assert_eq!(inline("a ** b").text, "a ** b");
        assert_eq!(inline("res_partner_id").text, "res_partner_id");
        // UTF-16 offsets after Vietnamese text.
        let v = inline("Sửa `x`");
        assert_eq!(v.code, vec![(4, 1)]);
    }

    #[test]
    fn blocks_split_markdown() {
        let b = blocks(
            "# Title\n\nSome text\nwrapped.\n\n- one\n- two\n1. first\n\n```rust\nfn main() {}\n```\n> quote\n---\n| a | b |\n|---|---|\n| 1 | 22 |",
        );
        let kinds: Vec<Kind> = b.iter().map(|x| x.0).collect();
        assert_eq!(
            kinds,
            vec![
                Kind::Heading,
                Kind::Para,
                Kind::Bullet,
                Kind::Bullet,
                Kind::Bullet,
                Kind::Code,
                Kind::Quote,
                Kind::Rule,
                Kind::Code
            ]
        );
        assert_eq!(b[1].1, "Some text wrapped.");
        assert_eq!(b[4].2, "1.");
        assert_eq!(b[5].1, "fn main() {}");
        assert!(b[8].1.contains("1  │  22"), "{}", b[8].1);
    }
}
