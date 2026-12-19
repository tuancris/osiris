//! Vim emulation (Tools > Vim): a small modal layer over the editor's [`Document`].
//! Normal / Insert / Visual / Visual Line modes, counts, operators (d y c > <) with
//! motions, registers (charwise / linewise), undo/redo, `:w :q :wq :N` and `/` search.
//! The engine ([`Vim::feed`]) only touches a `Document`, so it is unit-tested without a window;
//! [`key`] / [`char`] glue it to `App::on_key` / `App::on_char`.

use super::app::{App, Focus};
use super::input::Command;
use crate::model::editor::{Document, EditKind};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
}

/// Engine input: a typed char or one of the few non-char keys Vim cares about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Esc,
    Enter,
    Back,
    /// Ctrl+R.
    Redo,
}

/// What the host must do after a key (things outside the document).
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Save,
    Quit,
    SaveQuit,
    Msg(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Excl,
    Incl,
    Line,
}

#[derive(Default)]
pub struct Vim {
    pub mode: Mode,
    count: usize,
    op: Option<char>,
    op_count: usize,
    /// `g`, `r`, `f F t T` waiting for their second char.
    prefix: Option<char>,
    /// Command line being typed, including its leading `:` or `/`.
    cmd: Option<String>,
    reg: String,
    reg_line: bool,
    search: String,
    vstart: usize,
    vcur: usize,
    /// Undo group opened by a change (`cw`, `o`...) and closed by Esc, so `u` undoes the typing too.
    group: Option<(usize, (usize, usize), Vec<crate::model::editor::Caret>)>,
}

thread_local!(static VIM: RefCell<Vim> = RefCell::new(Vim::default()));

// ------------------------------------------------------------------ host glue

pub fn enabled() -> bool {
    crate::state::get("vim.enabled").is_some_and(|v| v == "1")
}

pub fn toggle(a: &mut App) {
    let on = !enabled();
    crate::state::set("vim.enabled", if on { "1" } else { "0" });
    let group = VIM.with(|v| {
        let mut v = v.borrow_mut();
        v.reset_all();
        v.group.take()
    });
    if let (Some((mark, before, extra)), Some(od)) = (group, a.doc_mut()) {
        od.doc.end_group(mark, before, extra);
    }
    if on && let Some(od) = a.doc_mut() {
        let p = clamp_normal(&od.doc, od.doc.caret);
        od.doc.caret = p;
        od.doc.anchor = p;
    }
    a.flash(if on { "Vim emulation on" } else { "Vim emulation off" });
}

/// Mode indicator for the status bar (None when Vim is off).
pub fn status() -> Option<String> {
    if !enabled() {
        return None;
    }
    VIM.with(|v| {
        let v = v.borrow();
        if let Some(c) = &v.cmd {
            return Some(c.clone());
        }
        Some(match v.mode {
            Mode::Insert => "-- INSERT --".into(),
            Mode::Visual => "-- VISUAL --".into(),
            Mode::VisualLine => "-- VISUAL LINE --".into(),
            Mode::Normal => {
                let mut s = String::from("NORMAL");
                let pend: String = [v.op_count, v.count].iter().filter(|n| **n > 0).map(|n| n.to_string()).chain(v.op.map(String::from)).chain(v.prefix.map(String::from)).collect();
                if !pend.is_empty() {
                    s.push(' ');
                    s.push_str(&pend);
                }
                s
            }
        })
    })
}

/// Paint a block caret (Normal mode).
pub fn block_caret() -> bool {
    enabled() && VIM.with(|v| v.borrow().mode == Mode::Normal)
}

fn active(a: &App) -> bool {
    enabled() && a.focus == Focus::Editor && a.menu.is_none() && a.dialog.is_none() && a.popup.is_none() && a.ide.comp.is_none() && a.doc().is_some_and(|d| d.page.is_none())
}

