//! Draws one session's screen and turns the mouse on it into selections, links and scrolling.

use super::screen::{INDEX, Pos, RGB, Row, Screen, style::*};
use crate::theme::Theme;
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
};
use std::{cell::RefCell, collections::HashMap, path::{Path, PathBuf}};

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(String),
    File(PathBuf, usize),
}

/// A link's cells on one row.
#[derive(Clone, Debug)]
pub struct Span {
    pub row: usize,
    pub from: usize,
    pub to: usize,
    pub target: Target,
}

/// What one session shows, kept between paints.
#[derive(Default)]
pub struct View {
    /// First line shown while scrolled up; `None` follows the output.
    pub scrolled: Option<u64>,
    pub selection: Option<(Pos, Pos)>,
    /// The word or line a double or triple click selected; dragging extends by them.
    pub anchor: Option<(Pos, Pos)>,
    pub clicks: u32,
    pub links: Vec<Span>,
    links_for: (u64, usize, usize),
    /// Where the screen was drawn: its area, first line and that line's top.
    pub area: Option<R>,
    pub start: usize,
    pub top: f32,
    pub fit: usize,
    cell: (f32, f32),
}

impl View {
    /// Line and column under a point (clamped to the text).
    pub fn cell_at(&self, s: &Screen, x: f32, y: f32) -> (usize, usize) {
        let Some(r) = self.area else { return (0, 0) };
        let row = self.start as f32 + ((y - self.top) / self.cell.1).floor();
        let col = ((x - r.x) / self.cell.0).max(0.0);
        ((row.max(0.0) as usize).min(s.lines().len().saturating_sub(1)), (col as usize).min(s.cols - 1))
    }
    /// The boundary between characters nearest to a point.
    pub fn pos_at(&self, s: &Screen, x: f32, y: f32) -> Pos {
        let (row, col) = self.cell_at(s, x, y);
        let r = self.area.unwrap_or(R::new(0., 0., 1., 1.));
        let at = r.x + (col as f32 + 0.5) * self.cell.0;
        (row as u64 + s.dropped, col + (x > at) as usize)
    }
    pub fn scroll(&mut self, s: &Screen, lines: f32) {
        let max = s.lines().len().saturating_sub(self.fit);
        let at = self.scrolled.map_or(max, |t| (t.saturating_sub(s.dropped) as usize).min(max));
        self.scroll_to(s, (at as f32 + lines).round().max(0.0) as usize)
    }
    pub fn scroll_to(&mut self, s: &Screen, line: usize) {
        let max = s.lines().len().saturating_sub(self.fit);
        self.scrolled = (line < max && !s.is_alt()).then_some(line as u64 + s.dropped);
    }
    pub fn reveal(&mut self, s: &Screen, line: u64) {
        let i = line.saturating_sub(s.dropped) as usize;
        if i < self.start + 1 || i + 1 > self.start + self.fit {
            self.scroll_to(s, i.saturating_sub(self.fit / 2));
        }
    }
    pub fn text(&self, s: &Screen) -> Option<String> {
        let (a, b) = self.selection.filter(|(a, b)| a != b)?;
        Some(s.text(a, b)).filter(|t| !t.is_empty())
    }
    /// The word or the whole line around a position.
    pub fn unit(s: &Screen, (row, col): (usize, usize), line: bool) -> (Pos, Pos) {
        let (a, b) = s.line_of(row);
        if line {
            return ((a as u64 + s.dropped, 0), (b as u64 - 1 + s.dropped, s.cols));
        }
        let (text, at) = s.joined(a, b);
        let chars: Vec<char> = text.chars().collect();
        let here = at.iter().rposition(|p| *p <= (row, col));
        let Some(i) = here.filter(|&i| at[i].0 == row && col <= at[i].1 + 1) else {
            return ((row as u64 + s.dropped, col), (row as u64 + s.dropped, col));
        };
        let kind = |c: char| if c == ' ' { 0 } else if "()[]{}'\",`<>|│;".contains(c) { 1 } else { 2 };
        let k = kind(chars[i]);
        let (mut from, mut to) = (i, i);
        if k != 1 {
            while from > 0 && kind(chars[from - 1]) == k { from -= 1 }
            while to + 1 < chars.len() && kind(chars[to + 1]) == k { to += 1 }
        }
        let wide = s.lines()[at[to].0].cells[at[to].1].style & WIDE != 0;
        ((at[from].0 as u64 + s.dropped, at[from].1), (at[to].0 as u64 + s.dropped, at[to].1 + 1 + wide as usize))
    }

