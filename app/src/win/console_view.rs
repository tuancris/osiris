//! The Run / Debug console body: output lines with ANSI colours, links, soft wraps, the level
//! filter, the folded command line, and the find bar (OpenIDEA's ConsoleView + ConsoleFindBar).

use super::app::{App, Focus, Hit, Tool};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::ui::TextField;
use crate::icons::{self, Icon};
use crate::model::editor::search::Query;
use crate::model::run::{Span, Stream};
use std::collections::{HashMap, HashSet};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// IDEA folds a launch command line of this many characters or more to its program.
const COMMAND_FOLD: usize = 1000;
const FIND_H: f32 = 32.0;
const LH: f32 = 20.0;
const MAX_MATCHES: usize = 10_000;

pub const LEVELS: [&str; 5] = ["Error", "Warning", "Info", "Debug", "Trace"];

pub(super) const CASE: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/inline/matchCase.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/inline/matchCase_dark.svg"))) };
pub(super) const WORDS: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/inline/exactWords.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/inline/exactWords_dark.svg"))) };
pub(super) const REGEX: Icon = Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/inline/regex.svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/inline/regex_dark.svg"))) };

/// One painted row: a byte range of a line. Empty `ConsoleUi::rows` means row = line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// The command line, shown as its program and ` ...`.
    pub folded: bool,
    /// Lines after this one (first, count) that fold into one placeholder at its end; shown or not.
    pub fold: Option<(usize, usize, bool)>,
}

/// The lines of a console that match the fold patterns, kept while the output streams in.
#[derive(Default)]
pub struct Folds {
    console: usize,
    patterns: Vec<String>,
    /// Lines up to this id were looked at.
    seen: usize,
    hits: Vec<usize>,
    /// First lines of the runs the user unfolded.
    open: HashSet<usize>,
    /// The painted placeholders with the first line of their run.
    rects: Vec<(R, usize)>,
}

impl Folds {
    /// Looks at new lines; `base` is the id of `lines[0]`. The runs as (first line, count, open).
    fn scan(&mut self, console: usize, patterns: &[String], base: usize, lines: &[(Stream, String)]) -> Vec<(usize, usize, bool)> {
        if self.console != console || self.patterns != patterns || self.seen > base + lines.len() {
            let open = if self.console == console { std::mem::take(&mut self.open) } else { HashSet::new() };
            *self = Folds { console, patterns: patterns.to_vec(), open, ..Default::default() };
        }
        let patterns = || self.patterns.iter().filter(|p| !p.is_empty());
        for (i, (s, text)) in lines.iter().enumerate().skip(self.seen.saturating_sub(base)) {
            if !matches!(s, Stream::System) && patterns().any(|p| text.contains(p.as_str())) {
                self.hits.push(base + i);
            }
        }
        self.seen = base + lines.len();
        let gone = self.hits.partition_point(|h| *h < base);
        self.hits.drain(..gone);
        let mut runs: Vec<(usize, usize, bool)> = Vec::new();
        for h in &self.hits {
            let i = h - base;
            match runs.last_mut() {
                Some(r) if r.0 + r.1 == i => r.1 += 1,
                _ => runs.push((i, 1, self.open.contains(h))),
            }
        }
        runs
    }
}

#[derive(Default)]
pub struct Find {
    pub field: TextField,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub focused: bool,
    matches: Vec<(usize, usize, usize)>,
    pub active: usize,
    key: String,
    invalid: bool,
}

impl Find {
    /// Recomputes the matches when the query or the output changed.
    fn refresh(&mut self, id: usize, lines: &[(Stream, String)]) {
        let f = self;
        let key = format!("{id}/{}/{}/{}{}{}/{}", lines.len(), lines.last().map_or(0, |l| l.1.len()), f.case, f.word, f.regex, f.field.text);
        if key == f.key {
            return;
        }
        f.key = key;
        f.matches.clear();
        f.invalid = false;
        if f.field.text.is_empty() {
            return;
        }
        match (Query { text: f.field.text.clone(), case: f.case, word: f.word, regex: f.regex }).compile() {
            Ok(re) => {
                'all: for (i, (_, t)) in lines.iter().enumerate() {
                    for m in re.find_iter(t).filter(|m| !m.is_empty()) {
                        f.matches.push((i, m.start(), m.end()));
                        if f.matches.len() >= MAX_MATCHES { break 'all }
                    }
                }
            }
            Err(_) => f.invalid = true,
        }
        f.active = f.active.min(f.matches.len().saturating_sub(1));
    }
}

