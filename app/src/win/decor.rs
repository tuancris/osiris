//! What the editor shows from the structure of the code: breadcrumbs, method separators, rainbow
//! brackets and indent guides, and the regions folded when a file opens.

use super::app::{App, Focus, Hit, OpenDoc};
use super::gfx::{Align, Font, R};
use crate::icons;
use crate::model::editor::{Document, fold::FoldRegion};
use crate::model::lsp::Symbol;
use crate::model::outline;
use ide_core::settings::Settings;
use ide_language::SyntaxHighlightKind as K;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};

const MAX_BYTES: usize = 2 << 20;
const CRUMBS_H: f32 = 25.0;

struct Outline {
    version: u64,
    symbols: Vec<Symbol>,
    /// Lines a function or method starts at, its decorators included.
    methods: HashSet<usize>,
}

type Answer = (PathBuf, Outline);
/// Per line: column and colour (`None` for a bracket without a partner).
type Brackets = Rc<Vec<Vec<(u32, Option<u8>)>>>;

struct State {
    files: HashMap<PathBuf, Rc<Outline>>,
    busy: Option<(PathBuf, u64)>,
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
    /// Lines of the crumbs on screen.
    crumbs: Vec<(usize, usize)>,
    brackets: HashMap<PathBuf, ((u64, u64, u32), Brackets)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new({
        let (tx, rx) = channel();
        State { files: HashMap::new(), busy: None, tx, rx, crumbs: Vec::new(), brackets: HashMap::new() }
    });
}

fn methods(symbols: &[Symbol], lines: &[&str], out: &mut HashSet<usize>) {
    for s in symbols {
        if matches!(s.kind, 6 | 9 | 12) {
            let mut top = s.line as usize;
            while top > 0 && lines.get(top - 1).is_some_and(|l| super::code_vision::prefix(l)) { top -= 1; }
            out.insert(top);
        }
        methods(&s.children, lines, out);
    }
}

/// Keeps the outline of the active file current, on a background thread.
fn outline(a: &App) -> Option<Rc<Outline>> {
    let d = a.doc().filter(|d| d.page.is_none() && d.doc.rope.len_bytes() <= MAX_BYTES)?;
    let path = d.doc.path.clone()?;
    STATE.with(|s| {
        let s = &mut *s.borrow_mut();
        while let Ok((p, o)) = s.rx.try_recv() {
            s.busy = None;
            if s.files.len() > 32 { s.files.clear(); }
            s.files.insert(p, Rc::new(o));
        }
        let have = s.files.get(&path).cloned();
        if have.as_ref().is_none_or(|o| o.version != d.doc.version) && s.busy.is_none() {
            let (rope, version, tx, notify, p) = (d.doc.rope.clone(), d.doc.version, s.tx.clone(), a.notify(), path.clone());
            s.busy = Some((path, version));
            std::thread::spawn(move || {
                let text = rope.to_string();
                let symbols = outline::symbols(&p, &text);
                let mut m = HashSet::new();
                methods(&symbols, &text.lines().collect::<Vec<_>>(), &mut m);
                m.remove(&0);
                let _ = tx.send((p, Outline { version, symbols, methods: m }));
                notify();
            });
        }
        have
    })
}

// -------------------------------------------------------------- breadcrumbs

/// The declarations around `line`, outermost first.
fn around(symbols: &[Symbol], line: u32, out: &mut Vec<(String, usize, usize)>) {
    if let Some(s) = symbols.iter().filter(|s| s.line <= line && line <= s.end_line).last() {
        out.push((s.name.clone(), s.line as usize, s.col as usize));
        around(&s.children, line, out);
    }
}