    /// Links on lines `start..end`: OSC 8 hyperlinks, URLs, and references to files that exist.
    fn find_links(&mut self, s: &Screen, start: usize, end: usize, roots: &[PathBuf]) {
        if self.links_for == (s.rev, start, end) {
            return;
        }
        self.links_for = (s.rev, start, end);
        self.links.clear();
        if start >= end {
            return;
        }
        let mut first = s.line_of(start).0;
        while first < end {
            let last = s.line_of(first).1;
            let (text, at) = s.joined(first, last);
            // Byte offsets of the text to cells.
            let cell = |byte: usize| text[..byte].chars().count();
            let mut found: Vec<(usize, usize, Target)> = Vec::new();
            for (i, p) in at.iter().enumerate() {
                let l = s.lines()[p.0].cells[p.1].link;
                if l != 0 && let Some(url) = s.urls.get(l as usize - 1) {
                    match found.last_mut() {
                        Some((_, to, Target::Url(u))) if *to == i && u == url => *to += 1,
                        _ => found.push((i, i + 1, Target::Url(url.clone()))),
                    }
                }
            }
            if text.contains("://") {
                found.extend(crate::win::web_links::urls(&text).map(|(b, u)| (cell(b), cell(b + u.len()), Target::Url(u.to_owned()))));
            }
            if text.contains([':', '(', '"']) {
                let mut roots: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
                let here = prompt_dir(s, first);
                roots.extend(here.as_deref());
                found.extend(crate::model::nav::links::find_all(&text, &roots).into_iter().map(|l| (cell(l.start), cell(l.end), Target::File(l.path, l.line))));
            }
            for (i, (a, b, target)) in found.iter().enumerate() {
                if found[..i].iter().any(|f| f.0 < *b && *a < f.1) {
                    continue;
                }
                for p in &at[*a..*b] {
                    if !(start..end).contains(&p.0) {
                        continue;
                    }
                    let to = p.1 + 1 + (s.lines()[p.0].cells[p.1].style & WIDE != 0) as usize;
                    match self.links.last_mut() {
                        Some(l) if l.row == p.0 && l.to == p.1 && l.target == *target => l.to = to,
                        _ => self.links.push(Span { row: p.0, from: p.1, to, target: target.clone() }),
                    }
                }
            }
            first = last;
        }
        self.links.sort_by_key(|l| (l.row, l.from));
    }
}

/// The directory in the last Windows prompt (`PS C:\dir>`, `C:\dir>`) at or above a line: cmd and
/// PowerShell don't report it.
pub fn prompt_dir(s: &Screen, line: usize) -> Option<PathBuf> {
    use std::sync::LazyLock;
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^(?:\([^)]*\) )*(?:PS )?([A-Za-z]:\\[^<>|?*]*)>").unwrap());
    (line.saturating_sub(300)..=line.min(s.lines().len() - 1)).rev().find_map(|i| {
        let row = &s.lines()[i];
        if row.wrapped || !row.cells.iter().take(60).any(|c| c.c == ':') {
            return None;
        }
        RE.captures(&s.joined(i, s.line_of(i).1).0).map(|c| PathBuf::from(&c[1]))
    })
}