/// The console shown inside another tool window (a service's output, a container's log, a response).
#[derive(Clone)]
pub enum ServiceLog {
    Live(std::sync::Arc<parking_lot::Mutex<crate::model::run::Console>>),
    Saved(std::sync::Arc<Vec<(Stream, String)>>),
}

impl ServiceLog {
    pub fn id(&self) -> usize {
        match self {
            ServiceLog::Live(c) => std::sync::Arc::as_ptr(c) as *const u8 as usize,
            ServiceLog::Saved(l) => std::sync::Arc::as_ptr(l) as *const u8 as usize,
        }
    }
}

pub struct ConsoleUi {
    /// The Services / HTTP Client console; it takes the console keys while its window is at the bottom.
    pub service: Option<(Tool, ServiceLog)>,
    /// The text on screen is not a log: no colours by level.
    pub plain: bool,
    /// Scroll and follow of such a console docked at a side.
    pub side: (f32, bool),
    /// Services and HTTP Client were painted in this frame.
    pub drawn: [bool; 2],
    pub find: Option<Find>,
    /// Bit i shows [`LEVELS`]`[i]`; lines without a level always show.
    pub levels: u8,
    /// Consoles whose command line was unfolded.
    pub unfolded: HashSet<usize>,
    pub rows: Vec<Row>,
    folds: Folds,
    /// Run tabs in the order they were opened, the pinned ones, and their configurations' icons.
    pub order: Vec<usize>,
    pub pinned: HashSet<usize>,
    pub icons: HashMap<String, Icon>,
    /// Test results of saved logs, by the log's id, and what their view shows.
    pub tests: HashMap<usize, Box<crate::model::tests::TestRun>>,
    pub test: super::test_view::TestUi,
    key: (usize, usize, usize, usize, u8, (bool, usize, usize)),
}

impl Default for ConsoleUi {
    fn default() -> Self {
        ConsoleUi { service: None, plain: false, side: (0.0, false), drawn: [false; 2], find: None, levels: 31, unfolded: HashSet::new(), rows: Vec::new(), folds: Folds::default(), order: Vec::new(), pinned: HashSet::new(), icons: HashMap::new(), tests: HashMap::new(), test: Default::default(), key: (0, 0, 0, 0, 31, (false, 0, 0)) }
    }
}

