//! Agent replies as laid-out Markdown, painted with DirectWrite: paragraphs that wrap,
//! headings, bullet and numbered lists, quotes, fenced code blocks and tables, and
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
    Table,
    Rule,
}

pub struct Cell {
    layout: Option<IDWriteTextLayout>,
    inl: Inline,
}

/// A table whose columns share the width; long cells wrap.
pub struct Table {
    cols: Vec<f32>,
    /// Height and cells of each row; the first one is the header.
    rows: Vec<(f32, Vec<Cell>)>,
}

const CELL_X: f32 = 8.0;
const CELL_Y: f32 = 5.0;

pub struct Block {
    pub kind: Kind,
    pub layout: Option<IDWriteTextLayout>,
    /// Left indent of the text (lists, quotes, code padding).
    pub indent: f32,
    pub h: f32,
    /// "•" or "3." for list items, the language of a code block.
    pub marker: String,
    /// Ranges (UTF-16) of inline code, to tint.
    pub code: Vec<(u32, u32)>,
    pub links: Vec<(u32, u32, String)>,
    pub text: String,
    /// Syntax colours of a code block (UTF-16 start, length). Applied on every paint, because
    /// brushes die with the render target.
    pub syntax: Vec<(u32, u32, ide_language::SyntaxHighlightKind)>,
    pub table: Option<Table>,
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

/// Chat text: a line end is a line break, as the agents' own apps show it.
pub fn keep_breaks(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 64);
    let mut fence = false;
    for l in src.lines() {
        out.push_str(l);
        let t = l.trim_start();
        let mark = t.starts_with("```") || t.starts_with("~~~");
        if !fence && !mark && !t.is_empty() {
            out.push_str("  ");
        }
        fence ^= mark;
        out.push('\n');
    }
    out
}