/// The 16 base colours, the 6×6×6 cube and the greys, as `0xrrggbbaa` on a dark background.
pub fn ansi(n: usize) -> u32 {
    const BASE: [u32; 16] = [
        0x202124ff, 0xe74856ff, 0x43b85bff, 0xe5c07bff, 0x5294e2ff, 0xbc72daff, 0x35bfc4ff, 0xccccccff,
        0x858585ff, 0xff6961ff, 0x79d670ff, 0xffdf80ff, 0x78acffff, 0xe896ffff, 0x61d6d6ff, 0xffffffff,
    ];
    let rgb = |r: usize, g: usize, b: usize| u32::from_be_bytes([r as u8, g as u8, b as u8, 255]);
    match n {
        0..16 => BASE[n],
        16..232 => {
            let k = n - 16;
            let ch = |x| [0, 95, 135, 175, 215, 255][x];
            rgb(ch(k / 36), ch(k / 6 % 6), ch(k % 6))
        }
        232..256 => {
            let x = 8 + (n - 232) * 10;
            rgb(x, x, x)
        }
        _ => 0,
    }
}
const LIGHT: [u32; 16] = [
    0x000000ff, 0xc91b00ff, 0x248a3dff, 0x8a6d00ff, 0x0451a5ff, 0xa626a4ff, 0x0e7c86ff, 0x555555ff,
    0x6e6e6eff, 0xcd3131ff, 0x2e9e47ff, 0x9a7b00ff, 0x2b6cd6ff, 0xbc05bcff, 0x0598bcff, 0x333333ff,
];

/// Colour of an ANSI run in a Run/Debug console, readable on the theme's background.
pub fn ansi_color(c: crate::model::run::AnsiColor, dark: bool) -> u32 {
    let c = match c {
        crate::model::run::AnsiColor::Index(n) => INDEX | n as u32,
        crate::model::run::AnsiColor::Rgb(v) => RGB | v >> 8,
    };
    readable(exact(c, dark), if dark { 0x1e1f22ff } else { 0xffffffff })
}

fn exact(c: u32, dark: bool) -> u32 {
    let n = (c & 0xff) as usize;
    match c & 0xff00_0000 {
        INDEX if n < 16 && !dark => LIGHT[n],
        INDEX => ansi(n),
        _ => (c & 0xff_ffff) << 8 | 0xff,
    }
}

/// `fg`, moved toward white or black until it reads on `bg` (WCAG contrast 4.5, xterm's
/// `minimumContrastRatio` in the reference).
pub fn readable(fg: u32, bg: u32) -> u32 {
    thread_local!(static SEEN: RefCell<HashMap<(u32, u32), u32>> = RefCell::default());
    if let Some(c) = SEEN.with(|s| s.borrow().get(&(fg, bg)).copied()) {
        return c;
    }
    let lum = |c: u32| {
        let ch = |v: u32| {
            let v = (v & 255) as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c >> 24) + 0.7152 * ch(c >> 16) + 0.0722 * ch(c >> 8)
    };
    let ratio = |a: f32, b: f32| (a.max(b) + 0.05) / (a.min(b) + 0.05);
    let back = lum(bg);
    let to = if back < 0.18 { 255.0 } else { 0.0 };
    let mut out = fg;
    for step in 1..=10 {
        if ratio(lum(out), back) >= 4.5 {
            break;
        }
        let k = step as f32 / 10.0;
        let mix = |shift: u32| (((fg >> shift & 255) as f32 * (1.0 - k) + to * k) as u32) << shift;
        out = mix(24) | mix(16) | mix(8) | (fg & 255);
    }
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() > 4096 {
            s.clear()
        }
        s.insert((fg, bg), out)
    });
    out
}

/// Foreground (`None`: the theme's) and background (`None`: not painted) of a cell.
fn colors(style: u16, fg: u32, bg: u32, t: &Theme) -> (u32, Option<u32>) {
    let fg = if style & BOLD != 0 && (INDEX..INDEX + 8).contains(&fg) { fg + 8 } else { fg };
    let mut f = if fg == 0 { t.fg_editor } else { exact(fg, t.dark) };
    let mut b = (bg != 0).then(|| exact(bg, t.dark));
    if style & INVERSE != 0 {
        (f, b) = (b.unwrap_or(t.island), Some(f));
    }
    (f, b)
}

