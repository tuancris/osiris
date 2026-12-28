//! The terminal's screen: applies the shell's output (VT sequences) to a grid of cells with
//! scrollback, an alternate screen, scroll regions, colours, wide characters and links.

use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;

/// Lines kept above the screen (xterm's setting in the reference).
pub const SCROLLBACK: usize = 10_000;

/// Colours: 0 is the theme's own, `INDEX | n` one of the 256 palette colours, `RGB | rrggbb` exact.
pub const INDEX: u32 = 1 << 24;
pub const RGB: u32 = 2 << 24;

pub mod style {
    pub const BOLD: u16 = 1;
    pub const DIM: u16 = 2;
    pub const ITALIC: u16 = 4;
    pub const UNDERLINE: u16 = 8;
    pub const INVERSE: u16 = 16;
    pub const HIDDEN: u16 = 32;
    pub const STRIKE: u16 = 64;
    /// Takes two columns; the next cell is its [`SPACER`].
    pub const WIDE: u16 = 128;
    pub const SPACER: u16 = 256;
}
use style::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    pub c: char,
    pub fg: u32,
    pub bg: u32,
    pub style: u16,
    /// 1-based index into [`Screen::urls`] (OSC 8 hyperlinks); 0 = none.
    pub link: u16,
}
impl Default for Cell {
    fn default() -> Self {
        Cell { c: ' ', fg: 0, bg: 0, style: 0, link: 0 }
    }
}

/// A line of the grid. Cells past the end are blank, so short lines take little memory.
#[derive(Clone, Default, Debug)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// Continues the line above, which was longer than the screen.
    pub wrapped: bool,
    /// Combining marks and joined emoji by column.
    pub marks: Option<Box<Vec<(u16, String)>>>,
}
impl Row {
    fn blank(bg: u32, cols: usize) -> Self {
        Row { cells: if bg == 0 { Vec::new() } else { vec![Cell { bg, ..Default::default() }; cols] }, ..Default::default() }
    }
    fn is_blank(&self) -> bool {
        self.cells.iter().all(|c| c.c == ' ' && c.bg == 0 && c.style == 0)
    }
    fn set(&mut self, x: usize, cell: Cell) {
        if self.cells.len() <= x {
            self.cells.resize(x + 1, Cell::default());
        }
        self.cells[x] = cell;
        if let Some(m) = &mut self.marks {
            m.retain(|(c, _)| *c as usize != x);
        }
    }
    /// Blanks columns `a..b`; a wide character cut in half goes as a whole.
    fn erase(&mut self, a: usize, b: usize, bg: u32) {
        let n = self.cells.len();
        let a = if a > 0 && self.cells.get(a).is_some_and(|c| c.style & SPACER != 0) { a - 1 } else { a };
        let b = if b < n && self.cells[b].style & SPACER != 0 { b + 1 } else { b };
        if let Some(m) = &mut self.marks {
            m.retain(|(c, _)| !(a..b).contains(&(*c as usize)));
        }
        if bg == 0 && b >= n {
            self.cells.truncate(a);
            return;
        }
        if n < b {
            self.cells.resize(b, Cell::default());
        }
        for c in &mut self.cells[a..b] {
            *c = Cell { bg, ..Default::default() };
        }
    }
    fn mark(&self, x: usize) -> Option<&str> {
        self.marks.as_ref()?.iter().find(|(c, _)| *c as usize == x).map(|(_, s)| s.as_str())
    }
    /// The text of columns `a..b` with combining marks.
    pub fn text(&self, a: usize, b: usize) -> String {
        let mut s = String::new();
        for x in a..b.min(self.cells.len()) {
            let c = &self.cells[x];
            if c.style & SPACER == 0 {
                s.push(c.c);
                if let Some(m) = self.mark(x) {
                    s.push_str(m)
                }
            }
        }
        s
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct Pen {
    fg: u32,
    bg: u32,
    style: u16,
    link: u16,
}

#[derive(Clone, Copy, Default, Debug)]
struct Saved {
    x: usize,
    y: usize,
    pen: Pen,
    graphics: [bool; 2],
    shift: usize,
    origin: bool,
}

/// The main or the alternate screen: the last `rows` lines are on screen, the rest is scrollback.
#[derive(Default, Debug)]
struct Buffer {
    lines: VecDeque<Row>,
    x: usize,
    y: usize,
    top: usize,
    bottom: usize,
    saved: Saved,
}

/// A position: line number since the terminal started, and column.
pub type Pos = (u64, usize);

pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    main: Buffer,
    alt: Option<Buffer>,
    pen: Pen,
    graphics: [bool; 2],
    shift: usize,
    origin: bool,
    insert: bool,
    no_wrap: bool,
    newline: bool,
    last: char,
    /// Lines dropped from the front of the scrollback, so that positions stay valid.
    pub dropped: u64,
    /// Changes with everything that is drawn or searched.
    pub rev: u64,
    pub closed: bool,
    pub exit: Option<i32>,
    /// Anything was printed yet.
    pub started: bool,
    /// Answers to the program's queries, to be written back to it.
    pub reply: String,
    pub cursor_hidden: bool,
    /// DECSCUSR: 0 = the user's setting, 1/2 block, 3/4 underline, 5/6 bar.
    pub cursor_shape: u8,
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub bracketed_paste: bool,
    /// 0, 9, 1000, 1002 or 1003.
    pub mouse: u16,
    pub mouse_sgr: bool,
    pub focus_events: bool,
    pub title: Option<String>,
    /// The shell's directory, when it reports one.
    pub cwd: Option<String>,
    /// Shell integration: a command is running / its last exit status.
    pub running: bool,
    pub finished: Option<i32>,
    began: Option<std::time::Instant>,
    /// How long the last command ran.
    pub took: std::time::Duration,
    pub bell: bool,
    /// Text a program asked to put on the clipboard (OSC 52).
    pub clipboard: Option<String>,
    pub urls: Vec<String>,
    /// Default foreground and background (`0xrrggbbaa`), reported to programs that ask.
    pub theme: (u32, u32),
}

impl Default for Screen {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let (cols, rows) = (cols.max(2), rows.max(1));
        Screen {
            cols,
            rows,
            main: Self::buffer(rows),
            alt: None,
            pen: Pen::default(),
            graphics: [false; 2],
            shift: 0,
            origin: false,
            insert: false,
            no_wrap: false,
            newline: false,
            last: ' ',
            dropped: 0,
            rev: 0,
            closed: false,
            exit: None,
            started: false,
            reply: String::new(),
            cursor_hidden: false,
            cursor_shape: 0,
            app_cursor: false,
            app_keypad: false,
            bracketed_paste: false,
            mouse: 0,
            mouse_sgr: false,
            focus_events: false,
            title: None,
            cwd: None,
            running: false,
            finished: None,
            began: None,
            took: Default::default(),
            bell: false,
            clipboard: None,
            urls: Vec::new(),
            theme: (0xccccccff, 0x1e1f22ff),
        }
    }
    fn buffer(rows: usize) -> Buffer {
        Buffer { lines: (0..rows).map(|_| Row::default()).collect(), bottom: rows - 1, ..Default::default() }
    }
    /// Applies output of the shell.
    pub fn feed(&mut self, parser: &mut vte::Parser, bytes: &[u8]) {
        parser.advance(self, bytes);
        self.rev = self.rev.wrapping_add(1);
    }
    pub fn is_alt(&self) -> bool {
        self.alt.is_some()
    }
    fn b(&self) -> &Buffer {
        self.alt.as_ref().unwrap_or(&self.main)
    }
    fn bm(&mut self) -> &mut Buffer {
        self.alt.as_mut().unwrap_or(&mut self.main)
    }
    pub fn lines(&self) -> &VecDeque<Row> {
        &self.b().lines
    }
    /// Index of the first line on screen; those before it are scrollback.
    pub fn base(&self) -> usize {
        self.b().lines.len().saturating_sub(self.rows)
    }
    /// Line index and column of the cursor.
    pub fn cursor(&self) -> (usize, usize) {
        (self.base() + self.b().y, self.b().x.min(self.cols - 1))
    }
    /// Lines up to the last one with text (or the cursor).
    pub fn used(&self) -> usize {
        let b = self.b();
        let cursor = self.base() + b.y + 1;
        let last = (cursor..b.lines.len()).rev().find(|&i| !b.lines[i].is_blank());
        last.map_or(cursor, |i| i + 1)
    }
    fn row(&mut self) -> &mut Row {
        let y = self.base() + self.b().y;
        &mut self.bm().lines[y]
    }
    fn blank(&self) -> Row {
        Row::blank(self.pen.bg, self.cols)
    }

