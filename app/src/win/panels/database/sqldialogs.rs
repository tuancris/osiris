//! The dialogs of SQL files: the values of parameters, and the statements run before.

use super::dbicons as ic;
use super::engine::{self, Inbox, engine};
use crate::icons;
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::panel::Dialog;
use crate::win::ui::TextField;
use ide_db::{DataSource, HistoryEntry};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const SEARCH: u32 = 3;
const DELETE: u32 = 4;
const CLEAR: u32 = 5;
const LIST: u32 = 6;
const PREVIEW: u32 = 7;
const ROWS: u32 = 1000;
const ROW_H: f32 = 24.0;

thread_local! {
    /// The values given last, by parameter.
    static VALUES: RefCell<HashMap<String, String>> = RefCell::default();
}

type OnValues = Box<dyn FnOnce(&mut App, HashMap<String, String>)>;

pub struct ParamsDialog {
    fields: Vec<(String, TextField, R)>,
    focus: usize,
    scroll: f32,
    run: Option<OnValues>,
    done: bool,
}

impl ParamsDialog {
    pub fn new(names: Vec<String>, run: impl FnOnce(&mut App, HashMap<String, String>) + 'static) -> Self {
        let fields = names
            .into_iter()
            .map(|n| {
                let old = VALUES.with_borrow(|v| v.get(&n).cloned()).unwrap_or_default();
                let mut f = TextField::new(old).placeholder("NULL");
                f.code = true;
                f.anchor = 0;
                f.caret = f.text.len();
                (n, f, R::default())
            })
            .collect();
        Self { fields, focus: 0, scroll: 0.0, run: Some(Box::new(run)), done: false }
    }

    fn ok(&mut self, a: &mut App) {
        let values: HashMap<_, _> = self.fields.iter().map(|(n, f, _)| (n.clone(), f.text.clone())).collect();
        VALUES.with_borrow_mut(|v| v.extend(values.clone()));
        self.done = true;
        if let Some(f) = self.run.take() {
            f(a, values);
        }
    }

    fn turn(&mut self, to: usize) {
        self.focus = to;
        let f = &mut self.fields[to].1;
        (f.anchor, f.caret) = (0, f.text.len());
    }
}

impl Dialog for ParamsDialog {
    fn title(&self) -> String {
        "Parameters".into()
    }
    fn size(&self) -> (f32, f32) {
        (460.0, 112.0 + 36.0 * self.fields.len().min(10) as f32)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let list = R::new(b.x, b.y + 12.0, b.w, b.h - 100.0);
        let total = 36.0 * self.fields.len() as f32;
        let at = 36.0 * self.focus as f32;
        if at + 36.0 - self.scroll > list.h.max(36.0) {
            self.scroll = at + 36.0 - list.h.max(36.0);
        }
        self.scroll = self.scroll.min(at).clamp(0.0, (total - list.h).max(0.0));
        let w = self.fields.iter().map(|f| a.gfx.measure(&f.0, Font::Code12)).fold(40.0, f32::max).min(170.0);
        a.gfx.clip(list);
        for (i, (name, f, r)) in self.fields.iter_mut().enumerate() {
            let y = list.y + 36.0 * i as f32 - self.scroll;
            *r = R::new(b.x + 32.0 + w, y, b.r() - 16.0 - (b.x + 32.0 + w), 28.0);
            if y > list.b() || y + 36.0 < list.y {
                continue;
            }
            a.gfx.text(name, R::new(b.x + 16.0, y, w + 8.0, 28.0), Font::Code12, t.fg_strong, Align::Left);
            a.ui_field(f, *r, i == self.focus, Hit::Dialog(ROWS + i as u32));
        }
        a.gfx.unclip();
        let hint = "Values are inserted as SQL: quote strings, e.g. 'abc'.";
        a.gfx.text(hint, R::new(b.x + 16.0, b.b() - 82.0, b.w - 32.0, 20.0), Font::Ui13, t.fg_muted, Align::Left);
        crate::win::dialogs::ok_cancel(a, b, "Execute", true);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            OK => self.ok(a),
            CANCEL => self.done = true,
            ROWS.. => {
                self.focus = ((id - ROWS) as usize).min(self.fields.len() - 1);
                let (_, f, r) = &mut self.fields[self.focus];
                f.click(a, *r, x, y, false, clicks);
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let n = self.fields.len();
        match VIRTUAL_KEY(vk) {
            VK_RETURN => self.ok(a),
            VK_ESCAPE => self.done = true,
            VK_TAB if m.shift => self.turn((self.focus + n - 1) % n),
            VK_TAB => self.turn((self.focus + 1) % n),
            VK_DOWN => self.turn((self.focus + 1).min(n - 1)),
            VK_UP => self.turn(self.focus.saturating_sub(1)),
            _ => return self.fields[self.focus].1.key(vk, m, a.hwnd),
        }
        true
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        self.fields[self.focus].1.char(ch)
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, _: f32) {}
    fn text_cursor(&self, id: u32) -> bool {
        id >= ROWS
    }
    fn takes_tab(&self) -> bool {
        true
    }
}

pub struct HistoryDialog {
    source: DataSource,
    all: Option<Result<Vec<HistoryEntry>, String>>,
    /// Entries that match the search.
    shown: Vec<usize>,
    search: TextField,
    search_r: R,
    sel: usize,
    scroll: f32,
    preview_scroll: f32,
    list: R,
    done: bool,
}

/// The history of a data source arrived.
struct Loaded(String, Result<Vec<HistoryEntry>, String>);

impl HistoryDialog {
    pub fn open(a: &mut App, s: &DataSource) {
        let mut search = TextField::default().placeholder("Search");
        search.search_icon = true;
        let d = Self { source: s.clone(), all: None, shown: vec![], search, search_r: R::default(), sel: 0, scroll: 0.0, preview_scroll: 0.0, list: R::default(), done: false };
        d.load(a, None);
        a.open_dialog(Box::new(d));
    }

