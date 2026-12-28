//! Inlay hints: small grey labels inside the code, such as parameter names and inferred types from
//! the language server, and the column of each value of an SQL INSERT. A hint is not text: its room
//! is spacing in the line's text layout, so the caret, selection and mouse need no special case.

use super::app::App;
use super::gfx::{Align, Font, Gfx, R};
use super::menu::{Action, MenuItem};
use super::vcs::ops;
use crate::model::{editor::Document, lsp, sqlinsert};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;

const MAX_BYTES: usize = 2 << 20;
/// Longer labels end in "…".
const MAX_LABEL: usize = 50;
const PAD: f32 = 5.0;
const GAP: f32 = 4.0;
/// Lines asked for around those on screen.
const AROUND: usize = 60;
/// Servers answer nothing while they index.
const RETRIES: u8 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Type,
    Parameter,
    Other,
}

/// A hint as the server sent it.
#[derive(Clone, Debug, PartialEq)]
pub struct Raw {
    pub line: u32,
    pub col: u32,
    pub label: String,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
struct Hint {
    /// Char offset it stands before.
    pos: usize,
    label: String,
    kind: Kind,
    /// With its margins.
    w: f32,
}

#[derive(Default)]
struct File {
    /// The text the hints are placed in.
    rope: ropey::Rope,
    version: Option<u64>,
    hints: Vec<Hint>,
    /// What the server was last asked for.
    asked: Option<(u64, Range<usize>)>,
    waiting: bool,
    empty: u8,
    /// Widest sum of hints on one line.
    extra: f32,
    /// SQL: the version `inserts` were read from.
    read: Option<u64>,
    inserts: Vec<sqlinsert::Insert>,
}

thread_local! {
    static FILES: RefCell<HashMap<PathBuf, File>> = RefCell::default();
    static MENU: RefCell<Option<Kind>> = const { RefCell::new(None) };
}

fn is_sql(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["sql", "psql", "pgsql", "ddl", "dml"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn language(p: &Path) -> &'static str {
    if is_sql(p) { "sql" } else { lsp::language_id(p).unwrap_or("") }
}

fn wanted(kind: Kind) -> bool {
    let o = crate::state::options();
    let i = &o.editor.inlay;
    match kind {
        Kind::Type => i.types,
        Kind::Parameter => i.parameters,
        Kind::Other => i.other,
    }
}

fn on(p: &Path) -> bool {
    let o = crate::state::options();
    Gfx::SPACING && o.editor.inlay_hints && !o.editor.inlay.disabled_languages.iter().any(|l| l.eq_ignore_ascii_case(language(p)))
}

fn place(g: &Gfx, rope: &ropey::Rope, raw: impl Iterator<Item = (usize, String, Kind)>) -> (Vec<Hint>, f32) {
    let mut hints: Vec<Hint> = raw
        .filter(|h| !h.1.is_empty())
        .map(|(pos, mut label, kind)| {
            if label.chars().count() > MAX_LABEL {
                label = label.chars().take(MAX_LABEL - 1).chain(['…']).collect();
            }
            let w = g.measure(&label, Font::Ui12).ceil() + 2.0 * PAD + GAP;
            Hint { pos, label, kind, w }
        })
        .collect();
    hints.sort_by_key(|h| h.pos);
    let (mut line, mut sum, mut extra) = (usize::MAX, 0.0, 0f32);
    for h in &hints {
        let l = rope.char_to_line(h.pos.min(rope.len_chars()));
        sum = if l == line { sum + h.w } else { h.w };
        (line, extra) = (l, extra.max(sum));
    }
    (hints, extra)
}

/// Moves the hints along with an edit; those inside the replaced text go.
fn follow(f: &mut File, rope: &ropey::Rope) {
    let (old, new) = (f.rope.len_chars(), rope.len_chars());
    let most = old.min(new);
    let head = f.rope.chars().zip(rope.chars()).take(most).take_while(|(a, b)| a == b).count();
    let tail = f.rope.chars_at(old).reversed().zip(rope.chars_at(new).reversed()).take(most - head).take_while(|(a, b)| a == b).count();
    f.hints.retain_mut(|h| {
        if h.pos >= old - tail {
            h.pos = h.pos + new - old;
            return true;
        }
        h.pos <= head
    });
    f.rope = rope.clone();
}

/// Before the editor paints: keeps the hints of the lines on screen current.
pub fn sync(a: &mut App) {
    let Some(d) = a.docs.get(a.active) else { return };
    let Some(path) = d.doc.path.clone() else { return };
    if d.page.is_some() || d.doc.locked || d.doc.rope.len_bytes() > MAX_BYTES {
        return;
    }
    let (version, rope) = (d.doc.version, d.doc.rope.clone());
    let sql = is_sql(&path);
    if !sql && lsp::language_id(&path).is_none() {
        return;
    }
    let open: Vec<PathBuf> = a.docs.iter().filter_map(|d| d.doc.path.clone()).collect();
    let show = on(&path);
    let top = d.doc.scroll_line.max(0.0) as usize;
    let first = d.doc.row_to_line(top);
    let last = d.doc.row_to_line(top + (a.editor_rect.h / a.gfx.line_h) as usize + 1);
    let ask = FILES.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|p, _| open.contains(p));
        let f = f.entry(path.clone()).or_default();
        if f.version != Some(version) {
            if !f.hints.is_empty() {
                follow(f, &rope);
            }
            (f.version, f.rope) = (Some(version), rope.clone());
        }
        if !show && !sql {
            (f.hints, f.asked, f.extra) = (vec![], None, 0.0);
            return false;
        }
        let known = if sql { f.read == Some(version) } else { f.asked.as_ref().is_some_and(|(v, r)| *v == version && r.start <= first && last <= r.end) };
        !known && !std::mem::replace(&mut f.waiting, true)
    });
    if !ask {
        return;
    }
    if sql {
        let wait = pause(&path);
        ops::run_always(
            a,
            move || {
                std::thread::sleep(wait);
                sqlinsert::parse(&rope.to_string())
            },
            move |a, inserts| read(a, &path, version, inserts),
        );
        return;
    }
    if server(a, &path).is_none() {
        // Asked for again on the next paint; a starting server causes one.
        return FILES.with(|f| f.borrow_mut().get_mut(&path).unwrap().waiting = false);
    }
    later(a, path, pause_ms(version));
}