fn printable(vk: u16) -> bool {
    matches!(vk, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
}

/// WM_KEYDOWN hook. `Some` means Vim took the key.
pub fn key(a: &mut App, vk: u16) -> Option<(Command, bool)> {
    if !active(a) {
        return None;
    }
    let m = super::input::mods();
    let plain = !m.ctrl && !m.alt;
    let (mode, idle) = VIM.with(|v| {
        let v = v.borrow();
        (v.mode, v.cmd.is_none() && v.op.is_none() && v.prefix.is_none() && v.count == 0)
    });
    let k = match vk {
        _ if mode == Mode::Insert => {
            if vk == 0x1B && plain {
                Key::Esc
            } else {
                return None;
            }
        }
        0x10..=0x12 => return None,
        // Nothing pending in Normal mode: let Esc close the find bar, hover etc.
        0x1B if plain && mode == Mode::Normal && idle => return None,
        0x1B if plain => Key::Esc,
        0x0D if plain => Key::Enter,
        0x08 if plain => Key::Back,
        0x52 if m.ctrl && !m.alt && !m.shift => Key::Redo,
        0x2E if plain => Key::Char('x'),
        // The char itself arrives as WM_CHAR; keep the editor from acting on the key.
        _ if plain && (printable(vk) || vk == 0x09) => return Some((Command::Repaint, true)),
        _ if !idle && plain => return Some((Command::Repaint, true)),
        _ => return None,
    };
    run(a, k);
    Some((Command::Repaint, true))
}

/// WM_CHAR hook: true when Vim consumed the char (every char outside Insert mode).
pub fn char(a: &mut App, ch: char) -> bool {
    if !active(a) || VIM.with(|v| v.borrow().mode == Mode::Insert) {
        return false;
    }
    run(a, Key::Char(ch));
    true
}

fn run(a: &mut App, k: Key) {
    let Some(od) = a.doc_mut() else { return };
    let v0 = od.doc.version;
    let eff = VIM.with(|v| v.borrow_mut().feed(&mut od.doc, k));
    if a.doc().is_some_and(|d| d.doc.version != v0) {
        a.mark_edit();
        a.after_edit();
    }
    a.ensure_caret_visible();
    a.caret_on = true;
    match eff {
        Effect::None => {}
        Effect::Msg(s) => a.flash(s),
        Effect::Save => {
            a.explicit_save();
            a.flash("Saved");
        }
        Effect::Quit => a.close_tab(a.active),
        Effect::SaveQuit => {
            a.explicit_save();
            a.close_tab(a.active);
        }
    }
}

// --------------------------------------------------------------- text helpers

fn len(d: &Document) -> usize {
    d.rope.len_chars()
}
fn ch(d: &Document, p: usize) -> char {
    if p < len(d) { d.rope.char(p) } else { '\n' }
}
fn line(d: &Document, p: usize) -> usize {
    d.rope.char_to_line(p.min(len(d)))
}
fn ls(d: &Document, l: usize) -> usize {
    d.rope.line_to_char(l.min(d.line_count() - 1))
}
/// Position of the line's break (or the end of the text).
fn le(d: &Document, l: usize) -> usize {
    let l = l.min(d.line_count() - 1);
    ls(d, l) + d.line_len(l)
}
fn first_nb(d: &Document, l: usize) -> usize {
    let (mut p, e) = (ls(d, l), le(d, l));
    while p < e && matches!(ch(d, p), ' ' | '\t') {
        p += 1;
    }
    p
}
/// Normal mode never rests on a line break (except on an empty line).
fn clamp_normal(d: &Document, p: usize) -> usize {
    let l = line(d, p);
    let (s, e) = (ls(d, l), le(d, l));
    if p >= e && e > s { e - 1 } else { p.clamp(s, e) }
}
fn class(c: char) -> u8 {
    if c.is_alphanumeric() || c == '_' {
        2
    } else if c.is_whitespace() {
        0
    } else {
        1
    }
}
fn next_word(d: &Document, mut p: usize) -> usize {
    let n = len(d);
    if p >= n {
        return n;
    }
    let k = class(ch(d, p));
    if k != 0 {
        while p < n && class(ch(d, p)) == k {
            p += 1;
        }
    }
    while p < n && class(ch(d, p)) == 0 {
        // An empty line counts as a word.
        if ch(d, p) == '\n' && ch(d, p + 1) == '\n' && p + 1 < n {
            return p + 1;
        }
        p += 1;
    }
    p
}
fn word_end(d: &Document, mut p: usize) -> usize {
    let n = len(d);
    if p + 1 >= n {
        return p;
    }
    p += 1;
    while p < n && class(ch(d, p)) == 0 {
        p += 1;
    }
    if p >= n {
        return n.saturating_sub(1);
    }
    let k = class(ch(d, p));
    while p + 1 < n && class(ch(d, p + 1)) == k {
        p += 1;
    }
    p
}
fn word_back(d: &Document, mut p: usize) -> usize {
    if p == 0 {
        return 0;
    }
    p -= 1;
    while p > 0 && class(ch(d, p)) == 0 {
        p -= 1;
    }
    let k = class(ch(d, p));
    while p > 0 && class(ch(d, p - 1)) == k {
        p -= 1;
    }
    p
}
fn indent_of(d: &Document, l: usize) -> String {
    d.line_text(l).chars().take_while(|c| *c == ' ' || *c == '\t').collect()
}

/// Runs `f` as one undo step, then rests the caret at `after(d)`.
fn edit(d: &mut Document, s: usize, e: usize, text: &str, after: impl FnOnce(&Document) -> usize) {
    let before = (d.caret, d.anchor);
    let extra = d.extra.clone();
    let mark = d.begin_group();
    replace(d, s, e, text, after);
    d.end_group(mark, before, extra);
}

/// Replaces `s..e` (inside whatever undo group is open) and rests the caret at `after(d)`.
fn replace(d: &mut Document, s: usize, e: usize, text: &str, after: impl FnOnce(&Document) -> usize) {
    if s != e || !text.is_empty() {
        d.anchor = s;
        d.caret = e;
        d.insert(text, EditKind::Other);
    }
    let c = after(d).min(len(d));
    d.caret = c;
    d.anchor = c;
    d.goal_col = None;
}

/// Substring search from `from` (exclusive), wrapping around.
fn find(d: &Document, needle: &str, from: usize, fwd: bool) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let text = d.rope.to_string();
    let fb = d.rope.char_to_byte(from.min(len(d)));
    let hit = if fwd {
        let start = fb + text[fb..].chars().next().map_or(0, |c| c.len_utf8());
        text.get(start..).and_then(|s| s.find(needle)).map(|i| i + start).or_else(|| text.find(needle))
    } else {
        text[..fb].rfind(needle).or_else(|| text.rfind(needle))
    };
    hit.map(|b| d.rope.byte_to_char(b))
}