/// Letters that every monospace font has at one cell's width; others get a cell each, so that a
/// fallback font can't push the rest of the line aside.
fn plain(c: char) -> bool {
    matches!(c as u32, 0x20..=0x7e | 0xa0..=0x24f | 0x370..=0x3ff | 0x400..=0x52f | 0x1e00..=0x1eff | 0x2010..=0x2027)
}

pub struct Paint<'a> {
    pub focused: bool,
    pub dragging: bool,
    pub cursor: bool,
    pub roots: &'a [PathBuf],
    /// Matches of the find bar, and the current one.
    pub matches: &'a [(Pos, Pos)],
    pub current: usize,
    pub link_hit: u32,
    pub scroll_hit: Hit,
}

impl View {
    /// Draws the screen in `r`. Returns the cursor's place.
    pub fn paint(&mut self, a: &mut App, s: &Screen, r: R, p: Paint) -> Option<(f32, f32)> {
        let t = a.theme;
        let (cw, lh) = (a.gfx.term_w * crate::state::options().terminal.column_width.clamp(1.0, 2.0), line_height(a));
        let fit = ((r.h / lh) as usize).max(1);
        let lines = s.lines();
        // With scrollback the last line stays at the bottom edge, so that it holds still while
        // the window is being resized; a screen without it starts at the top.
        let last = if s.is_alt() { lines.len() } else { s.used().max(s.base() + fit).min(lines.len()) };
        let start;
        if let Some(top) = self.scrolled.map(|l| l.saturating_sub(s.dropped) as usize).filter(|l| l + fit < last && !s.is_alt()) {
            (start, self.top) = (top, r.y);
        } else {
            self.scrolled = None;
            if s.is_alt() {
                (start, self.top) = (0, r.y);
            } else {
                start = last.saturating_sub((r.h / lh).ceil() as usize);
                self.top = r.b() - r.h.max((last - start) as f32 * lh);
            }
        }
        let end = (start + (r.h / lh).ceil() as usize + 1).min(lines.len());
        (self.area, self.start, self.fit, self.cell) = (Some(r), start, fit, (cw, lh));
        if self.selection.is_some_and(|(x, y)| x.0.min(y.0) < s.dropped) {
            self.selection = None;
        }
        if crate::state::options().terminal.highlight_hyperlinks {
            self.find_links(s, start, end, p.roots);
        } else {
            self.links.clear();
        }
        let selection = self.selection.map(|(a, b)| (a.min(b), a.max(b))).filter(|(a, b)| a != b);
        let snap = |v: f32| (v * a.gfx.dpi / 96.0).round() * 96.0 / a.gfx.dpi;
        let (cy, cx) = s.cursor();
        a.gfx.clip(r);
        for i in start..end {
            let y = self.top + (i - start) as f32 * lh;
            let row = &lines[i];
            let id = i as u64 + s.dropped;
            let bar = |from: usize, to: usize| {
                let x = snap(r.x + from as f32 * cw);
                R::new(x, snap(y), snap(r.x + to as f32 * cw) - x, snap(y + lh) - snap(y))
            };
            // Backgrounds, then matches and the selection, then text.
            let mut from = 0;
            while from < row.cells.len() {
                let c = &row.cells[from];
                let (_, bg) = colors(c.style, c.fg, c.bg, &t);
                let mut to = from + 1;
                while to < row.cells.len() && { let c = &row.cells[to]; colors(c.style, c.fg, c.bg, &t).1 == bg } { to += 1 }
                if let Some(bg) = bg {
                    a.gfx.fill(bar(from, to), bg);
                }
                from = to;
            }
            let range = |x: Pos, y: Pos| {
                if id < x.0 || id > y.0 { return None }
                let from = if id == x.0 { x.1 } else { 0 };
                let to = if id == y.0 { y.1 } else { s.cols };
                (from < to).then_some((from, to))
            };
            let near = p.matches.partition_point(|m| m.1.0 < id);
            for (k, m) in p.matches.iter().enumerate().skip(near).take_while(|(_, m)| m.0.0 <= id) {
                if let Some((x, y)) = range(m.0, m.1) {
                    a.gfx.fill(bar(x, y), t.search_result);
                    if k == p.current { a.gfx.stroke_round(bar(x, y), 1.0, t.fg_strong, 1.0) }
                }
            }
            if let Some((x, y)) = selection.and_then(|(x, y)| range(x, y)) {
                a.gfx.fill(bar(x, y), if p.focused { t.selection } else { t.selection_inactive });
            }
            let links: Vec<&Span> = self.links.iter().filter(|l| l.row == i).collect();
            text(a, row, &t, r, y, (cw, lh), &links);
        }
        let mut place = None;
        if !s.closed && !s.cursor_hidden && (start..end).contains(&cy) {
            let c = R::new(snap(r.x + cx as f32 * cw), snap(self.top + (cy - start) as f32 * lh), cw, lh);
            place = Some((c.x, c.y));
            let shape = match s.cursor_shape {
                1 | 2 => "block",
                3 | 4 => "underline",
                5 | 6 => "bar",
                _ => &crate::state::options().terminal.cursor_shape,
            };
            if !p.focused {
                a.gfx.stroke_round(c, 0.0, t.caret, 1.0)
            } else if p.cursor {
                match shape {
                    "underline" => a.gfx.fill(R::new(c.x, c.b() - 2.0, c.w, 2.0), t.caret),
                    "bar" => a.gfx.fill(R::new(c.x, c.y, 2.0, c.h), t.caret),
                    _ => {
                        let cell = lines[cy].cells.get(cx).copied().unwrap_or_default();
                        let w = if cell.style & WIDE != 0 { cw * 2.0 } else { cw };
                        a.gfx.fill(R::new(c.x, c.y, w, c.h), t.caret);
                        if cell.c != ' ' {
                            a.gfx.text(&cell.c.to_string(), R::new(r.x + cx as f32 * cw, c.y, w + cw, lh), Font::Term, readable(t.island, t.caret), Align::Left);
                        }
                    }
                }
            }
        }
        a.gfx.unclip();
        for (k, l) in self.links.iter().enumerate().take(5000) {
            let b = R::new(r.x + l.from as f32 * cw, self.top + (l.row - start) as f32 * lh, (l.to - l.from) as f32 * cw, lh);
            let (top, bottom) = (b.y.max(r.y), b.b().min(r.b()));
            if bottom > top {
                a.push_hit(R::new(b.x, top, b.w.min(r.r() - b.x), bottom - top), Hit::Panel(super::Tool::Terminal, p.link_hit + k as u32));
            }
        }
        if !s.is_alt() && s.lines().len() > fit && (s.base() > 0 || self.scrolled.is_some()) {
            let area = R::new(r.x, r.y, r.w + 8.0, r.h);
            a.ui_vscroll(area, last as f32 * lh, start as f32 * lh, Some(p.scroll_hit));
        }
        place
    }
}