fn pause(p: &Path) -> Duration {
    // The first look at a file is not a pause in typing.
    let first = FILES.with(|f| f.borrow().get(p).is_none_or(|f| f.read.is_none()));
    Duration::from_millis(if first || cfg!(test) { 0 } else { 250 })
}

fn pause_ms(version: u64) -> u64 {
    if version == 0 { 0 } else { 300 }
}

fn later(a: &App, path: PathBuf, ms: u64) {
    ops::run_always(a, move || std::thread::sleep(Duration::from_millis(ms)), move |a, _| request(a, &path));
}

fn server<'a>(a: &'a mut App, path: &Path) -> Option<&'a mut lsp::Lsp> {
    a.ide.lsp.get_mut(lsp::language_id(path)?).filter(|l| l.supports("inlayHintProvider") == Some(true))
}

/// Asks for the lines on screen, after a pause in typing and scrolling.
fn request(a: &mut App, path: &Path) {
    let done = |asked: Option<(u64, Range<usize>)>| {
        FILES.with(|f| {
            if let Some(f) = f.borrow_mut().get_mut(path) {
                f.waiting = false;
                if asked.is_some() {
                    f.asked = asked;
                }
            }
        })
    };
    let Some(d) = a.docs.get(a.active).filter(|d| d.doc.path.as_deref() == Some(path)).map(|d| &d.doc) else { return done(None) };
    let (version, rope) = (d.version, d.rope.clone());
    let top = d.scroll_line.max(0.0) as usize;
    let first = d.row_to_line(top).saturating_sub(AROUND);
    let last = (d.row_to_line(top + (a.editor_rect.h / a.gfx.line_h) as usize) + AROUND).min(rope.len_lines().saturating_sub(1));
    a.lsp_sync();
    let Some(l) = server(a, path) else { return done(None) };
    l.inlay_hints(path, &rope, first, last, version);
    // Until the end of the file: nothing below to ask for.
    done(Some((version, first..if last + 1 >= rope.len_lines() { usize::MAX } else { last })));
}