// --------------------------------------------------------------------- engine

impl Vim {
    fn reset(&mut self) {
        self.count = 0;
        self.op = None;
        self.op_count = 0;
        self.prefix = None;
    }

    fn reset_all(&mut self) {
        self.reset();
        self.cmd = None;
        self.mode = Mode::Normal;
    }

    fn visual(&self) -> bool {
        matches!(self.mode, Mode::Visual | Mode::VisualLine)
    }

    /// Mirrors the Vim visual range into the document selection (Vim includes the char under the cursor).
    fn show(&self, d: &mut Document) {
        let n = len(d);
        let (a, b) = (self.vstart.min(self.vcur), self.vstart.max(self.vcur));
        let down = self.vcur >= self.vstart;
        let (s, e) = if self.mode == Mode::VisualLine { (ls(d, line(d, a)), le(d, line(d, b))) } else { (a, (b + 1).min(n)) };
        if down {
            (d.anchor, d.caret) = (s, e);
        } else {
            (d.anchor, d.caret) = (e, s);
        }
    }

    fn enter_visual(&mut self, d: &mut Document, m: Mode) {
        if self.mode == m {
            self.leave_visual(d);
            return;
        }
        if !self.visual() {
            self.vstart = d.caret;
            self.vcur = d.caret;
        }
        self.mode = m;
        self.show(d);
    }

    fn leave_visual(&mut self, d: &mut Document) {
        self.mode = Mode::Normal;
        let p = clamp_normal(d, self.vcur);
        d.caret = p;
        d.anchor = p;
    }

    fn yank(&mut self, d: &Document, s: usize, e: usize, linewise: bool) {
        self.reg = d.rope.slice(s..e).to_string();
        if linewise && !self.reg.ends_with('\n') {
            self.reg.push('\n');
        }
        self.reg_line = linewise;
    }

    pub fn feed(&mut self, d: &mut Document, k: Key) -> Effect {
        let n = len(d);
        self.vstart = self.vstart.min(n);
        self.vcur = self.vcur.min(n);
        if self.mode == Mode::Insert {
            if k == Key::Esc {
                self.mode = Mode::Normal;
                if let Some((mark, before, extra)) = self.group.take() {
                    d.end_group(mark, before, extra);
                }
                let p = d.caret.min(d.anchor);
                let p = if p > ls(d, line(d, p)) { p - 1 } else { p };
                d.caret = p;
                d.anchor = p;
            }
            return Effect::None;
        }
        if let Some(cmd) = self.cmd.as_mut() {
            match k {
                Key::Esc => self.cmd = None,
                Key::Back => {
                    cmd.pop();
                    if cmd.is_empty() {
                        self.cmd = None;
                    }
                }
                Key::Char(c) => cmd.push(c),
                Key::Enter => {
                    let cmd = self.cmd.take().unwrap_or_default();
                    return self.run_cmd(d, &cmd);
                }
                Key::Redo => {}
            }
            return Effect::None;
        }
        match k {
            Key::Esc => {
                self.reset();
                if self.visual() {
                    self.leave_visual(d);
                }
                Effect::None
            }
            Key::Redo => {
                for _ in 0..self.count.max(1) {
                    d.redo();
                }
                self.reset();
                self.after_history(d);
                Effect::None
            }
            Key::Enter => self.char(d, '+'),
            Key::Back => self.char(d, 'h'),
            Key::Char(c) => self.char(d, c),
        }
    }

    fn after_history(&mut self, d: &mut Document) {
        let p = clamp_normal(d, d.caret.min(d.anchor));
        d.caret = p;
        d.anchor = p;
        if self.visual() {
            self.mode = Mode::Normal;
        }
    }

