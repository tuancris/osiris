//! A dialog described as a list of rows (OpenIDEA's Form): labels in one column, controls in
//! the other, "Modify options" flags as chips, searchable branch fields. The Git dialogs in
//! `forms.rs` only say which rows they have and what the default button does.

use crate::icons::{self, Icon};
use crate::win::{
    app::{App, Hit},
    dialog_focus::Kind as Ctl,
    gfx::{Align, Font, R},
    input::{Mods, mods},
    menu::{Action, MenuItem},
    panel::Dialog,
    ui::TextField,
};
use std::{any::Any, path::PathBuf, rc::Rc};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const OK: u32 = 1;
pub const CANCEL: u32 = 2;
pub const EXTRA: u32 = 3;
const OPTIONS: u32 = 4;
const BOX: u32 = 5;
const CHIP: u32 = 300;
const OPT_FIELD: u32 = 400;
const ITEM: u32 = 1000;
const PER: u32 = 20;
const DROP: u32 = 5000;
const DROP_BG: u32 = 4999;
const PAD: f32 = 16.0;
const ROW: f32 = 36.0;

pub struct Check {
    pub key: &'static str,
    pub text: String,
    pub on: bool,
    pub enabled: bool,
}

pub enum Kind {
    Info(String),
    Text(TextField),
    Area(TextField),
    Checks(Vec<Check>),
    /// (title, explanation, explanation in the code font)
    Radios(Vec<(String, String, bool)>, usize),
    Combo(Vec<String>, usize),
    /// An editable combo box: any text, and (value, kind) suggestions.
    Pick(TextField, Vec<(String, String)>),
    /// A folder with a Browse button.
    Folder(TextField),
    /// A check box with a value in the middle of its sentence: "… truncated to [1] commits".
    Limit(Check, TextField, String),
    Hint(String),
    Section(String),
}

pub struct Item {
    pub key: &'static str,
    pub label: String,
    pub kind: Kind,
    pub hidden: bool,
    r: R,
}

pub struct Opt {
    pub flag: &'static str,
    pub label: &'static str,
    pub on: bool,
    /// The option takes a value, typed in its own row.
    pub value: Option<TextField>,
    /// Flags this one switches off.
    pub excludes: &'static [&'static str],
    pub(super) r: R,
}

