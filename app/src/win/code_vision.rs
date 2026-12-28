//! Code Vision: "3 usages · author, date" in a row of its own above each declaration (or after its
//! line, by setting). Usages come from the language server and only for the declarations on screen;
//! the author from the file's blame, which `vcs::blame` keeps up to date.

use super::app::{App, Hit};
use super::gfx::{Align, Font, R};
use super::menu::{Action, MenuItem};
use super::vcs::{blame, ops};
use crate::model::{lsp, outline};
use ide_core::editor_settings::CodeVisionPosition;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_BYTES: usize = 2 << 20;
/// Usage requests in flight: more would delay completion.
const PARALLEL: usize = 4;
/// Servers answer "none" while they are still indexing: ask again before believing it.
const RETRIES: u8 = 2;
const RETRY: Duration = Duration::from_millis(1500);
const GAP: f32 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Usages,
    Author,
}

#[derive(Clone, Default)]
struct Count {
    n: Option<usize>,
    /// The file version it was asked for, and since when.
    asked: Option<(u64, Instant)>,
    fresh: Option<u64>,
    empty: u8,
}

struct Target {
    /// Name with its owners and how many of that name came before: keeps a count through edits.
    key: String,
    line: u32,
    col: u32,
    end: u32,
    /// The line the row goes above: over decorators and annotations.
    top: usize,
    count: Count,
    author: Option<String>,
}

#[derive(Default)]
struct Vision {
    version: Option<u64>,
    busy: bool,
    /// The blame the authors were read from.
    blamed: Option<(u64, u64)>,
    targets: Vec<Target>,
}

thread_local! {
    static FILES: RefCell<HashMap<PathBuf, Vision>> = RefCell::default();
    static MENU: RefCell<Option<Kind>> = const { RefCell::new(None) };
}

fn label(n: usize) -> String {
    match n {
        0 => "no usages".into(),
        1 => "1 usage".into(),
        n => format!("{n} usages"),
    }
}

/// Whether the file's author hints need its blame.
pub fn wants_blame(path: Option<&Path>) -> bool {
    let o = crate::state::options();
    let i = &o.editor.inlay;
    i.code_vision && i.code_vision_author && path.is_some_and(|p| FILES.with(|f| f.borrow().get(p).is_some_and(|v| !v.targets.is_empty())))
}

/// Attribute, annotation and decorator lines belong to the declaration below them.
pub(super) fn prefix(line: &str) -> bool {
    let s = line.trim_start();
    s.starts_with("#[") || s.starts_with("#![") || s.strip_prefix('@').is_some_and(|r| r.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.'))
}

fn collect(symbols: &[lsp::Symbol], owner: &str, lines: &[&str], seen: &mut HashMap<String, u32>, out: &mut Vec<Target>) {
    for s in symbols {
        // Classes, methods, constructors, enums, interfaces, functions, structs, type aliases.
        let named = !(s.name.starts_with('<') || s.name.ends_with(" callback"));
        let path = format!("{owner}.{}", s.name);
        if matches!(s.kind, 5 | 6 | 9 | 10 | 11 | 12 | 23) && named {
            let n = seen.entry(path.clone()).or_default();
            *n += 1;
            let mut top = s.line as usize;
            while top > 0 && s.line as usize - top < 50 && lines.get(top - 1).is_some_and(|l| prefix(l)) {
                top -= 1;
            }
            out.push(Target { key: format!("{path}#{n}"), line: s.line, col: s.col, end: s.end_line, top, count: Count::default(), author: None });
        }
        collect(&s.children, &path, lines, seen, out);
    }
}

fn targets(path: &Path, text: &str) -> Vec<Target> {
    let mut out = vec![];
    collect(&outline::symbols(path, text), "", &text.lines().collect::<Vec<_>>(), &mut HashMap::new(), &mut out);
    out.sort_by_key(|t| t.line);
    out.dedup_by_key(|t| t.line);
    out
}

/// "Lan +2 24/12/2026": who changed the lines last, and how many others did.
fn author(b: &blame::Blame, from: usize, to: usize) -> Option<String> {
    let mut latest: Vec<(&str, f64)> = vec![];
    for (name, ms) in (from..=to).filter_map(|l| b.author(l)) {
        match latest.iter_mut().find(|a| a.0 == name) {
            Some(a) => a.1 = a.1.max(ms),
            None => latest.push((name, ms)),
        }
    }
    let (name, ms) = *latest.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let others = if latest.len() > 1 { format!(" +{}", latest.len() - 1) } else { String::new() };
    Some(format!("{name}{others} {}", blame::day(ms)))
}

fn server<'a>(a: &'a mut App, path: &Path) -> Option<&'a mut lsp::Lsp> {
    a.ide.lsp.get_mut(lsp::language_id(path)?).filter(|l| l.supports("referencesProvider") == Some(true))
}

