//! Markdown laid out and painted with DirectWrite: paragraphs that wrap, headings, bullet and
//! numbered lists, quotes, fenced code blocks and tables, and inline `code`, **bold**, *italic*,
//! ~~strikethrough~~ and [links](…).
//!
//! [`render`] lays out a whole text, for agent replies and documentation popups. The Markdown
//! preview (`viewers::markdown`) builds, paints and hit-tests single [`Block`]s with a larger
//! [`Look`], so that only what is on screen is laid out.

use crate::win::gfx::{Font, Gfx, R};
use crate::win::viewers::markdown::inline::len16;
pub use crate::win::viewers::markdown::inline::{Inline, inline};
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
    /// Where its text starts in the block's.
    start: u32,
}

/// A table whose columns share the width; long cells wrap.
pub struct Table {
    cols: Vec<f32>,
    /// Height and cells of each row; the first one is the header.
    rows: Vec<(f32, Vec<Cell>)>,
    head: bool,
    pad: (f32, f32),
}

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
    /// What is selected and copied; a table's cells are separated by tabs and line ends.
    pub text: String,
    /// Syntax colours of a code block (UTF-16 start, length). Applied on every paint, because
    /// brushes die with the render target.
    pub syntax: Vec<(u32, u32, ide_language::SyntaxHighlightKind)>,
    pub table: Option<Table>,
    /// Space above and below the text of a code block.
    pad: (f32, f32),
    /// Hash of the source it was laid out from, to reuse it while a text streams in.
    src: u64,
    /// A block of a document rather than of a chat: inline code has a background.
    doc: bool,
}

pub struct Rendered {
    pub blocks: Vec<Block>,
    pub h: f32,
}

const GAP: f32 = 8.0;

thread_local! {
    static CHAT: std::cell::RefCell<Option<Look>> = const { std::cell::RefCell::new(None) };
}

/// Fonts and sizes.
#[derive(Clone)]
pub struct Look {
    pub body: IDWriteTextFormat,
    /// By level, 1 to 6.
    heads: Vec<IDWriteTextFormat>,
    code: IDWriteTextFormat,
    code_family: Vec<u16>,
    /// Size of inline code.
    code_size: f32,
    pub size: f32,
    bold: DWRITE_FONT_WEIGHT,
    doc: bool,
}

fn family(f: &IDWriteTextFormat) -> Vec<u16> {
    unsafe {
        let n = f.GetFontFamilyNameLength() as usize + 1;
        let mut buf = vec![0u16; n];
        let _ = f.GetFontFamilyName(&mut buf);
        buf
    }
}

impl Look {
    /// The agent chat's fonts (Settings › Agents › General); empty families are the interface
    /// and editor fonts.
    pub fn agent(gfx: &Gfx, ui: &str, size: f32, code: &str, code_size: f32) -> Option<Self> {
        let heads = [1.25, 1.2, 1.08, 1.08, 1.0, 1.0].map(|k| (k * size).round());
        let named = |s: &str, f: Font| {
            let first = s.split(',').map(|n| n.trim().trim_matches(['"', '\''])).find(|n| !n.is_empty() && gfx.has_family(n));
            first.map_or_else(|| family(gfx.format(f)), |n| crate::win::gfx::wide(&format!("{n}\0")))
        };
        let inline = (code_size - 0.5).max(6.0);
        Self::with_fonts(gfx, named(ui, Font::Ui13), named(code, Font::Code), size, 1.5, &heads, 1.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, (code_size, inline, 1.5), false)
    }

    fn chat(gfx: &Gfx) -> Option<Self> {
        let (h1, h2) = (16.0, 14.0);
        Self::make(gfx, 13.0, 1.5, &[h1, h1, h2, h2, h2, h2], 1.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, (12.0, 12.0, 1.5), false)
    }

    /// The Markdown preview's: `size` is that of the body text.
    pub fn doc(gfx: &Gfx, size: f32) -> Option<Self> {
        let heads = [1.9, 1.5, 1.25, 1.0, 0.83, 0.67].map(|k| k * size);
        Self::make(gfx, size, 1.6, &heads, 1.25, DWRITE_FONT_WEIGHT_BOLD, (size * 0.93, size * 0.9, 1.45), true)
    }