/// The server's hints for `version`, or `None` when it failed or withdrew.
pub fn answer(a: &mut App, path: &Path, version: u64, items: Option<Vec<Raw>>) {
    let failed = items.is_none();
    let items = items.unwrap_or_default();
    let again = FILES.with(|f| {
        let mut f = f.borrow_mut();
        let f = f.get_mut(path).filter(|f| f.version == Some(version) && f.asked.as_ref().is_some_and(|k| k.0 == version))?;
        if items.is_empty() && f.empty < RETRIES && !f.waiting {
            f.empty += 1;
            f.waiting = true;
            return Some(1500 * f.empty as u64);
        }
        if failed || items.is_empty() && !f.hints.is_empty() && f.empty < RETRIES {
            return None;
        }
        f.empty = if items.is_empty() { f.empty } else { 0 };
        let rope = f.rope.clone();
        (f.hints, f.extra) = place(&a.gfx, &rope, items.into_iter().map(|h| (lsp::from_lsp(&rope, h.line, h.col), h.label, h.kind)));
        None
    });
    if let Some(ms) = again {
        later(a, path.to_path_buf(), ms);
    }
}

/// The server learnt more (`workspace/inlayHint/refresh`, or it finished indexing).
pub fn refresh() {
    FILES.with(|f| f.borrow_mut().values_mut().for_each(|f| (f.asked, f.empty) = (None, 0)));
}

fn read(a: &mut App, path: &Path, version: u64, inserts: Vec<sqlinsert::Insert>) {
    FILES.with(|f| {
        let mut f = f.borrow_mut();
        let Some(f) = f.get_mut(path) else { return };
        f.waiting = false;
        if f.version != Some(version) {
            return;
        }
        let rope = f.rope.clone();
        let values = inserts.iter().flat_map(|i| &i.columns).flat_map(|c| &c.values);
        (f.hints, f.extra) = place(&a.gfx, &rope, values.filter_map(|v| Some((rope.byte_to_char(v.span.start), v.hint.clone()?, Kind::Parameter))));
        (f.inserts, f.read) = (inserts, Some(version));
    })
}

/// The INSERT column and values that go with the caret, as char ranges.
pub fn insert_pair(d: &Document) -> Vec<(usize, usize)> {
    let Some(p) = d.path.as_deref().filter(|p| is_sql(p)) else { return vec![] };
    if d.has_selection() || !crate::state::options().editor.code_editing.highlight_usages {
        return vec![];
    }
    FILES.with(|f| {
        let f = f.borrow();
        let Some(f) = f.get(p).filter(|f| f.read == Some(d.version)) else { return vec![] };
        let at = d.rope.char_to_byte(d.caret.min(d.rope.len_chars()));
        sqlinsert::pair(&f.inserts, at).into_iter().map(|s| (d.rope.byte_to_char(s.start), d.rope.byte_to_char(s.end))).collect()
    })
}

/// What a line's hints need when it is painted: (column, label, width).
pub type Line = Vec<(usize, String, f32)>;

/// Hints in columns `from..=to` of `line`, as columns counted from `from`.
pub fn line(d: &Document, line: usize, from: usize, to: usize) -> Line {
    let Some(p) = d.path.as_deref() else { return vec![] };
    FILES.with(|f| {
        let f = f.borrow();
        let Some(f) = f.get(p).filter(|f| !f.hints.is_empty() && f.version == Some(d.version) && on(p)) else { return vec![] };
        let start = d.rope.line_to_char(line);
        let i = f.hints.partition_point(|h| h.pos < start + from);
        let end = start + to.min(d.line_len(line));
        f.hints[i..].iter().take_while(|h| h.pos <= end).filter(|h| wanted(h.kind)).map(|h| (h.pos - start - from, h.label.clone(), h.w)).collect()
    })
}

/// Opens the room for `hints` in the line's layout.
pub fn space(g: &Gfx, l: &IDWriteTextLayout, text: &str, hints: &Line) {
    let mut i = 0;
    while i < hints.len() {
        let col = hints[i].0;
        let mut w = 0.0;
        while i < hints.len() && hints[i].0 == col {
            w += hints[i].2;
            i += 1;
        }
        let mut chars = text.chars();
        // After the character before, so that the caret stands next to the code behind the hint.
        let skipped: u32 = chars.by_ref().take(col.saturating_sub(1)).map(|c| c.len_utf16() as u32).sum();
        let Some(c) = chars.next() else { continue };
        if col > 0 && c != '\t' {
            g.space_out(l, skipped, c.len_utf16() as u32, 0.0, w);
        } else if col == 0 {
            g.space_out(l, 0, c.len_utf16() as u32, w, 0.0);
        } else if let Some(n) = chars.next() {
            g.space_out(l, skipped + 1, n.len_utf16() as u32, w, 0.0);
        }
    }
}

