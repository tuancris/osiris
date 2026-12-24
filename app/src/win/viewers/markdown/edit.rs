//! Writing Markdown: Enter continues lists and quotes, and the formatting commands of the
//! floating toolbar, the editor's menu and the keyboard.

use super::parse::{closes, delimiter, fence, list_marker, split_cells, task};
use crate::icons::Icon;
use crate::model::editor::{Document, EditKind};
use crate::win::app::{App, Drag, Focus, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// First id of the toolbar's buttons.
pub const BAR: u32 = 3000;

macro_rules! icon {
    ($p:literal) => {
        Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/", $p, ".svg")), dark: None }
    };
}

/// (icon, label, shortcut, command, starts a group).
pub const TOOLS: [(Icon, &str, &str, &str, bool); 11] = [
    (icon!("mdBold"), "Bold", "Ctrl+B", "markdown.bold", false),
    (icon!("mdItalic"), "Italic", "Ctrl+I", "markdown.italic", false),
    (icon!("mdStrike"), "Strikethrough", "Ctrl+Shift+S", "markdown.strike", false),
    (icon!("mdInlineCode"), "Inline code", "Ctrl+Shift+C", "markdown.code", false),
    (icon!("mdLink"), "Link", "Ctrl+Shift+U", "markdown.link", false),
    (icon!("mdBulletList"), "Bullet list", "", "markdown.bulletList", true),
    (icon!("mdOrderedList"), "Ordered list", "", "markdown.orderedList", false),
    (icon!("mdTaskList"), "Task list", "", "markdown.taskList", false),
    (icon!("quote"), "Blockquote", "", "markdown.quote", true),
    (icon!("mdCodeBlock"), "Code block", "", "markdown.codeBlock", false),
    (icon!("mdTable"), "Insert Table", "", "markdown.table", false),
];

const HEADS: [(&str, &str); 7] = [
    ("Paragraph", "markdown.h0"),
    ("H1", "markdown.h1"),
    ("H2", "markdown.h2"),
    ("H3", "markdown.h3"),
    ("H4", "markdown.h4"),
    ("H5", "markdown.h5"),
    ("H6", "markdown.h6"),
];
const FORMAT_TABLE: &str = "markdown.formatTable";

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// Whether line `line` is inside a fenced code block.
fn in_code(d: &Document, line: usize) -> bool {
    let mut open = None;
    for l in d.rope.lines().take(line) {
        // Most lines need no copy.
        let Some(c) = l.chars().find(|c| !c.is_whitespace()).filter(|c| matches!(c, '`' | '~')) else { continue };
        let _ = c;
        let s = l.to_string();
        match open {
            Some(f) if closes(&s, f) => open = None,
            None => open = fence(&s).map(|(c, n, _)| (c, n)),
            _ => {}
        }
    }
    open.is_some()
}

/// Enter in a list or a quote: the next line starts with the same marker, the next number or an
/// empty check box. On an item without text it ends the list. False when it is a plain Enter.
pub fn newline(d: &mut Document) -> bool {
    if !super::is_markdown(d.path.as_deref()) || d.has_selection() {
        return false;
    }
    let (line, col) = d.line_col(d.caret);
    let text = d.line_text(line);
    // `>` bars, then an optional marker.
    let mut at = 0;
    let quotes = |s: &str| s.trim_start().starts_with('>');
    while quotes(&text[at..]) {
        at += text[at..].find('>').unwrap_or(0) + 1;
        at += usize::from(text[at..].starts_with(' '));
    }
    let rest = &text[at..];
    let indent = rest.len() - rest.trim_start().len();
    let item = &rest[indent..];
    let marker = list_marker(item);
    if at == 0 && marker.is_none() {
        return false;
    }
    let mut start = at + indent;
    let mut next = text[..at].to_string();
    if !next.is_empty() && !next.ends_with(' ') {
        next.push(' ');
    }
    if let Some((kind, n, len)) = marker {
        let after = &item[len..];
        let gap = (after.len() - after.trim_start().len()).clamp(1, 4);
        start += len + gap.min(after.len());
        next = text[..at + indent].to_string();
        next.push_str(&match kind {
            '.' | ')' => format!("{}{kind}", n + 1),
            _ => kind.to_string(),
        });
        next.push_str(&" ".repeat(gap));
        if task(after.trim_start()).is_some() || matches!(after.trim(), "[ ]" | "[x]" | "[X]") {
            start = (start + 4).min(text.len());
            next.push_str("[ ] ");
        }
    }
    if col < chars(&text[..start]) && !text[start..].trim().is_empty() || in_code(d, line) {
        return false;
    }
    let from = d.pos(line, 0);
    if text[start..].trim().is_empty() {
        // An empty item: its marker goes, and so does the list.
        let keep = if marker.is_some() { &text[..at] } else { "" };
        d.replace_ranges(&[(from, from + chars(&text), keep.to_string())]);
        d.caret = from + chars(keep);
        d.anchor = d.caret;
        return true;
    }
    // Spaces around the caret do not move to the new line.
    let tail: String = text.chars().skip(col).collect();
    let skip = chars(&tail) - chars(tail.trim_start());
    let new = format!("\n{next}");
    let at_caret = d.caret;
    let mut edits = vec![(at_caret, at_caret + skip, new.clone())];
    if let Some((kind @ ('.' | ')'), n, _)) = marker {
        edits.extend(renumber(d, line + 1, at + indent, kind, n + 2));
    }
    d.replace_ranges(&edits);
    d.caret = at_caret + chars(&new);
    d.anchor = d.caret;
    d.goal_col = None;
    true
}

/// Counts on the items after an inserted one, from line `line`.
fn renumber(d: &Document, line: usize, indent: usize, kind: char, mut n: usize) -> Vec<(usize, usize, String)> {
    let mut edits = Vec::new();
    for l in line..d.line_count().min(line + 500) {
        let t = d.line_text(l);
        let ind = t.len() - t.trim_start().len();
        if t.trim().is_empty() || ind > indent {
            continue;
        }
        let Some((_, old, len)) = list_marker(t.trim_start()).filter(|m| m.0 == kind && ind == indent) else { break };
        // A list numbered 1. 1. 1. stays so.
        if old + 1 != n {
            break;
        }
        let at = d.pos(l, chars(&t[..ind]));
        edits.push((at, at + len - 1, n.to_string()));
        n += 1;
    }
    edits
}

/// Checks or clears the task on a source line.
pub fn toggle_task(app: &mut App, line: usize) {
    let Some(d) = app.doc_mut().map(|d| &mut d.doc).filter(|d| !d.locked && line < d.line_count()) else { return };
    let t = d.line_text(line);
    let Some(i) = ["[ ]", "[x]", "[X]"].iter().filter_map(|b| t.find(b)).min() else { return };
    let at = d.pos(line, chars(&t[..i]) + 1);
    let new = if t[i..].starts_with("[ ]") { "x" } else { " " };
    d.replace_ranges(&[(at, at + 1, new.into())]);
    changed(app);
}

fn changed(app: &mut App) {
    app.mark_edit();
    app.rehighlight();
    app.after_edit();
}

/// Puts `mark` around the selection or the word at the caret, or takes it away.
fn toggle(d: &mut Document, mark: &str) {
    let n = chars(mark);
    let (mut a, mut b) = d.selection();
    if a == b {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        while a > 0 && word(d.rope.char(a - 1)) {
            a -= 1;
        }
        while b < d.rope.len_chars() && word(d.rope.char(b)) {
            b += 1;
        }
    }
    // Spaces at the ends stay outside: `** a**` is no emphasis.
    while b > a && d.rope.char(b - 1).is_whitespace() {
        b -= 1;
    }
    while a < b && d.rope.char(a).is_whitespace() {
        a += 1;
    }
    if a == b {
        // Nothing to mark: the caret goes between the marks.
        d.anchor = d.caret;
        d.insert(&mark.repeat(2), EditKind::Other);
        d.caret -= n;
        d.anchor = d.caret;
        return;
    }
    let len = d.rope.len_chars();
    let c = mark.chars().next().unwrap_or('*');
    let run = |mut p: usize, back: bool| {
        let mut k = 0;
        while if back { p > 0 && d.rope.char(p - 1) == c } else { p < len && d.rope.char(p) == c } {
            p = if back { p - 1 } else { p + 1 };
            k += 1;
        }
        k
    };
    // `***x***` is both: one mark in it is italic, two are bold.
    let has = |k: usize| if c == '*' && n == 1 { k % 2 == 1 } else { k >= n };
    let outside = has(run(a, true).min(run(b, false)));
    let inner = run(a, false).min(run(b, true));
    let inside = has(inner) && b - a > 2 * n;
    let (s, e);
    if outside {
        d.replace_ranges(&[(a - n, a, String::new()), (b, b + n, String::new())]);
        (s, e) = (a - n, b - n);
    } else if inside {
        d.replace_ranges(&[(a, a + n, String::new()), (b - n, b, String::new())]);
        (s, e) = (a, b - 2 * n);
    } else {
        d.replace_ranges(&[(a, a, mark.into()), (b, b, mark.into())]);
        (s, e) = (a + n, b + n);
    }
    (d.anchor, d.caret) = (s, e);
}

fn link(d: &mut Document, clip: Option<String>) {
    let url = clip.map(|c| c.trim().to_string()).filter(|c| (c.starts_with("http://") || c.starts_with("https://")) && !c.contains(char::is_whitespace)).unwrap_or_default();
    let (a, b) = d.selection();
    let text = d.selected_text();
    d.insert(&format!("[{text}]({url})"), EditKind::Other);
    // The part still to be written: the text, or the address.
    let at = if a == b { a + 1 } else { a + chars(&text) + 3 };
    (d.anchor, d.caret) = (at, if a == b { at } else { at + chars(&url) });
}

#[derive(Clone, Copy, PartialEq)]
enum Lines {
    Bullet,
    Number,
    Task,
    Quote,
    Head(usize),
}

/// Changes what the selected lines start with; a second time takes it away.
fn lines(d: &mut Document, to: Lines) {
    let (a, b) = d.selection();
    let (l0, mut l1) = (d.line_col(a).0, d.line_col(b).0);
    if l1 > l0 && d.line_col(b).1 == 0 {
        l1 -= 1;
    }
    // What a line starts with: length, and whether it is what is asked for.
    let head = |t: &str| -> (usize, bool) {
        match to {
            Lines::Quote => match t.strip_prefix('>') {
                Some(r) => (1 + usize::from(r.starts_with(' ')), true),
                None => (0, false),
            },
            Lines::Head(n) => match super::parse::heading(t) {
                Some((k, _)) => (k + usize::from(t[k..].starts_with(' ')), k == n),
                None => (0, n == 0),
            },
            _ => match list_marker(t) {
                Some((kind, _, len)) => {
                    let rest = &t[len..];
                    let gap = usize::from(rest.starts_with(' '));
                    let boxed = task(rest.trim_start()).is_some();
                    let bullet = matches!(kind, '-' | '*' | '+');
                    (len + gap + if boxed { 4 } else { 0 }, match to { Lines::Bullet => bullet && !boxed, Lines::Number => !bullet, _ => boxed })
                }
                None => (0, false),
            },
        }
    };
    let rows: Vec<(usize, String)> = (l0..=l1).map(|l| (l, d.line_text(l))).filter(|(_, t)| l0 == l1 || !t.trim().is_empty()).collect();
    let on = !matches!(to, Lines::Head(0)) && rows.iter().all(|(_, t)| head(t.trim_start()).1);
    let mut edits = Vec::new();
    for (k, (l, t)) in rows.iter().enumerate() {
        let ind = t.len() - t.trim_start().len();
        let (n, _) = head(&t[ind..]);
        let new = match to {
            _ if on => String::new(),
            Lines::Bullet => "- ".into(),
            Lines::Number => format!("{}. ", k + 1),
            Lines::Task => "- [ ] ".into(),
            Lines::Quote => "> ".into(),
            Lines::Head(0) => String::new(),
            Lines::Head(n) => format!("{} ", "#".repeat(n)),
        };
        let at = d.pos(*l, chars(&t[..ind]));
        edits.push((at, at + chars(&t[ind..(ind + n).min(t.len())]), new));
    }
    d.replace_ranges(&edits);
}

fn insert_block(d: &mut Document, text: &str, caret: usize) {
    let (a, _) = d.selection();
    let (line, col) = d.line_col(a);
    // On lines of its own, with an empty one above.
    let blank = |l: usize| d.line_text(l).trim().is_empty();
    let lead = if col > 0 { "\n\n" } else if line > 0 && !blank(line - 1) { "\n" } else { "" };
    let end = d.selection().1;
    let tail = if end < d.rope.len_chars() && d.rope.char(end) != '\n' { "\n\n" } else { "\n" };
    d.insert(&format!("{lead}{text}{tail}"), EditKind::Other);
    d.caret = a + chars(lead) + caret;
    d.anchor = d.caret;
}

/// The lines of the table around `line`.
fn table_at(d: &Document, line: usize) -> Option<(usize, usize)> {
    let bar = |l: usize| d.line_text(l).contains('|');
    if !bar(line) {
        return None;
    }
    let mut a = line;
    while a > 0 && bar(a - 1) {
        a -= 1;
    }
    let mut b = line + 1;
    while b < d.line_count() && bar(b) {
        b += 1;
    }
    let cut = (a..b).find(|l| delimiter(&d.line_text(*l)).is_some())?;
    (cut > a).then_some((cut - 1, b))
}

/// The table's columns made equally wide.
pub fn aligned(rows: &[String]) -> Option<Vec<String>> {
    let sides = delimiter(rows.get(1)?)?;
    let cells: Vec<Vec<String>> = rows.iter().map(|r| split_cells(r)).collect();
    let n = cells.iter().map(Vec::len).max()?.max(sides.len());
    let wide = |s: &str| s.chars().map(|c| match c as u32 { 0x300..=0x36f | 0x200b..=0x200d | 0xfe0f => 0, 0x1100..=0x115f | 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0x1f300..=0x1faff => 2, _ => 1 }).sum::<usize>();
    let w: Vec<usize> = (0..n).map(|c| cells.iter().enumerate().filter(|(r, _)| *r != 1).filter_map(|(_, r)| r.get(c)).map(|s| wide(s)).max().unwrap_or(0).max(3)).collect();
    let indent = &rows[0][..rows[0].len() - rows[0].trim_start().len()];
    Some(
        cells
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let mut out = format!("{indent}|");
                for c in 0..n {
                    let side = sides.get(c).copied().unwrap_or(-1);
                    let s = row.get(c).map_or("", String::as_str);
                    if r == 1 {
                        let left = s.starts_with(':');
                        let right = s.ends_with(':');
                        out.push_str(&format!(" {}{}{} |", if left { ":" } else { "" }, "-".repeat(w[c] - usize::from(left) - usize::from(right)), if right { ":" } else { "" }));
                        continue;
                    }
                    let free = w[c] - wide(s);
                    let (a, b) = match side { 1 => (free, 0), 0 => (free / 2, free - free / 2), _ => (0, free) };
                    out.push_str(&format!(" {}{s}{} |", " ".repeat(a), " ".repeat(b)));
                }
                out
            })
            .collect(),
    )
}