    #[allow(clippy::too_many_arguments)]
    fn make(gfx: &Gfx, size: f32, line: f32, heads: &[f32], head_line: f32, bold: DWRITE_FONT_WEIGHT, (block, code_size, code_line): (f32, f32, f32), doc: bool) -> Option<Self> {
        Self::with_fonts(gfx, family(gfx.format(Font::Ui13)), family(gfx.format(Font::Code)), size, line, heads, head_line, bold, (block, code_size, code_line), doc)
    }

    #[allow(clippy::too_many_arguments)]
    fn with_fonts(gfx: &Gfx, ui: Vec<u16>, code_family: Vec<u16>, size: f32, line: f32, heads: &[f32], head_line: f32, bold: DWRITE_FONT_WEIGHT, (block, code_size, code_line): (f32, f32, f32), doc: bool) -> Option<Self> {
        let mk = |fam: &[u16], size: f32, line: f32, weight: DWRITE_FONT_WEIGHT| -> Option<IDWriteTextFormat> {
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
                let _ = f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, size * line, size * (line / 2.0 + 0.4));
                Some(f)
            }
        };
        Some(Self {
            body: mk(&ui, size, line, DWRITE_FONT_WEIGHT_NORMAL)?,
            heads: heads.iter().map(|s| mk(&ui, *s, head_line, bold)).collect::<Option<_>>()?,
            code: mk(&code_family, block, code_line, DWRITE_FONT_WEIGHT_NORMAL)?,
            code_family,
            code_size,
            size,
            bold,
            doc,
        })
    }

    pub fn head(&self, level: usize) -> &IDWriteTextFormat {
        &self.heads[level.clamp(1, 6) - 1]
    }

    /// Height of a line of body text.
    pub fn line(&self) -> f32 {
        self.size * if self.doc { 1.6 } else { 1.5 }
    }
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
    src.lines().filter(|r| !r.contains('-') || !r.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))).map(|r| split_row(r).iter().map(|c| inline(&c.replace("<br>", "\n"))).collect()).collect()
}

/// The texts between the bars of a table row.
pub fn split_row(r: &str) -> Vec<String> {
    let r = r.trim().replace("\\|", "\u{1}");
    let r = r.strip_prefix('|').unwrap_or(&r);
    let r = r.strip_suffix('|').unwrap_or(r);
    r.split('|').map(|c| c.trim().replace('\u{1}', "|")).collect()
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
fn text_layout(gfx: &Gfx, inl: &Inline, fmt: &IDWriteTextFormat, w: f32, look: &Look, code: bool) -> (Option<IDWriteTextLayout>, f32) {
    let _ = code;
    let t16 = wide(&inl.text);
    let layout = unsafe { gfx.dwrite.CreateTextLayout(&t16, fmt, w, 100000.0).ok() };
    let mut lh = look.line();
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
                let _ = l.SetFontWeight(look.bold, range(a, n));
            }
            for &(a, n) in &inl.italic {
                let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range(a, n));
            }
            for &(a, n) in &inl.strike {
                let _ = l.SetStrikethrough(true, range(a, n));
            }
            for &(a, n) in &inl.code {
                let _ = l.SetFontFamilyName(PCWSTR(look.code_family.as_ptr()), range(a, n));
                let _ = l.SetFontSize(look.code_size, range(a, n));
            }
            if !look.doc {
                for (a, n, _) in &inl.links {
                    let _ = l.SetUnderline(true, range(*a, *n));
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            lh = m.height.ceil();
        }
    }
    (layout, lh)
}

/// Alignment of a table column: -1 left, 0 centre, 1 right.
pub type Side = i8;