/// Before the editor paints: keeps declarations, counts, authors and the rows held for them current.
pub fn sync(a: &mut App) {
    let o = crate::state::options();
    let inlay = &o.editor.inlay;
    let Some(d) = a.docs.get(a.active) else { return };
    let Some(path) = d.doc.path.clone() else { return };
    let on = inlay.code_vision
        && (inlay.code_vision_usages || inlay.code_vision_author)
        && d.page.is_none()
        && d.doc.rope.len_bytes() <= MAX_BYTES
        && !super::actions::gaps::soft_wrap(&path);
    if !on {
        FILES.with(|f| f.borrow_mut().remove(&path));
        set_rows(a, vec![]);
        return;
    }
    let version = d.doc.version;
    let rope = d.doc.rope.clone();
    let blamed = d.blame.as_ref().map(|b| b.stamp());
    let open: Vec<PathBuf> = a.docs.iter().filter_map(|d| d.doc.path.clone()).collect();
    let stale = FILES.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|p, _| open.contains(p));
        let v = f.entry(path.clone()).or_default();
        (v.version != Some(version) && !std::mem::replace(&mut v.busy, true)).then_some(v.version.is_some())
    });
    if let Some(edited) = stale {
        // Once typing pauses.
        let wait = Duration::from_millis(if cfg!(test) || !edited { 0 } else { 400 });
        let (p, text) = (path.clone(), rope.clone());
        ops::run_always(
            a,
            move || {
                std::thread::sleep(wait);
                targets(&p, &text.to_string())
            },
            move |_, mut new| {
                FILES.with(|f| {
                    let mut f = f.borrow_mut();
                    let Some(v) = f.get_mut(&path) else { return };
                    let mut old: HashMap<String, (Count, Option<String>)> = v.targets.drain(..).map(|t| (t.key, (t.count, t.author))).collect();
                    for t in &mut new {
                        if let Some((c, who)) = old.remove(&t.key) {
                            (t.count, t.author) = (c, who);
                        }
                    }
                    (v.targets, v.version, v.busy, v.blamed) = (new, Some(version), false, None);
                })
            },
        );
    }
    refresh(a, version, blamed);
}

fn refresh(a: &mut App, version: u64, blamed: Option<(u64, u64)>) {
    let o = crate::state::options();
    let inlay = &o.editor.inlay;
    let Some(path) = a.docs[a.active].doc.path.clone() else { return };
    let usages = inlay.code_vision_usages && server(a, &path).is_some();
    let (first, last) = {
        let d = &a.docs[a.active].doc;
        let top = d.scroll_line.max(0.0) as usize;
        (d.row_to_line(top).saturating_sub(10) as u32, d.row_to_line(top + (a.editor_rect.h / a.gfx.line_h) as usize).saturating_add(10) as u32)
    };
    let mut ask = vec![];
    let mut rows = vec![];
    FILES.with(|f| {
        let mut f = f.borrow_mut();
        let Some(v) = f.get_mut(&path).filter(|v| v.version == Some(version)) else { return rows.push(usize::MAX) };
        if inlay.code_vision_author && blamed.is_some_and(|b| b.0 == version) && v.blamed != blamed {
            if let Some(b) = &a.docs[a.active].blame {
                for t in &mut v.targets {
                    t.author = author(b, t.line as usize, t.end as usize);
                }
            }
            v.blamed = blamed;
        }
        if usages {
            let now = Instant::now();
            let mut flying = v.targets.iter().filter(|t| t.count.asked.is_some_and(|(_, at)| now - at < Duration::from_secs(10)) && t.count.fresh != Some(version)).count();
            for (i, t) in v.targets.iter_mut().enumerate().filter(|(_, t)| (first..=last).contains(&t.line)) {
                let c = &mut t.count;
                let done = c.fresh == Some(version) && (c.n != Some(0) || c.empty > RETRIES);
                let waits = c.asked.is_some_and(|(v, at)| v == version && now - at < if c.fresh == Some(version) { RETRY } else { Duration::from_secs(10) });
                if flying < PARALLEL && !done && !waits {
                    c.asked = Some((version, now));
                    flying += 1;
                    ask.push((i, t.line, t.col));
                }
            }
        }
        let top = |p: CodeVisionPosition| p == CodeVisionPosition::Top;
        for t in &v.targets {
            // A count on its way holds its row, so the code does not move when it arrives.
            let counted = usages && top(inlay.code_vision_usages_position) && (t.count.n != Some(0) || inlay.code_vision_no_usages);
            let known = inlay.code_vision_author && top(inlay.code_vision_author_position) && t.author.is_some();
            if counted || known {
                rows.push(t.top);
            }
        }
    });
    if rows != [usize::MAX] {
        set_rows(a, rows);
    }
    if !ask.is_empty() {
        a.lsp_sync();
        let rope = a.docs[a.active].doc.rope.clone();
        if let Some(l) = server(a, &path) {
            for (_, line, col) in ask {
                let pos = lsp::from_lsp(&rope, line, col);
                l.count_references(&path, &rope, pos, version, line);
            }
        }
    }
}