    /// Reads the history, after removing statements (all of them for `Some(None)`).
    fn load(&self, a: &App, remove: Option<Option<Vec<String>>>) {
        let (db, id) = (engine(a.notify()).db(a.project.as_deref()), self.source.id.clone());
        engine(a.notify()).run(Inbox::Dialog, async move {
            let r = async {
                if let Some(texts) = remove {
                    db.remove_history(&id, texts).await?;
                }
                db.history(&id).await
            };
            let r = r.await.map_err(engine::msg);
            Loaded(id, r)
        });
    }

    fn filter(&mut self) {
        let words = self.search.text.to_lowercase();
        let words: Vec<&str> = words.split_whitespace().collect();
        self.shown = match &self.all {
            Some(Ok(v)) => v.iter().enumerate().filter(|(_, e)| {
                let t = e.text.to_lowercase();
                words.iter().all(|w| t.contains(w))
            }).map(|(i, _)| i).collect(),
            _ => vec![],
        };
        self.sel = self.sel.min(self.shown.len().saturating_sub(1));
    }

    fn entry(&self) -> Option<&HistoryEntry> {
        let Some(Ok(v)) = &self.all else { return None };
        v.get(*self.shown.get(self.sel)?)
    }

    fn go(&mut self, to: usize) {
        self.sel = to.min(self.shown.len().saturating_sub(1));
        self.preview_scroll = 0.0;
        let y = self.sel as f32 * ROW_H;
        self.scroll = self.scroll.clamp((y + ROW_H - self.list.h).max(0.0), y);
    }

    fn paste(&mut self, a: &mut App) {
        let Some(text) = self.entry().map(|e| e.text.clone()) else { return };
        self.done = true;
        super::sqlbar::paste(a, &text);
    }