/// The text of a table as it is selected and copied.
pub fn table_text(cells: &[Vec<Inline>]) -> String {
    cells.iter().map(|r| r.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n")
}

/// Lays out a table. `chars` are the longest cells of each column, for a table laid out in parts.
pub fn table_block(gfx: &Gfx, mut cells: Vec<Vec<Inline>>, sides: &[Side], head: bool, chars: Option<&[usize]>, width: f32, look: &Look) -> Block {
    let pad = if look.doc { (10.0, 4.0) } else { (8.0, 5.0) };
    let n = cells.iter().map(Vec::len).max().unwrap_or(0).max(chars.map_or(0, <[usize]>::len));
    for row in &mut cells {
        row.resize_with(n, Inline::default);
    }
    let text = table_text(&cells);
    let zoom = look.size / 13.0;
    let mut natural = vec![24.0f32; n];
    if let Some(chars) = chars {
        for (w, c) in natural.iter_mut().zip(chars) {
            *w = w.max(*c as f32 * look.size * 0.56 + 2.0 * pad.0 + 4.0);
        }
    }
    for (k, row) in cells.iter_mut().enumerate() {
        for (i, c) in row.iter_mut().enumerate() {
            if k == 0 && head {
                c.bold = vec![(0, len16(&c.text))];
            }
            if chars.is_some() {
                continue;
            }
            for l in c.text.lines() {
                // The widest face of the cell; bold runs get a little slack.
                let plain = gfx.measure(l, if k == 0 && head { Font::Ui13Bold } else { Font::Ui13 }) * 1.06;
                let w = if c.code.is_empty() { plain } else { plain.max(gfx.measure(l, Font::Code12)) };
                natural[i] = natural[i].max(w * zoom + 2.0 * pad.0 + 4.0);
            }
        }
    }
    let cols = fit_columns(&natural, width);
    let mut start = 0;
    let rows: Vec<(f32, Vec<Cell>)> = cells
        .into_iter()
        .map(|row| {
            let mut h = look.line();
            let row = row
                .into_iter()
                .zip(&cols)
                .enumerate()
                .map(|(c, (inl, w))| {
                    let (layout, lh) = text_layout(gfx, &inl, &look.body, (w - 2.0 * pad.0).max(12.0), look, false);
                    if let Some(l) = &layout
                        && let Some(side) = sides.get(c).filter(|s| **s >= 0)
                    {
                        unsafe {
                            let _ = l.SetTextAlignment(if *side == 0 { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_TRAILING });
                        }
                    }
                    h = h.max(lh);
                    let cell = Cell { layout, start, inl };
                    start += len16(&cell.inl.text) + 1;
                    cell
                })
                .collect();
            (h + 2.0 * pad.1, row)
        })
        .collect();
    let h = rows.iter().map(|r| r.0).sum();
    Block { h, text, table: Some(Table { cols, rows, head, pad }), ..blank(Kind::Table, look) }
}

fn blank(kind: Kind, look: &Look) -> Block {
    Block { kind, layout: None, indent: 0.0, h: 0.0, marker: String::new(), code: Vec::new(), links: Vec::new(), text: String::new(), syntax: Vec::new(), table: None, pad: (0.0, 0.0), src: 0, doc: look.doc }
}

/// Lays out a paragraph, a heading, a list item or a quote; `width` includes `indent`.
pub fn text_block(gfx: &Gfx, kind: Kind, inl: Inline, fmt: &IDWriteTextFormat, indent: f32, width: f32, look: &Look) -> Block {
    let (layout, h) = text_layout(gfx, &inl, fmt, (width - indent).max(40.0), look, false);
    Block { layout, indent, h, code: inl.code, links: inl.links, text: inl.text, ..blank(kind, look) }
}

/// Lays out a code block with `pad` above and below its text.
pub fn code_block(gfx: &Gfx, text: String, lang: String, pad: (f32, f32), width: f32, look: &Look) -> Block {
    let indent = if look.doc { 12.0 } else { 10.0 };
    let inl = Inline::plain(text);
    let (layout, h) = text_layout(gfx, &inl, &look.code, (width - 2.0 * indent).max(40.0), look, true);
    Block { layout, indent, h: h + pad.0 + pad.1, marker: lang, text: inl.text, pad, ..blank(Kind::Code, look) }
}

/// Lays out `src` (Markdown when `markdown`, else plain text) to `width`.
pub fn render(gfx: &Gfx, src: &str, width: f32, markdown: bool) -> Rendered {
    let look = CHAT.with(|f| {
        if f.borrow().is_none() {
            *f.borrow_mut() = Look::chat(gfx);
        }
        f.borrow().clone()
    });
    let Some(look) = look else { return Rendered { blocks: Vec::new(), h: 0.0 } };
    render_with(gfx, src, width, markdown, &look, None)
}

/// `render` in the fonts of `look`. `old` is the layout of an earlier state of the same text in
/// the same width and fonts: blocks that didn't change are taken from it.
pub fn render_with(gfx: &Gfx, src: &str, width: f32, markdown: bool, look: &Look, old: Option<Rendered>) -> Rendered {
    use std::hash::{Hash, Hasher};
    let mut old = old.map_or_else(Vec::new, |o| o.blocks).into_iter();
    let zoom = look.size / 13.0;
    let parts = if markdown { blocks(src) } else { vec![(Kind::Para, src.trim_end().to_string(), String::new())] };
    let mut out: Vec<Block> = Vec::new();
    let mut h = 0.0;
    for (kind, text, marker) in parts {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (kind as u8, &text, &marker).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(b) = old.next().filter(|b| b.src == key && b.kind == kind) {
            out.push(b);
            h += gap(&out, out.len() - 1) + out[out.len() - 1].h;
            continue;
        }
        let mut b = match kind {
            Kind::Rule => Block { h: 9.0, text, ..blank(kind, look) },
            Kind::Table => table_block(gfx, table_cells(&text), &[], true, None, width, look),
            Kind::Code => code_block(gfx, text, String::new(), (8.0, 8.0), width, look),
            Kind::Heading => text_block(gfx, kind, inline(&text), look.head(marker.parse().unwrap_or(3)), 0.0, width, look),
            Kind::Bullet => {
                let indent = 8.0
                    + 8.0 * marker.chars().take_while(|c| *c == ' ').count() as f32
                    + match marker.trim_start() {
                        // Check marks come from an emoji font whose widths differ.
                        "☐" | "☑" | "▶" => 16.0,
                        m => (gfx.measure(m, Font::Ui13) * zoom).max(8.0),
                    }
                    + 6.0;
                text_block(gfx, kind, inline(&text), &look.body, indent, width, look)
            }
            Kind::Quote => text_block(gfx, kind, inline(&text), &look.body, 12.0, width, look),
            Kind::Para => text_block(gfx, kind, if markdown { inline(&text) } else { Inline::plain(text) }, &look.body, 0.0, width, look),
        };
        b.marker = marker;
        b.src = key;
        out.push(b);
        h += gap(&out, out.len() - 1) + out[out.len() - 1].h;
    }
    Rendered { blocks: out, h }
}

/// The rectangles of a text range of a layout painted at (`x`, `y`).
pub fn range_rects(l: &IDWriteTextLayout, a: u32, len: u32, x: f32, y: f32) -> Vec<R> {
    unsafe {
        let mut n = 0;
        let _ = l.HitTestTextRange(a, len, x, y, None, &mut n);
        let mut rects = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
        if n == 0 || l.HitTestTextRange(a, len, x, y, Some(&mut rects), &mut n).is_err() {
            return Vec::new();
        }
        rects.iter().map(|m| R::new(m.left, m.top, m.width, m.height)).collect()
    }
}

/// Colours of inline code and links. Applied on every paint: brushes die with the render target.
#[allow(clippy::too_many_arguments)]
fn tint(gfx: &Gfx, l: &IDWriteTextLayout, code: &[(u32, u32)], links: &[(u32, u32, String)], theme: &crate::theme::Theme, doc: bool, x: f32, y: f32) {
    for &(a, n) in code {
        if doc {
            for r in range_rects(l, a, n, x, y) {
                gfx.fill_round(R::new(r.x - 2.0, r.y + r.h * 0.12, r.w + 4.0, r.h * 0.78), 3.0, theme.border);
            }
        } else {
            gfx.color_range(l, a, n, if theme.dark { 0xd5b778ff } else { 0x9e6a03ff });
        }
    }
    for (a, n, _) in links {
        gfx.color_range(l, *a, *n, theme.link);
    }
}

/// Paints `r` at (`x`, `y`). Returns the height painted.
pub fn paint(gfx: &Gfx, r: &Rendered, x: f32, y: f32, width: f32, fg: u32, theme: &crate::theme::Theme) -> f32 {
    paint_selected(gfx, r, x, y, width, fg, theme, None)
}

/// A place in a rendered text: block and UTF-16 offset.
pub type Pos = (usize, u32);

fn gap(blocks: &[Block], i: usize) -> f32 {
    match i {
        0 => 0.0,
        _ if blocks[i].kind == Kind::Bullet && blocks[i - 1].kind == Kind::Bullet => 2.0,
        _ => GAP,
    }
}

/// The end of the text.
pub fn end(r: &Rendered) -> Pos {
    r.blocks.last().map_or((0, 0), |b| (r.blocks.len() - 1, len16(&b.text)))
}

fn offset_in(l: &IDWriteTextLayout, x: f32, y: f32) -> (u32, bool) {
    unsafe {
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let _ = l.HitTestPoint(x, y, &mut trailing, &mut inside, &mut m);
        (m.textPosition + if trailing.as_bool() { m.length } else { 0 }, inside.as_bool())
    }
}

/// A box of `selection`, a search match or the like behind the text `a..b` of a block painted at (`x`, `y`).
pub fn block_rects(b: &Block, a: u32, e: u32, x: f32, y: f32) -> Vec<R> {
    if e <= a {
        return Vec::new();
    }
    if let Some(l) = &b.layout {
        return range_rects(l, a, e - a, x + b.indent, y + b.pad.0);
    }
    let mut out = Vec::new();
    if let Some(t) = &b.table {
        t.each(|c, r| {
            let len = len16(&c.inl.text);
            let (s, z) = (a.max(c.start), e.min(c.start + len));
            if let Some(l) = c.layout.as_ref().filter(|_| z > s) {
                out.extend(range_rects(l, s - c.start, z - s, x + r.x + t.pad.0, y + r.y + t.pad.1));
            }
        });
    }
    out
}

impl Table {
    /// Every cell with its box relative to the table.
    fn each<'a>(&'a self, mut f: impl FnMut(&'a Cell, R)) {
        let mut y = 0.0;
        for (h, row) in &self.rows {
            let mut x = 0.0;
            for (cell, w) in row.iter().zip(&self.cols) {
                f(cell, R::new(x, y, *w, *h));
                x += w;
            }
            y += h;
        }
    }

    /// The cell at a point, or the nearest one.
    fn near(&self, x: f32, y: f32) -> Option<(&Cell, R)> {
        let mut best: Option<(&Cell, R)> = None;
        self.each(|c, r| {
            if best.is_none() || (y >= r.y && (x >= r.x || best.is_some_and(|b| b.1.y < r.y))) {
                best = Some((c, r));
            }
        });
        best
    }
}

/// The text offset nearest to a point relative to the block.
pub fn block_offset(b: &Block, x: f32, y: f32) -> u32 {
    if let Some(l) = &b.layout {
        return offset_in(l, x - b.indent, y - b.pad.0).0;
    }
    match b.table.as_ref().and_then(|t| t.near(x, y).map(|n| (t, n))) {
        Some((t, (c, r))) => c.start + c.layout.as_ref().map_or(0, |l| offset_in(l, x - r.x - t.pad.0, y - r.y - t.pad.1).0).min(len16(&c.inl.text)),
        None => 0,
    }
}

/// The position nearest to (`px`, `py`) when `r` is painted at (`x`, `y`).
pub fn position_at(r: &Rendered, x: f32, y: f32, px: f32, py: f32) -> Pos {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        cy += gap(&r.blocks, i);
        if py < cy {
            return (i, 0);
        }
        if py < cy + b.h {
            return (i, block_offset(b, px - x, py - cy));
        }
        cy += b.h;
    }
    end(r)
}