/// Holds rows above `lines`, keeping the text on screen where it is.
fn set_rows(a: &mut App, mut lines: Vec<usize>) {
    lines.sort_unstable();
    lines.dedup();
    let Some(d) = a.docs.get_mut(a.active).map(|d| &mut d.doc) else { return };
    if d.lens_rows == lines {
        return;
    }
    let row = d.scroll_line.max(0.0);
    let (line, lens) = d.row_at(row as usize);
    d.lens_rows = lines;
    if row >= 1.0 {
        d.scroll_line = (d.line_to_row(line) - (lens && d.lens_above(line)) as usize) as f32 + row.fract();
    }
}

/// The server's answer for the declaration at `line`.
pub fn answer(path: &Path, version: u64, line: u32, n: Option<usize>) {
    FILES.with(|f| {
        let mut f = f.borrow_mut();
        let Some(t) = f.get_mut(path).filter(|v| v.version == Some(version)).and_then(|v| v.targets.iter_mut().find(|t| t.line == line)) else { return };
        let c = &mut t.count;
        c.fresh = Some(version);
        // A failed request says nothing about usages.
        c.empty = if n.unwrap_or(0) == 0 { c.empty.saturating_add(1) } else { 0 };
        if let Some(n) = n {
            // Zero is shown once the server had time to index, and never replaces a count at once.
            if n > 0 || c.empty > RETRIES {
                c.n = Some(n);
            }
        }
    });
}

/// What stands above (`right` false) or after the declaration on `line`.
fn hints(path: &Path, line: usize, right: bool) -> Vec<(Kind, u32, String)> {
    let o = crate::state::options();
    let i = &o.editor.inlay;
    let here = |p: CodeVisionPosition| (p == CodeVisionPosition::Right) == right;
    FILES.with(|f| {
        let f = f.borrow();
        let Some(t) = f.get(path).and_then(|v| v.targets.iter().find(|t| if right { t.line as usize == line } else { t.top == line })) else { return vec![] };
        let mut out = vec![];
        if let Some(n) = t.count.n.filter(|&n| i.code_vision_usages && here(i.code_vision_usages_position) && (n > 0 || i.code_vision_no_usages)) {
            out.push((Kind::Usages, t.line, label(n)));
        }
        if let Some(who) = t.author.as_ref().filter(|_| i.code_vision_author && here(i.code_vision_author_position)) {
            out.push((Kind::Author, t.line, who.clone()));
        }
        out
    })
}