/// The level a log line declares (index into [`LEVELS`]): `level=…` fields and `[warn]` markers in
/// any case, bare words only in upper case.
pub fn log_level(text: &str) -> Option<usize> {
    use std::sync::LazyLock;
    const W: &str = "FATAL|CRITICAL|SEVERE|EMERG|ALERT|ERROR|ERR|WARNING|WARN|NOTICE|INFO|DEBUG|TRACE|VERBOSE|FINEST|FINER|FINE";
    static RES: LazyLock<[regex::Regex; 3]> = LazyLock::new(|| {
        [
            regex::Regex::new(&format!(r#"(?i)(?:^|[^A-Za-z0-9_])(?:level|lvl|severity)["']?\s*[:=]\s*["']?({W})\b"#)).unwrap(),
            regex::Regex::new(&format!(r"(?i)[\[<]({W})[\]>]")).unwrap(),
            regex::Regex::new(&format!(r"(?:^|[^A-Za-z0-9_$.\-])({W})(?:[^A-Za-z0-9_]|$)")).unwrap(),
        ]
    });
    let m = RES.iter().find_map(|r| r.captures(text))?;
    Some(match m[1].to_ascii_uppercase().as_str() {
        "FATAL" | "CRITICAL" | "SEVERE" | "EMERG" | "ALERT" | "ERROR" | "ERR" => 0,
        "WARNING" | "WARN" | "NOTICE" => 1,
        "INFO" => 2,
        "DEBUG" => 3,
        _ => 4,
    })
}

/// End of the program in a command line (a quoted one up to its closing quote).
fn program_end(line: &str) -> usize {
    if let Some(rest) = line.strip_prefix('"') {
        rest.find('"').map_or(line.len(), |i| i + 2)
    } else {
        line.find(char::is_whitespace).unwrap_or(line.len())
    }
}

/// The command line the IDE printed at the top of a run, when it is long enough to fold.
fn command_line(lines: &[(Stream, String)]) -> bool {
    lines.first().is_some_and(|(s, t)| matches!(s, Stream::System) && t.len() >= COMMAND_FOLD)
}

/// Rows for `lines`, or none when every line is one whole row.
pub fn build_rows(lines: &[(Stream, String)], cols: Option<usize>, levels: u8, fold: bool, runs: &[(usize, usize, bool)]) -> Vec<Row> {
    let fold = fold && command_line(lines);
    if cols.is_none() && levels == 31 && !fold && runs.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Row> = Vec::with_capacity(lines.len());
    let mut runs = runs.iter().copied().peekable();
    let mut hidden = 0;
    for (i, (_, text)) in lines.iter().enumerate() {
        if i < hidden {
            continue;
        }
        let mut own = None;
        if let Some(run) = runs.next_if(|r| r.0 == i) {
            // Its placeholder goes to the end of the line before.
            match out.last_mut() {
                Some(r) => r.fold = Some(run),
                None => own = Some(run),
            }
            if !run.2 {
                hidden = run.0 + run.1;
                if own.is_some() {
                    out.push(Row { line: i, start: 0, end: 0, folded: false, fold: own });
                }
                continue;
            }
        }
        if i == 0 && fold {
            out.push(Row { line: 0, start: 0, end: program_end(text), folded: true, fold: None });
            continue;
        }
        if levels != 31 && log_level(text).is_some_and(|l| levels & (1 << l) == 0) {
            continue;
        }
        let whole = Row { line: i, start: 0, end: text.len(), folded: false, fold: own };
        match cols {
            Some(cols) if text.len() > cols => {
                let mut start = 0;
                for (n, (b, _)) in text.char_indices().enumerate() {
                    if n > 0 && n % cols == 0 {
                        out.push(Row { start, end: b, ..whole });
                        start = b;
                    }
                }
                out.push(Row { start, ..whole });
            }
            _ => out.push(whole),
        }
    }
    // Everything filtered out still has to differ from "no mapping".
    if out.is_empty() && !lines.is_empty() {
        out.push(Row { line: 0, start: 0, end: 0, folded: false, fold: None });
    }
    out
}

fn level_color(setting: &str, dark: bool) -> u32 {
    use crate::model::run::AnsiColor;
    let hex = |s: &str| u32::from_str_radix(s, 16).ok().filter(|_| s.len() == 6).map(|v| (v << 8) | 0xff);
    if let Some(c) = setting.strip_prefix('#').and_then(hex) {
        return c;
    }
    let i = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"].iter().position(|n| setting.contains(n)).unwrap_or(7);
    super::terminal::ansi_color(AnsiColor::Index(i as u8), dark)
}

impl App {
    /// Whether the Run or Debug console is on screen.
    pub fn console_shown(&self) -> bool {
        self.bottom_tool == Some(Tool::Run) || (self.bottom_tool == Some(Tool::Debug) && self.debug_console) || self.service_log().is_some()
    }

    /// The console the bottom Services or HTTP Client window shows.
    pub fn service_log(&self) -> Option<&ServiceLog> {
        self.con.service.as_ref().filter(|s| self.bottom_tool == Some(s.0)).map(|s| &s.1)
    }

    /// The row a (line, byte) position is painted on.
    pub fn console_row_of(&self, line: usize, byte: usize) -> usize {
        if self.con.rows.is_empty() {
            return line;
        }
        let i = self.con.rows.partition_point(|r| (r.line, r.start) <= (line, byte));
        i.saturating_sub(1)
    }

    /// Scrolls so that a position is visible, keeping the scroll when it already is.
    pub fn console_reveal(&mut self, line: usize, byte: usize) {
        let row = self.console_row_of(line, byte);
        self.console_follow = false;
        if let Some(v) = self.console_view {
            let y = row as f32 * v.lh;
            if y < self.console_scroll || y + v.lh > self.console_scroll + v.body.h - 8.0 {
                self.console_scroll = (y - v.body.h / 2.0).max(0.0);
            }
        }
    }

    pub fn console_soft_wrap(&mut self) {
        let on = !crate::state::options().console.soft_wrap;
        self.run_horizontal = 0.0;
        // Shared by every console and kept, like Settings › Console › Use soft wraps.
        super::actions::gaps::set_global(self, "console.softWrap", serde_json::json!(on), |o| o.console.soft_wrap = on);
    }

    pub fn console_levels_menu(&self) -> Vec<MenuItem> {
        const IDS: [&str; 5] = ["output.level0", "output.level1", "output.level2", "output.level3", "output.level4"];
        LEVELS.iter().enumerate().map(|(i, l)| MenuItem::new(*l, Action::Cmd(IDS[i])).checked(self.con.levels & (1 << i) != 0)).collect()
    }

    // ------------------------------------------------------------------ find

    pub fn console_find_toggle(&mut self) {
        if self.con.find.is_some() { self.con.find = None } else { self.console_find_open() }
    }

    pub fn console_find_open(&mut self) {
        let seed = self.console_selection_text().filter(|s| !s.contains('\n'));
        let f = self.con.find.get_or_insert_with(|| Find { field: TextField::new("").placeholder("Find in console"), ..Default::default() });
        if let Some(s) = seed {
            f.field.set(s);
        }
        f.field.anchor = 0;
        f.field.search_icon = true;
        f.focused = true;
        f.key.clear();
        self.focus = Focus::Console;
    }

    pub fn console_find_step(&mut self, forward: bool) {
        self.console_find_refresh();
        let Some(f) = self.con.find.as_mut().filter(|f| !f.matches.is_empty()) else { return };
        let n = f.matches.len();
        f.active = if forward { (f.active + 1) % n } else { (f.active + n - 1) % n };
        let (l, b, _) = f.matches[f.active];
        self.console_reveal(l, b);
    }

    fn console_find_refresh(&mut self) {
        let Some(mut f) = self.con.find.take() else { return };
        self.with_console(|id, l| f.refresh(id, l));
        self.con.find = Some(f);
    }

    /// The match nearest the view becomes the current one while typing.
    fn console_find_typed(&mut self) {
        self.console_find_refresh();
        if let Some(f) = self.con.find.as_mut() {
            f.active = 0;
            if let Some(&(l, b, _)) = f.matches.first() { self.console_reveal(l, b) }
        }
    }

    /// Keys of a focused Run / Debug console before every other shortcut: Ctrl+F and the find bar.
    pub fn console_key_first(&mut self, vk: u16, m: &Mods) -> bool {
        if self.focus != Focus::Console || !self.console_shown() || self.menu.is_some() || self.dialog.is_some() || self.popup.is_some() {
            return false;
        }
        let key = VIRTUAL_KEY(vk);
        if key == VK_F && m.ctrl && !m.shift && !m.alt {
            self.console_find_open();
            return true;
        }
        let Some(f) = self.con.find.as_mut() else { return false };
        match key {
            VK_F3 => { self.console_find_step(!m.shift); return true }
            _ if !f.focused => return false,
            VK_ESCAPE => self.con.find = None,
            VK_RETURN => self.console_find_step(!m.shift),
            VK_DOWN => self.console_find_step(true),
            VK_UP => self.console_find_step(false),
            VK_C | VK_W | VK_X if m.alt && !m.ctrl => {
                match key { VK_C => f.case = !f.case, VK_W => f.word = !f.word, _ => f.regex = !f.regex }
                self.console_find_typed();
            }
            _ => {
                let hwnd = self.hwnd;
                let before = f.field.text.clone();
                if !f.field.key(vk, m, hwnd) { return false }
                if f.field.text != before { self.console_find_typed() }
            }
        }
        true
    }

    /// Text typed while the console's find field has the caret.
    pub fn console_find_char(&mut self, ch: char) -> bool {
        let Some(f) = self.con.find.as_mut().filter(|f| f.focused) else { return false };
        f.field.char(ch);
        self.console_find_typed();
        true
    }

    pub fn console_find_click(&mut self, id: u8, x: f32, y: f32, clicks: u32) {
        let r = self.hit_rect(Hit::ConsoleFind(0));
        let Some(mut f) = self.con.find.take() else { return };
        f.focused = true;
        self.focus = Focus::Console;
        match id {
            0 => f.field.click(self, r, x, y, false, clicks),
            1 => f.case = !f.case,
            2 => f.word = !f.word,
            3 => f.regex = !f.regex,
            6 => return,
            _ => {}
        }
        self.con.find = Some(f);
        match id {
            1..=3 => self.console_find_typed(),
            4 => self.console_find_step(false),
            5 => self.console_find_step(true),
            _ => {}
        }
    }

    fn paint_console_find(&mut self, r: R) {
        let t = self.theme;
        let Some(mut f) = self.con.find.take() else { return };
        self.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
        let fw = (r.w - 160.0).clamp(80.0, 420.0);
        let fr = R::new(r.x + 8.0, r.y + 3.0, fw, 25.0);
        let focused = f.focused && self.focus == Focus::Console && self.active_window;
        self.ui_field(&mut f.field, fr, focused, Hit::ConsoleFind(0));
        let mut x = fr.r() - 72.0;
        for (i, ic, on) in [(1u8, CASE, f.case), (2, WORDS, f.word), (3, REGEX, f.regex)] {
            let b = R::new(x, fr.y + 2.0, 21.0, 21.0);
            let h = Hit::ConsoleFind(i);
            self.gfx.fill(b, t.input_bg);
            if on { self.gfx.fill_round(b, 4.0, t.tree_selected) } else { self.button_bg(b, h, 4.0) }
            self.gfx.icon(ic, t.dark, b.x + 2.5, b.y + 2.5, 16.0);
            self.hit(b, h);
            x += 23.0;
        }
        let none = !f.field.text.is_empty() && f.matches.is_empty();
        let count = if f.invalid { "Bad regex".into() } else if f.field.text.is_empty() { String::new() } else if none { "0 results".into() } else { format!("{}/{}{}", f.active + 1, f.matches.len(), if f.matches.len() >= MAX_MATCHES { "+" } else { "" }) };
        let mut x = fr.r() + 8.0;
        let w = self.gfx.measure(&count, Font::Ui12);
        self.gfx.text(&count, R::new(x, r.y, w + 2.0, r.h - 1.0), Font::Ui12, if none || f.invalid { t.danger } else { t.fg_muted }, Align::Left);
        x += w + 6.0;
        let any = !f.matches.is_empty();
        self.con.find = Some(f);
        self.ui_icon_button(x, r.y + 3.0, icons::ARROW_UP, Hit::ConsoleFind(4), any);
        self.ui_icon_button(x + 26.0, r.y + 3.0, icons::ARROW_DOWN, Hit::ConsoleFind(5), any);
        self.ui_icon_button((r.r() - 30.0).max(x + 52.0), r.y + 3.0, icons::CLOSE, Hit::ConsoleFind(6), true);
    }

    // ----------------------------------------------------------------- paint

    #[allow(clippy::type_complexity)]
    pub fn paint_console(&mut self, body: R, lines: &[(Stream, String)], input: Option<&str>, colors: Option<(&HashMap<usize, Vec<Span>>, usize)>) {
        let t = self.theme;
        let lh = LH;
        let id = self.console_id().unwrap_or(0);
        let mut body = body;
        let ours = self.console_shown();
        if ours && self.con.find.is_some() && body.h > FIND_H + lh {
            if let Some(f) = self.con.find.as_mut() { f.refresh(id, lines) }
            self.paint_console_find(R::new(body.x, body.y, body.w, FIND_H));
            body = R::new(body.x, body.y + FIND_H, body.w, body.h - FIND_H);
        }
        let opts = crate::state::options();
        let wrap = opts.console.soft_wrap;
        let cols = wrap.then(|| (((body.w - 24.0) / self.gfx.char_w) as usize).max(20));
        let levels = if ours { self.con.levels } else { 31 };
        let fold = ours && !self.con.unfolded.contains(&id);
        let base = colors.map_or(0, |c| c.1);
        let runs = if ours { self.con.folds.scan(id, &opts.console.fold_patterns, base, lines) } else { Vec::new() };
        self.con.folds.rects.clear();
        let fold = (fold, runs.iter().map(|r| r.1).sum(), self.con.folds.open.len());
        let key = (id, lines.len(), lines.last().map_or(0, |l| l.1.len()).wrapping_add(colors.map_or(0, |c| c.1) << 20), cols.unwrap_or(0), levels, fold);
        if key != self.con.key {
            self.con.rows = build_rows(lines, cols, levels, fold.0, &runs);
            self.con.key = key;
        }
        let rows = std::mem::take(&mut self.con.rows);
        let count = if rows.is_empty() { lines.len() } else { rows.len() };
        let pending_input = input.filter(|text| !text.is_empty());
        let total = count + pending_input.is_some() as usize;
        let content = total as f32 * lh + 8.0;
        let max_scroll = (content - body.h).max(0.0);
        if self.console_follow {
            self.console_scroll = max_scroll;
        }
        self.console_scroll = self.console_scroll.clamp(0.0, max_scroll);
        self.gfx.clip(body);
        let mut web = Vec::new();
        let mut links = Vec::new();
        let first = (self.console_scroll / lh) as usize;
        let n = (body.h / lh) as usize + 2;
        let row_at = |i: usize| rows.get(i).copied().unwrap_or_else(|| Row { line: i, start: 0, end: lines.get(i).map_or(0, |l| l.1.len()), folded: false, fold: None });
        let mut dx = 0.;
        if !wrap && (self.bottom_tool == Some(Tool::Run) || self.service_log().is_some()) && self.run_horizontal > 0. {
            let longest = (first..(first + n).min(count)).map(|i| { let r = row_at(i); self.gfx.measure(&lines[r.line].1[r.start..r.end], Font::Code) }).fold(0., f32::max);
            self.run_horizontal = self.run_horizontal.min((longest - body.w + 32.).max(0.));
            dx = self.run_horizontal;
        }
        self.console_view = Some(super::console_sel::ConsoleView { body, scroll: self.console_scroll, dx, lh });
        let sel_id = self.console_sel.and_then(|_| self.console_id());
        let mut fold_hit = None;
        for i in first..(first + n).min(total) {
            let y = body.y + 4.0 + i as f32 * lh - self.console_scroll;
            let r = R::new(body.x + 12.0 - dx, y, body.w - 24.0 + dx, lh);
            if i < count {
                let row = row_at(i);
                let (s, full) = &lines[row.line];
                let text = &full[row.start..row.end];
                let shown = |a: usize, b: usize| { let (a, b) = (a.max(row.start), b.min(row.end)); (a < b).then(|| (a - row.start, b - row.start)) };
                for (at, url) in super::web_links::urls(full) {
                    if let Some((a, b)) = shown(at, at + url.len()) {
                        let x = r.x + self.gfx.measure(&text[..a], Font::Code);
                        web.push((R::new(x, y, self.gfx.measure(&text[a..b], Font::Code), lh), url));
                    }
                }
                if let Some(f) = self.con.find.as_ref().filter(|_| ours) {
                    let from = f.matches.partition_point(|m| m.0 < row.line);
                    for (k, m) in f.matches[from..].iter().enumerate().take_while(|(_, m)| m.0 == row.line) {
                        if let Some((a, b)) = shown(m.1, m.2) {
                            let xa = self.gfx.measure(&text[..a], Font::Code);
                            let mr = R::new(r.x + xa, y + 1.0, self.gfx.measure(&text[a..b], Font::Code), lh - 2.0);
                            self.gfx.fill_round(mr, 2.0, t.search_result);
                            if from + k == f.active { self.gfx.stroke_round(mr, 2.0, t.fg_strong, 1.0) }
                        }
                    }
                }
                if let Some(id) = sel_id
                    && let Some((a, b, eol)) = self.console_sel_bytes(id, row.line, full)
                    && let (a, b) = (a.clamp(row.start, row.end), b.clamp(row.start, row.end))
                {
                    let xa = self.gfx.measure(&text[..a - row.start], Font::Code);
                    let xb = self.gfx.measure(&text[..b - row.start], Font::Code) + if eol && row.end == full.len() { 6.0 } else { 0.0 };
                    if xb > xa {
                        self.gfx.fill(R::new(r.x + xa, y + 1.0, xb - xa, lh - 2.0), if self.focus == Focus::Console { t.selection } else { t.selection_inactive });
                    }
                }
                let lc = &opts.console.log_colors;
                let level = (lc.enabled && !self.con.plain && !matches!(s, Stream::System)).then(|| log_level(full)).flatten();
                let c = match (level, s) {
                    (Some(l), _) => level_color([&lc.error, &lc.warn, &lc.info, &lc.debug, &lc.trace][l], t.dark),
                    (_, Stream::System) => t.fg_muted,
                    (_, Stream::Out) => t.fg_editor,
                    (_, Stream::Err) => t.danger,
                };
                match colors.and_then(|(m, first)| m.get(&(first + row.line))) {
                    Some(spans) => {
                        // Uncoloured gaps in the stream colour, each run in its ANSI colour.
                        let mut at = 0;
                        let draw = |gfx: &super::gfx::Gfx, a: usize, b: usize, col: u32| {
                            if b > a && text.is_char_boundary(a) && text.is_char_boundary(b) && b <= text.len() {
                                let x = gfx.measure(&text[..a], Font::Code);
                                gfx.text(&text[a..b], R::new(r.x + x, y, (r.w - x).max(0.0), lh), Font::Code, col, Align::Left);
                            }
                        };
                        for &(a, b, ac) in spans {
                            let Some((a, b)) = shown(a, b) else { continue };
                            draw(&self.gfx, at, a, c);
                            draw(&self.gfx, a, b, super::terminal::ansi_color(ac, t.dark));
                            at = b;
                        }
                        draw(&self.gfx, at, text.len(), c);
                    }
                    None => self.gfx.text(text, r, Font::Code, c, Align::Left),
                }
                let x_end = r.x + self.gfx.measure(text, Font::Code);
                if row.folded {
                    let w = self.gfx.measure(" ...", Font::Code) + 6.0;
                    let fr = R::new(x_end, y + 1.0, w, lh - 2.0);
                    self.gfx.fill_round(fr, 3.0, if self.is_hover(Hit::ConsoleFold) { t.toolbar_pressed } else { t.toolbar_hover });
                    self.gfx.text(" ...", fr, Font::Code, t.fg_muted, Align::Left);
                    fold_hit = Some(fr);
                } else if row.line == 0 && ours && row.end == full.len() && command_line(lines) {
                    // Folds the expanded command line again from its end.
                    let fr = R::new(x_end + self.gfx.char_w, y + 2.0, 16.0, 16.0);
                    self.button_bg(fr, Hit::ConsoleFold, 3.0);
                    self.gfx.icon(icons::CHEVRON_UP, t.dark, fr.x, fr.y, 16.0);
                    fold_hit = Some(fr);
                }
                if let Some((from, n, open)) = row.fold.filter(|_| ours && (row.end == full.len() || row.folded || row.end == 0)) {
                    let text = if open { "Fold".to_owned() } else { format!("<{n} internal line{}>", if n == 1 { "" } else { "s" }) };
                    let x = x_end + if row.end > row.start { self.gfx.char_w } else { 0.0 } + if row.folded { 40.0 } else { 0.0 };
                    let fr = R::new(x, y + 1.0, self.gfx.measure(&text, Font::Code) + 8.0, lh - 2.0);
                    let hot = fr.contains(self.mouse.0, self.mouse.1);
                    self.gfx.fill_round(fr, 3.0, if hot { t.toolbar_pressed } else { t.toolbar_hover });
                    self.gfx.text(&text, R::new(fr.x + 4.0, y, fr.w, lh), Font::Code, t.fg_muted, Align::Left);
                    self.con.folds.rects.push((fr, base + from));
                }
                if let Some(l) = crate::model::nav::links::find(full, self.project.as_deref())
                    && self.console_links.len() < u16::MAX as usize
                    && let Some((a, b)) = shown(l.start, l.end)
                {
                    let xa = self.gfx.measure(&text[..a], Font::Code);
                    let xb = self.gfx.measure(&text[..b], Font::Code);
                    let lr = R::new(r.x + xa, y, xb - xa, lh);
                    self.gfx.text(&text[a..b], R::new(lr.x, y, lr.w + 40.0, lh), Font::Code, t.link, Align::Left);
                    self.gfx.fill(R::new(lr.x, y + lh - 3.0, lr.w, 1.0), t.link);
                    links.push((lr, (l.path, l.line)));
                }
            } else if let Some(text) = pending_input {
                let input_rect = R::new(body.x + 12.0, y, body.w - 24.0, lh);
                self.gfx.text(text, input_rect, Font::Code, t.success, Align::Left);
                if self.focus == Focus::Console && self.caret_on {
                    let w = self.gfx.measure(text, Font::Code);
                    self.gfx.fill(R::new(input_rect.x + w, y + 2.0, 2.0, lh - 4.0), t.caret);
                }
            }
        }
        self.con.rows = rows;
        self.hit(body, if input.is_some() { Hit::ConsoleInput } else { Hit::Console });
        // Links register after the body so they win the hit test; indices stay valid until the next paint.
        for (rect, url) in web { self.web_link(body, rect, url, url); }
        self.gfx.unclip();
        let clipped = |lr: R| {
            let (top, bot, left) = (lr.y.max(body.y), lr.b().min(body.b()), lr.x.max(body.x));
            (bot > top).then(|| R::new(left, top, (lr.r().min(body.r()) - left).max(0.), bot - top))
        };
        for (lr, target) in links {
            let i = self.console_links.len() as u16;
            self.console_links.push(target);
            if let Some(r) = clipped(lr) { self.hit(r, Hit::ConsoleLink(i)) }
        }
        if let Some(r) = fold_hit.and_then(clipped) { self.hit(r, Hit::ConsoleFold) }
        let folds: Vec<R> = self.con.folds.rects.iter().filter_map(|f| clipped(f.0)).collect();
        for r in folds { self.hit(r, Hit::ConsoleFold) }
        self.vscroll(body, content, self.console_scroll, Some(Hit::ConsoleVScroll));
    }

    pub fn console_toggle_fold(&mut self) {
        let (x, y) = self.mouse;
        let f = &mut self.con.folds;
        if let Some((_, id)) = f.rects.iter().find(|r| r.0.contains(x, y)) {
            if !f.open.remove(id) { f.open.insert(*id); }
            return;
        }
        if let Some(id) = self.console_id() && !self.con.unfolded.remove(&id) {
            self.con.unfolded.insert(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(s: Stream, t: &str) -> (Stream, String) {
        (s, t.into())
    }

    #[test]
    fn levels_of_odoo_and_json_logs() {
        assert_eq!(log_level("2026-12-20 10:00:01,001 12 INFO hrm odoo.modules: loaded"), Some(2));
        assert_eq!(log_level("2026-12-20 10:00:01,001 12 CRITICAL hrm odoo: boom"), Some(0));
        assert_eq!(log_level(r#"{"level":"warning","msg":"x"}"#), Some(1));
        assert_eq!(log_level("[debug] starting"), Some(3));
        assert_eq!(log_level("an error in prose and Info too"), None);
    }

    #[test]
    fn rows_wrap_filter_and_fold() {
        let lines = vec![l(Stream::System, &format!("python.exe {}", "x".repeat(1200))), l(Stream::Out, "12 INFO ? đđđđđđđđđđđđ"), l(Stream::Out, "12 ERROR ? b"), l(Stream::Out, "tail")];
        // Nothing to map: rows are lines.
        assert!(build_rows(&lines, None, 31, false, &[]).is_empty());
        let r = build_rows(&lines, None, 31, true, &[]);
        assert_eq!((r.len(), r[0]), (4, Row { line: 0, start: 0, end: 10, folded: true, fold: None }));
        // Hide Info; the line without a level stays.
        let r = build_rows(&lines, None, 31 & !(1 << 2), true, &[]);
        assert_eq!(r.iter().map(|r| r.line).collect::<Vec<_>>(), [0, 2, 3]);
        // Wrapping cuts at char boundaries and covers the whole line.
        let r: Vec<_> = build_rows(&lines, Some(12), 31, true, &[]).into_iter().filter(|r| r.line == 1).collect();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].start, r[1].start, r[1].end), (0, r[0].end, lines[1].1.len()));
        assert_eq!(lines[1].1[r[0].start..r[0].end].chars().count(), 12);
    }
}