/// The word around `at`, or all of `text`.
pub fn word(text: &str, at: u32, all: bool) -> (u32, u32) {
    let t = wide(text);
    if all {
        return (0, t.len() as u32);
    }
    let word = |u: u16| char::from_u32(u as u32).is_some_and(|c| c.is_alphanumeric() || c == '_' || ('\u{300}'..='\u{36f}').contains(&c));
    let (mut s, mut e) = (at as usize, at as usize);
    while s > 0 && t.get(s - 1).is_some_and(|&u| word(u)) {
        s -= 1;
    }
    while t.get(e).is_some_and(|&u| word(u)) {
        e += 1;
    }
    (s as u32, e as u32)
}

/// The word (or, with `block`, the whole block) around `p`.
pub fn expand(r: &Rendered, p: Pos, block: bool) -> (Pos, Pos) {
    let Some(b) = r.blocks.get(p.0) else { return (p, p) };
    let (s, e) = word(&b.text, p.1, block);
    ((p.0, s), (p.0, e))
}

/// `text` between two UTF-16 offsets.
pub fn part(text: &str, s: u32, e: u32) -> String {
    let t = wide(text);
    let e = (e as usize).min(t.len());
    String::from_utf16_lossy(&t[(s as usize).min(e)..e])
}

/// The selected text, blocks on their own lines.
pub fn text_between(r: &Rendered, from: Pos, to: Pos) -> String {
    let mut out = Vec::new();
    for (i, b) in r.blocks.iter().enumerate().take(to.0 + 1).skip(from.0) {
        let s = if i == from.0 { from.1 } else { 0 };
        let e = if i == to.0 { to.1 } else { u32::MAX };
        let part = part(&b.text, s, e);
        out.push(if b.kind == Kind::Bullet && s == 0 && e > 0 { format!("{} {part}", b.marker) } else { part });
    }
    out.join("\n")
}