/// Splits Markdown into blocks: (kind, text, marker).
pub fn blocks(src: &str) -> Vec<(Kind, String, String)> {
    let mut out: Vec<(Kind, String, String)> = Vec::new();
    let mut lines = src.lines().peekable();
    let mut para = String::new();
    let mut blank = false;
    let flush = |para: &mut String, out: &mut Vec<(Kind, String, String)>| {
        if !para.trim().is_empty() {
            out.push((Kind::Para, para.trim_end().to_string(), String::new()));
        }
        para.clear();
    };
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        let after_item = std::mem::replace(&mut blank, t.is_empty()) == false;
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut para, &mut out);
            let fence = &t[..3];
            let lang = t.trim_start_matches(['`', '~']).split_whitespace().next().unwrap_or_default().to_string();
            let mut code = String::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with(fence) {
                    break;
                }
                code.push_str(l);
                code.push('\n');
            }
            out.push((Kind::Code, code.trim_end_matches('\n').to_string(), lang));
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
            out.push((Kind::Table, table.join("\n"), String::new()));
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
        if matches!(t.trim_end(), "---" | "***" | "___") {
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
                match b.strip_prefix("[ ] ").map(|r| ("☐", r)).or_else(|| b.strip_prefix("[x] ").map(|r| ("☑", r))).or_else(|| b.strip_prefix("[>] ").map(|r| ("▶", r)))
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
        // A list item's text continues on the indented lines right after it.
        if para.is_empty() && t.len() < line.len() && after_item
            && let Some((Kind::Bullet, item, _)) = out.last_mut()
        {
            if item.ends_with("  ") {
                item.truncate(item.trim_end().len());
                item.push('\n');
            } else {
                item.push(' ');
            }
            item.push_str(t);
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
    for b in out.iter_mut().filter(|b| b.0 == Kind::Bullet) {
        b.1.truncate(b.1.trim_end().len());
    }
    out
}

/// The cells of a table's rows, without the `|---|` line. `\|` is a bar inside a cell.
fn table_cells(src: &str) -> Vec<Vec<Inline>> {
    src.lines()
        .filter(|r| !r.contains('-') || !r.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')))
        .map(|r| {
            let r = r.trim().replace("\\|", "\u{1}");
            let r = r.strip_prefix('|').unwrap_or(&r);
            let r = r.strip_suffix('|').unwrap_or(r);
            r.split('|').map(|c| inline(c.trim().replace('\u{1}', "|").replace("<br>", "\n").as_str())).collect()
        })
        .collect()
}

/// Column widths for `natural` ones: columns that fit an equal share keep theirs, the others
/// divide what is left.
fn fit_columns(natural: &[f32], width: f32) -> Vec<f32> {
    let mut out = natural.to_vec();
    if natural.iter().sum::<f32>() <= width {
        return out;
    }
    let mut left = width;
    let mut open: Vec<usize> = (0..natural.len()).collect();
    while !open.is_empty() {
        let share = left / open.len() as f32;
        let (fits, rest): (Vec<usize>, Vec<usize>) = open.iter().partition(|&&i| natural[i] <= share);
        if fits.is_empty() {
            for i in rest {
                out[i] = share;
            }
            break;
        }
        left -= fits.iter().map(|&i| natural[i]).sum::<f32>();
        open = rest;
    }
    out
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn range(a: u32, n: u32) -> DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE { startPosition: a, length: n }
}

/// The layout of `inl` wrapped at `w`, and its height.
fn text_layout(gfx: &Gfx, inl: &Inline, fmt: &IDWriteTextFormat, w: f32, code_family: &[u16], code: bool) -> (Option<IDWriteTextLayout>, f32) {
    let _ = code;
    let t16 = wide(&inl.text);
    let layout = unsafe { gfx.dwrite.CreateTextLayout(&t16, fmt, w, 100000.0).ok() };
    let mut lh = 18.0;
    if let Some(l) = &layout {
        // The macOS fonts come without ligatures already.
        #[cfg(windows)]
        {
            if code {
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
    (layout, lh)
}

fn table(gfx: &Gfx, src: &str, width: f32, body: &IDWriteTextFormat, code_family: &[u16]) -> Table {
    let mut cells = table_cells(src);
    let n = cells.iter().map(Vec::len).max().unwrap_or(0);
    let mut natural = vec![24.0f32; n];
    for (k, row) in cells.iter_mut().enumerate() {
        row.resize_with(n, Inline::default);
        for (i, c) in row.iter_mut().enumerate() {
            if k == 0 {
                c.bold = vec![(0, c.text.encode_utf16().count() as u32)];
            }
            for l in c.text.lines() {
                // The widest face of the cell; bold runs get a little slack.
                let plain = gfx.measure(l, if k == 0 { Font::Ui13Bold } else { Font::Ui13 }) * 1.06;
                let w = if c.code.is_empty() { plain } else { plain.max(gfx.measure(l, Font::Code12)) };
                natural[i] = natural[i].max(w + 2.0 * CELL_X + 4.0);
            }
        }
    }
    let cols = fit_columns(&natural, width);
    let rows = cells
        .into_iter()
        .map(|row| {
            let mut h = 18.0f32;
            let row = row
                .into_iter()
                .zip(&cols)
                .map(|(inl, w)| {
                    let (layout, lh) = text_layout(gfx, &inl, body, (w - 2.0 * CELL_X).max(12.0), code_family, false);
                    h = h.max(lh);
                    Cell { layout, inl }
                })
                .collect();
            (h + 2.0 * CELL_Y, row)
        })
        .collect();
    Table { cols, rows }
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
                table: None,
            });
            h += 9.0;
            continue;
        }
        if kind == Kind::Table {
            let t = table(gfx, &text, width, &body, &code_family);
            let th = t.rows.iter().map(|r| r.0).sum::<f32>();
            out.push(Block { kind, layout: None, indent: 0.0, h: th, marker, code: Vec::new(), links: Vec::new(), text, syntax: Vec::new(), table: Some(t) });
            h += th;
            continue;
        }
        let (indent, fmt, inl) = match kind {
            Kind::Code => (10.0, &code_fmt, Inline { text: text.clone(), ..Default::default() }),
            Kind::Heading => (0.0, if marker == "1" || marker == "2" { &h1 } else { &h2 }, inline(&text)),
            Kind::Bullet => (
                8.0 + 8.0 * marker.chars().take_while(|c| *c == ' ').count() as f32
                    + match marker.trim_start() {
                        // Check marks come from an emoji font whose widths differ.
                        "☐" | "☑" | "▶" => 16.0,
                        m => gfx.measure(m, Font::Ui13).max(8.0),
                    }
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
        let (layout, lh) = text_layout(gfx, &inl, fmt, w, &code_family, kind == Kind::Code);
        let bh = lh + 2.0 * pad;
        out.push(Block { kind, layout, indent, h: bh, marker, code: inl.code, links: inl.links, text: inl.text, syntax: Vec::new(), table: None });
        h += bh;
    }
    Rendered { blocks: out, h }
}

/// Colours of inline code and links. Applied on every paint: brushes die with the render target.
fn tint(gfx: &Gfx, l: &IDWriteTextLayout, code: &[(u32, u32)], links: &[(u32, u32, String)], theme: &crate::theme::Theme) {
    for &(a, n) in code {
        gfx.color_range(l, a, n, if theme.dark { 0xd5b778ff } else { 0x9e6a03ff });
    }
    for (a, n, _) in links {
        gfx.color_range(l, *a, *n, theme.link);
    }
}

/// Paints `r` at (`x`, `y`). Returns the height painted.
pub fn paint(gfx: &Gfx, r: &Rendered, x: f32, y: f32, width: f32, fg: u32, theme: &crate::theme::Theme) -> f32 {
    paint_selected(gfx, r, x, y, width, fg, theme, None)
}

/// A place in a rendered text: block and UTF-16 offset. Tables are selected as a whole.
pub type Pos = (usize, u32);

fn gap(r: &Rendered, i: usize) -> f32 {
    match i {
        0 => 0.0,
        _ if r.blocks[i].kind == Kind::Bullet && r.blocks[i - 1].kind == Kind::Bullet => 2.0,
        _ => GAP,
    }
}

fn pad(b: &Block) -> f32 {
    if b.kind == Kind::Code { 8.0 } else { 0.0 }
}

fn len16(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// The end of the text.
pub fn end(r: &Rendered) -> Pos {
    r.blocks.last().map_or((0, 0), |b| (r.blocks.len() - 1, len16(&b.text)))
}

/// The position nearest to (`px`, `py`) when `r` is painted at (`x`, `y`).
pub fn position_at(r: &Rendered, x: f32, y: f32, px: f32, py: f32) -> Pos {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        cy += gap(r, i);
        if py < cy {
            return (i, 0);
        }
        if py < cy + b.h {
            let Some(l) = &b.layout else { return (i, if py < cy + b.h / 2.0 { 0 } else { len16(&b.text) }) };
            unsafe {
                let mut trailing = windows::core::BOOL(0);
                let mut inside = windows::core::BOOL(0);
                let mut m = DWRITE_HIT_TEST_METRICS::default();
                let _ = l.HitTestPoint(px - x - b.indent, py - cy - pad(b), &mut trailing, &mut inside, &mut m);
                return (i, m.textPosition + if trailing.as_bool() { m.length } else { 0 });
            }
        }
        cy += b.h;
    }
    end(r)
}

/// The word (or, with `block`, the whole block) around `p`.
pub fn expand(r: &Rendered, p: Pos, block: bool) -> (Pos, Pos) {
    let Some(b) = r.blocks.get(p.0) else { return (p, p) };
    let t = wide(&b.text);
    if block || b.layout.is_none() {
        return ((p.0, 0), (p.0, t.len() as u32));
    }
    let word = |u: u16| char::from_u32(u as u32).is_some_and(|c| c.is_alphanumeric() || c == '_' || ('\u{300}'..='\u{36f}').contains(&c));
    let (mut s, mut e) = (p.1 as usize, p.1 as usize);
    while s > 0 && t.get(s - 1).is_some_and(|&u| word(u)) {
        s -= 1;
    }
    while t.get(e).is_some_and(|&u| word(u)) {
        e += 1;
    }
    ((p.0, s as u32), (p.0, e as u32))
}

/// The selected text, blocks on their own lines.
pub fn text_between(r: &Rendered, from: Pos, to: Pos) -> String {
    let mut out = Vec::new();
    for (i, b) in r.blocks.iter().enumerate().take(to.0 + 1).skip(from.0) {
        let t = wide(&b.text);
        let s = if i == from.0 { from.1 as usize } else { 0 }.min(t.len());
        let e = if i == to.0 { to.1 as usize } else { t.len() }.min(t.len());
        let part = String::from_utf16_lossy(&t[s..e.max(s)]);
        out.push(if b.kind == Kind::Bullet && s == 0 && e > 0 { format!("{} {part}", b.marker) } else { part });
    }
    out.join("\n")
}

/// Boxes and texts of the code blocks when `r` is painted at (`x`, `y`).
pub fn code_boxes(r: &Rendered, x: f32, y: f32, width: f32) -> Vec<(crate::win::gfx::R, String)> {
    let mut cy = y;
    let mut out = Vec::new();
    for (i, b) in r.blocks.iter().enumerate() {
        cy += gap(r, i);
        if b.kind == Kind::Code {
            out.push((crate::win::gfx::R::new(x, cy, width, b.h), b.text.clone()));
        }
        cy += b.h;
    }
    out
}

fn paint_selection(gfx: &Gfx, b: &Block, i: usize, x: f32, y: f32, width: f32, (from, to): (Pos, Pos), color: u32) {
    if i < from.0 || i > to.0 {
        return;
    }
    let Some(l) = &b.layout else {
        if b.kind == Kind::Table && from != to {
            gfx.fill(crate::win::gfx::R::new(x, y, width, b.h), color);
        }
        return;
    };
    let s = if i == from.0 { from.1 } else { 0 };
    let e = if i == to.0 { to.1 } else { len16(&b.text) };
    if e <= s {
        return;
    }
    unsafe {
        let mut n = 0;
        let _ = l.HitTestTextRange(s, e - s, x + b.indent, y + pad(b), None, &mut n);
        let mut rects = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
        if n > 0 && l.HitTestTextRange(s, e - s, x + b.indent, y + pad(b), Some(&mut rects), &mut n).is_ok() {
            for m in rects {
                gfx.fill(crate::win::gfx::R::new(m.left, m.top, m.width.max(3.0), m.height), color);
            }
        }
    }
}

/// `paint` with the selection behind the text.
#[allow(clippy::too_many_arguments)]
pub fn paint_selected(gfx: &Gfx, r: &Rendered, x: f32, y: f32, width: f32, fg: u32, theme: &crate::theme::Theme, sel: Option<(Pos, Pos)>) -> f32 {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        cy += gap(r, i);
        if b.kind != Kind::Code && let Some(s) = sel {
            paint_selection(gfx, b, i, x, cy, width, s, theme.selection);
        }
        match b.kind {
            Kind::Rule => {
                gfx.fill(crate::win::gfx::R::new(x, cy + 4.0, width, 1.0), theme.border);
            }
            Kind::Table => {
                if let Some(tb) = &b.table {
                    let w = tb.cols.iter().sum::<f32>();
                    let mut ry = cy;
                    for (k, (h, row)) in tb.rows.iter().enumerate() {
                        if k == 0 && sel.is_none() {
                            gfx.fill(crate::win::gfx::R::new(x, ry, w, *h), theme.elev);
                        }
                        let mut cx = x;
                        for (cell, cw) in row.iter().zip(&tb.cols) {
                            if let Some(l) = &cell.layout {
                                tint(gfx, l, &cell.inl.code, &cell.inl.links, theme);
                                gfx.draw_layout(l, cx + CELL_X, ry + CELL_Y, fg);
                            }
                            cx += cw;
                            gfx.fill(crate::win::gfx::R::new(cx - 1.0, ry, 1.0, *h), theme.border_popup);
                        }
                        ry += h;
                        gfx.fill(crate::win::gfx::R::new(x, ry - 1.0, w, 1.0), theme.border_popup);
                    }
                    gfx.fill(crate::win::gfx::R::new(x, cy, w, 1.0), theme.border_popup);
                    gfx.fill(crate::win::gfx::R::new(x, cy, 1.0, b.h), theme.border_popup);
                }
            }
            Kind::Code => {
                gfx.fill_round(crate::win::gfx::R::new(x, cy, width, b.h), 6.0, theme.elev);
                gfx.stroke_round(crate::win::gfx::R::new(x, cy, width, b.h), 6.0, theme.border, 1.0);
                if let Some(s) = sel {
                    paint_selection(gfx, b, i, x, cy, width, s, theme.selection);
                }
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
                    tint(gfx, l, &b.code, &b.links, theme);
                    gfx.draw_layout(l, x + b.indent, cy, fg);
                }
            }
        }
        cy += b.h;
    }
    cy - y
}

fn link_in(l: &IDWriteTextLayout, links: &[(u32, u32, String)], x: f32, y: f32) -> Option<String> {
    if links.is_empty() {
        return None;
    }
    unsafe {
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if l.HitTestPoint(x, y, &mut trailing, &mut inside, &mut m).is_ok() && inside.as_bool() {
            let pos = m.textPosition;
            return links.iter().find(|(a, n, _)| pos >= *a && pos < a + n).map(|l| l.2.clone());
        }
    }
    None
}

/// The link under (`px`, `py`) when `r` is painted at (`x`, `y`).
pub fn link_at(r: &Rendered, x: f32, y: f32, px: f32, py: f32) -> Option<String> {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        if i > 0 {
            cy += if b.kind == Kind::Bullet && r.blocks[i - 1].kind == Kind::Bullet { 2.0 } else { GAP };
        }
        if py >= cy && py < cy + b.h {
            if let Some(tb) = &b.table {
                let mut ry = cy;
                for (h, row) in &tb.rows {
                    let mut cx = x;
                    for (cell, cw) in row.iter().zip(&tb.cols) {
                        if py >= ry && py < ry + h && px >= cx && px < cx + cw {
                            return cell.layout.as_ref().and_then(|l| link_in(l, &cell.inl.links, px - cx - CELL_X, py - ry - CELL_Y));
                        }
                        cx += cw;
                    }
                    ry += h;
                }
            } else if let Some(url) = b.layout.as_ref().and_then(|l| link_in(l, &b.links, px - x - b.indent, py - cy)) {
                return Some(url);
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
                Kind::Table
            ]
        );
        assert_eq!(b[1].1, "Some text wrapped.");
        assert_eq!(b[4].2, "1.");
        assert_eq!((b[5].1.as_str(), b[5].2.as_str()), ("fn main() {}", "rust"));
        let cells: Vec<Vec<String>> = table_cells(&b[8].1).into_iter().map(|r| r.into_iter().map(|c| c.text).collect()).collect();
        assert_eq!(cells, [["a", "b"], ["1", "22"]]);
        assert_eq!(table_cells("| `a\\|b` | |")[0][0].text, "a|b");
        let item = blocks("- first\n  goes on\n\n  new paragraph");
        assert_eq!(item[0].1, "first goes on");
        assert_eq!(item[1].0, Kind::Para);
        let chat = blocks(&keep_breaks("one\ntwo\n---\n- a\n  b\n```\nx\n```"));
        assert_eq!((chat[0].1.as_str(), chat[1].0, chat[2].1.as_str(), chat[3].1.as_str()), ("one\ntwo", Kind::Rule, "a\nb", "x"));
    }

    #[test]
    fn wide_tables_share_the_width() {
        assert_eq!(fit_columns(&[50.0, 60.0], 200.0), [50.0, 60.0]);
        assert_eq!(fit_columns(&[50.0, 500.0, 400.0], 350.0), [50.0, 150.0, 150.0]);
    }
}