fn format_table(d: &mut Document) -> bool {
    let (line, col) = d.line_col(d.caret);
    let Some((a, b)) = table_at(d, line) else { return false };
    let rows: Vec<String> = (a..b).map(|l| d.line_text(l)).collect();
    let Some(new) = aligned(&rows) else { return false };
    let edits: Vec<_> = rows.iter().zip(&new).enumerate().filter(|(_, (o, n))| o != n).map(|(k, (o, n))| { let p = d.pos(a + k, 0); (p, p + chars(o), n.clone()) }).collect();
    d.replace_ranges(&edits);
    let p = d.pos(line, col.min(d.line_len(line)));
    (d.caret, d.anchor) = (p, p);
    true
}

fn editable(app: &App) -> bool {
    app.doc().is_some_and(|d| !d.doc.locked && super::is_markdown(d.doc.path.as_deref()) && !d.view.as_deref().is_some_and(|v| v.hides_text()))
}

pub fn supports(app: &App, c: &str) -> Option<bool> {
    let known = TOOLS.iter().any(|t| t.3 == c) || HEADS.iter().any(|h| h.1 == c);
    if c == FORMAT_TABLE {
        return Some(editable(app) && app.doc().is_some_and(|d| table_at(&d.doc, d.doc.line_col(d.doc.caret).0).is_some()));
    }
    known.then(|| editable(app))
}