    fn run_cmd(&mut self, d: &mut Document, cmd: &str) -> Effect {
        if let Some(s) = cmd.strip_prefix('/') {
            if !s.is_empty() {
                self.search = s.to_owned();
            }
            return self.jump_search(d, true);
        }
        let c = cmd.strip_prefix(':').unwrap_or(cmd).trim();
        match c {
            "" => Effect::None,
            "w" | "w!" => Effect::Save,
            "q" | "q!" | "close" => Effect::Quit,
            "wq" | "wq!" | "x" => Effect::SaveQuit,
            "$" => {
                let p = first_nb(d, d.line_count() - 1);
                self.goto(d, p);
                Effect::None
            }
            _ => match c.parse::<usize>() {
                Ok(l) => {
                    let p = first_nb(d, l.max(1) - 1);
                    self.goto(d, p);
                    Effect::None
                }
                Err(_) => Effect::Msg(format!("E492: Not an editor command: {c}")),
            },
        }
    }

    fn goto(&mut self, d: &mut Document, p: usize) {
        if self.visual() {
            self.vcur = p;
            self.show(d);
        } else {
            d.caret = clamp_normal(d, p);
            d.anchor = d.caret;
        }
        d.goal_col = None;
    }

    fn jump_search(&mut self, d: &mut Document, fwd: bool) -> Effect {
        let cur = if self.visual() { self.vcur } else { d.caret };
        match find(d, &self.search, cur, fwd) {
            Some(p) => {
                self.goto(d, p);
                Effect::None
            }
            None => Effect::Msg(format!("E486: Pattern not found: {}", self.search)),
        }
    }

    /// Target of a motion from `cur`, or None if `m` isn't a motion.
    fn motion(&self, d: &mut Document, m: char, arg: char, n: usize, has_count: bool, cur: usize) -> Option<(usize, Kind)> {
        let l = line(d, cur);
        let last = d.line_count() - 1;
        let mut goal = None;
        let r = match m {
            'h' => (cur.saturating_sub(n).max(ls(d, l)), Kind::Excl),
            'l' | ' ' => ((cur + n).min(le(d, l)), Kind::Excl),
            'j' | 'k' => {
                let g = d.goal_col.unwrap_or(cur - ls(d, l));
                goal = Some(g);
                let t = if m == 'j' { (l + n).min(last) } else { l.saturating_sub(n) };
                (d.pos(t, g), Kind::Line)
            }
            '+' => (first_nb(d, (l + n).min(last)), Kind::Line),
            '-' => (first_nb(d, l.saturating_sub(n)), Kind::Line),
            // `cw` is `ce`, but on a word's last char it changes just that char.
            'w' if self.op == Some('c') && class(ch(d, cur)) != 0 => {
                let mut p = cur;
                for i in 0..n {
                    if i > 0 || class(ch(d, p + 1)) == class(ch(d, p)) {
                        p = word_end(d, p);
                    }
                }
                (p, Kind::Incl)
            }
            'w' => {
                let mut p = cur;
                for _ in 0..n {
                    p = next_word(d, p);
                }
                // `dw` on the last word of a line stops at the line end.
                if self.op.is_some() && p > le(d, l) && line(d, p) > l && p == ls(d, line(d, p)) {
                    p = le(d, line(d, p) - 1).max(cur);
                }
                (p, Kind::Excl)
            }
            'b' => {
                let mut p = cur;
                for _ in 0..n {
                    p = word_back(d, p);
                }
                (p, Kind::Excl)
            }
            'e' => {
                let mut p = cur;
                for _ in 0..n {
                    p = word_end(d, p);
                }
                (p, Kind::Incl)
            }
            '0' => (ls(d, l), Kind::Excl),
            '^' => (first_nb(d, l), Kind::Excl),
            '$' => {
                goal = Some(usize::MAX);
                let t = (l + n - 1).min(last);
                (le(d, t), Kind::Excl)
            }
            'G' => (first_nb(d, if has_count { (n - 1).min(last) } else { last }), Kind::Line),
            'g' => (first_nb(d, if has_count { (n - 1).min(last) } else { 0 }), Kind::Line),
            'f' | 't' => {
                let e = le(d, l);
                let mut p = cur;
                for _ in 0..n {
                    let start = if m == 't' && ch(d, p + 1) == arg && p == cur { p + 2 } else { p + 1 };
                    p = (start..e).find(|&q| ch(d, q) == arg)?;
                }
                (if m == 't' { p - 1 } else { p }, Kind::Incl)
            }
            'F' | 'T' => {
                let s = ls(d, l);
                let mut p = cur;
                for _ in 0..n {
                    let end = if m == 'T' && p > s && ch(d, p - 1) == arg && p == cur { p - 1 } else { p };
                    p = (s..end).rev().find(|&q| ch(d, q) == arg)?;
                }
                (if m == 'T' { p + 1 } else { p }, Kind::Excl)
            }
            'n' | 'N' => (find(d, &self.search, cur, m == 'n')?, Kind::Excl),
            _ => return None,
        };
        d.goal_col = goal;
        Some(r)
    }