    fn delete(&mut self, a: &App) {
        if let Some(text) = self.entry().map(|e| e.text.clone()) {
            self.load(a, Some(Some(vec![text])));
        }
    }
}

impl Dialog for HistoryDialog {
    fn title(&self) -> String {
        format!("{} Query History", self.source.name)
    }
    fn size(&self) -> (f32, f32) {
        (820.0, 520.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        self.search_r = R::new(b.x + 16.0, b.y + 12.0, 320.0, 28.0);
        a.ui_field(&mut self.search, self.search_r, true, Hit::Dialog(SEARCH));
        let some = self.entry().is_some();
        a.ui_icon_button(self.search_r.r() + 8.0, b.y + 14.0, icons::REMOVE, Hit::Dialog(DELETE), some);
        let any = matches!(&self.all, Some(Ok(v)) if !v.is_empty());
        a.ui_icon_button(self.search_r.r() + 36.0, b.y + 14.0, icons::DELETE, Hit::Dialog(CLEAR), any);
        let l = R::new(b.x + 16.0, b.y + 50.0, 348.0, b.h - 50.0 - 60.0);
        let p = R::new(l.r() + 12.0, l.y, b.r() - 16.0 - l.r() - 12.0, l.h);
        for r in [l, p] {
            a.gfx.fill_round(r, 4.0, t.input_bg);
            a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        }
        self.list = l.inset(1.0, 1.0);
        let l = self.list;
        a.push_hit(l, Hit::Dialog(LIST));
        a.push_hit(p, Hit::Dialog(PREVIEW));
        let total = self.shown.len() as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (total - l.h).max(0.0));
        a.gfx.clip(l);
        if let Some(Ok(v)) = &self.all {
            let first = (self.scroll / ROW_H) as usize;
            for (k, i) in self.shown.iter().enumerate().skip(first).take((l.h / ROW_H) as usize + 2) {
                let r = R::new(l.x, l.y + k as f32 * ROW_H - self.scroll, l.w, ROW_H);
                a.ui_row_bg(r, k == self.sel, true, Hit::Dialog(ROWS + k as u32));
                a.gfx.icon(ic::CONSOLE, t.dark, r.x + 6.0, r.y + 4.0, 16.0);
                let one: String = v[*i].text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
                a.gfx.text(&one, R::new(r.x + 28.0, r.y, r.w - 34.0, ROW_H), Font::Code12, t.fg_strong, Align::Left);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(l, total, self.scroll, None);
        let note = match &self.all {
            None => "Loading…",
            Some(Err(e)) => e,
            Some(Ok(v)) if v.is_empty() => "No statements yet",
            Some(Ok(_)) if self.shown.is_empty() => "Nothing found",
            _ => "",
        };
        if !note.is_empty() {
            a.gfx.text(note, R::new(l.x + 10.0, l.y + 6.0, l.w - 20.0, 20.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        // The whole statement.
        let inner = p.inset(8.0, 6.0);
        let text = self.entry().map(|e| e.text.clone()).unwrap_or_default();
        let total = text.lines().count() as f32 * 18.0;
        self.preview_scroll = self.preview_scroll.clamp(0.0, (total - inner.h).max(0.0));
        a.gfx.clip(inner);
        for (i, s) in text.lines().enumerate().skip((self.preview_scroll / 18.0) as usize).take((inner.h / 18.0) as usize + 2) {
            let s: String = s.replace('\t', "    ").chars().take(400).collect();
            a.gfx.text(&s, R::new(inner.x, inner.y + i as f32 * 18.0 - self.preview_scroll, inner.w, 18.0), Font::Code12, t.fg_editor, Align::Left);
        }
        a.gfx.unclip();
        a.ui_vscroll(p, total, self.preview_scroll, None);
        let y = b.b() - 42.0;
        let w = a.button_w("Close");
        a.ui_button(R::new(b.r() - 16.0 - w, y, w, 28.0), "Close", false, true, Hit::Dialog(CANCEL));
        let pw = a.button_w("Paste");
        a.ui_button(R::new(b.r() - 28.0 - w - pw, y, pw, 28.0), "Paste", true, some, Hit::Dialog(OK));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            OK => self.paste(a),
            CANCEL => self.done = true,
            SEARCH => self.search.click(a, self.search_r, x, y, false, clicks),
            DELETE => self.delete(a),
            CLEAR => self.load(a, Some(None)),
            ROWS.. => {
                self.go((id - ROWS) as usize);
                if clicks == 2 {
                    self.paste(a);
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let page = ((self.list.h / ROW_H) as usize).max(1);
        match VIRTUAL_KEY(vk) {
            VK_RETURN => self.paste(a),
            VK_ESCAPE => self.done = true,
            VK_DOWN => self.go(self.sel + 1),
            VK_UP => self.go(self.sel.saturating_sub(1)),
            VK_NEXT => self.go(self.sel + page),
            VK_PRIOR => self.go(self.sel.saturating_sub(page)),
            VK_DELETE if self.search.caret == self.search.text.len() => self.delete(a),
            _ => {
                let used = self.search.key(vk, m, a.hwnd);
                self.filter();
                return used;
            }
        }
        true
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        let used = self.search.char(ch);
        self.filter();
        used
    }
    fn wheel(&mut self, _: &mut App, x: f32, _: f32, lines: f32) {
        if x > self.list.r() {
            self.preview_scroll = (self.preview_scroll + lines * 18.0).max(0.0);
        } else {
            self.scroll = (self.scroll + lines * ROW_H).max(0.0);
        }
    }
    fn poll(&mut self, _: &mut App) {
        let Some(e) = engine::running() else { return };
        for m in e.take(Inbox::Dialog) {
            if let Ok(m) = m.downcast::<Loaded>()
                && m.0 == self.source.id
            {
                self.all = Some(m.1);
                self.filter();
            }
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == SEARCH
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        match id {
            DELETE => Some(("Delete".into(), "Delete")),
            CLEAR => Some(("Clear History".into(), "")),
            _ => None,
        }
    }
}

#[cfg(test)]
impl HistoryDialog {
    pub fn texts(&self) -> Vec<String> {
        let Some(Ok(v)) = &self.all else { return vec![] };
        self.shown.iter().map(|i| v[*i].text.clone()).collect()
    }
}