pub fn command(app: &mut App, c: &str) -> bool {
    if supports(app, c).is_none() {
        return false;
    }
    if !editable(app) {
        return true;
    }
    let clip = (c == "markdown.link").then(|| crate::win::sys::clipboard_get(app.hwnd)).flatten();
    let Some(d) = app.doc_mut().map(|d| &mut d.doc) else { return true };
    d.collapse_carets();
    match c {
        "markdown.bold" => toggle(d, "**"),
        "markdown.italic" => toggle(d, "*"),
        "markdown.strike" => toggle(d, "~~"),
        "markdown.code" => toggle(d, "`"),
        "markdown.link" => link(d, clip),
        "markdown.bulletList" => lines(d, Lines::Bullet),
        "markdown.orderedList" => lines(d, Lines::Number),
        "markdown.taskList" => lines(d, Lines::Task),
        "markdown.quote" => lines(d, Lines::Quote),
        "markdown.codeBlock" => {
            let t = d.selected_text();
            insert_block(d, &format!("```\n{}\n```", t.trim_end_matches('\n')), 3);
        }
        "markdown.table" => {
            if d.has_selection() {
                let (_, e) = d.selection();
                (d.caret, d.anchor) = (e, e);
            }
            insert_block(d, "|     |     |     |\n| --- | --- | --- |\n|     |     |     |\n|     |     |     |", 2);
        }
        FORMAT_TABLE => {
            format_table(d);
        }
        _ => lines(d, Lines::Head(c.trim_start_matches("markdown.h").parse().unwrap_or(0))),
    }
    app.focus = Focus::Editor;
    changed(app);
    app.ensure_caret_visible();
    true
}