pub fn opt(flag: &'static str, excludes: &'static [&'static str]) -> Opt {
    Opt { flag, label: flag, on: false, value: None, excludes, r: R::default() }
}

type Hook = Rc<dyn Fn(&mut Form, &mut App)>;
type Submit = Rc<dyn Fn(&mut Form, &mut App) -> bool>;

#[derive(Clone, Copy, PartialEq)]
enum At {
    Item(usize),
    Opt(usize),
}

pub struct Form {
    pub id: &'static str,
    pub title: String,
    pub width: f32,
    /// Width of the label column; 0 puts rows without labels at the left edge.
    pub label_w: f32,
    pub items: Vec<Item>,
    pub opts: Vec<Opt>,
    pub ok: String,
    pub extra: Option<String>,
    pub extra_check: Option<Check>,
    /// Shown below the first field; a non-empty one or `blocked` disables the default button.
    pub error: String,
    pub blocked: bool,
    /// Runs after every change of a value and once data arrived.
    pub changed: Option<Hook>,
    pub submit: Option<Submit>,
    pub on_extra: Option<Hook>,
    /// Repository the form acts on (an index into `roots`).
    pub roots: Vec<PathBuf>,
    /// The last value a hook filled in itself, to see whether the user changed it since.
    pub memo: String,
    /// Pages listed at the left (only the first is ever shown) and the height that needs.
    pub sidebar: Option<(Vec<(&'static str, Icon)>, f32)>,
    focus: At,
    drop: Option<(usize, f32, usize)>,
    drop_r: R,
    pub done: bool,
}

impl Form {
    pub fn new(id: &'static str, title: impl Into<String>, width: f32, ok: &str) -> Self {
        Self {
            id,
            title: title.into(),
            width,
            label_w: 0.0,
            items: vec![],
            opts: vec![],
            ok: ok.into(),
            extra: None,
            extra_check: None,
            error: String::new(),
            blocked: false,
            changed: None,
            submit: None,
            on_extra: None,
            roots: vec![],
            sidebar: None,
            memo: String::new(),
            focus: At::Item(usize::MAX),
            drop: None,
            drop_r: R::default(),
            done: false,
        }
    }
    pub fn row(mut self, key: &'static str, label: &str, kind: Kind) -> Self {
        if self.focus == At::Item(usize::MAX) && matches!(kind, Kind::Text(_) | Kind::Area(_) | Kind::Pick(..) | Kind::Folder(_)) {
            self.focus = At::Item(self.items.len());
        }
        self.items.push(Item { key, label: label.into(), kind, hidden: false, r: R::default() });
        self
    }
    pub fn labels(mut self, w: f32) -> Self {
        self.label_w = w;
        self
    }
    pub fn on_change(mut self, f: impl Fn(&mut Form, &mut App) + 'static) -> Self {
        self.changed = Some(Rc::new(f));
        self
    }
    pub fn on_ok(mut self, f: impl Fn(&mut Form, &mut App) -> bool + 'static) -> Self {
        self.submit = Some(Rc::new(f));
        self
    }
    /// Runs the change hook once and shows the dialog.
    pub fn open(mut self, a: &mut App) {
        self.notify(a);
        a.open_dialog(Box::new(self));
    }
    /// The open form `id`, for results that arrive later.
    pub fn with(a: &mut App, id: &'static str, f: impl FnOnce(&mut Form, &mut App)) {
        a.with_dialog(|d, a| {
            if let Some(form) = d.as_any().downcast_mut::<Form>().filter(|x| x.id == id) {
                f(form, a);
            }
        });
    }

    pub fn item(&mut self, key: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.key == key)
    }
    pub fn text(&self, key: &str) -> String {
        self.items
            .iter()
            .find(|i| i.key == key)
            .and_then(|i| match &i.kind {
                Kind::Text(f) | Kind::Area(f) | Kind::Pick(f, _) | Kind::Folder(f) => Some(f.text.trim().to_string()),
                Kind::Limit(_, f, _) => Some(f.text.trim().to_string()),
                Kind::Combo(o, s) => o.get(*s).cloned(),
                Kind::Info(s) => Some(s.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }
    pub fn set_text(&mut self, key: &str, v: &str) {
        if let Some(i) = self.item(key) {
            match &mut i.kind {
                Kind::Text(f) | Kind::Area(f) | Kind::Pick(f, _) | Kind::Folder(f) => f.set(v),
                Kind::Info(s) | Kind::Hint(s) => *s = v.into(),
                _ => {}
            }
        }
    }
    pub fn select_all(&mut self, key: &str) {
        if let Some(Item { kind: Kind::Text(f) | Kind::Pick(f, _) | Kind::Folder(f), .. }) = self.item(key) {
            f.anchor = 0;
            f.caret = f.text.len();
        }
    }
    pub fn focus_on(&mut self, key: &str) {
        if let Some(i) = self.items.iter().position(|i| i.key == key) {
            self.focus = At::Item(i);
        }
    }
    pub fn sel(&self, key: &str) -> usize {
        self.items
            .iter()
            .find(|i| i.key == key)
            .and_then(|i| match &i.kind {
                Kind::Combo(_, s) | Kind::Radios(_, s) => Some(*s),
                _ => None,
            })
            .unwrap_or(0)
    }
    fn checks(&self) -> impl Iterator<Item = &Check> {
        self.items
            .iter()
            .flat_map(|i| match &i.kind {
                Kind::Checks(c) => c.as_slice(),
                Kind::Limit(c, ..) => std::slice::from_ref(c),
                _ => &[],
            })
            .chain(self.extra_check.iter())
    }
    pub fn check(&mut self, key: &str) -> Option<&mut Check> {
        self.items
            .iter_mut()
            .flat_map(|i| match &mut i.kind {
                Kind::Checks(c) => c.as_mut_slice(),
                Kind::Limit(c, ..) => std::slice::from_mut(c),
                _ => &mut [],
            })
            .chain(self.extra_check.iter_mut())
            .find(|c| c.key == key)
    }
    pub fn on(&self, key: &str) -> bool {
        self.checks().any(|c| c.key == key && c.on && c.enabled)
    }
    pub fn opt_on(&self, flag: &str) -> bool {
        self.opts.iter().any(|o| o.flag == flag && o.on)
    }
    pub fn opt_value(&self, flag: &str) -> Option<String> {
        self.opts.iter().find(|o| o.flag == flag && o.on).and_then(|o| o.value.as_ref()).map(|v| v.text.trim().to_string())
    }
    pub fn hide(&mut self, key: &str, hidden: bool) {
        if let Some(i) = self.item(key) {
            i.hidden = hidden;
        }
    }
    /// The repository chosen in the `repo` combo box.
    pub fn root(&self) -> Option<PathBuf> {
        self.roots.get(self.sel("repo")).or(self.roots.first()).cloned()
    }

    fn notify(&mut self, a: &mut App) {
        if let Some(f) = self.changed.clone() {
            f(self, a);
        }
    }

    fn lines(text: &str, w: f32) -> f32 {
        text.lines().map(|l| (l.chars().count() as f32 * 6.3 / w).ceil().max(1.0)).sum()
    }
    fn control_w(&self, i: &Item) -> f32 {
        self.width - self.side_w() - 2.0 * PAD - if i.label.is_empty() && self.label_w == 0.0 { 0.0 } else { self.label_w }
    }
    fn side_w(&self) -> f32 {
        if self.sidebar.is_some() { 200.0 } else { 0.0 }
    }
    fn item_h(&self, i: &Item) -> f32 {
        if i.hidden {
            return 0.0;
        }
        match &i.kind {
            Kind::Info(_) => 26.0,
            Kind::Text(_) | Kind::Pick(..) | Kind::Combo(..) | Kind::Folder(_) | Kind::Limit(..) => ROW,
            Kind::Area(_) => 80.0,
            Kind::Checks(_) => 30.0,
            Kind::Radios(o, _) => o.iter().map(|(_, h, _)| 24.0 + if h.is_empty() { 4.0 } else { Self::lines(h, self.control_w(i) - 24.0) * 20.0 + 7.0 }).sum(),
            Kind::Hint(t) => {
                if t.is_empty() {
                    0.0
                } else {
                    Self::lines(t, self.control_w(i)) * 20.0 + 8.0
                }
            }
            Kind::Section(_) => 28.0,
        }
    }
    fn chips_h(&self) -> f32 {
        let on = self.opts.iter().filter(|o| o.on && o.value.is_none()).count();
        (if on > 0 { 30.0 } else { 0.0 }) + self.opts.iter().filter(|o| o.on && o.value.is_some()).count() as f32 * ROW
    }
    fn error_h(&self) -> f32 {
        if self.error.is_empty() { 0.0 } else { 20.0 }
    }
    /// Rows the error is shown under: the first field.
    fn error_item(&self) -> usize {
        self.items.iter().position(|i| !i.hidden && matches!(i.kind, Kind::Text(_) | Kind::Pick(..) | Kind::Folder(_))).unwrap_or(0)
    }

    fn field_mut(&mut self, at: At) -> Option<&mut TextField> {
        match at {
            At::Item(i) => match &mut self.items.get_mut(i)?.kind {
                Kind::Text(f) | Kind::Area(f) | Kind::Pick(f, _) | Kind::Folder(f) => Some(f),
                Kind::Limit(c, f, _) if c.on => Some(f),
                _ => None,
            },
            At::Opt(k) => self.opts.get_mut(k)?.value.as_mut(),
        }
    }

    /// Suggestions of the open dropdown: everything until the user types, then the matches.
    fn matches(&self, i: usize, typed: bool) -> Vec<(String, String)> {
        let Some(Item { kind: Kind::Pick(f, o), .. }) = self.items.get(i) else { return vec![] };
        let q = f.text.trim().to_lowercase();
        if !typed || q.is_empty() || o.iter().any(|x| x.0.to_lowercase() == q) {
            return o.clone();
        }
        o.iter().filter(|x| x.0.to_lowercase().contains(&q)).cloned().collect()
    }

    fn pick(&mut self, a: &mut App, n: usize) {
        let Some((i, _, _)) = self.drop.take() else { return };
        let Some((v, _)) = self.matches(i, true).get(n).cloned() else { return };
        if let Some(f) = self.field_mut(At::Item(i)) {
            f.set(v);
        }
        self.notify(a);
    }

    fn accept(&mut self, a: &mut App) {
        if self.blocked || !self.error.is_empty() {
            return;
        }
        if let Some(f) = self.submit.clone()
            && f(self, a)
        {
            self.done = true;
        }
    }

    fn paint_drop(&mut self, a: &mut App) {
        let Some((i, scroll, sel)) = self.drop else { return };
        let Some(r) = self.items.get(i).map(|x| x.r) else { return };
        let rows = self.matches(i, true);
        if rows.is_empty() {
            self.drop_r = R::default();
            return;
        }
        let t = a.theme;
        let shown = rows.len().min(10) as f32;
        let h = shown * 24.0 + 12.0;
        let y = if r.b() + 2.0 + h > a.height - 4.0 { (r.y - 2.0 - h).max(4.0) } else { r.b() + 2.0 };
        let b = R::new(r.x, y, r.w, h);
        self.drop_r = b;
        for k in 1..=4 {
            let s = k as f32 * 2.0;
            a.gfx.fill_round(R::new(b.x - s / 2.0, b.y - s / 4.0 + 2.0, b.w + s, b.h + s), 8.0 + s / 2.0, 0x00000010);
        }
        a.gfx.fill_round(b, 8.0, t.popup);
        a.gfx.stroke_round(b, 8.0, t.border_popup, 1.0);
        a.push_hit(b, Hit::Dialog(DROP_BG));
        let scroll = scroll.clamp(0.0, (rows.len() as f32 - shown).max(0.0)).floor();
        self.drop = Some((i, scroll, sel));
        for (n, (v, kind)) in rows.iter().enumerate().skip(scroll as usize).take(shown as usize) {
            let row = R::new(b.x + 6.0, b.y + 6.0 + (n as f32 - scroll) * 24.0, b.w - 12.0, 24.0);
            let h = Hit::Dialog(DROP + n as u32);
            if n == sel {
                a.gfx.fill_round(row, 4.0, t.tree_selected);
            } else if a.hover_is(h) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            a.gfx.icon(if kind == "tag" { super::ic::TAG } else { icons::BRANCH }, t.dark, row.x + 6.0, row.y + 4.0, 16.0);
            let kw = a.gfx.measure(kind, Font::Ui12);
            a.gfx.text(v, R::new(row.x + 28.0, row.y, row.w - 40.0 - kw, 24.0), Font::Ui13, t.fg_strong, Align::Left);
            a.gfx.text(kind, R::new(row.r() - kw - 10.0, row.y, kw + 4.0, 24.0), Font::Ui12, t.fg_muted, Align::Left);
            a.push_hit(row, h);
        }
        a.ui_vscroll(b.inset(0.0, 6.0), rows.len() as f32 * 24.0, scroll * 24.0, None);
    }
}

pub fn radio(a: &mut App, x: f32, y: f32, on: bool, hit: Hit, w: f32, h: f32) {
    let t = a.theme;
    let (cx, cy) = (x + 8.0, y + 12.0);
    a.dialog_control(hit, R::new(x, y + 4.0, 16.0, 16.0), Ctl::Check);
    a.dialog_ring(hit, R::new(x, y + 4.0, 16.0, 16.0), 8.0);
    if on {
        a.gfx.ellipse(cx, cy, 8.0, t.accent);
        a.gfx.ellipse(cx, cy, 3.0, 0xffffffff);
    } else {
        a.gfx.stroke_round(R::new(x, y + 4.0, 16.0, 16.0), 8.0, if a.hover_is(hit) { t.accent } else { t.fg_faint }, 1.0);
    }
    a.push_hit(R::new(x, y, w, h), hit);
}

pub fn check(a: &mut App, x: f32, y: f32, c: &Check, hit: Hit) -> f32 {
    if c.enabled {
        return a.ui_checkbox(x, y, &c.text, c.on, hit);
    }
    let t = a.theme;
    a.gfx.stroke_round(R::new(x, y + 4.0, 16.0, 16.0), 3.0, t.border_popup, 1.0);
    let w = a.gfx.measure(&c.text, Font::Ui13);
    a.gfx.text(&c.text, R::new(x + 22.0, y, w + 2.0, 24.0), Font::Ui13, t.fg_faint, Align::Left);
    w + 26.0
}

impl Dialog for Form {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn dismiss_child(&mut self) -> bool {
        self.drop.take().is_some()
    }
    fn size(&self) -> (f32, f32) {
        let content: f32 = self.items.iter().map(|i| self.item_h(i)).sum::<f32>() + self.chips_h() + self.error_h();
        let extra = if self.extra.is_some() && self.extra_check.is_some() { 38.0 } else { 0.0 };
        if let Some((_, h)) = &self.sidebar {
            return (self.width, *h);
        }
        (self.width, 44.0 + content + extra + 12.0 + 28.0 + PAD)
    }
    fn min_size(&self) -> (f32, f32) {
        (360.0, self.size().1)
    }
    fn paint(&mut self, a: &mut App, whole: R) {
        let t = a.theme;
        let side = self.side_w();
        let body = R::new(whole.x + side, whole.y, whole.w - side, whole.h);
        if let Some((pages, _)) = &self.sidebar {
            let line = whole.b() - 60.0;
            a.gfx.fill(R::new(whole.x + side - 1.0, whole.y - 12.0, 1.0, line - whole.y + 12.0), t.border_popup);
            a.gfx.fill(R::new(whole.x, line, whole.w, 1.0), t.border_popup);
            for (n, (l, ic)) in pages.iter().enumerate() {
                let r = R::new(whole.x + 5.0, whole.y - 5.0 + n as f32 * 24.0, side - 11.0, 24.0);
                if n == 0 {
                    a.gfx.fill_round(r, 4.0, t.tree_selected);
                }
                a.gfx.icon(*ic, t.dark, r.x + 8.0, r.y + 4.0, 16.0);
                a.gfx.text(l, R::new(r.x + 31.0, r.y, r.w - 34.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
            }
        }
        let error_at = self.error_item();
        let focus = self.focus;
        let mut y = body.y;
        let (label_w, error) = (self.label_w, self.error.clone());
        for i in 0..self.items.len() {
            let h = self.item_h(&self.items[i]);
            if h == 0.0 {
                continue;
            }
            let it = &mut self.items[i];
            let x0 = body.x + PAD;
            let lw = if it.label.is_empty() && label_w == 0.0 { 0.0 } else { label_w };
            let c = R::new(x0 + lw, y, body.w - 2.0 * PAD - lw, h);
            let hit = |k: u32| Hit::Dialog(ITEM + i as u32 * PER + k);
            if !it.label.is_empty() {
                let mono = it.label.starts_with("git ");
                a.gfx.text(&it.label, R::new(x0, y, lw - 6.0, 28.0f32.min(h)), if mono { Font::Code12 } else { Font::Ui13 }, if mono { t.fg_muted } else { t.fg_strong }, Align::Left);
            }
            match &mut it.kind {
                Kind::Info(s) => a.gfx.text(s, R::new(c.x, y, c.w, 24.0), Font::Ui13, t.fg_strong, Align::Left),
                Kind::Text(f) | Kind::Pick(f, _) | Kind::Folder(f) => {
                    let mut r = R::new(c.x, y, c.w, 28.0);
                    it.r = r;
                    let folder = matches!(it.key, "folder" | "location");
                    a.ui_field(f, r, focus == At::Item(i), hit(0));
                    if i == error_at && !error.is_empty() {
                        a.gfx.stroke_round(r, 4.0, t.danger, 2.0);
                    }
                    if matches!(it.kind, Kind::Pick(..)) || folder {
                        // The arrow or folder button at the right end of the field.
                        r = R::new(r.r() - 26.0, r.y + 2.0, 24.0, 24.0);
                        a.gfx.fill(R::new(r.x, r.y + 1.0, 22.0, 22.0), t.input_bg);
                        let ic: Icon = if folder { icons::FOLDER } else { icons::CHEVRON_DOWN };
                        if a.hover_is(hit(1)) {
                            a.gfx.fill_round(r.inset(1.0, 1.0), 4.0, t.toolbar_hover);
                        }
                        a.gfx.icon(ic, t.dark, r.x + 4.0, r.y + 4.0, 16.0);
                        a.push_hit(r, hit(1));
                    }
                }
                Kind::Area(f) => {
                    let r = R::new(c.x, y, c.w, 72.0);
                    it.r = r;
                    a.ui_field(f, r, focus == At::Item(i), hit(0));
                }
                Kind::Checks(v) => {
                    let mut x = c.x;
                    for (k, ch) in v.iter().enumerate() {
                        x += check(a, x, y, ch, hit(k as u32)) + 14.0;
                    }
                }
                Kind::Radios(o, sel) => {
                    let mut yy = y;
                    for (k, (title, hint, mono)) in o.iter().enumerate() {
                        let hh = if hint.is_empty() { 0.0 } else { Form::lines(hint, c.w - 24.0) * 20.0 + 3.0 };
                        radio(a, c.x, yy, k == *sel, hit(k as u32), c.w, 24.0 + hh);
                        a.gfx.text(title, R::new(c.x + 24.0, yy, c.w - 24.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
                        if !hint.is_empty() {
                            a.gfx.paragraph(hint, R::new(c.x + 24.0, yy + 23.0, c.w - 24.0, hh), if *mono { Font::Code12 } else { Font::Ui12 }, t.fg_muted);
                        }
                        yy += 28.0 + hh;
                    }
                }
                Kind::Combo(o, sel) => {
                    let r = R::new(c.x, y, c.w.min(if label_w > 0.0 && it.key != "repo" { 220.0 } else { 1000.0 }), 28.0);
                    it.r = r;
                    let s = o.get(*sel).cloned().unwrap_or_default();
                    a.ui_combo(r, &s, hit(0));
                }
                Kind::Limit(ch, f, after) => {
                    let w = check(a, c.x, y, ch, hit(0));
                    let r = R::new(c.x + w + 4.0, y - 2.0, 74.0, 28.0);
                    it.r = r;
                    if ch.on {
                        a.ui_field(f, r, focus == At::Item(i), hit(1));
                    } else {
                        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
                        a.gfx.text(&f.text, R::new(r.x + 8.0, r.y, r.w - 16.0, r.h), Font::Ui13, t.fg_faint, Align::Left);
                    }
                    a.gfx.text(after, R::new(r.r() + 8.0, y, 200.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
                }
                Kind::Hint(s) => {
                    a.gfx.paragraph(s, R::new(c.x, y, c.w, h), Font::Ui12, t.fg_muted);
                }
                Kind::Section(s) => {
                    let w = a.gfx.measure(s, Font::Ui13Bold);
                    a.gfx.text(s, R::new(c.x, y, w + 4.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
                    a.gfx.fill(R::new(c.x + w + 8.0, y + 12.0, (c.w - w - 8.0).max(0.0), 1.0), t.border_popup);
                }
            }
            y += h;
            if i == error_at && !error.is_empty() {
                a.gfx.text(&error, R::new(c.x, y - 6.0, c.w, 20.0), Font::Ui12, t.danger, Align::Left);
                y += 20.0;
            }
        }
        // Chosen options: flags as chips, those with a value as rows.
        let mut x = body.x + PAD;
        let mut any = false;
        for (k, o) in self.opts.iter_mut().enumerate().filter(|(_, o)| o.on && o.value.is_none()) {
            let w = a.gfx.measure(o.flag, Font::Code12) + 30.0;
            let r = R::new(x, y, w, 22.0);
            o.r = r;
            let h = Hit::Dialog(CHIP + k as u32);
            a.gfx.fill_round(r, 4.0, if a.hover_is(h) { t.toolbar_pressed } else { t.toolbar_hover });
            a.gfx.text(o.flag, R::new(x + 8.0, y, w - 28.0, 22.0), Font::Code12, t.fg_strong, Align::Left);
            a.gfx.icon(icons::CLOSE, t.dark, r.r() - 18.0, y + 5.0, 12.0);
            a.push_hit(r, h);
            x += w + 6.0;
            any = true;
        }
        if any {
            y += 30.0;
        }
        for (k, o) in self.opts.iter_mut().enumerate() {
            let Some(f) = o.value.as_mut().filter(|_| o.on) else { continue };
            let lw = a.gfx.measure(o.label, Font::Code12).max(60.0) + 10.0;
            a.gfx.text(o.label, R::new(body.x + PAD, y, lw, 28.0), Font::Code12, t.fg_muted, Align::Left);
            o.r = R::new(body.x + PAD + lw, y, body.w - 2.0 * PAD - lw - 28.0, 28.0);
            a.ui_field(f, o.r, focus == At::Opt(k), Hit::Dialog(OPT_FIELD + k as u32));
            a.ui_icon_button(o.r.r() + 4.0, y + 2.0, icons::CLOSE, Hit::Dialog(CHIP + k as u32), true);
            y += ROW;
        }
        // Buttons.
        let by = body.b() - PAD - 28.0;
        let mut left = body.x + PAD;
        if !self.opts.is_empty() {
            let w = a.gfx.measure("Modify options", Font::Ui13) + 38.0;
            let r = R::new(left, by, w, 28.0);
            let h = Hit::Dialog(OPTIONS);
            a.dialog_control(h, r, Ctl::Combo);
            a.dialog_ring(h, r, 4.0);
            a.gfx.fill_round(r, 4.0, if a.hover_is(h) { t.toolbar_pressed } else { t.toolbar_hover });
            a.gfx.text("Modify options", R::new(r.x + 10.0, by, w - 30.0, 28.0), Font::Ui13, t.fg_strong, Align::Left);
            a.gfx.icon(icons::CHEVRON_DOWN, t.dark, r.r() - 22.0, by + 6.0, 16.0);
            a.push_hit(r, h);
            left += w + 10.0;
        }
        let ey = if self.extra.is_some() && self.extra_check.is_some() { by - 38.0 } else { by };
        if let Some(l) = self.extra.clone() {
            let w = a.button_w(&l);
            a.ui_button(R::new(left, ey, w, 28.0), &l, false, true, Hit::Dialog(EXTRA));
            left += w + 12.0;
        }
        if let Some(c) = &self.extra_check {
            check(a, left, ey + 2.0, c, Hit::Dialog(BOX));
        }
        let cw = a.button_w("Cancel");
        let ow = a.button_w(&self.ok);
        let enabled = !self.blocked && self.error.is_empty();
        a.ui_button(R::new(body.r() - PAD - cw - 10.0 - ow, by, ow, 28.0), &self.ok.clone(), true, enabled, Hit::Dialog(OK));
        a.ui_button(R::new(body.r() - PAD - cw, by, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
        self.paint_drop(a);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        let was_open = self.drop;
        if id != DROP_BG && id < DROP {
            self.drop = None;
        }
        match id {
            OK => self.accept(a),
            CANCEL => self.done = true,
            EXTRA => {
                if let Some(f) = self.on_extra.clone() {
                    f(self, a);
                }
            }
            OPTIONS => {
                let r = a.hit_rect(Hit::Dialog(OPTIONS));
                let items: Vec<MenuItem> = self.opts.iter().enumerate().map(|(k, o)| MenuItem::new(o.label, Action::Dialog(CHIP + k as u32)).checked(o.on)).collect();
                a.open_menu_below(items, r);
            }
            BOX => {
                if let Some(c) = self.extra_check.as_mut() {
                    c.on = !c.on;
                }
                self.notify(a);
            }
            CHIP..=399 => self.action(a, id),
            OPT_FIELD..=499 => {
                let k = (id - OPT_FIELD) as usize;
                self.focus = At::Opt(k);
                if let Some(o) = self.opts.get_mut(k)
                    && let Some(f) = o.value.as_mut()
                {
                    f.click(a, o.r, x, y, mods().shift, n);
                }
            }
            DROP_BG => {}
            DROP.. => self.pick(a, (id - DROP) as usize),
            ITEM.. => {
                let i = ((id - ITEM) / PER) as usize;
                let k = ((id - ITEM) % PER) as usize;
                let Some(it) = self.items.get_mut(i) else { return };
                let r = it.r;
                match &mut it.kind {
                    Kind::Pick(..) if k == 1 => {
                        self.focus = At::Item(i);
                        // Clicking the arrow again closes the list.
                        if was_open.is_none_or(|d| d.0 != i) {
                            self.drop = Some((i, 0.0, usize::MAX));
                        }
                    }
                    Kind::Folder(_) if k == 1 => {
                        self.focus = At::Item(i);
                        BROWSE.with(|b| b.set(Some((self.id, it.key))));
                        a.pending_action = Some(Action::Cmd("vcs.browseFolder"));
                    }
                    Kind::Text(f) | Kind::Area(f) | Kind::Pick(f, _) | Kind::Folder(f) => {
                        f.click(a, r, x, y, mods().shift, n);
                        self.focus = At::Item(i);
                    }
                    Kind::Limit(c, ..) if k == 0 => {
                        c.on = !c.on;
                        self.focus = At::Item(i);
                        self.notify(a);
                    }
                    Kind::Limit(_, f, _) => {
                        f.click(a, r, x, y, mods().shift, n);
                        self.focus = At::Item(i);
                    }
                    Kind::Checks(c) => {
                        if let Some(c) = c.get_mut(k) {
                            c.on = !c.on;
                        }
                        self.notify(a);
                    }
                    Kind::Radios(_, s) => {
                        *s = k;
                        self.notify(a);
                    }
                    Kind::Combo(o, s) => {
                        let items = o.iter().enumerate().map(|(n, l)| MenuItem::new(l, Action::Dialog(100_000 + (i * 1000 + n) as u32)).checked(n == *s)).collect();
                        a.open_menu_below(items, r);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            CHIP..=399 => {
                let k = (id - CHIP) as usize;
                let Some(o) = self.opts.get_mut(k) else { return };
                o.on = !o.on;
                let (on, ex, has_field) = (o.on, o.excludes, o.value.is_some());
                if on {
                    for o in &mut self.opts {
                        if ex.contains(&o.flag) {
                            o.on = false;
                        }
                    }
                    if has_field {
                        self.focus = At::Opt(k);
                    }
                } else if self.focus == At::Opt(k) {
                    self.focus = At::Item(self.error_item());
                }
                self.notify(a);
            }
            100_000.. => {
                let (i, n) = ((id - 100_000) as usize / 1000, (id - 100_000) as usize % 1000);
                if let Some(Item { kind: Kind::Combo(_, s), .. }) = self.items.get_mut(i) {
                    *s = n;
                }
                self.notify(a);
            }
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        let at = self.focus;
        let r = match at {
            At::Item(i) => self.items.get(i).map(|i| i.r),
            At::Opt(k) => self.opts.get(k).map(|o| o.r),
        };
        if let (Some(r), Some(f)) = (r, self.field_mut(at)) {
            f.click(a, r, x, y, true, 1);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if let Some((i, scroll, sel)) = self.drop {
            let n = self.matches(i, true).len();
            match key {
                VK_ESCAPE => {
                    self.drop = None;
                    return true;
                }
                VK_DOWN | VK_UP if n > 0 => {
                    let s = match (key, sel) {
                        (VK_DOWN, usize::MAX) => 0,
                        (VK_DOWN, s) => (s + 1) % n,
                        (_, usize::MAX | 0) => n - 1,
                        (_, s) => s - 1,
                    };
                    let top = scroll.min(s as f32).max(s as f32 - 9.0);
                    self.drop = Some((i, top, s));
                    return true;
                }
                VK_RETURN if sel < n => {
                    self.pick(a, sel);
                    return true;
                }
                _ => {}
            }
        } else if key == VK_DOWN
            && let At::Item(i) = self.focus
            && matches!(self.items.get(i), Some(Item { kind: Kind::Pick(..), .. }))
        {
            self.drop = Some((i, 0.0, usize::MAX));
            return true;
        }
        let area = matches!(self.focus, At::Item(i) if matches!(self.items.get(i), Some(Item { kind: Kind::Area(_), .. })));
        if key == VK_RETURN && (m.ctrl || !area) {
            self.drop = None;
            self.accept(a);
            return true;
        }
        let at = self.focus;
        let hwnd = a.hwnd;
        let Some(f) = self.field_mut(at) else { return false };
        let before = f.text.clone();
        let used = f.key(vk, m, hwnd);
        if f.text != before {
            self.typed(a);
        }
        used
    }
    fn char(&mut self, a: &mut App, c: char) -> bool {
        let at = self.focus;
        let Some(f) = self.field_mut(at) else { return false };
        let used = f.char(c);
        if used {
            self.typed(a);
        }
        used
    }
    fn wheel(&mut self, _a: &mut App, x: f32, y: f32, lines: f32) {
        if let Some((_, s, _)) = self.drop.as_mut()
            && self.drop_r.contains(x, y)
        {
            *s = (*s + lines).max(0.0);
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        (OPT_FIELD..500).contains(&id)
            || (ITEM..DROP_BG).contains(&id) && (id - ITEM) % PER == 0 && self.items.get(((id - ITEM) / PER) as usize).is_some_and(|i| matches!(i.kind, Kind::Text(_) | Kind::Area(_) | Kind::Pick(..) | Kind::Folder(_)))
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl Form {
    fn typed(&mut self, a: &mut App) {
        if let At::Item(i) = self.focus
            && matches!(self.items.get(i), Some(Item { kind: Kind::Pick(..), .. }))
        {
            self.drop = Some((i, 0.0, usize::MAX));
        }
        self.notify(a);
    }
}

thread_local! {
    /// The folder row whose Browse button was pressed; the system dialog opens outside `App`.
    static BROWSE: std::cell::Cell<Option<(&'static str, &'static str)>> = const { std::cell::Cell::new(None) };
}

/// `vcs.browseFolder`: the folder dialog of the row that asked for it.
pub fn browsed(a: &mut App, path: PathBuf) {
    let Some((id, key)) = BROWSE.with(|b| b.take()) else { return };
    Form::with(a, id, |f, a| {
        f.set_text(key, &path.to_string_lossy());
        f.notify(a);
    });
}

// ------------------------------------------------------------------ message boxes

type Run = Box<dyn FnOnce(&mut App)>;

/// A question with its own buttons; the first is the default one. Cancel comes last.
pub struct Ask {
    title: String,
    text: String,
    buttons: Vec<(String, Option<Run>)>,
    done: bool,
}

impl Ask {
    pub fn new(title: impl Into<String>, text: impl Into<String>) -> Self {
        Self { title: title.into(), text: text.into(), buttons: vec![], done: false }
    }
    pub fn button(mut self, label: &str, f: impl FnOnce(&mut App) + 'static) -> Self {
        self.buttons.push((label.into(), Some(Box::new(f))));
        self
    }
    pub fn cancel(mut self, label: &str) -> Self {
        self.buttons.push((label.into(), None));
        self
    }
    pub fn open(self, a: &mut App) {
        a.open_dialog(Box::new(self));
    }
    fn text_h(&self) -> f32 {
        Form::lines(&self.text, 400.0).min(14.0) * 20.0
    }
}

impl Dialog for Ask {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn message(&self) -> bool {
        true
    }
    fn size(&self) -> (f32, f32) {
        (480.0, 24.0 + 26.0 + self.text_h() + 20.0 + 28.0 + 20.0)
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let c = R::new(r.x + 20.0, r.y + 20.0, 24.0, 24.0);
        a.gfx.ellipse(c.x + 12.0, c.y + 12.0, 11.0, t.accent);
        a.gfx.text("?", R::new(c.x, c.y, 24.0, 24.0), Font::Ui15, 0xffffffff, Align::Center);
        a.gfx.text(&self.title, R::new(r.x + 58.0, r.y + 18.0, r.w - 78.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        a.gfx.paragraph(&self.text, R::new(r.x + 58.0, r.y + 46.0, r.w - 78.0, self.text_h() + 4.0), Font::Ui13, t.fg);
        let mut x = r.r() - 20.0;
        for (i, (l, _)) in self.buttons.iter().enumerate().rev() {
            let w = a.button_w(l);
            x -= w;
            a.ui_button(R::new(x, r.b() - 48.0, w, 28.0), l, i == 0, true, Hit::Dialog(1 + i as u32));
            x -= 10.0;
        }
    }
    fn click(&mut self, a: &mut App, id: u32, _x: f32, _y: f32, _n: u32) {
        if let Some((_, f)) = self.buttons.get_mut((id as usize).wrapping_sub(1)) {
            self.done = true;
            if let Some(f) = f.take() {
                f(a);
            }
        }
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