    // ---------------------------------------------------------------- moving lines

    fn scroll_up(&mut self, n: usize) {
        let (top, bottom, alt) = (self.b().top, self.b().bottom, self.alt.is_some());
        for _ in 0..n.min(if top == 0 && !alt { usize::MAX } else { bottom + 1 - top }).min(self.rows) {
            let blank = self.blank();
            let base = self.base();
            if top == 0 && !alt {
                let gone = &mut self.main.lines[base];
                if gone.cells.capacity() > gone.cells.len() * 2 {
                    gone.cells.shrink_to_fit();
                }
                // The first line joins the scrollback; the rest of the region moves up.
                self.main.lines.insert(base + bottom + 1, blank);
                if self.main.lines.len() > self.rows + SCROLLBACK {
                    self.main.lines.pop_front();
                    self.dropped += 1;
                }
            } else {
                let b = self.bm();
                b.lines.remove(base + top);
                b.lines.insert(base + bottom, blank);
            }
        }
    }
    fn scroll_down(&mut self, n: usize) {
        let (top, bottom) = (self.b().top, self.b().bottom);
        self.insert_lines(top, bottom, n)
    }
    fn insert_lines(&mut self, at: usize, bottom: usize, n: usize) {
        let base = self.base();
        for _ in 0..n.min(bottom + 1 - at) {
            let blank = self.blank();
            let b = self.bm();
            b.lines.remove(base + bottom);
            b.lines.insert(base + at, blank);
        }
    }
    fn delete_lines(&mut self, at: usize, bottom: usize, n: usize) {
        let base = self.base();
        for _ in 0..n.min(bottom + 1 - at) {
            let blank = self.blank();
            let b = self.bm();
            b.lines.remove(base + at);
            b.lines.insert(base + bottom, blank);
        }
    }
    fn line_feed(&mut self) {
        let last = self.rows - 1;
        let b = self.bm();
        if b.y == b.bottom {
            self.scroll_up(1)
        } else if b.y < last {
            b.y += 1
        }
    }
    fn go(&mut self, x: usize, y: usize) {
        let (cols, rows, origin) = (self.cols, self.rows, self.origin);
        let b = self.bm();
        b.x = x.min(cols - 1);
        b.y = if origin { (b.top + y).min(b.bottom) } else { y.min(rows - 1) };
    }
    fn erase(&mut self, y: usize, a: usize, b: usize) {
        let (bg, cols, base) = (self.pen.bg, self.cols, self.base());
        let buf = self.bm();
        let Some(row) = buf.lines.get_mut(base + y) else { return };
        row.erase(a, b, bg);
        if a == 0 {
            row.wrapped = false
        }
        if a < cols && b >= cols && let Some(next) = buf.lines.get_mut(base + y + 1) {
            next.wrapped = false
        }
    }
    pub fn clear_scrollback(&mut self) {
        let base = self.main.lines.len().saturating_sub(self.rows);
        self.main.lines.drain(..base);
        self.dropped += base as u64;
        self.rev = self.rev.wrapping_add(1);
    }
    /// "Clear Buffer": keeps only the line with the cursor, now at the top.
    pub fn clear(&mut self) {
        if self.alt.is_some() {
            return;
        }
        self.clear_scrollback();
        let y = self.main.y;
        for _ in 0..y {
            self.main.lines.pop_front();
            self.main.lines.push_back(Row::default());
        }
        self.dropped += y as u64;
        self.main.y = 0;
    }
    fn alternate(&mut self, on: bool, save: bool) {
        if on == self.alt.is_some() {
            return;
        }
        if on {
            if save {
                self.save()
            }
            let mut b = Self::buffer(self.rows);
            (b.x, b.y) = (self.main.x, self.main.y);
            self.alt = Some(b);
        } else {
            self.alt = None;
            if save {
                // The inactive main cursor followed resize/reflow, unlike the saved coordinates.
                let pos = (self.main.x, self.main.y);
                self.restore();
                (self.main.x, self.main.y) = pos;
            }
        }
    }
    fn save(&mut self) {
        let (pen, graphics, shift, origin) = (self.pen, self.graphics, self.shift, self.origin);
        let b = self.bm();
        b.saved = Saved { x: b.x, y: b.y, pen, graphics, shift, origin };
    }
    fn restore(&mut self) {
        let s = self.b().saved;
        (self.pen, self.graphics, self.shift, self.origin) = (s.pen, s.graphics, s.shift, s.origin);
        let (cols, rows) = (self.cols, self.rows);
        let b = self.bm();
        (b.x, b.y) = (s.x.min(cols - 1), s.y.min(rows - 1));
    }
    fn reset(&mut self) {
        let mut n = Screen::new(self.cols, self.rows);
        n.dropped = self.dropped + self.main.lines.len() as u64;
        n.rev = self.rev;
        n.started = self.started;
        n.cwd = self.cwd.take();
        n.theme = self.theme;
        n.reply = std::mem::take(&mut self.reply);
        *self = n;
    }