/// Paints the breadcrumbs of the active editor and returns what is left of `body`.
pub(super) fn crumbs(a: &mut App, body: R) -> R {
    STATE.with(|s| s.borrow_mut().crumbs.clear());
    let opt = crate::state::options();
    let o = &opt.editor.breadcrumbs;
    let Some(d) = a.doc().filter(|d| d.page.is_none() && !d.doc.locked) else { return body };
    if !o.show || a.distraction_free || o.disabled_languages.iter().any(|l| *l == d.lang.0) || body.h < 120.0 { return body; }
    let line = d.doc.rope.char_to_line(d.doc.caret.min(d.doc.rope.len_chars())) as u32;
    let Some(tree) = outline(a).filter(|o| !o.symbols.is_empty()) else { return body };
    let top = o.placement == "top";
    let bar = R::new(body.x, if top { body.y } else { body.b() - CRUMBS_H }, body.w, CRUMBS_H);
    let rest = R::new(body.x, if top { body.y + CRUMBS_H } else { body.y }, body.w, body.h - CRUMBS_H);
    let mut list = Vec::new();
    around(&tree.symbols, line, &mut list);
    let t = a.theme;
    a.gfx.fill(R::new(bar.x, if top { bar.b() - 1.0 } else { bar.y }, bar.w, 1.0), t.border);
    a.gfx.clip(bar);
    let mut x = bar.x + 12.0;
    let last = list.len();
    for (i, (name, line, col)) in list.into_iter().enumerate() {
        if i > 0 {
            a.gfx.icon(icons::CHEVRON_RIGHT, t.dark, x, bar.y + 6.0, 14.0);
            x += 16.0;
        }
        let w = a.gfx.measure(&name, Font::Ui12);
        let r = R::new(x - 3.0, bar.y + 3.0, w + 8.0, CRUMBS_H - 6.0);
        if r.r() > bar.r() - 4.0 { break; }
        let hit = Hit::Crumb(i);
        if a.is_hover(hit) { a.gfx.fill_round(r, 4.0, t.toolbar_hover); }
        a.gfx.text(&name, R::new(x, bar.y, w + 2.0, CRUMBS_H), Font::Ui12, if i + 1 == last { t.fg_strong } else { t.fg_secondary }, Align::Left);
        a.hit(r, hit);
        STATE.with(|s| s.borrow_mut().crumbs.push((line, col)));
        x += w + 5.0;
    }
    a.gfx.unclip();
    rest
}

pub(super) fn click_crumb(a: &mut App, i: usize) {
    let Some((line, col)) = STATE.with(|s| s.borrow().crumbs.get(i).copied()) else { return };
    let Some(path) = a.doc().and_then(|d| d.doc.path.clone()) else { return };
    a.goto(&path, line, col);
    a.ensure_caret_visible();
    a.focus = Focus::Editor;
}

// ------------------------------------------------------------ line painting

/// Lines with a separator above them, when the option is on.
pub(super) fn separators(a: &App, s: &Settings) -> Option<impl Fn(usize) -> bool + use<>> {
    if !s.editor.appearance.method_separators { return None; }
    let o = outline(a)?;
    Some(move |line: usize| o.methods.contains(&line))
}

const DARK: [u32; 5] = [0xe8ba36ff, 0x54a857ff, 0x359ff4ff, 0xc77dbbff, 0xe0957bff];
const LIGHT: [u32; 5] = [0x9b7500ff, 0x0f8a3cff, 0x0b62d6ff, 0x9a3fb5ff, 0xb5541fff];

pub fn rainbow(dark: bool, level: usize) -> u32 {
    if dark { DARK[level % 5] } else { LIGHT[level % 5] }
}

/// Colours of the brackets of the file by nesting depth.
pub(super) fn brackets(od: &OpenDoc, s: &Settings) -> Option<Brackets> {
    let e = &s.editor;
    let path = od.doc.path.as_ref().filter(|_| e.rainbow_brackets && od.doc.rope.len_bytes() <= MAX_BYTES)?;
    let k = &e.rainbow_bracket_kinds;
    let look = e.rainbow_bracket_colors.clamp(2, 5) | (k.round as u32) << 8 | (k.square as u32) << 9 | (k.curly as u32) << 10;
    let key = (od.doc.version, od.hl.version, look);
    STATE.with(|s| {
        let s = &mut *s.borrow_mut();
        if let Some((at, b)) = s.brackets.get(path) && *at == key { return Some(b.clone()); }
        if s.brackets.len() > 32 { s.brackets.clear(); }
        let b = Rc::new(color(od, k.round, k.square, k.curly, e.rainbow_bracket_colors.clamp(2, 5) as usize));
        s.brackets.insert(path.clone(), (key, b.clone()));
        Some(b)
    })
}

