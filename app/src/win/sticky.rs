//! Sticky lines: the headers of the scopes around the first visible line stay at the top of the
//! editor while scrolling (Editor › General › Sticky Lines). A click goes to the header.

use super::app::{App, Focus, Hit, OpenDoc};
use super::gfx::{Align, Font, R, wide};
use super::vcs::ops;
use crate::model::editor::{Document, fold};
use std::time::Duration;

/// Larger texts are scanned for scopes in the background, once typing pauses.
const INLINE: usize = 128 << 10;
const MAX_UP: usize = 20;

fn balance(s: &str) -> i32 {
    let mut quote = None;
    let mut n = 0;
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                it.next();
            }
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(') => n += 1,
            (None, ')') => n -= 1,
            _ => {}
        }
    }
    n
}

/// The line a scope opened on `line` is known by: over a lone `{` and a signature of several lines.
fn header(d: &Document, line: usize) -> usize {
    let code = |l: usize| {
        let s = d.line_text(l);
        s.split("//").next().unwrap_or("").trim().to_owned()
    };
    let (mut at, mut text) = (line, code(line));
    let mut open = balance(&text);
    while at > line.saturating_sub(MAX_UP) && at > 0 {
        let above = code(at - 1);
        let ends = above.is_empty() || above.ends_with([';', '{', '}']) || above.ends_with("*/") || above.starts_with(['#', '@', '*']);
        if ends || !(open < 0 || text == "{" && !above.ends_with([',', ':'])) {
            break;
        }
        (at, text) = (at - 1, above);
        open += balance(&text);
    }
    at
}

/// Header lines of the scopes around `line`, outermost first.
fn enclosing(d: &Document, line: usize, max: usize) -> Vec<usize> {
    let before = d.regions.partition_point(|r| r.start < line);
    let braces = !fold::indent_based(d.path.as_deref());
    let mut out: Vec<usize> = d.regions[..before].iter().filter(|r| r.end >= line && r.end < d.line_count()).map(|r| if braces { header(d, r.start) } else { r.start }).collect();
    out.sort_unstable();
    out.dedup();
    let cut = out.len().saturating_sub(max);
    out.split_off(cut)
}

fn limit(od: &OpenDoc) -> usize {
    let o = crate::state::options();
    let e = &o.editor;
    let off = |p: &std::path::Path| {
        let id = crate::model::lsp::language_id(p).unwrap_or("");
        super::actions::gaps::soft_wrap(p) || e.code_editing.sticky_lines_disabled_languages.iter().any(|l| l.eq_ignore_ascii_case(id) || l.eq_ignore_ascii_case(&od.lang.0))
    };
    if !e.sticky_scroll || od.page.is_some() || od.doc.locked || od.doc.path.as_deref().is_some_and(off) { 0 } else { e.code_editing.sticky_lines_max.clamp(1, 20) as usize }
}

/// The lines that stick right now. `n` rows cover the first `n` visible ones; they show the
/// outermost headers of the line below them, as long as it has that many.
pub fn lines(od: &OpenDoc) -> Vec<usize> {
    let (d, max) = (&od.doc, limit(od));
    let mut out = vec![];
    if d.scroll_line <= 0.0 {
        return out;
    }
    let top = d.scroll_line as usize;
    for n in 1..=max {
        if top + n >= d.row_count() {
            break;
        }
        let around = enclosing(d, d.row_to_line(top + n), max);
        if around.len() < n {
            break;
        }
        out = around[..n].to_vec();
    }
    // A header still on screen below the rows does not need one.
    out.retain(|&l| d.line_to_row(l) <= top + max);
    out
}

/// Rows kept free above the caret's line when the view scrolls up to it.
pub fn margin(od: &OpenDoc, line: usize) -> usize {
    enclosing(&od.doc, line, limit(od)).len()
}