pub fn line_height(a: &App) -> f32 {
    (a.gfx.term_h * crate::state::options().terminal.line_height.clamp(1.0, 3.0)).round()
}

fn text(a: &App, row: &Row, t: &Theme, r: R, y: f32, (cw, lh): (f32, f32), links: &[&Span]) {
    let cols = ((r.w / cw).ceil() as usize + 1).min(row.cells.len());
    let look = |x: usize| {
        let c = &row.cells[x];
        let link = links.iter().any(|l| (l.from..l.to).contains(&x));
        (c.style & !(WIDE | SPACER), c.fg, c.bg, link)
    };
    let mut x = 0;
    let mut s = String::new();
    while x < cols {
        let kind = look(x);
        let from = x;
        s.clear();
        if plain(row.cells[x].c) && row.cells[x].style & WIDE == 0 {
            while x < cols && look(x) == kind && plain(row.cells[x].c) && row.cells[x].style & WIDE == 0 {
                s.push(row.cells[x].c);
                x += 1;
                if row.marks.is_some() { s.push_str(marks(row, x - 1)) }
            }
        } else {
            s.push(row.cells[x].c);
            s.push_str(marks(row, x));
            x += if row.cells[x].style & WIDE != 0 { 2 } else { 1 };
        }
        let (style, fg, bg, link) = kind;
        if style & HIDDEN != 0 {
            continue;
        }
        let (mut c, back) = colors(style, fg, bg, t);
        // Block and box elements keep their exact colour, as neighbours must match.
        if !s.starts_with(|c: char| matches!(c as u32, 0x2500..=0x259f | 0xe0a0..=0xe0d7)) {
            c = readable(c, back.unwrap_or(t.island));
        }
        if link { c = t.link }
        if style & DIM != 0 { c = (c & !0xff) | 0x90 }
        let area = R::new(r.x + from as f32 * cw, y, (x - from) as f32 * cw, lh);
        if s.trim_start().is_empty() {
            // Only its underline shows.
        } else if cw != a.gfx.term_w {
            for (k, ch) in s.chars().enumerate() {
                a.gfx.text(ch.encode_utf8(&mut [0; 4]), R::new(area.x + k as f32 * cw, y, cw * 2.0, lh), font(style), c, Align::Left);
            }
        } else {
            a.gfx.text(&s, R::new(area.x, y, area.w + cw * 2.0, lh), font(style), c, Align::Left);
        }
        if style & UNDERLINE != 0 || link { a.gfx.fill(R::new(area.x, y + lh - 2.0, area.w, 1.0), c) }
        if style & STRIKE != 0 { a.gfx.fill(R::new(area.x, y + lh / 2.0, area.w, 1.0), c) }
    }
}