    fn char(&mut self, d: &mut Document, c: char) -> Effect {
        let vis = self.visual();
        let cur = if vis { self.vcur } else { d.caret };
        let (m, arg) = match self.prefix.take() {
            Some('r') => {
                let n = self.count.max(1);
                self.reset();
                let e = le(d, line(d, cur));
                if cur + n <= e {
                    edit(d, cur, cur + n, &c.to_string().repeat(n), |_| cur + n - 1);
                }
                return Effect::None;
            }
            Some('g') if c == 'g' => ('g', '\0'),
            Some('g') => {
                self.reset();
                return Effect::None;
            }
            Some(p) => (p, c),
            None => {
                if c.is_ascii_digit() && (c != '0' || self.count > 0) {
                    self.count = (self.count * 10 + (c as usize - '0' as usize)).min(99_999);
                    return Effect::None;
                }
                if matches!(c, 'g' | 'f' | 'F' | 't' | 'T') || (c == 'r' && !vis && self.op.is_none()) {
                    self.prefix = Some(c);
                    return Effect::None;
                }
                (c, '\0')
            }
        };
        let has = self.count > 0 || self.op_count > 0;
        let n = self.count.max(1) * self.op_count.max(1);
        if !(vis && m == 'o')
            && let Some((t, kind)) = self.motion(d, m, arg, n, has, cur)
        {
            if let Some(op) = self.op {
                self.reset();
                self.apply(d, op, cur, t, kind);
            } else if vis {
                self.reset();
                self.vcur = clamp_normal(d, t);
                self.show(d);
            } else {
                self.reset();
                d.caret = clamp_normal(d, t);
                d.anchor = d.caret;
            }
            return Effect::None;
        }
        if let Some(op) = self.op {
            self.reset();
            if c == op {
                let l = line(d, cur);
                self.apply(d, op, cur, ls(d, l + n - 1), Kind::Line);
            }
            return Effect::None;
        }
        self.reset();
        if vis {
            let kind = if self.mode == Mode::VisualLine { Kind::Line } else { Kind::Incl };
            let (s, e) = (self.vstart, self.vcur);
            match c {
                'o' => {
                    (self.vstart, self.vcur) = (e, s);
                    self.show(d);
                }
                'v' => self.enter_visual(d, Mode::Visual),
                'V' => self.enter_visual(d, Mode::VisualLine),
                'd' | 'x' | 'y' | 'c' | '>' | '<' => self.apply(d, if c == 'x' { 'd' } else { c }, s, e, kind),
                's' => self.apply(d, 'c', s, e, kind),
                'D' | 'X' | 'Y' | 'C' | 'S' | 'R' => {
                    let op = match c {
                        'Y' => 'y',
                        'C' | 'S' | 'R' => 'c',
                        _ => 'd',
                    };
                    self.apply(d, op, s, e, Kind::Line)
                }
                'p' | 'P' => {
                    let (reg, rl) = (self.reg.clone(), self.reg_line);
                    self.apply(d, 'd', s, e, kind);
                    (self.reg, self.reg_line) = (reg, rl);
                    self.put(d, true, 1);
                }
                ':' => {
                    self.leave_visual(d);
                    self.cmd = Some(":".into());
                }
                _ => {}
            }
            return Effect::None;
        }
        let l = line(d, cur);
        let (s, e) = (ls(d, l), le(d, l));
        match c {
            'i' => self.insert_at(d, cur),
            'a' => self.insert_at(d, if e > s { (cur + 1).min(e) } else { cur }),
            'I' => self.insert_at(d, first_nb(d, l)),
            'A' => self.insert_at(d, e),
            'o' => {
                let ind = indent_of(d, l);
                let k = ind.chars().count();
                self.begin_change(d);
                replace(d, e, e, &format!("\n{ind}"), |_| e + 1 + k);
            }
            'O' => {
                let ind = indent_of(d, l);
                let k = ind.chars().count();
                self.begin_change(d);
                replace(d, s, s, &format!("{ind}\n"), |_| s + k);
            }
            'x' if e > s => self.apply(d, 'd', cur, (cur + n).min(e), Kind::Excl),
            'X' if cur > s => self.apply(d, 'd', cur.saturating_sub(n).max(s), cur, Kind::Excl),
            's' => self.apply(d, 'c', cur, (cur + n).min(e), Kind::Excl),
            'S' => self.apply(d, 'c', cur, ls(d, l + n - 1), Kind::Line),
            'D' | 'C' => {
                let t = le(d, l + n - 1);
                self.apply(d, if c == 'D' { 'd' } else { 'c' }, cur, t, Kind::Excl);
            }
            'Y' => self.apply(d, 'y', cur, ls(d, l + n - 1), Kind::Line),
            'p' | 'P' => self.put(d, c == 'P', n),
            'u' => {
                for _ in 0..n {
                    d.undo();
                }
                self.after_history(d);
            }
            'J' => {
                let times = n.max(2) - 1;
                let before = (d.caret, d.anchor);
                let extra = d.extra.clone();
                let mark = d.begin_group();
                let mut at = cur;
                for _ in 0..times {
                    if l + 1 >= d.line_count() {
                        break;
                    }
                    let (e, nb) = (le(d, l), first_nb(d, l + 1));
                    let sep = if e == ls(d, l) || ch(d, nb) == ')' || nb == le(d, l + 1) { "" } else { " " };
                    d.anchor = e;
                    d.caret = nb;
                    d.insert(sep, EditKind::Other);
                    at = e;
                }
                d.caret = at;
                d.anchor = at;
                d.end_group(mark, before, extra);
            }
            'v' => self.enter_visual(d, Mode::Visual),
            'V' => self.enter_visual(d, Mode::VisualLine),
            'd' | 'y' | 'c' | '>' | '<' => {
                self.op = Some(c);
                self.op_count = n * usize::from(has);
            }
            ':' | '/' => self.cmd = Some(c.to_string()),
            _ => {}
        }
        Effect::None
    }