/// Before the editor paints: scopes for the arrows in the gutter and the sticky lines.
pub fn sync(a: &mut App) {
    let Some(od) = a.docs.get_mut(a.active) else { return };
    let d = &mut od.doc;
    if d.regions_version == d.version {
        return;
    }
    if d.rope.len_bytes() <= INLINE {
        return d.refresh_regions();
    }
    thread_local!(static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if BUSY.replace(true) {
        return;
    }
    let (path, rope, version, first) = (d.path.clone(), d.rope.clone(), d.version, d.regions.is_empty());
    ops::run_always(
        a,
        move || {
            std::thread::sleep(Duration::from_millis(if first { 0 } else { 300 }));
            (fold::compute_regions(&rope, fold::indent_based(path.as_deref())), path)
        },
        move |a, (regions, path)| {
            BUSY.set(false);
            if let Some(d) = a.docs.iter_mut().map(|d| &mut d.doc).find(|d| d.path == path && d.version == version) {
                (d.regions, d.regions_version) = (regions, version);
            }
        },
    );
}

/// Paints the rows over the top of the text; returns them for the mouse.
pub fn paint(a: &App, body: R, gutter: f32, text_x: f32) -> Vec<(R, Hit)> {
    let Some(od) = a.docs.get(a.active) else { return vec![] };
    let list = lines(od);
    if list.is_empty() || body.h < a.gfx.line_h * (list.len() + 3) as f32 {
        return vec![];
    }
    let (t, h, d) = (a.theme, a.gfx.line_h, &od.doc);
    let caret_line = d.line_col(d.caret).0;
    let numbers = crate::state::options().editor.appearance.line_numbers;
    let num_w = gutter - super::chrome::ICONS - super::chrome::BAR - super::chrome::FOLD;
    let (sel_a, sel_b) = d.selection();
    let mut out = vec![];
    a.gfx.clip(body);
    for (i, &line) in list.iter().enumerate() {
        let r = R::new(body.x, body.y + i as f32 * h, body.w, h);
        let hit = Hit::Sticky(line);
        a.gfx.fill(r, if a.is_hover(hit) { t.current_line } else { t.island });
        if numbers {
            a.gfx.text(&(line + 1).to_string(), R::new(r.x, r.y, num_w - 4.0, h), Font::Code12, if line == caret_line { t.line_number_current } else { t.line_number }, Align::Right);
        }
        let text = d.line_text(line);
        if let Some(l) = a.gfx.layout(&wide(&text), Font::Code, h) {
            let to16 = |col: u32| -> u32 { text.chars().take(col as usize).map(|c| c.len_utf16() as u32).sum() };
            for s in od.hl.lines.get(line).into_iter().flatten() {
                let (x, z) = (to16(s.start), to16(s.end));
                if z > x {
                    a.gfx.color_range(&l, x, z - x, t.syntax(s.kind));
                }
            }
            a.gfx.clip(R::new(text_x - 2.0, r.y, body.r() - text_x + 2.0, h));
            let start = d.rope.line_to_char(line);
            let end = start + text.chars().count();
            if sel_a < end && sel_b > start {
                let x = |p: usize| text_x - d.scroll_x + super::paint::hit_x(&l, to16((p.clamp(start, end) - start) as u32)).0;
                a.gfx.fill(R::new(x(sel_a), r.y, x(sel_b) - x(sel_a), h), if a.focus == Focus::Editor { t.selection } else { t.selection_inactive });
            }
            a.gfx.draw_layout(&l, text_x - d.scroll_x, r.y, t.fg_editor);
            a.gfx.unclip();
        }
        out.push((r, hit));
    }
    let bottom = body.y + list.len() as f32 * h;
    a.gfx.fill(R::new(body.x + gutter, body.y, 1.0, bottom - body.y), t.indent_guide);
    a.gfx.fill(R::new(body.x, bottom, body.w, 1.0), t.indent_guide);
    a.gfx.unclip();
    out
}

/// Puts the caret where the header was clicked; the line takes the place of its row.
pub fn click(a: &mut App, line: usize, x: f32, y: f32) {
    a.focus = Focus::Editor;
    if x < a.text_x - 5.0 {
        return;
    }
    let Some(text) = a.doc().map(|d| d.doc.line_text(line)) else { return };
    let Some(l) = a.gfx.layout(&wide(&text), Font::Code, a.gfx.line_h) else { return };
    let row = ((y - a.editor_rect.y) / a.gfx.line_h).max(0.0).floor();
    let text_x = a.text_x;
    let Some(d) = a.doc_mut().map(|d| &mut d.doc) else { return };
    let col = super::input::col_at(&l, &text, x - text_x + d.scroll_x);
    let p = d.pos(line, col);
    d.extra.clear();
    (d.caret, d.anchor) = (p, p);
    d.scroll_line = (d.line_to_row(line) as f32 - row).max(0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(name: &str, text: &str) -> Document {
        let mut d = Document::from_text(Some(name.into()), text);
        d.regions = fold::compute_regions(&d.rope, fold::indent_based(d.path.as_deref()));
        d
    }

    #[test]
    fn headers_around_a_line() {
        let d = doc("a.py", "class A:\n    x = 1\n\n    def f(self):\n        if self:\n            return 1\n        return 2\n");
        assert_eq!(enclosing(&d, 5, 5), [0, 3, 4]);
        assert_eq!(enclosing(&d, 5, 2), [3, 4]);
        assert_eq!(enclosing(&d, 1, 5), [0]);
        assert!(enclosing(&d, 0, 5).is_empty());
        let d = doc("A.java", "@Entity\npublic class A\n{\n    void f(int a,\n           int b) {\n        g();\n        h();\n    }\n}\n");
        assert_eq!(enclosing(&d, 6, 5), [1, 3]);
        let d = doc("a.sql", "INSERT INTO t (\n    a,\n    b\n)\nSELECT\n    1,\n    2;\n");
        assert_eq!(enclosing(&d, 2, 5), [0]);
        assert!(enclosing(&d, 5, 5).is_empty());
    }
}