fn marks(row: &Row, x: usize) -> &str {
    row.marks.as_ref().and_then(|m| m.iter().find(|(c, _)| *c as usize == x)).map_or("", |(_, s)| s)
}

fn font(style: u16) -> Font {
    if style & BOLD != 0 { Font::TermBold } else if style & ITALIC != 0 { Font::TermItalic } else { Font::Term }
}

#[test]
fn words_links_and_scrolling() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("models.py"), "x").unwrap();
    let mut s = Screen::new(20, 4);
    s.feed(&mut vte::Parser::new(), b"see https://github.com/org/repo.git now\r\nmodels.py:12: error");
    let mut v = View { fit: 4, ..Default::default() };
    v.find_links(&s, 0, 4, &[dir.path().to_path_buf()]);
    // The URL wraps onto the second row; both parts open it.
    let rows: Vec<_> = v.links.iter().map(|l| (l.row, l.from, l.to)).collect();
    assert_eq!(rows, [(0, 4, 20), (1, 0, 15), (2, 0, 12)]);
    assert_eq!(v.links[1].target, Target::Url("https://github.com/org/repo.git".into()));
    assert_eq!(v.links[2].target, Target::File(dir.path().join("models.py"), 11));
    let (a, b) = View::unit(&s, (1, 3), false);
    assert_eq!(s.text(a, b), "https://github.com/org/repo.git");
    let (a, b) = View::unit(&s, (0, 0), true);
    assert_eq!(s.text(a, b), "see https://github.com/org/repo.git now");
    s.feed(&mut vte::Parser::new(), &b"\r\nx".repeat(20));
    v.scroll(&s, -5.0);
    assert_eq!(v.scrolled, Some((s.lines().len() - 4 - 5) as u64));
    v.scroll(&s, 9.0);
    assert_eq!(v.scrolled, None);
    let mut s = Screen::new(60, 4);
    s.feed(&mut vte::Parser::new(), b"(.venv) PS C:\\My Work\\app> ls\r\nout");
    assert_eq!(prompt_dir(&s, 1), Some(PathBuf::from("C:\\My Work\\app")));
}

#[test]
fn unreadable_colours_are_moved() {
    assert_eq!(readable(0xffffffff, 0x000000ff), 0xffffffff);
    assert_ne!(readable(0x202124ff, 0x1e1f22ff), 0x202124ff);
    assert_ne!(readable(0xffff00ff, 0xffffffff), 0xffff00ff);
}