/// Paints the hints of a line whose text starts at `x0`.
pub fn paint(a: &App, hints: &Line, l: &IDWriteTextLayout, text: &str, x0: f32, y: f32) {
    let t = a.theme;
    let (fg, bg) = if t.dark { (0x868a91ff, 0x868a911f) } else { (0x73767cff, 0x73767c1f) };
    let h = (a.gfx.line_h - 4.0).min(18.0);
    let mut i = 0;
    while i < hints.len() {
        let same = hints[i..].iter().take_while(|o| o.0 == hints[i].0).count();
        let group = &hints[i..i + same];
        let total: f32 = group.iter().map(|h| h.2).sum();
        let to: u32 = text.chars().take(group[0].0).map(|c| c.len_utf16() as u32).sum();
        let mut at = x0 + super::paint::hit_x(l, to).0 - if at_start(text, group[0].0) { 0.0 } else { total };
        for (_, label, w) in group {
            let r = R::new(at + GAP / 2.0, y + (a.gfx.line_h - h) / 2.0, w - GAP, h);
            a.gfx.fill_round(r, 4.0, bg);
            a.gfx.text(label, R::new(r.x + PAD, y, r.w - PAD, a.gfx.line_h), Font::Ui12, fg, Align::Left);
            at += w;
        }
        i += same;
    }
}

/// How much wider than its text the widest line is.
pub fn extra(p: Option<&Path>) -> f32 {
    let Some(p) = p else { return 0.0 };
    FILES.with(|f| f.borrow().get(p).filter(|f| !f.hints.is_empty() && on(p)).map_or(0.0, |f| f.extra))
}

/// Right click: the menu of the hint at the point, if there is one.
pub fn context(a: &mut App, x: f32, y: f32) -> bool {
    let Some(kind) = at(a, x, y) else { return false };
    MENU.with(|m| *m.borrow_mut() = Some(kind));
    let name = match kind {
        Kind::Type => "Type hints",
        Kind::Parameter => "Parameter name hints",
        Kind::Other => "Other hints",
    };
    a.open_menu(vec![MenuItem::new(&format!("Disable {name}"), Action::Inlay(0)), MenuItem::sep(), MenuItem::new("Inlay Hints Settings…", Action::Inlay(1))], x, y);
    true
}

fn at(a: &App, x: f32, y: f32) -> Option<Kind> {
    let d = &a.doc()?.doc;
    if d.path.as_deref().is_some_and(super::actions::gaps::soft_wrap) {
        return None;
    }
    let p = a.pos_at(x, y)?;
    let line = d.rope.char_to_line(p);
    let hints = self::line(d, line, 0, usize::MAX);
    let text = d.line_text(line);
    let layout = a.gfx.layout(&super::gfx::wide(&text), Font::Code, a.gfx.line_h)?;
    space(&a.gfx, &layout, &text, &hints);
    let start = d.rope.line_to_char(line);
    let col = hints.iter().map(|h| h.0).find(|&c| {
        let w: f32 = hints.iter().filter(|h| h.0 == c).map(|h| h.2).sum();
        let to: u32 = text.chars().take(c).map(|c| c.len_utf16() as u32).sum();
        let r = a.text_x - d.scroll_x + super::paint::hit_x(&layout, to).0 + if at_start(&text, c) { w } else { 0.0 };
        (r - w..r).contains(&x)
    })?;
    FILES.with(|f| f.borrow().get(d.path.as_deref()?)?.hints.iter().find(|h| h.pos == start + col && wanted(h.kind)).map(|h| h.kind))
}

/// Whether the room of a hint at `col` lies behind the column's own position.
pub fn at_start(text: &str, col: usize) -> bool {
    col == 0 || text.chars().nth(col - 1) == Some('\t')
}

pub fn action(a: &mut App, id: u32) {
    let key = match MENU.with(|m| m.borrow_mut().take()) {
        _ if id == 1 => return a.open_dialog(Box::new(super::settings::SettingsDialog::new(Some("Inlay Hints".into()), a.project.clone()))),
        Some(Kind::Type) => "editor.inlay.types",
        Some(Kind::Parameter) => "editor.inlay.parameters",
        _ => "editor.inlay.other",
    };
    if let Err(e) = super::settings::form::set_global(a.project.as_deref(), key, false.into()) {
        a.notice("Cannot change the setting", e, 2, vec![]);
    }
}