    // ---------------------------------------------------------------- resizing

    /// Gives the screen a new size, re-wrapping long lines (never on the alternate screen, whose
    /// program repaints it).
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        let old = (self.cols, self.rows);
        self.rev = self.rev.wrapping_add(1);
        (self.cols, self.rows) = (cols, rows);
        if let Some(b) = &mut self.alt {
            b.lines.resize(rows, Row::default());
            for l in &mut b.lines {
                l.erase(cols, l.cells.len().max(cols), 0);
            }
            (b.x, b.y, b.top, b.bottom) = (b.x.min(cols - 1), b.y.min(rows - 1), 0, rows - 1);
        }
        let b = &mut self.main;
        let mut base = b.lines.len() - old.1;
        for _ in rows..old.1 {
            if b.lines.len() > base + b.y + 1 {
                b.lines.pop_back(); // blank rows below the prompt go first
            } else {
                base += 1;
                b.y -= 1;
            }
        }
        for _ in old.1..rows {
            // ConPTY keeps what left its screen in the scrollback; elsewhere it comes back.
            if cfg!(windows) || base == 0 {
                b.lines.push_back(Row::default());
            } else {
                base -= 1;
                b.y += 1;
            }
        }
        if cols != old.0 {
            let cursor = (base + b.y, b.x);
            let was_top = base == 0;
            let (lines, (cy, cx)) = reflow(std::mem::take(&mut b.lines), cols, cursor);
            b.lines = lines;
            while (was_top || b.lines.len() - cy > rows) && b.lines.len() > rows && b.lines.len() > cy + 1 && b.lines.back().is_some_and(Row::is_blank) {
                b.lines.pop_back();
            }
            while b.lines.len() < rows {
                b.lines.push_back(Row::default());
            }
            // The cursor always stays on screen.
            while b.lines.len() - rows > cy {
                b.lines.pop_back();
            }
            (b.y, b.x) = (cy - (b.lines.len() - rows), cx.min(cols));
            while b.lines.len() > rows + SCROLLBACK {
                b.lines.pop_front();
                self.dropped += 1;
            }
        }
        let b = &mut self.main;
        (b.top, b.bottom) = (0, rows - 1);
        (b.saved.x, b.saved.y) = (b.saved.x.min(cols - 1), b.saved.y.min(rows - 1));
    }

    // ---------------------------------------------------------------- text

    /// First and one past the last row of the (wrapped) line that row `i` belongs to.
    pub fn line_of(&self, i: usize) -> (usize, usize) {
        let l = self.lines();
        let (mut a, mut b) = (i, i + 1);
        while a > 0 && l.get(a).is_some_and(|r| r.wrapped) {
            a -= 1
        }
        while l.get(b).is_some_and(|r| r.wrapped) {
            b += 1
        }
        (a, b)
    }
    /// Text of rows `a..b` as one line, and the (row, column) of each of its characters.
    pub fn joined(&self, a: usize, b: usize) -> (String, Vec<(usize, usize)>) {
        let (mut s, mut at) = (String::new(), Vec::new());
        for i in a..b {
            let row = &self.lines()[i];
            for (x, c) in row.cells.iter().enumerate() {
                if c.style & SPACER == 0 {
                    s.push(c.c);
                    at.push((i, x));
                }
            }
        }
        (s, at)
    }
    /// Selected text between two positions; wrapped lines come out whole.
    pub fn text(&self, from: Pos, to: Pos) -> String {
        let lines = self.lines();
        let (a, b) = (from.min(to), from.max(to));
        let first = a.0.saturating_sub(self.dropped) as usize;
        let last = (b.0.saturating_sub(self.dropped) as usize).min(lines.len().saturating_sub(1));
        let mut out = String::new();
        for i in first..=last {
            let from = if i as u64 + self.dropped == a.0 { a.1 } else { 0 };
            let to = if i as u64 + self.dropped == b.0 { b.1 } else { self.cols };
            let mut s = lines[i].text(from, to);
            let goes_on = lines.get(i + 1).is_some_and(|r| r.wrapped);
            if !goes_on && (i < last || to >= self.cols || lines[i].cells.len() <= to) {
                s.truncate(s.trim_end_matches(' ').len());
            }
            out += &s;
            if i < last && !goes_on {
                out.push('\n')
            }
        }
        out
    }
    #[cfg(test)]
    pub fn dump(&self) -> String {
        self.lines().iter().map(|l| l.text(0, self.cols)).collect::<Vec<_>>().join("\n")
    }

    fn sgr(&mut self, params: &vte::Params) {
        let p: Vec<&[u16]> = params.iter().collect();
        if p.is_empty() {
            self.pen = Pen { link: self.pen.link, ..Default::default() };
        }
        let mut i = 0;
        while i < p.len() {
            let v = p[i];
            let pen = &mut self.pen;
            match v[0] {
                0 => *pen = Pen { link: pen.link, ..Default::default() },
                1 => pen.style |= BOLD,
                2 => pen.style |= DIM,
                3 => pen.style |= ITALIC,
                4 if v.get(1) == Some(&0) => pen.style &= !UNDERLINE,
                4 | 21 => pen.style |= UNDERLINE,
                7 => pen.style |= INVERSE,
                8 => pen.style |= HIDDEN,
                9 => pen.style |= STRIKE,
                22 => pen.style &= !(BOLD | DIM),
                23 => pen.style &= !ITALIC,
                24 => pen.style &= !UNDERLINE,
                27 => pen.style &= !INVERSE,
                28 => pen.style &= !HIDDEN,
                29 => pen.style &= !STRIKE,
                n @ 30..=37 => pen.fg = INDEX | (n as u32 - 30),
                n @ 90..=97 => pen.fg = INDEX | (n as u32 - 82),
                39 => pen.fg = 0,
                n @ 40..=47 => pen.bg = INDEX | (n as u32 - 40),
                n @ 100..=107 => pen.bg = INDEX | (n as u32 - 92),
                49 => pen.bg = 0,
                n @ (38 | 48 | 58) => {
                    // `38;5;n`, `38;2;r;g;b` or with colons (then perhaps an empty colour space).
                    let sub: Vec<u16> = if v.len() > 1 {
                        v[1..].to_vec()
                    } else {
                        let kind = p.get(i + 1).map_or(0, |v| v[0]);
                        let len = match kind { 5 => 2, 2 => 4, _ => 0 };
                        let s = p.iter().skip(i + 1).take(len).map(|v| v[0]).collect();
                        i += len;
                        s
                    };
                    let color = match sub[..] {
                        [5, n, ..] => Some(INDEX | (n as u32 & 255)),
                        [2, _, r, g, b] | [2, r, g, b] | [2, _, r, g, b, _] => {
                            Some(RGB | (r.min(255) as u32) << 16 | (g.min(255) as u32) << 8 | b.min(255) as u32)
                        }
                        _ => None,
                    };
                    match (n, color) {
                        (38, Some(c)) => self.pen.fg = c,
                        (48, Some(c)) => self.pen.bg = c,
                        _ => {}
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn mode(&mut self, n: u16, on: bool) {
        match n {
            1 => self.app_cursor = on,
            6 => {
                self.origin = on;
                self.go(0, 0)
            }
            7 => self.no_wrap = !on,
            25 => self.cursor_hidden = !on,
            9 | 1000 | 1002 | 1003 => self.mouse = if on { n } else { 0 },
            1004 => self.focus_events = on,
            1006 => self.mouse_sgr = on,
            47 | 1047 => self.alternate(on, false),
            1048 => if on { self.save() } else { self.restore() },
            1049 => self.alternate(on, true),
            2004 => self.bracketed_paste = on,
            _ => {}
        }
    }
    fn mode_state(&self, n: u16) -> u8 {
        let on = match n {
            1 => self.app_cursor,
            6 => self.origin,
            7 => !self.no_wrap,
            25 => !self.cursor_hidden,
            9 | 1000 | 1002 | 1003 => self.mouse == n,
            1004 => self.focus_events,
            1006 => self.mouse_sgr,
            47 | 1047 | 1049 => self.alt.is_some(),
            2004 => self.bracketed_paste,
            _ => return 0,
        };
        if on { 1 } else { 2 }
    }
}

/// Re-wraps the lines at `cols`, and says where the cursor went.
fn reflow(lines: VecDeque<Row>, cols: usize, cursor: (usize, usize)) -> (VecDeque<Row>, (usize, usize)) {
    let mut out: VecDeque<Row> = VecDeque::with_capacity(lines.len());
    let mut at = cursor;
    let mut lines = lines.into_iter().enumerate().peekable();
    while let Some((i, first)) = lines.next() {
        let start = out.len();
        let mut offset = (i == cursor.0).then_some(cursor.1);
        if first.cells.len() <= cols && lines.peek().is_none_or(|(_, n)| !n.wrapped) {
            if let Some(x) = offset {
                at = (start, x);
            }
            out.push_back(first);
            continue;
        }
        let mut whole = first;
        while let Some((j, next)) = lines.next_if(|(_, n)| n.wrapped) {
            let n = whole.cells.len();
            if j == cursor.0 {
                offset = Some(n + cursor.1);
            }
            if let Some(m) = next.marks {
                whole.marks.get_or_insert_default().extend(m.into_iter().map(|(x, s)| (x.saturating_add(n as u16), s)));
            }
            whole.cells.extend(next.cells);
        }
        let total = whole.cells.len();
        let mut from = 0;
        loop {
            let mut to = (from + cols).min(total);
            if to < total && whole.cells[to].style & SPACER != 0 && to > from + 1 {
                to -= 1; // a wide character doesn't fit in the last column
            }
            let marks: Vec<_> = whole.marks.iter().flat_map(|m| m.iter()).filter(|(x, _)| (from..to).contains(&(*x as usize))).map(|(x, s)| (x - from as u16, s.clone())).collect();
            if let Some(x) = offset && x >= from && (x < to || to == total) {
                at = (out.len(), x - from);
            }
            out.push_back(Row { cells: whole.cells[from..to].to_vec(), wrapped: from > 0 || whole.wrapped, marks: (!marks.is_empty()).then(|| Box::new(marks)) });
            from = to;
            if from >= total {
                break;
            }
        }
    }
    // A cursor beyond the text of its line may need rows of its own.
    if at.1 > cols {
        at.1 = cols;
    }
    (out, at)
}

/// The DEC line-drawing set (`ESC ( 0`).
fn graphic(c: char) -> char {
    const G: &str = "◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·";
    match c {
        '`'..='~' => G.chars().nth(c as usize - '`' as usize).unwrap_or(c),
        _ => c,
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in s.iter().filter(|c| **c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

impl vte::Perform for Screen {
    fn print(&mut self, c: char) {
        self.started = true;
        let c = if self.graphics[self.shift] { graphic(c) } else { c };
        let w = c.width().unwrap_or(0);
        let (cols, wrap) = (self.cols, !self.no_wrap);
        if w == 0 {
            // Joins the character before it.
            let x = self.b().x;
            let row = self.row();
            let Some(mut x) = x.min(row.cells.len()).checked_sub(1) else { return };
            if x > 0 && row.cells[x].style & SPACER != 0 {
                x -= 1
            }
            let m = row.marks.get_or_insert_default();
            match m.iter_mut().find(|(c, _)| *c as usize == x) {
                Some((_, s)) if s.len() < 64 => s.push(c),
                Some(_) => {}
                None => m.push((x as u16, c.into())),
            }
            return;
        }
        if self.b().x + w > cols {
            if wrap {
                self.line_feed();
                self.bm().x = 0;
                self.row().wrapped = true;
            } else {
                self.bm().x = cols - w;
            }
        }
        let (x, pen, insert) = (self.b().x, self.pen, self.insert);
        let row = self.row();
        if insert && x < row.cells.len() {
            for _ in 0..w {
                row.cells.insert(x, Cell::default());
            }
            row.cells.truncate(cols);
        }
        // Overwriting half of a wide character removes the other half.
        if row.cells.get(x).is_some_and(|c| c.style & SPACER != 0) && x > 0 {
            row.cells[x - 1].c = ' ';
            row.cells[x - 1].style &= !WIDE;
        }
        if let Some(n) = row.cells.get_mut(x + w) && n.style & SPACER != 0 {
            *n = Cell::default();
        }
        let cell = Cell { c, fg: pen.fg, bg: pen.bg, style: pen.style | if w == 2 { WIDE } else { 0 }, link: pen.link };
        row.set(x, cell);
        if w == 2 {
            row.set(x + 1, Cell { c: ' ', style: pen.style | SPACER, ..cell });
        }
        self.bm().x = x + w;
        self.last = c;
    }
    fn execute(&mut self, b: u8) {
        let cols = self.cols;
        match b {
            7 => self.bell = true,
            8 => {
                let b = self.bm();
                b.x = b.x.min(cols - 1).saturating_sub(1)
            }
            9 => {
                let b = self.bm();
                b.x = ((b.x / 8 + 1) * 8).min(cols - 1)
            }
            10..=12 => {
                self.line_feed();
                if self.newline {
                    self.bm().x = 0
                }
            }
            13 => self.bm().x = 0,
            14 => self.shift = 1,
            15 => self.shift = 0,
            _ => {}
        }
        self.started |= matches!(b, 10);
    }
    fn esc_dispatch(&mut self, inter: &[u8], _ignore: bool, b: u8) {
        match (inter, b) {
            ([b'('], b) => self.graphics[0] = b == b'0',
            ([b')'], b) => self.graphics[1] = b == b'0',
            ([], b'7') => self.save(),
            ([], b'8') => self.restore(),
            ([], b'D') => self.line_feed(),
            ([], b'E') => {
                self.line_feed();
                self.bm().x = 0
            }
            ([], b'M') => {
                if self.b().y == self.b().top {
                    self.scroll_down(1)
                } else {
                    let b = self.bm();
                    b.y = b.y.saturating_sub(1)
                }
            }
            ([], b'c') => self.reset(),
            ([], b'=') => self.app_keypad = true,
            ([], b'>') => self.app_keypad = false,
            _ => {}
        }
    }
    fn csi_dispatch(&mut self, params: &vte::Params, inter: &[u8], ignore: bool, c: char) {
        use std::fmt::Write;
        if ignore {
            return;
        }
        let arg = |i: usize| params.iter().nth(i).and_then(|p| p.first().copied()).unwrap_or(0) as usize;
        let k = arg(0);
        let n = k.max(1);
        let (cols, rows) = (self.cols, self.rows);
        match (inter, c) {
            ([b'?'], 'h' | 'l') => {
                let all: Vec<u16> = params.iter().map(|p| p[0]).collect();
                all.into_iter().for_each(|m| self.mode(m, c == 'h'));
                return;
            }
            ([b'?'], 'J' | 'K') => {}
            ([b'?', b'$'], 'p') => {
                let _ = write!(self.reply, "\x1b[?{k};{}$y", self.mode_state(k as u16));
                return;
            }
            ([b'>'], 'c') => return self.reply.push_str("\x1b[>0;276;0c"),
            ([b' '], 'q') => {
                self.cursor_shape = k.min(6) as u8;
                return;
            }
            ([b'!'], 'p') => {
                self.pen = Pen::default();
                (self.origin, self.insert, self.no_wrap, self.app_cursor, self.cursor_hidden) = (false, false, false, false, false);
                let b = self.bm();
                (b.top, b.bottom) = (0, rows - 1);
                return;
            }
            ([], _) => {}
            _ => return,
        }
        let base = self.base();
        let (x, y) = (self.b().x.min(cols - 1), self.b().y);
        let (top, bottom) = (self.b().top, self.b().bottom);
        match c {
            '@' => {
                let blank = Cell { bg: self.pen.bg, ..Default::default() };
                let row = self.row();
                if x < row.cells.len() {
                    row.cells.splice(x..x, std::iter::repeat_n(blank, n.min(cols - x)));
                    row.cells.truncate(cols);
                }
            }
            'A' => self.bm().y = y.saturating_sub(n).max(if y >= top { top } else { 0 }),
            'B' | 'e' => self.bm().y = (y + n).min(if y <= bottom { bottom } else { rows - 1 }),
            'C' | 'a' => self.bm().x = (x + n).min(cols - 1),
            'D' => self.bm().x = x.saturating_sub(n),
            'E' => (self.bm().x, self.bm().y) = (0, (y + n).min(rows - 1)),
            'F' => (self.bm().x, self.bm().y) = (0, y.saturating_sub(n)),
            'G' | '`' => self.bm().x = n.min(cols) - 1,
            'd' => self.go(x, n - 1),
            'H' | 'f' => self.go(arg(1).max(1) - 1, n - 1),
            'I' => self.bm().x = ((x / 8 + n) * 8).min(cols - 1),
            'Z' => self.bm().x = (x.div_ceil(8)).saturating_sub(n) * 8,
            'J' => match k {
                0 => {
                    if self.b().x < cols { self.erase(y, x, cols) }
                    (y + 1..rows).for_each(|i| self.erase(i, 0, cols))
                }
                1 => {
                    (0..y).for_each(|i| self.erase(i, 0, cols));
                    self.erase(y, 0, x + 1)
                }
                2 => (0..rows).for_each(|i| self.erase(i, 0, cols)),
                3 if self.alt.is_none() => self.clear_scrollback(),
                _ => {}
            },
            'K' => match k {
                // With the cursor past the last column nothing is left to erase.
                0 if self.b().x < cols => self.erase(y, x, cols),
                1 => self.erase(y, 0, x + 1),
                2 => self.erase(y, 0, cols),
                _ => {}
            },
            'L' if (top..=bottom).contains(&y) => {
                self.insert_lines(y, bottom, n);
                self.bm().x = 0
            }
            'M' if (top..=bottom).contains(&y) => {
                self.delete_lines(y, bottom, n);
                self.bm().x = 0
            }
            'P' => {
                let bg = self.pen.bg;
                let row = &mut self.bm().lines[base + y];
                let len = row.cells.len();
                if x < len {
                    row.cells.drain(x..(x + n).min(len));
                    if bg != 0 {
                        row.cells.resize(cols, Cell { bg, ..Default::default() });
                    }
                }
            }
            'S' => self.scroll_up(n),
            'T' if params.len() < 5 => self.scroll_down(n),
            'X' => self.erase(y, x, (x + n).min(cols)),
            'b' => (0..n.min(cols * rows)).for_each(|_| vte::Perform::print(self, self.last)),
            'c' if k == 0 => self.reply.push_str("\x1b[?1;2c"),
            'h' | 'l' => match k {
                4 => self.insert = c == 'h',
                20 => self.newline = c == 'h',
                _ => {}
            },
            'm' => self.sgr(params),
            'n' if k == 5 => self.reply.push_str("\x1b[0n"),
            'n' if k == 6 => {
                let row = if self.origin { y - top.min(y) } else { y };
                let _ = write!(self.reply, "\x1b[{};{}R", row + 1, x + 1);
            }
            'r' => {
                let last = if arg(1) == 0 { rows } else { arg(1).min(rows) };
                if n < last {
                    let b = self.bm();
                    (b.top, b.bottom) = (n - 1, last - 1);
                    self.go(0, 0)
                }
            }
            's' => self.save(),
            'u' => self.restore(),
            't' if k == 18 => {
                let _ = write!(self.reply, "\x1b[8;{rows};{cols}t");
            }
            _ => {}
        }
    }
    fn osc_dispatch(&mut self, params: &[&[u8]], bell: bool) {
        use std::fmt::Write;
        let text = |i: usize| params.get(i).map(|p| String::from_utf8_lossy(p).into_owned()).unwrap_or_default();
        // The parser splits at `;`, which titles and URLs may hold.
        let rest = |i: usize| params.get(i..).unwrap_or_default().iter().map(|p| String::from_utf8_lossy(p)).collect::<Vec<_>>().join(";");
        match params.first().copied().unwrap_or_default() {
            b"0" | b"2" => self.title = Some(rest(1).trim().to_owned()).filter(|t| !t.is_empty()),
            b"7" => {
                let url = rest(1);
                if let Some((_, path)) = url.strip_prefix("file://").and_then(|u| u.split_once('/')) {
                    let p = percent_decode(path);
                    let drive = p.as_bytes().get(1) == Some(&b':');
                    self.cwd = Some(if drive { p } else { format!("/{p}") });
                }
            }
            b"8" => {
                let url = rest(2);
                self.pen.link = if url.is_empty() {
                    0
                } else if let Some(i) = self.urls.iter().rposition(|u| *u == url) {
                    i as u16 + 1
                } else if self.urls.len() < 4096 {
                    self.urls.push(url);
                    self.urls.len() as u16
                } else {
                    0
                };
            }
            b"9" if text(1) == "9" => self.cwd = Some(rest(2).trim_matches('"').to_owned()).filter(|p| !p.is_empty()),
            n @ (b"10" | b"11") if text(1) == "?" => {
                let c = if n == b"10" { self.theme.0 } else { self.theme.1 }.to_be_bytes();
                let end = if bell { "\x07" } else { "\x1b\\" };
                let _ = write!(self.reply, "\x1b]{0};rgb:{1:02x}{1:02x}/{2:02x}{2:02x}/{3:02x}{3:02x}{4}", text(0), c[0], c[1], c[2], end);
            }
            b"52" => {
                let data = params.get(2).copied().unwrap_or_default();
                // Programs may set the clipboard, never read it.
                if data != b"?" && data.len() < 1_400_000 {
                    self.clipboard = base64(data).and_then(|b| String::from_utf8(b).ok()).filter(|s| !s.is_empty());
                }
            }
            b"133" => match params.get(1).copied().unwrap_or_default() {
                b"C" => (self.running, self.finished, self.began) = (true, None, Some(std::time::Instant::now())),
                b"D" => {
                    if self.running {
                        self.took = self.began.take().map(|t| t.elapsed()).unwrap_or_default();
                        self.finished = Some(text(2).parse().unwrap_or(0));
                    }
                    self.running = false
                }
                b"Osiris" if text(2) == "ClearScrollback" => self.clear_scrollback(),
                _ => {}
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(cols: usize, rows: usize, s: &str) -> Screen {
        let mut sc = Screen::new(cols, rows);
        sc.feed(&mut vte::Parser::new(), s.as_bytes());
        sc
    }
    fn rows(s: &Screen) -> Vec<String> {
        s.lines().iter().map(|l| l.text(0, s.cols).trim_end().to_owned()).collect()
    }

    #[test]
    fn colours_styles_and_erasing() {
        let s = screen(20, 3, "\x1b[32m*\x1b[0mx\x1b[38;5;196mR\x1b[38;2;1;2;3mT\x1b[48:2::9:8:7;1;4mU\x1b[0;7mV");
        let c = &s.lines()[0].cells;
        assert_eq!((c[0].fg, c[1].fg, c[2].fg, c[3].fg), (INDEX | 2, 0, INDEX | 196, RGB | 0x010203));
        assert_eq!((c[4].bg, c[4].style), (RGB | 0x090807, BOLD | UNDERLINE));
        assert_eq!((c[5].fg, c[5].style), (0, INVERSE));
        let s = screen(20, 3, "abcdef\r\x1b[2C\x1b[K");
        assert_eq!(s.lines()[0].cells.len(), 2);
        let s = screen(10, 3, "abcdef\x1b[1;2H\x1b[2P\x1b[2@");
        assert_eq!(rows(&s)[0], "a  def");
        let s = screen(6, 2, "\x1b[44mab\x1b[K");
        assert_eq!(s.lines()[0].cells.iter().map(|c| c.bg).collect::<Vec<_>>(), vec![INDEX | 4; 6]);
    }

    #[test]
    fn wide_characters_and_vietnamese() {
        let s = screen(6, 3, "你好吗x");
        assert_eq!(rows(&s), ["你好吗", "x", ""]);
        assert_eq!(s.cursor(), (1, 1));
        // Half of a wide character overwritten: the other half goes.
        let s = screen(10, 1, "你好\x1b[1;2Hx");
        assert_eq!(rows(&s), [" x好"]);
        // Precomposed and decomposed letters both take one column.
        let s = screen(20, 1, "Tiếng Vie\u{302}\u{323}t");
        assert_eq!(s.cursor(), (0, 10));
        assert_eq!(rows(&s), ["Tiếng Vie\u{302}\u{323}t"]);
        assert_eq!(screen(20, 1, "👍🏽|").cursor().1, 5);
    }

    #[test]
    fn scroll_region_and_scrollback() {
        let s = screen(10, 3, "1\r\n2\r\n3\r\n4");
        assert_eq!(rows(&s), ["1", "2", "3", "4"]);
        assert_eq!(s.base(), 1);
        // A region below the first line scrolls inside the screen only.
        let s = screen(10, 4, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[3;1H\nX");
        assert_eq!(rows(&s), ["a", "c", "X", "d"]);
        let s = screen(10, 4, "a\r\nb\r\nc\r\nd\x1b[2;1H\x1b[L");
        assert_eq!(rows(&s), ["a", "", "b", "c"]);
        let s = screen(10, 4, "a\r\nb\r\nc\r\nd\x1b[2;1H\x1b[2M");
        assert_eq!(rows(&s), ["a", "d", "", ""]);
        let mut s = screen(10, 2, &"x\r\n".repeat(SCROLLBACK + 50));
        assert_eq!(s.lines().len(), SCROLLBACK + 2);
        assert_eq!(s.dropped, 49);
        s.clear_scrollback();
        assert_eq!((s.lines().len(), s.dropped), (2, SCROLLBACK as u64 + 49));
    }

    #[test]
    fn alternate_screen_comes_back() {
        let mut s = screen(10, 3, "shell$ vim\x1b[?1049h\x1b[2J\x1b[Hfile\x1b[?1h\x1b[?1000h\x1b[?1006h");
        assert!(s.is_alt() && s.app_cursor && s.mouse == 1000 && s.mouse_sgr);
        assert_eq!(rows(&s), ["file", "", ""]);
        s.resize(8, 2);
        s.feed(&mut vte::Parser::new(), b"\x1b[?1000l\x1b[?1l\x1b[?1049l!");
        assert!(!s.is_alt() && s.mouse == 0);
        assert_eq!(s.lines().iter().map(|l| l.text(0, 8)).collect::<String>().trim_end(), "shell$ vim!");
    }

    #[test]
    fn reflow_keeps_text_and_cursor() {
        let mut s = screen(10, 4, "abcdefghijklmnop\r\n> hi");
        assert_eq!(rows(&s), ["abcdefghij", "klmnop", "> hi", ""]);
        s.resize(20, 4);
        assert_eq!(rows(&s), ["abcdefghijklmnop", "> hi", "", ""]);
        assert_eq!(s.cursor(), (1, 4));
        s.resize(5, 4);
        assert_eq!(rows(&s), ["abcde", "fghij", "klmno", "p", "> hi"]);
        assert_eq!(s.cursor(), (4, 4));
        // Selecting over wrapped rows gives the line back.
        assert_eq!(s.text((0, 0), (4, 5)), "abcdefghijklmnop\n> hi");
        s.resize(10, 2);
        assert_eq!(s.cursor(), (2, 4));
        s.resize(10, 6);
        assert_eq!(s.lines().len() - s.base(), 6);
        assert_eq!(s.text((0, 0), (9, 0)).trim_end(), "abcdefghijklmnop\n> hi");
        // A wide character never straddles two rows.
        let mut s = screen(6, 3, "a你好");
        s.resize(4, 3);
        assert_eq!(rows(&s), ["a你", "好", ""]);
    }

    #[test]
    fn osc_and_replies() {
        let s = screen(30, 3, "\x1b]0;a;b\x07\x1b]7;file:///C:/D%E1%BB%B1%20%C3%A1n\x07\x1b]8;;https://x.y/a;b\x1b\\link\x1b]8;;\x1b\\ \x1b]52;c;eGluIGNow6Bv\x07\x1b]133;C\x07\x1b]133;D;2\x07");
        assert_eq!(s.title.as_deref(), Some("a;b"));
        assert_eq!(s.cwd.as_deref(), Some("C:/Dự án"));
        assert_eq!(s.urls, ["https://x.y/a;b"]);
        assert_eq!((s.lines()[0].cells[0].link, s.lines()[0].cells[4].link), (1, 0));
        assert_eq!(s.clipboard.as_deref(), Some("xin chào"));
        assert_eq!((s.running, s.finished), (false, Some(2)));
        let mut s = Screen::new(100, 20);
        let mut p = vte::Parser::new();
        s.feed(&mut p, b"\x1b[1t\x1b[6");
        s.feed(&mut p, b"n\x1b[c\x1b[3;5H\x1b[6n\x1b[?2004$p");
        assert_eq!(s.reply, "\x1b[1;1R\x1b[?1;2c\x1b[3;5R\x1b[?2004;2$y");
        let s = screen(5, 1, "\x1b(0lqk\x1b(B|");
        assert_eq!(rows(&s), ["┌─┐|"]);
    }
}