fn color(od: &OpenDoc, round: bool, square: bool, curly: bool, colors: usize) -> Vec<Vec<(u32, Option<u8>)>> {
    let mut out: Vec<Vec<(u32, Option<u8>)>> = Vec::with_capacity(od.doc.rope.len_lines());
    let mut open: Vec<(char, usize, usize)> = Vec::new();
    for (l, line) in od.doc.rope.lines().enumerate() {
        let mut row = Vec::new();
        let mut spans = od.hl.lines.get(l).map(|v| v.iter().filter(|s| matches!(s.kind, K::String | K::StringSpecial | K::Escape | K::Regexp | K::Comment | K::DocComment | K::Docstring | K::PrefixedString)).collect::<Vec<_>>()).unwrap_or_default();
        spans.sort_by_key(|s| s.start);
        for (c, ch) in line.chars().enumerate() {
            let on = match ch {
                '(' | ')' => round,
                '[' | ']' => square,
                '{' | '}' => curly,
                _ => continue,
            };
            if !on || spans.iter().any(|s| (s.start..s.end).contains(&(c as u32))) { continue; }
            if matches!(ch, '(' | '[' | '{') {
                row.push((c as u32, None));
                open.push((ch, l, row.len() - 1));
                continue;
            }
            let want = match ch { ')' => '(', ']' => '[', _ => '{' };
            let mate = open.last().filter(|o| o.0 == want).copied();
            let Some((_, ol, oi)) = mate else {
                row.push((c as u32, None));
                continue;
            };
            open.pop();
            let level = Some((open.len() % colors) as u8);
            if ol == l { row[oi].1 = level } else { out[ol][oi].1 = level }
            row.push((c as u32, level));
        }
        out.push(row);
    }
    out
}

/// The furthest first row: past the end only when asked for. Wrapped rows are not counted, so a
/// wrapped file can always scroll to its last line.
pub(super) fn scroll_max(d: &Document, view: f32) -> f32 {
    let rows = d.row_count() as f32;
    if crate::state::options().editor.general.scroll_past_end || d.path.as_deref().is_some_and(super::actions::gaps::soft_wrap) {
        (rows - 1.0).max(0.0)
    } else if rows <= view {
        0.0
    } else {
        // A free row below the last one: the horizontal scrollbar lies there.
        rows + 1.0 - view
    }
}

/// Settings › Appearance › "Distraction free mode text width".
pub(super) fn centered(a: &App, body: R) -> R {
    if !a.distraction_free { return body; }
    let w = crate::state::options().editor.appearance.distraction_free_width as f32 * a.gfx.char_w + a.gutter_width() + 30.0;
    if body.w <= w { body } else { R::new(body.x + ((body.w - w) / 2.0).round(), body.y, w, body.h) }
}

// ----------------------------------------------------------------- folding

/// Folds the regions of "Fold by default" in a file that was just opened.
pub fn fold_defaults(d: &mut Document) {
    let opt = crate::state::options();
    let o = &opt.editor.folding;
    if !o.show_outline || !(o.file_header || o.imports || o.doc_comments) || d.rope.len_bytes() > MAX_BYTES || d.line_count() < 3 { return; }
    let (header, imports) = d.top_regions();
    let mut folds: Vec<_> = header.filter(|_| o.file_header).into_iter().chain(imports.filter(|_| o.imports)).collect();
    if o.doc_comments {
        let docs = super::actions::gaps::doc_comment_lines(d);
        let mut i = header.map_or(0, |h| h.end + 1);
        while i < docs.len() {
            let start = i;
            while docs.get(i) == Some(&true) { i += 1; }
            if i > start + 1 { folds.push(FoldRegion { start, end: i - 1, open_col: None }); }
            i += 1;
        }
    }
    for f in folds { d.fold(f); }
}

/// The dots after a folded header; returns the space they take.
pub(super) fn fold_mark(a: &App, x: f32, y: f32) -> f32 {
    let (t, h) = (a.theme, a.gfx.line_h);
    let r = R::new(x + 4.0, y + 2.0, a.gfx.char_w * 3.0, h - 4.0);
    a.gfx.fill_round(r, 3.0, t.toolbar_hover);
    a.gfx.text("...", R::new(r.x, y - 1.0, r.w, h), Font::Code, t.fg_muted, Align::Left);
    r.w + 8.0
}

#[cfg(test)]
#[path = "decor_tests.rs"]
mod tests;