/// Boxes and texts of the code blocks when `r` is painted at (`x`, `y`).
pub fn code_boxes(r: &Rendered, x: f32, y: f32, width: f32) -> Vec<(R, String)> {
    let mut cy = y;
    let mut out = Vec::new();
    for (i, b) in r.blocks.iter().enumerate() {
        cy += gap(&r.blocks, i);
        if b.kind == Kind::Code {
            out.push((R::new(x, cy, width, b.h), b.text.clone()));
        }
        cy += b.h;
    }
    out
}

/// `paint` with the selection behind the text.
#[allow(clippy::too_many_arguments)]
pub fn paint_selected(gfx: &Gfx, r: &Rendered, x: f32, y: f32, width: f32, fg: u32, theme: &crate::theme::Theme, sel: Option<(Pos, Pos)>) -> f32 {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        cy += gap(&r.blocks, i);
        let part = sel.filter(|(from, to)| (from.0..=to.0).contains(&i)).map(|(from, to)| (if i == from.0 { from.1 } else { 0 }, if i == to.0 { to.1 } else { len16(&b.text) }));
        let marks: Vec<(u32, u32, u32)> = part.map(|(a, e)| (a, e, theme.selection)).into_iter().collect();
        paint_block(gfx, b, x, cy, width, fg, theme, &marks);
        cy += b.h;
    }
    cy - y
}

