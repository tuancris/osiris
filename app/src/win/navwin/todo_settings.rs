//! Settings › Editor › TODO: the words to look for, their colours, and named filters.
//! Changes are kept in the dialog until Apply.

use super::super::app::{App, Hit};
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::menu::{Action, MenuItem};
use super::super::ui::TextField;
use crate::icons;
use crate::model::nav::todo::{Filter, Pattern, Settings};

pub const BASE: u32 = 96_000;
pub const END: u32 = 98_000;
const CASE: u32 = BASE;
const COMMENTS: u32 = BASE + 1;
const ADD: u32 = BASE + 2;
const DEFAULTS: u32 = BASE + 3;
const ADD_FILTER: u32 = BASE + 4;
/// Per pattern: on, word, colour, remove.
const ON: u32 = BASE + 100;
const WORD: u32 = BASE + 200;
const COLOR: u32 = BASE + 300;
const REMOVE: u32 = BASE + 400;
const NAME: u32 = BASE + 500;
const DROP: u32 = BASE + 600;
/// Colour menu: pattern * 10 + colour.
const PICK: u32 = BASE + 700;
/// Filter * 32 + pattern.
const MEMBER: u32 = BASE + 1000;
const MAX: usize = 28;

pub const COLORS: [&str; 6] = ["Blue", "Red", "Yellow", "Green", "Violet", "Grey"];
pub fn color(a: &App, i: u8) -> u32 {
    let t = a.theme;
    match i {
        0 => t.accent,
        1 => t.danger,
        2 => t.warning,
        3 => t.success,
        4 => if t.dark { 0xb189f5ff } else { 0x834df0ff },
        _ => t.fg_muted,
    }
}

pub struct Page {
    pub set: Settings,
    saved: Settings,
    words: Vec<TextField>,
    names: Vec<TextField>,
    focus: Option<u32>,
    scroll: f32,
    view: R,
}