/// Paints the hints of `line` at `x`; returns their places for the mouse.
pub fn paint(a: &App, path: &Path, line: usize, right: bool, x: f32, y: f32, clip: R) -> Vec<(R, Hit)> {
    const USER: crate::icons::Icon = crate::icons::Icon {
        light: br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path fill="#73767c" d="M8 2a3 3 0 110 6 3 3 0 010-6zM2.5 14c0-3 2.5-5 5.5-5s5.5 2 5.5 5z"/></svg>"##,
        dark: Some(br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path fill="#868a91" d="M8 2a3 3 0 110 6 3 3 0 010-6zM2.5 14c0-3 2.5-5 5.5-5s5.5 2 5.5 5z"/></svg>"##),
    };
    let (t, h) = (a.theme, a.gfx.line_h);
    let mut x = x;
    let mut out = vec![];
    for (kind, decl, text) in hints(path, line, right) {
        let icon = if kind == Kind::Author { 14.0 } else { 0.0 };
        let w = icon + a.gfx.measure(&text, Font::Ui12).ceil();
        let hit = Hit::Vision(kind, decl);
        let hot = a.is_hover(hit);
        let color = if hot { t.accent } else if t.dark { 0x868a91ff } else { 0x73767cff };
        if icon > 0.0 {
            a.gfx.icon(USER, t.dark, x, y + (h - 10.0) / 2.0, 10.0);
        }
        a.gfx.text(&text, R::new(x + icon, y, w - icon + 2.0, h), Font::Ui12, color, Align::Left);
        if hot {
            a.gfx.fill(R::new(x + icon, y + h / 2.0 + 7.0, w - icon, 1.0), color);
        }
        let (l, r) = (x.max(clip.x), (x + w).min(clip.r()));
        if r > l {
            out.push((R::new(l, y.max(clip.y), r - l, h.min(clip.b() - y)), hit));
        }
        x += w + GAP;
    }
    out
}

pub fn click(a: &mut App, kind: Kind, line: u32) {
    match kind {
        Kind::Author => blame::toggle(a),
        Kind::Usages => {
            let Some(path) = a.doc().and_then(|d| d.doc.path.clone()) else { return };
            let col = FILES.with(|f| f.borrow().get(&path).and_then(|v| v.targets.iter().find(|t| t.line == line)).map(|t| t.col));
            let Some(d) = a.doc_mut().map(|d| &mut d.doc) else { return };
            let p = lsp::from_lsp(&d.rope, line, col.unwrap_or(0));
            (d.caret, d.anchor) = (p, p);
            d.extra.clear();
            a.find_usages();
        }
    }
}

const HIDE: u32 = 1;
const HIDE_ALL: u32 = 2;
const SETTINGS: u32 = 3;

pub fn context(a: &mut App, kind: Kind, x: f32, y: f32) {
    MENU.with(|m| *m.borrow_mut() = Some(kind));
    a.open_menu(
        vec![
            MenuItem::new(if kind == Kind::Usages { "Hide Usages" } else { "Hide Code Author" }, Action::Vision(HIDE)),
            MenuItem::new("Hide Code Vision", Action::Vision(HIDE_ALL)),
            MenuItem::sep(),
            MenuItem::new("Code Vision Settings…", Action::Vision(SETTINGS)),
        ],
        x,
        y,
    );
}

pub fn action(a: &mut App, id: u32) {
    let key = match (id, MENU.with(|m| m.borrow_mut().take())) {
        (SETTINGS, _) => return a.open_dialog(Box::new(super::settings::SettingsDialog::new(Some("Inlay Hints".into()), a.project.clone()))),
        (HIDE, Some(Kind::Usages)) => "editor.inlay.codeVisionUsages",
        (HIDE, Some(Kind::Author)) => "editor.inlay.codeVisionAuthor",
        _ => "editor.inlay.codeVision",
    };
    set_option(a, key, false);
}

/// The Code Vision command: shows or hides all of it.
pub fn toggle(a: &mut App) {
    set_option(a, "editor.inlay.codeVision", !crate::state::options().editor.inlay.code_vision);
}

fn set_option(a: &mut App, key: &'static str, on: bool) {
    if let Err(e) = super::settings::form::set_global(a.project.as_deref(), key, on.into()) {
        a.notice("Cannot change the setting", e, 2, vec![]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_and_their_rows() {
        let text = "import os\n\n@dataclass\n@other(1)\nclass A:\n    x = 1\n\n    def f(self):\n        pass\n\ndef g():\n    pass\n\ndef g():\n    pass\n";
        let t = targets(Path::new("a.py"), text);
        let got: Vec<_> = t.iter().map(|t| (t.key.as_str(), t.line, t.top)).collect();
        assert_eq!(got, [(".A#1", 4, 2), (".A.f#1", 7, 7), (".g#1", 10, 10), (".g#2", 13, 13)]);
        assert_eq!([label(0), label(1), label(5)], ["no usages", "1 usage", "5 usages"]);
    }
}