/// Paints one block; `marks` are coloured boxes (start, end, colour) behind its text.
#[allow(clippy::too_many_arguments)]
pub fn paint_block(gfx: &Gfx, b: &Block, x: f32, cy: f32, width: f32, fg: u32, theme: &crate::theme::Theme, marks: &[(u32, u32, u32)]) {
    let behind = || {
        for &(a, e, color) in marks {
            for r in block_rects(b, a, e, x, cy) {
                gfx.fill(R::new(r.x, r.y, r.w.max(3.0), r.h), color);
            }
        }
    };
    match b.kind {
        Kind::Rule => {
            gfx.fill(R::new(x, cy + (b.h / 2.0).floor(), width, 1.0), if b.doc { theme.border_popup } else { theme.border });
        }
        Kind::Table => {
            let Some(tb) = &b.table else { return };
            let w = tb.cols.iter().sum::<f32>();
            if tb.head && let Some((h, _)) = tb.rows.first() {
                gfx.fill(R::new(x, cy, w, *h), theme.elev);
            }
            behind();
            tb.each(|cell, r| {
                if let Some(l) = &cell.layout {
                    let (tx, ty) = (x + r.x + tb.pad.0, cy + r.y + tb.pad.1);
                    tint(gfx, l, &cell.inl.code, &cell.inl.links, theme, b.doc, tx, ty);
                    gfx.draw_layout(l, tx, ty, fg);
                }
                gfx.fill(R::new(x + r.r() - 1.0, cy + r.y, 1.0, r.h), theme.border_popup);
            });
            let mut ry = cy;
            for (h, _) in &tb.rows {
                ry += h;
                gfx.fill(R::new(x, ry - 1.0, w, 1.0), theme.border_popup);
            }
            gfx.fill(R::new(x, cy, w, 1.0), theme.border_popup);
            gfx.fill(R::new(x, cy, 1.0, b.h), theme.border_popup);
        }
        Kind::Code => {
            let r = R::new(x, cy, width, b.h);
            if b.doc {
                gfx.fill_round(r, 6.0, theme.elev);
                // A long block is laid out in parts, which join.
                for (cut, y) in [(b.pad.0, r.y), (b.pad.1, r.b() - 6.0)] {
                    if cut == 0.0 {
                        gfx.fill(R::new(x, y, width, 6.0), theme.elev);
                    }
                }
            } else {
                gfx.fill_round(r, 6.0, theme.elev);
                gfx.stroke_round(r, 6.0, theme.border, 1.0);
            }
            behind();
            if let Some(l) = &b.layout {
                for &(a, n, k) in &b.syntax {
                    gfx.color_range(l, a, n, theme.syntax(k));
                }
                gfx.draw_layout(l, x + b.indent, cy + b.pad.0, theme.fg_editor);
            }
        }
        _ => {
            if b.kind == Kind::Quote {
                gfx.fill(R::new(x + 2.0, cy, 3.0, b.h), theme.border_popup);
            }
            if b.kind == Kind::Bullet {
                let depth = b.marker.chars().take_while(|c| *c == ' ').count() as f32;
                gfx.text(b.marker.trim_start(), R::new(x + 8.0 * depth, cy, b.indent - 8.0 * depth, 20.0), Font::Ui13, theme.fg_muted, crate::win::gfx::Align::Left);
            }
            let Some(l) = &b.layout else { return };
            if b.doc {
                // The code's background goes under the selection.
                tint(gfx, l, &b.code, &b.links, theme, true, x + b.indent, cy);
                behind();
            } else {
                behind();
                if b.kind != Kind::Quote {
                    tint(gfx, l, &b.code, &b.links, theme, false, x + b.indent, cy);
                }
            }
            gfx.draw_layout(l, x + b.indent, cy, if b.kind == Kind::Quote { theme.fg_muted } else { fg });
        }
    }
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

/// The link of a block at a point relative to it.
pub fn block_link(b: &Block, x: f32, y: f32) -> Option<String> {
    if let Some(t) = &b.table {
        let (c, r) = t.near(x, y).filter(|(_, r)| r.contains(x, y))?;
        return c.layout.as_ref().and_then(|l| link_in(l, &c.inl.links, x - r.x - t.pad.0, y - r.y - t.pad.1));
    }
    b.layout.as_ref().and_then(|l| link_in(l, &b.links, x - b.indent, y))
}

/// The link under (`px`, `py`) when `r` is painted at (`x`, `y`).
pub fn link_at(r: &Rendered, x: f32, y: f32, px: f32, py: f32) -> Option<String> {
    let mut cy = y;
    for (i, b) in r.blocks.iter().enumerate() {
        cy += gap(&r.blocks, i);
        if py >= cy && py < cy + b.h {
            return block_link(b, px - x, py - cy);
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