    /// Opens the undo group a change shares with the text typed after it.
    fn begin_change(&mut self, d: &mut Document) {
        if self.group.is_none() {
            let (before, extra) = ((d.caret, d.anchor), d.extra.clone());
            self.group = Some((d.begin_group(), before, extra));
        }
        self.mode = Mode::Insert;
    }

    fn insert_at(&mut self, d: &mut Document, p: usize) {
        d.caret = p;
        d.anchor = p;
        d.goal_col = None;
        self.mode = Mode::Insert;
    }

    fn put(&mut self, d: &mut Document, before: bool, n: usize) {
        if self.reg.is_empty() {
            return;
        }
        let cur = d.caret.min(d.anchor);
        let l = line(d, cur);
        let text = self.reg.repeat(n);
        if self.reg_line {
            if before {
                let at = ls(d, l);
                edit(d, at, at, &text, |d| first_nb(d, l));
            } else if l + 1 < d.line_count() {
                let at = ls(d, l + 1);
                edit(d, at, at, &text, |d| first_nb(d, l + 1));
            } else {
                let at = len(d);
                edit(d, at, at, &format!("\n{}", text.strip_suffix('\n').unwrap_or(&text)), |d| first_nb(d, l + 1));
            }
        } else {
            let at = if before || le(d, l) == ls(d, l) { cur } else { (cur + 1).min(le(d, l)) };
            let k = text.chars().count();
            edit(d, at, at, &text, |_| at + k - 1);
        }
    }