/// The shortcuts of the formatting commands, in the text of a Markdown file.
pub fn key(app: &mut App, vk: u16, m: &Mods) -> bool {
    if !m.ctrl || m.alt || app.focus != Focus::Editor || app.popup.is_some() || !editable(app) {
        return false;
    }
    let c = match (VIRTUAL_KEY(vk), m.shift) {
        (VK_B, false) => "markdown.bold",
        (VK_I, false) => "markdown.italic",
        (VK_S, true) => "markdown.strike",
        (VK_C, true) => "markdown.code",
        (VK_U, true) => "markdown.link",
        _ => return false,
    };
    command(app, c)
}

/// "Format" in the editor's menu.
pub fn menu(app: &App) -> Vec<MenuItem> {
    if !editable(app) {
        return Vec::new();
    }
    let mut v: Vec<MenuItem> = Vec::new();
    for (ic, label, key, c, group) in TOOLS {
        if group {
            v.push(MenuItem::sep());
        }
        v.push(MenuItem::new(label, Action::Cmd(c)).icon(ic).key(key));
    }
    v.push(MenuItem::new("Reformat Table", Action::Cmd(FORMAT_TABLE)).enabled(supports(app, FORMAT_TABLE) == Some(true)));
    v.push(MenuItem::sep());
    v.push(MenuItem::sub("Text style", heads(app)));
    vec![MenuItem::sub("Markdown", v), MenuItem::sep()]
}

