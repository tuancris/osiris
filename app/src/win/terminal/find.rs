//! The Terminal's find bar: Match Case, Words, Regex, the counter and Previous / Next.

use super::screen::{Pos, Screen};
use crate::win::{
    app::{App, Hit},
    console_view::{CASE, REGEX, WORDS},
    gfx::{Align, Font, R},
    tools::Tool,
    ui::TextField,
};
use crate::{icons, model::editor::search::Query};

const MAX: usize = 10_000;
pub const FIELD: u32 = 800_001;
pub const CLOSE: u32 = 800_002;
pub const OPTIONS: u32 = 800_003;
pub const PREVIOUS: u32 = 800_006;
pub const NEXT: u32 = 800_007;
pub const BAR: u32 = 800_008;

pub struct Find {
    pub field: TextField,
    /// Match Case, Words, Regex.
    pub on: [bool; 3],
    pub focused: bool,
    pub matches: Vec<(Pos, Pos)>,
    pub current: usize,
    invalid: bool,
    key: (u64, u32, String, [bool; 3]),
}

impl Find {
    pub fn new(seed: String) -> Self {
        let mut field = TextField::new(seed).placeholder("Find in terminal");
        field.anchor = 0;
        field.search_icon = true;
        Find { field, on: [false; 3], focused: true, matches: Vec::new(), current: 0, invalid: false, key: Default::default() }
    }
    /// Searches again when the query or the output changed. True when the query did.
    pub fn refresh(&mut self, s: &Screen, tab: u32) -> bool {
        let key = (s.rev, tab, self.field.text.clone(), self.on);
        if key == self.key {
            return false;
        }
        let typed = (key.1, &key.2, key.3) != (self.key.1, &self.key.2, self.key.3);
        self.key = key;
        let old = self.matches.get(self.current).copied();
        self.matches.clear();
        self.invalid = false;
        if !self.field.text.is_empty() {
            match (Query { text: self.field.text.clone(), case: self.on[0], word: self.on[1], regex: self.on[2] }).compile() {
                Err(_) => self.invalid = true,
                Ok(re) => {
                    let mut i = 0;
                    'all: while i < s.lines().len() {
                        let end = s.line_of(i).1;
                        let (text, at) = s.joined(i, end);
                        // Characters up to a byte, counted once along the line.
                        let (mut byte, mut n) = (0, 0);
                        for m in re.find_iter(&text).filter(|m| !m.is_empty()) {
                            n += text[byte..m.start()].chars().count();
                            let len = m.as_str().chars().count();
                            let (a, b) = (at[n], at[n + len - 1]);
                            self.matches.push(((a.0 as u64 + s.dropped, a.1), (b.0 as u64 + s.dropped, b.1 + 1)));
                            byte = m.end();
                            n += len;
                            if self.matches.len() >= MAX { break 'all }
                        }
                        i = end;
                    }
                }
            }
        }
        // The current match stays; a new query starts at the newest output.
        self.current = old.filter(|_| !typed).and_then(|o| self.matches.iter().position(|m| *m == o)).unwrap_or(self.matches.len().saturating_sub(1));
        typed
    }
    pub fn step(&mut self, forward: bool) -> Option<u64> {
        let n = self.matches.len();
        if n == 0 {
            return None;
        }
        self.current = (self.current + if forward { 1 } else { n - 1 }) % n;
        self.at()
    }
    /// The line of the current match.
    pub fn at(&self) -> Option<u64> {
        self.matches.get(self.current).map(|m| m.0.0)
    }
    /// "3/12", "0 results"
    pub fn counter(&self) -> String {
        if self.field.text.is_empty() {
            String::new()
        } else if self.invalid {
            "Bad regex".into()
        } else if self.matches.is_empty() {
            "0 results".into()
        } else {
            format!("{}/{}{}", self.current + 1, self.matches.len(), if self.matches.len() >= MAX { "+" } else { "" })
        }
    }
    /// Paints the bar in the upper right corner of `r`.
    pub fn paint(&mut self, a: &mut App, r: R, focused: bool) {
        let t = a.theme;
        let hit = |id| Hit::Panel(Tool::Terminal, id);
        let count = self.counter();
        let field = (r.w - 260.0).clamp(80.0, 220.0);
        let w = (field + 252.0).min(r.w);
        let bar = R::new(r.r() - w, r.y, w, 33.0);
        a.gfx.fill(bar, t.elev);
        a.gfx.fill(R::new(bar.x, bar.b() - 1.0, bar.w, 1.0), t.border);
        a.gfx.fill(R::new(bar.x, bar.y, 1.0, bar.h), t.border);
        a.push_hit(bar, hit(BAR));
        a.ui_field(&mut self.field, R::new(bar.x + 8.0, bar.y + 3.0, field, 26.0), focused && self.focused, hit(FIELD));
        let mut x = bar.x + field + 14.0;
        for (i, ic) in [CASE, WORDS, REGEX].into_iter().enumerate() {
            let b = R::new(x, bar.y + 5.0, 22.0, 22.0);
            let h = hit(OPTIONS + i as u32);
            if self.on[i] { a.gfx.fill_round(b, 4.0, t.tree_selected) } else { a.button_bg(b, h, 4.0) }
            a.gfx.icon(ic, t.dark, b.x + 3.0, b.y + 3.0, 16.0);
            a.push_hit(b, h);
            x += 24.0;
        }
        let bad = !self.field.text.is_empty() && self.matches.is_empty();
        a.gfx.text(&count, R::new(x + 2.0, bar.y, 72.0, 32.0), Font::Ui12, if bad { t.danger } else { t.fg_muted }, Align::Center);
        x += 78.0;
        let any = !self.matches.is_empty();
        a.ui_icon_button(x, bar.y + 4.0, icons::ARROW_UP, hit(PREVIOUS), any);
        a.ui_icon_button(x + 26.0, bar.y + 4.0, icons::ARROW_DOWN, hit(NEXT), any);
        a.ui_icon_button(x + 54.0, bar.y + 4.0, icons::CLOSE, hit(CLOSE), true);
    }
}

#[test]
fn finds_across_wrapped_rows_and_keeps_its_place() {
    let mut s = Screen::new(10, 3);
    let mut p = vte::Parser::new();
    s.feed(&mut p, "alpha beta gamma\r\nTiếng beta\r\nBETA".as_bytes());
    let mut f = Find::new("beta".into());
    f.refresh(&s, 1);
    assert_eq!(f.counter(), "3/3");
    assert_eq!(f.matches[1], ((2, 6), (2, 10)));
    assert_eq!(f.step(true), Some(0));
    s.feed(&mut p, b"\r\nbeta");
    f.refresh(&s, 1);
    assert_eq!(f.counter(), "1/4");
    f.on[0] = true;
    f.refresh(&s, 1);
    assert_eq!(f.counter(), "3/3");
    f.field.set("ta ga");
    f.refresh(&s, 1);
    assert_eq!(f.matches, [((0, 8), (1, 3))]);
    (f.on[2], f.field.text) = (true, "(".into());
    f.refresh(&s, 1);
    assert_eq!(f.counter(), "Bad regex");
}