    /// Applies operator `op` over `p..q` (either order) of the given kind.
    fn apply(&mut self, d: &mut Document, op: char, p: usize, q: usize, kind: Kind) {
        let total = len(d);
        let (a, b) = (p.min(q), p.max(q).min(total));
        let (la, lb) = (line(d, a), line(d, b));
        let lines = d.line_count();
        let (s, e) = match kind {
            Kind::Excl => (a, b),
            Kind::Incl => (a, (b + 1).min(total)),
            Kind::Line => (ls(d, la), if lb + 1 < lines { ls(d, lb + 1) } else { total }),
        };
        let linewise = kind == Kind::Line;
        let was_visual = self.visual();
        self.mode = Mode::Normal;
        match op {
            'y' => {
                self.yank(d, s, e, linewise);
                let c = if linewise { if was_visual { first_nb(d, la) } else { d.pos(la, d.line_col(p).1) } } else { s };
                d.caret = clamp_normal(d, c);
                d.anchor = d.caret;
            }
            'd' => {
                self.yank(d, s, e, linewise);
                if linewise {
                    let s = if e == total && s > 0 && !d.rope.slice(s..e).to_string().ends_with('\n') { s - 1 } else { s };
                    edit(d, s, e, "", |d| first_nb(d, la.min(d.line_count() - 1)));
                } else {
                    edit(d, s, e, "", |d| clamp_normal(d, s));
                }
            }
            'c' => {
                if linewise {
                    let (cs, ce) = (ls(d, la), le(d, lb));
                    self.yank(d, s, e, true);
                    let ind = indent_of(d, la);
                    let k = ind.chars().count();
                    self.begin_change(d);
                    replace(d, cs, ce, &ind, |_| cs + k);
                } else {
                    self.yank(d, s, e, false);
                    self.begin_change(d);
                    replace(d, s, e, "", |_| s);
                }
            }
            '>' | '<' => {
                let lb = if kind == Kind::Excl && lb > la && b == ls(d, lb) { lb - 1 } else { lb };
                let unit = d.indent.clone();
                let w = unit.chars().count().max(1);
                let mut edits = Vec::new();
                for l in la..=lb {
                    let st = ls(d, l);
                    if op == '>' {
                        if le(d, l) > st {
                            edits.push((st, st, unit.clone()));
                        }
                    } else {
                        let t = d.line_text(l);
                        let k = if t.starts_with('\t') { 1 } else { t.chars().take(w).take_while(|c| *c == ' ').count() };
                        if k > 0 {
                            edits.push((st, st + k, String::new()));
                        }
                    }
                }
                let before = (d.caret, d.anchor);
                let extra = d.extra.clone();
                let mark = d.begin_group();
                d.replace_ranges(&edits);
                let c = first_nb(d, la);
                d.caret = c;
                d.anchor = c;
                d.end_group(mark, before, extra);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds keys: `\x1b` Esc, `\r` Enter, `\x08` Backspace, `\x12` Ctrl+R; Insert-mode chars are typed.
    fn keys(v: &mut Vim, d: &mut Document, s: &str) -> Effect {
        let mut last = Effect::None;
        for c in s.chars() {
            let k = match c {
                '\x1b' => Key::Esc,
                '\r' => Key::Enter,
                '\x08' => Key::Back,
                '\x12' => Key::Redo,
                c => Key::Char(c),
            };
            if v.mode == Mode::Insert && k != Key::Esc {
                if c == '\r' { d.insert("\n", EditKind::Other) } else { d.insert(&c.to_string(), EditKind::Typing) }
                continue;
            }
            last = v.feed(d, k);
        }
        last
    }

    fn setup(text: &str) -> (Vim, Document) {
        (Vim::default(), Document::from_text(None, text))
    }

    fn text(d: &Document) -> String {
        d.rope.to_string()
    }

    fn lc(d: &Document) -> (usize, usize) {
        d.line_col(d.caret)
    }

    #[test]
    fn vim_motions() {
        let (mut v, mut d) = setup("foo bar.baz qux\n  second line\nthird\n");
        keys(&mut v, &mut d, "w");
        assert_eq!(lc(&d), (0, 4));
        keys(&mut v, &mut d, "w");
        assert_eq!(lc(&d), (0, 7));
        keys(&mut v, &mut d, "e");
        assert_eq!(lc(&d), (0, 10));
        keys(&mut v, &mut d, "b");
        assert_eq!(lc(&d), (0, 8));
        keys(&mut v, &mut d, "$");
        assert_eq!(lc(&d), (0, 14));
        keys(&mut v, &mut d, "0");
        assert_eq!(lc(&d), (0, 0));
        keys(&mut v, &mut d, "j^");
        assert_eq!(lc(&d), (1, 2));
        keys(&mut v, &mut d, "ll");
        assert_eq!(lc(&d), (1, 4));
        keys(&mut v, &mut d, "hk");
        assert_eq!(lc(&d), (0, 3));
        keys(&mut v, &mut d, "G");
        assert_eq!(lc(&d).0, 3);
        keys(&mut v, &mut d, "gg");
        assert_eq!(lc(&d), (0, 0));
        keys(&mut v, &mut d, "3G");
        assert_eq!(lc(&d), (2, 0));
        keys(&mut v, &mut d, "2k");
        assert_eq!(lc(&d), (0, 0));
        keys(&mut v, &mut d, "2w");
        assert_eq!(lc(&d), (0, 7));
        keys(&mut v, &mut d, "fq");
        assert_eq!(lc(&d), (0, 12));
        keys(&mut v, &mut d, "Fb");
        assert_eq!(lc(&d), (0, 8));
        // l never rests on the line break.
        keys(&mut v, &mut d, "50l");
        assert_eq!(lc(&d), (0, 14));
    }

    #[test]
    fn vim_delete_yank_put_counts() {
        let (mut v, mut d) = setup("one\ntwo\nthree\nfour\n");
        keys(&mut v, &mut d, "dd");
        assert_eq!(text(&d), "two\nthree\nfour\n");
        keys(&mut v, &mut d, "p");
        assert_eq!(text(&d), "two\none\nthree\nfour\n");
        assert_eq!(lc(&d), (1, 0));
        keys(&mut v, &mut d, "2dd");
        assert_eq!(text(&d), "two\nfour\n");
        keys(&mut v, &mut d, "ggyyP");
        assert_eq!(text(&d), "two\ntwo\nfour\n");
        keys(&mut v, &mut d, "Gkdd");
        assert_eq!(text(&d), "two\ntwo\n");
        // Charwise: x, dw, d$, p.
        let (mut v, mut d) = setup("hello big world");
        keys(&mut v, &mut d, "x");
        assert_eq!(text(&d), "ello big world");
        keys(&mut v, &mut d, "dw");
        assert_eq!(text(&d), "big world");
        keys(&mut v, &mut d, "wD");
        assert_eq!(text(&d), "big ");
        keys(&mut v, &mut d, "0P");
        assert_eq!(text(&d), "worldbig ");
        keys(&mut v, &mut d, "03x");
        assert_eq!(text(&d), "ldbig ");
        keys(&mut v, &mut d, "ywP");
        assert_eq!(text(&d), "ldbig ldbig ");
        // dw on the last word keeps the line break; dd on the last line.
        let (mut v, mut d) = setup("a b\nc");
        keys(&mut v, &mut d, "wdw");
        assert_eq!(text(&d), "a \nc");
        keys(&mut v, &mut d, "jdd");
        assert_eq!(text(&d), "a ");
        assert_eq!(v.reg, "c\n");
    }

    #[test]
    fn vim_change_insert_undo_redo() {
        let (mut v, mut d) = setup("foo bar\nbaz\n");
        keys(&mut v, &mut d, "cwqux\x1b");
        assert_eq!(text(&d), "qux bar\nbaz\n");
        assert_eq!(v.mode, Mode::Normal);
        assert_eq!(lc(&d), (0, 2));
        keys(&mut v, &mut d, "u");
        assert_eq!(text(&d), "foo bar\nbaz\n");
        keys(&mut v, &mut d, "\x12");
        assert_eq!(text(&d), "qux bar\nbaz\n");
        keys(&mut v, &mut d, "A!\x1b");
        assert_eq!(text(&d), "qux bar!\nbaz\n");
        keys(&mut v, &mut d, "onew\x1b");
        assert_eq!(text(&d), "qux bar!\nnew\nbaz\n");
        keys(&mut v, &mut d, "ggOtop\x1b");
        assert_eq!(text(&d), "top\nqux bar!\nnew\nbaz\n");
        keys(&mut v, &mut d, "j0C-\x1b");
        assert_eq!(text(&d), "top\n-\nnew\nbaz\n");
        keys(&mut v, &mut d, "jI>\x1b");
        assert_eq!(text(&d), "top\n-\n>new\nbaz\n");
        keys(&mut v, &mut d, "ccX\x1b");
        assert_eq!(text(&d), "top\n-\nX\nbaz\n");
        keys(&mut v, &mut d, "ggJ");
        assert_eq!(text(&d), "top -\nX\nbaz\n");
        keys(&mut v, &mut d, ">>");
        assert_eq!(d.line_text(0), format!("{}top -", d.indent));
        keys(&mut v, &mut d, "<<");
        assert_eq!(d.line_text(0), "top -");
        keys(&mut v, &mut d, "rZ");
        assert_eq!(d.line_text(0), "Zop -");
    }

    #[test]
    fn vim_visual() {
        let (mut v, mut d) = setup("abcdef\nghi\njkl\n");
        keys(&mut v, &mut d, "lvll");
        assert_eq!(v.mode, Mode::Visual);
        assert_eq!(d.selected_text(), "bcd");
        keys(&mut v, &mut d, "d");
        assert_eq!(text(&d), "aef\nghi\njkl\n");
        assert_eq!(v.mode, Mode::Normal);
        keys(&mut v, &mut d, "Vjy");
        assert_eq!(v.reg, "aef\nghi\n");
        assert!(v.reg_line);
        keys(&mut v, &mut d, "jVd");
        assert_eq!(text(&d), "aef\njkl\n");
        keys(&mut v, &mut d, "ve\x1b");
        assert_eq!(v.mode, Mode::Normal);
        assert!(!d.has_selection());
        keys(&mut v, &mut d, "0vlx");
        assert_eq!(text(&d), "aef\nl\n");
        keys(&mut v, &mut d, "ggVj>");
        assert_eq!(d.line_text(1), format!("{}l", d.indent));
        keys(&mut v, &mut d, "vecz\x1b");
        assert_eq!(d.line_text(0).trim(), "z");
    }

    #[test]
    fn vim_command_line_and_search() {
        let (mut v, mut d) = setup("alpha\nbeta\ngamma beta\ndelta\n");
        keys(&mut v, &mut d, ":3\r");
        assert_eq!(lc(&d), (2, 0));
        keys(&mut v, &mut d, ":1\r");
        assert_eq!(lc(&d), (0, 0));
        keys(&mut v, &mut d, "/beta\r");
        assert_eq!(lc(&d), (1, 0));
        keys(&mut v, &mut d, "n");
        assert_eq!(lc(&d), (2, 6));
        keys(&mut v, &mut d, "n");
        assert_eq!(lc(&d), (1, 0));
        keys(&mut v, &mut d, "N");
        assert_eq!(lc(&d), (2, 6));
        assert!(matches!(keys(&mut v, &mut d, "/zzz\r"), Effect::Msg(_)));
        assert_eq!(keys(&mut v, &mut d, ":w\r"), Effect::Save);
        assert_eq!(keys(&mut v, &mut d, ":q\r"), Effect::Quit);
        assert_eq!(keys(&mut v, &mut d, ":wq\r"), Effect::SaveQuit);
        // Backspace edits the command line; Esc cancels it and pending operators.
        keys(&mut v, &mut d, ":12\x08\r");
        assert_eq!(lc(&d), (0, 0));
        keys(&mut v, &mut d, ":2\x1b");
        assert_eq!(lc(&d), (0, 0));
        keys(&mut v, &mut d, "d\x1bj");
        assert_eq!(text(&d), "alpha\nbeta\ngamma beta\ndelta\n");
        assert_eq!(lc(&d), (1, 0));
    }
}