fn level(app: &App) -> usize {
    app.doc().and_then(|d| super::parse::heading(&d.doc.line_text(d.doc.line_col(d.doc.caret).0)).map(|h| h.0)).unwrap_or(0)
}

fn heads(app: &App) -> Vec<MenuItem> {
    let now = level(app);
    HEADS.iter().enumerate().map(|(n, (l, c))| MenuItem::new(*l, Action::Cmd(c)).checked(n == now)).collect()
}

pub fn click(app: &mut App, id: u32) {
    let n = (id - BAR) as usize;
    if n == TOOLS.len() {
        let r = app.hit_rect(Hit::View(id));
        let items = heads(app);
        return app.open_menu_below(items, r);
    }
    if let Some(t) = TOOLS.get(n) {
        command(app, t.3);
    }
}

pub fn tip(id: u32) -> Option<(&'static str, &'static str)> {
    let n = id.checked_sub(BAR)? as usize;
    if n == TOOLS.len() {
        return Some(("Text style", ""));
    }
    TOOLS.get(n).map(|t| (t.1, t.2))
}

/// The floating toolbar above the selection, once the mouse is released.
pub fn paint_bar(app: &mut App, body: R) {
    if app.focus != Focus::Editor || !app.active_window || !matches!(app.drag, Drag::None) || app.menu.is_some() || app.popup.is_some() || app.dialog.is_some() || app.ide.comp.is_some() || !editable(app) {
        return;
    }
    let Some(d) = app.doc().map(|d| &d.doc) else { return };
    let (a, b) = d.selection();
    if a == b || d.has_carets() || d.rope.slice(a..b).chars().all(char::is_whitespace) || app.doc().and_then(|d| d.view.as_deref()).is_some_and(|v| v.preview_focus()) {
        return;
    }
    let (la, lb) = (d.line_col(a).0, d.line_col(b).0);
    let line_h = app.gfx.line_h;
    let y_of = |l: usize| body.y + (d.line_to_row(l) as f32 - d.scroll_line) * line_h;
    let (mut top, bottom) = (y_of(la), y_of(lb) + line_h);
    if crate::win::actions::gaps::soft_wrap(d.path.as_deref().unwrap_or(std::path::Path::new(""))) {
        // Wrapped rows: where the selection's first line really is.
        if let Some(i) = (0..200).map_while(|i| crate::win::actions::gaps::wrap_row(i).map(|r| (i, r))).find(|(_, r)| r.0 >= la).map(|x| x.0) {
            top = body.y + i as f32 * line_h - d.scroll_line.fract() * line_h;
        }
    }
    let w = 34.0 + TOOLS.len() as f32 * 26.0 + 2.0 * 7.0 + 14.0;
    if w > body.w || bottom < body.y || top > body.b() {
        return;
    }
    let y = if top - 38.0 >= body.y { top - 38.0 } else if bottom + 38.0 <= body.b() { bottom + 4.0 } else { body.y + 4.0 };
    let col = d.line_col(a).1 as f32;
    let x = (app.text_x + col * app.gfx.char_w - d.scroll_x).clamp(body.x + 4.0, (body.r() - w - 16.0).max(body.x + 4.0)).round();
    let r = R::new(x, y.round(), w, 34.0);
    let t = app.theme;
    app.gfx.fill_round(R::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 3.0), 9.0, 0x00000030);
    app.gfx.fill_round(r, 8.0, t.popup);
    app.gfx.stroke_round(r, 8.0, t.border_popup, 1.0);
    app.hit(r, Hit::View(BAR + 99));
    let head = R::new(r.x + 5.0, r.y + 5.0, 38.0, 24.0);
    let hid = Hit::View(BAR + TOOLS.len() as u32);
    app.button_bg(head, hid, 4.0);
    let now = level(app);
    app.gfx.text(&if now > 0 { format!("H{now}") } else { "Text".into() }, R::new(head.x + 3.0, head.y, 28.0, 24.0), Font::Ui12, t.fg, Align::Left);
    app.gfx.icon(crate::icons::CHEVRON_DOWN, t.dark, head.r() - 13.0, head.y + 6.0, 12.0);
    app.hit(head, hid);
    let mut x = head.r() + 3.0;
    for (n, (ic, .., group)) in TOOLS.into_iter().enumerate() {
        if group {
            app.gfx.fill(R::new(x + 3.0, r.y + 9.0, 1.0, 16.0), t.border_popup);
            x += 7.0;
        }
        app.ui_icon_button(x, r.y + 5.0, ic, Hit::View(BAR + n as u32), true);
        x += 26.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` is the caret, or two of them the selection.
    fn doc(s: &str) -> Document {
        let a = s.find('¦').unwrap();
        let b = s.rfind('¦').unwrap();
        let text = s.replace('¦', "");
        let mut d = Document::from_text(Some("a.md".into()), &text);
        d.anchor = chars(&s[..a]);
        d.caret = if a == b { d.anchor } else { chars(&s[..b]) - 1 };
        d
    }
    fn shown(d: &Document) -> String {
        let mut v: Vec<char> = d.rope.chars().collect();
        let (a, b) = d.selection();
        v.insert(b, '¦');
        if a != b {
            v.insert(a, '¦');
        }
        v.into_iter().collect()
    }
    fn enter(s: &str) -> String {
        let mut d = doc(s);
        if !newline(&mut d) {
            return "plain".into();
        }
        shown(&d)
    }

    #[test]
    fn enter_continues_lists() {
        assert_eq!(enter("- a¦"), "- a\n- ¦");
        assert_eq!(enter("  * a¦ b"), "  * a\n  * ¦b");
        assert_eq!(enter("1. a¦\n2. b\n3. c"), "1. a\n2. ¦\n3. b\n4. c");
        assert_eq!(enter("- [x] a¦"), "- [x] a\n- [ ] ¦");
        assert_eq!(enter("> a¦"), "> a\n> ¦");
        assert_eq!(enter("> - a¦"), "> - a\n> - ¦");
        assert_eq!(enter("- a\n- ¦"), "- a\n¦");
        assert_eq!(enter("- [ ] ¦"), "¦");
        assert_eq!(enter("> ¦"), "¦");
        assert_eq!(enter("¦- a"), "plain");
        assert_eq!(enter("text¦"), "plain");
        assert_eq!(enter("```\n- a¦\n```"), "plain");
        assert_eq!(enter("-a¦"), "plain");
        let mut d = doc("1. a¦\n2. b");
        newline(&mut d);
        d.undo();
        assert_eq!(shown(&d), "1. a¦\n2. b", "one undo step");
    }

    #[test]
    fn marks_toggle() {
        let run = |s: &str, m: &str| {
            let mut d = doc(s);
            toggle(&mut d, m);
            shown(&d)
        };
        assert_eq!(run("a w¦ord b", "**"), "a **¦word¦** b");
        assert_eq!(run("a **¦word¦** b", "**"), "a ¦word¦ b");
        assert_eq!(run("a ¦**word**¦ b", "**"), "a ¦word¦ b");
        assert_eq!(run("**¦word¦**", "*"), "***¦word¦***");
        assert_eq!(run("***¦word¦***", "*"), "**¦word¦**");
        assert_eq!(run("¦ a b ¦", "~~"), " ~~¦a b¦~~ ");
        assert_eq!(run("a ¦", "`"), "a `¦`");
    }

    #[test]
    fn line_formats_toggle() {
        let run = |s: &str, l: Lines| {
            let mut d = doc(s);
            lines(&mut d, l);
            d.rope.to_string()
        };
        assert_eq!(run("¦a\nb¦", Lines::Number), "1. a\n2. b");
        assert_eq!(run("¦1. a\n2. b¦", Lines::Task), "- [ ] a\n- [ ] b");
        assert_eq!(run("¦- [ ] a\n- [x] b¦", Lines::Task), "a\nb");
        assert_eq!(run("## a¦", Lines::Head(3)), "### a");
        assert_eq!(run("## a¦", Lines::Head(0)), "a");
        assert_eq!(run("¦", Lines::Bullet), "- ");
        assert_eq!(run("¦a\n\nb¦", Lines::Quote), "> a\n\n> b");
        let mut d = doc("see ¦docs¦ x");
        link(&mut d, Some("https://a.b".into()));
        assert_eq!(shown(&d), "see [docs](¦https://a.b¦) x");
    }

    #[test]
    fn tables_align() {
        let rows: Vec<String> = ["|a|b|c|", "|:-|:-:|-:|", "|long|x|1|", "|đ|y\\|z||"].map(String::from).into();
        assert_eq!(aligned(&rows).unwrap(), ["| a    |  b   |   c |", "| :--- | :--: | --: |", "| long |  x   |   1 |", "| đ    | y\\|z |     |"]);
        let mut d = doc("x\n|a|b|\n|-|-|\n|1¦|2|\n");
        assert!(format_table(&mut d));
        assert_eq!(d.rope.to_string(), "x\n| a   | b   |\n| --- | --- |\n| 1   | 2   |\n");
    }
}