impl Page {
    pub fn new() -> Self {
        let set = Settings::load();
        let mut p = Self { saved: set.clone(), set, words: Vec::new(), names: Vec::new(), focus: None, scroll: 0.0, view: R::default() };
        p.fields();
        p
    }
    fn fields(&mut self) {
        self.words = self.set.patterns.iter().map(|p| TextField::new(&p.word)).collect();
        self.names = self.set.filters.iter().map(|f| TextField::new(&f.name).placeholder("Filter name")).collect();
        self.focus = None;
    }
    pub fn dirty(&self) -> bool {
        self.set != self.saved
    }
    /// Why it cannot be saved.
    fn problem(&self) -> Option<&'static str> {
        let f = &self.set.filters;
        if self.set.patterns.iter().any(|p| p.word.is_empty()) {
            Some("A TODO pattern is empty.")
        } else if self.set.patterns.iter().enumerate().any(|(i, p)| self.set.patterns[..i].iter().any(|q| q.word == p.word)) {
            Some("A TODO pattern with this word already exists.")
        } else if f.iter().any(|f| f.name.trim().is_empty()) {
            Some("A TODO filter has no name.")
        } else if f.iter().enumerate().any(|(i, x)| f[..i].iter().any(|y| y.name.trim() == x.name.trim())) {
            Some("A TODO filter with this name already exists.")
        } else if f.iter().any(|f| f.words.is_empty()) {
            Some("Select at least one TODO pattern for each filter.")
        } else {
            None
        }
    }
    pub fn apply(&mut self) -> Result<(), &'static str> {
        if self.dirty() {
            if let Some(e) = self.problem() {
                return Err(e);
            }
            self.set.save();
            self.saved = self.set.clone();
        }
        Ok(())
    }
    pub fn has_focus(&self) -> bool {
        self.focus.is_some()
    }
    pub fn blur(&mut self) {
        self.focus = None;
    }
    fn field(&mut self) -> Option<&mut TextField> {
        let id = self.focus?;
        if id >= NAME { self.names.get_mut((id - NAME) as usize) } else { self.words.get_mut((id - WORD) as usize) }
    }
    pub fn text_cursor(id: u32) -> bool {
        (WORD..COLOR).contains(&id) || (NAME..DROP).contains(&id)
    }

    pub fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        self.view = r;
        let member_rows = |w: f32, a: &App, set: &Settings| {
            let mut rows = 1;
            let mut x = 0.0;
            for p in &set.patterns {
                let pw = a.gfx.measure(&p.word, Font::Ui13) + 40.0;
                if x + pw > w && x > 0.0 {
                    rows += 1;
                    x = 0.0;
                }
                x += pw;
            }
            rows as f32 * 26.0
        };
        let mh = member_rows(r.w - 40.0, a, &self.set);
        let total = 78.0 + 32.0 * self.set.patterns.len() as f32 + 80.0 + (34.0 + mh) * self.set.filters.len() as f32 + 40.0;
        self.scroll = self.scroll.clamp(0.0, (total - r.h).max(0.0));
        a.gfx.clip(r);
        let hits = a.hits.len();
        let mut y = r.y - self.scroll;
        a.ui_checkbox(r.x, y, "Case sensitive", self.set.case, Hit::Dialog(CASE));
        a.ui_checkbox(r.x + 170.0, y, "Only in comments", self.set.comments, Hit::Dialog(COMMENTS));
        y += 36.0;
        a.gfx.text("Patterns", R::new(r.x, y, 200.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        a.ui_icon_button(r.x + 330.0, y, icons::ADD, Hit::Dialog(ADD), self.set.patterns.len() < MAX);
        y += 30.0;
        for i in 0..self.set.patterns.len() {
            let n = i as u32;
            let p = self.set.patterns[i].clone();
            a.ui_checkbox(r.x, y, "", p.on, Hit::Dialog(ON + n));
            a.ui_field(&mut self.words[i], R::new(r.x + 26.0, y, 160.0, 26.0), self.focus == Some(WORD + n), Hit::Dialog(WORD + n));
            a.gfx.ellipse(r.x + 202.0, y + 13.0, 5.0, color(a, p.color));
            a.ui_combo(R::new(r.x + 214.0, y, 104.0, 26.0), COLORS[p.color.min(5) as usize], Hit::Dialog(COLOR + n));
            a.ui_icon_button(r.x + 330.0, y + 1.0, icons::DELETE, Hit::Dialog(REMOVE + n), true);
            y += 32.0;
        }
        y += 4.0;
        a.ui_button(R::new(r.x, y, 130.0, 26.0), "Restore Defaults", false, true, Hit::Dialog(DEFAULTS));
        y += 42.0;
        a.gfx.text("Filters", R::new(r.x, y, 200.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        a.ui_icon_button(r.x + 330.0, y, icons::ADD, Hit::Dialog(ADD_FILTER), !self.set.patterns.is_empty() && self.set.filters.len() < MAX);
        y += 30.0;
        if self.set.filters.is_empty() {
            a.gfx.text("No filters. A filter limits the TODO window to some of the patterns.", R::new(r.x, y, r.w, 22.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        for f in 0..self.set.filters.len() {
            let n = f as u32;
            a.ui_field(&mut self.names[f], R::new(r.x, y, 318.0, 26.0), self.focus == Some(NAME + n), Hit::Dialog(NAME + n));
            a.ui_icon_button(r.x + 330.0, y + 1.0, icons::DELETE, Hit::Dialog(DROP + n), true);
            y += 30.0;
            let mut x = 0.0;
            for (i, p) in self.set.patterns.clone().iter().enumerate() {
                let pw = a.gfx.measure(&p.word, Font::Ui13) + 40.0;
                if x + pw > r.w - 40.0 && x > 0.0 {
                    x = 0.0;
                    y += 26.0;
                }
                let on = self.set.filters[f].words.contains(&p.word);
                a.ui_checkbox(r.x + 8.0 + x, y, &p.word, on, Hit::Dialog(MEMBER + n * 32 + i as u32));
                x += pw;
            }
            y += 30.0;
        }
        a.gfx.unclip();
        // Rows scrolled out of the page take no clicks.
        let mut k = 0;
        a.hits.retain(|(h, _)| {
            k += 1;
            k <= hits || h.y >= r.y - 14.0 && h.b() <= r.b() + 14.0
        });
        a.ui_vscroll(r, total, self.scroll, None);
        if let Some(e) = self.problem() {
            a.gfx.text(e, R::new(r.x, r.b() + 4.0, r.w, 20.0), Font::Ui12, t.danger, Align::Left);
        }
    }

    pub fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.focus = None;
        let s = &mut self.set;
        match id {
            CASE => s.case = !s.case,
            COMMENTS => s.comments = !s.comments,
            ADD => {
                if s.patterns.len() < MAX {
                    let word = std::iter::once("NOTE".to_owned()).chain((2..).map(|n| format!("NOTE{n}"))).find(|w| !s.patterns.iter().any(|p| p.word == *w)).unwrap_or_default();
                    s.patterns.push(Pattern { word, color: 3, on: true });
                    self.fields();
                    self.focus = Some(WORD + self.words.len() as u32 - 1);
                    if let Some(f) = self.field() {
                        (f.anchor, f.caret) = (0, f.text.len());
                    }
                }
            }
            DEFAULTS => {
                s.patterns = Settings::default().patterns;
                self.prune();
                self.fields();
            }
            ADD_FILTER => {
                if s.filters.len() < MAX && !s.patterns.is_empty() {
                    s.filters.push(Filter { name: String::new(), words: Vec::new() });
                    self.fields();
                    self.focus = Some(NAME + self.names.len() as u32 - 1);
                }
            }
            ON..WORD => {
                if let Some(p) = s.patterns.get_mut((id - ON) as usize) {
                    p.on = !p.on;
                }
            }
            WORD..COLOR | NAME..DROP => {
                self.focus = Some(id);
                let r = a.hit_rect(Hit::Dialog(id));
                if let Some(f) = self.field() {
                    f.click(a, r, x, y, false, clicks);
                }
            }
            COLOR..REMOVE => {
                let i = id - COLOR;
                let now = s.patterns.get(i as usize).map(|p| p.color as usize);
                let r = a.hit_rect(Hit::Dialog(id));
                a.open_menu_below(COLORS.iter().enumerate().map(|(c, l)| MenuItem::new(*l, Action::Dialog(PICK + i * 10 + c as u32)).checked(now == Some(c))).collect(), r);
            }
            REMOVE..NAME => {
                let i = (id - REMOVE) as usize;
                if i < s.patterns.len() {
                    s.patterns.remove(i);
                    self.prune();
                    self.fields();
                }
            }
            DROP..PICK => {
                let i = (id - DROP) as usize;
                if i < s.filters.len() {
                    s.filters.remove(i);
                    self.fields();
                }
            }
            MEMBER..END => {
                let (f, i) = (((id - MEMBER) / 32) as usize, ((id - MEMBER) % 32) as usize);
                if let (Some(f), Some(p)) = (s.filters.get_mut(f), s.patterns.get(i)) {
                    match f.words.iter().position(|w| *w == p.word) {
                        Some(k) => {
                            f.words.remove(k);
                        }
                        None => f.words.push(p.word.clone()),
                    }
                }
            }
            _ => {}
        }
    }
    /// Filters keep only words that are still patterns.
    fn prune(&mut self) {
        let s = &mut self.set;
        for f in &mut s.filters {
            f.words.retain(|w| s.patterns.iter().any(|p| p.word == *w));
        }
    }
    /// A choice of a colour menu.
    pub fn action(&mut self, id: u32) {
        let (i, c) = ((id - PICK) / 10, (id - PICK) % 10);
        if let Some(p) = self.set.patterns.get_mut(i as usize) {
            p.color = c as u8;
        }
    }
    fn typed(&mut self) {
        let Some(id) = self.focus else { return };
        if id >= NAME {
            let i = (id - NAME) as usize;
            self.set.filters[i].name = self.names[i].text.clone();
            return;
        }
        let i = (id - WORD) as usize;
        let word = self.words[i].text.trim().to_owned();
        let old = std::mem::replace(&mut self.set.patterns[i].word, word.clone());
        for f in &mut self.set.filters {
            for w in f.words.iter_mut().filter(|w| **w == old) {
                w.clone_from(&word);
            }
        }
    }
    pub fn key(&mut self, a: &App, vk: u16, m: &Mods) -> bool {
        let Some(f) = self.field() else { return false };
        let done = f.key(vk, m, a.hwnd);
        self.typed();
        done
    }
    pub fn char(&mut self, c: char) -> bool {
        // A word has no spaces.
        if c.is_whitespace() && self.focus.is_some_and(|id| id < NAME) {
            return true;
        }
        let Some(f) = self.field() else { return false };
        let done = f.char(c);
        self.typed();
        done
    }
    pub fn wheel(&mut self, lines: f32) {
        self.scroll = (self.scroll + lines * 24.0).max(0.0);
    }
}
