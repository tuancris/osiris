//! Dialogs of the table editor: the statements of its pending changes, and a calendar for date
//! and time columns.

use super::output::Output;
use crate::icons;
use crate::win::app::{App, Hit, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::panel::Dialog;
use crate::win::sys;
use crate::win::ui::TextField;
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const OK: u32 = 1;
pub const CANCEL: u32 = 2;
const COPY: u32 = 3;
const FIELD: u32 = 4;
const BACK: u32 = 5;
const FORWARD: u32 = 6;
const NOW: u32 = 7;
const TEXT: u32 = 8;
pub const DAY: u32 = 100;
const LINE_H: f32 = 18.0;
/// Lines the preview keeps; Copy takes all of them.
const LINES: usize = 5000;

// ---------------------------------------------------------------- preview

pub struct PreviewDialog {
    view: u32,
    title: String,
    text: String,
    lines: Vec<String>,
    count: usize,
    deletes: usize,
    scroll: f32,
    done: bool,
}

pub fn preview(a: &mut App, view: u32, table: &str, statements: Vec<String>) {
    let deletes = statements.iter().filter(|s| s.starts_with("DELETE")).count();
    let count = statements.len();
    let text = statements.iter().map(|s| format!("{s};\n")).collect::<String>();
    let lines = text.lines().take(LINES).map(|l| l.chars().take(1000).collect::<String>().replace('\t', "    ")).collect();
    a.open_dialog(Box::new(PreviewDialog { view, title: format!("Pending Changes of {table}"), text, lines, count, deletes, scroll: 0.0, done: false }));
}

impl Dialog for PreviewDialog {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        (760.0, 420.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let mut info = format!("{} in one transaction", if self.count == 1 { "1 statement".into() } else { format!("{} statements", self.count) });
        if self.deletes > 0 {
            info.push_str(&format!(", {}", if self.deletes == 1 { "1 row will be deleted".into() } else { format!("{} rows will be deleted", self.deletes) }));
        }
        a.gfx.text(&info, R::new(b.x + 16.0, b.y + 8.0, b.w - 32.0, 22.0), Font::Ui13, if self.deletes > 0 { t.warning } else { t.fg_muted }, Align::Left);
        let r = R::new(b.x + 16.0, b.y + 36.0, b.w - 32.0, b.h - 90.0);
        a.gfx.fill_round(r, 4.0, t.input_bg);
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        a.push_hit(r, Hit::Dialog(TEXT));
        let inner = r.inset(8.0, 6.0);
        let total = self.lines.len() as f32 * LINE_H;
        self.scroll = self.scroll.clamp(0.0, (total - inner.h).max(0.0));
        a.gfx.clip(inner);
        let first = (self.scroll / LINE_H) as usize;
        for (i, l) in self.lines.iter().enumerate().skip(first).take((inner.h / LINE_H) as usize + 2) {
            let c = if l.starts_with("DELETE") { t.danger } else { t.fg_editor };
            a.gfx.text(l, R::new(inner.x, inner.y + i as f32 * LINE_H - self.scroll, inner.w, LINE_H), Font::Code12, c, Align::Left);
        }
        a.gfx.unclip();
        a.ui_vscroll(R::new(r.x, inner.y, r.w, inner.h), total, self.scroll, None);
        let y = b.b() - 40.0;
        let mut x = b.r() - 16.0;
        for (label, id, primary) in [("Cancel", CANCEL, false), ("Copy to Clipboard", COPY, false), ("Submit", OK, true)] {
            let w = a.button_w(label);
            x -= w;
            a.ui_button(R::new(x, y, w, 28.0), label, primary, true, Hit::Dialog(id));
            x -= 10.0;
        }
    }
    fn click(&mut self, a: &mut App, id: u32, _: f32, _: f32, _: u32) {
        match id {
            OK => {
                let id = self.view;
                a.panel::<Output, _>(Tool::DatabaseOutput, |o, a| {
                    if let Some(v) = o.view_mut(id) {
                        v.submit_now(a);
                    }
                });
                self.done = true;
            }
            COPY => {
                sys::clipboard_set(a.hwnd, &self.text);
                a.flash("Copied to the clipboard");
            }
            CANCEL => self.done = true,
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, _: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_RETURN => self.click(a, OK, 0.0, 0.0, 1),
            VK_DOWN => self.scroll += LINE_H,
            VK_UP => self.scroll -= LINE_H,
            VK_NEXT => self.scroll += 10.0 * LINE_H,
            VK_PRIOR => self.scroll -= 10.0 * LINE_H,
            _ => return false,
        }
        true
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.scroll += lines * LINE_H;
    }
}

#[cfg(test)]
impl PreviewDialog {
    pub fn text(&self) -> &str {
        &self.text
    }
}

// ---------------------------------------------------------------- calendar

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn date(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// `2026-12-30` at the start of a value, and what follows it.
fn split_date(text: &str) -> Option<((i64, i64, i64), &str)> {
    let (d, rest) = (text.get(..10)?, &text[10..]);
    let mut p = d.split('-').map(|n| n.parse::<i64>().ok());
    let v = (p.next()??, p.next()??, p.next()??);
    (d.len() == 10 && date(days(v.0, v.1, v.2)) == v).then_some((v, rest))
}

pub fn is_date(type_name: &str) -> bool {
    let t = type_name.to_ascii_lowercase();
    !t.ends_with("[]") && (t == "date" || t.starts_with("timestamp") || t.starts_with("datetime"))
}

pub struct DateDialog {
    view: u32,
    cell: (usize, usize),
    title: String,
    /// The column has a time of day.
    time: bool,
    field: TextField,
    field_r: R,
    /// Shown month.
    month: (i64, i64),
    done: bool,
}

/// Local time as `2026-12-30 08:15:00`.
fn now() -> String {
    jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn calendar(a: &mut App, view: u32, cell: (usize, usize), column: &str, type_name: &str, value: Option<&str>) {
    let time = type_name.to_ascii_lowercase() != "date";
    let now = now();
    let start = value.unwrap_or("");
    let ((y, m, _), _) = split_date(start).or_else(|| split_date(&now)).unwrap_or(((2000, 1, 1), ""));
    let mut field = TextField::new(start);
    field.anchor = 0;
    a.open_dialog(Box::new(DateDialog { view, cell, title: format!("Edit {column}"), time, field, field_r: R::default(), month: (y, m), done: false }));
}

impl DateDialog {
    fn turn(&mut self, by: i64) {
        let n = self.month.0 * 12 + self.month.1 - 1 + by;
        self.month = (n.div_euclid(12), n.rem_euclid(12) + 1);
    }
    fn set_day(&mut self, z: i64) {
        let (y, m, d) = date(z);
        let rest = split_date(&self.field.text).map_or("", |(_, r)| r).to_owned();
        let rest = if self.time && rest.is_empty() { " 00:00:00".into() } else { rest };
        self.field.set(format!("{y:04}-{m:02}-{d:02}{rest}"));
        self.month = (y, m);
    }
    fn accept(&mut self, a: &mut App) {
        let (view, cell, text) = (self.view, self.cell, self.field.text.trim().to_owned());
        a.panel::<Output, _>(Tool::DatabaseOutput, |o, _| {
            if let Some(v) = o.view_mut(view) {
                v.put(cell, (!text.is_empty()).then_some(text));
            }
        });
        self.done = true;
    }
    fn first(&self) -> i64 {
        // The Monday on or before the first of the month; 1970-01-01 was a Thursday.
        let z = days(self.month.0, self.month.1, 1);
        z - (z + 3).rem_euclid(7)
    }
}

impl Dialog for DateDialog {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        (320.0, 366.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        self.field_r = R::new(b.x + 16.0, b.y + 12.0, b.w - 32.0, 28.0);
        self.field.placeholder = "NULL".into();
        a.ui_field(&mut self.field, self.field_r, true, Hit::Dialog(FIELD));
        const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let y = b.y + 48.0;
        a.ui_icon_button(b.x + 16.0, y, icons::CHEVRON_LEFT, Hit::Dialog(BACK), true);
        a.ui_icon_button(b.r() - 40.0, y, icons::CHEVRON_RIGHT, Hit::Dialog(FORWARD), true);
        let name = format!("{} {}", MONTHS[(self.month.1 - 1) as usize], self.month.0);
        a.gfx.text(&name, R::new(b.x + 40.0, y, b.w - 80.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Center);
        let w = ((b.w - 32.0) / 7.0).floor();
        for (i, d) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
            a.gfx.text(d, R::new(b.x + 16.0 + i as f32 * w, y + 28.0, w, 22.0), Font::Ui12, t.fg_muted, Align::Center);
        }
        let first = self.first();
        let chosen = split_date(&self.field.text).map(|((y, m, d), _)| days(y, m, d));
        let today = split_date(&now()).map(|((y, m, d), _)| days(y, m, d));
        for i in 0..42 {
            let z = first + i;
            let (_, m, d) = date(z);
            let r = R::new(b.x + 16.0 + (i % 7) as f32 * w, y + 52.0 + (i / 7) as f32 * 28.0, w, 28.0).inset(2.0, 2.0);
            let hit = Hit::Dialog(DAY + i as u32);
            if chosen == Some(z) {
                a.gfx.fill_round(r, 4.0, t.accent);
            } else if a.is_hover(hit) {
                a.gfx.fill_round(r, 4.0, t.toolbar_hover);
            }
            if today == Some(z) {
                a.gfx.stroke_round(r, 4.0, t.accent, 1.0);
            }
            let c = if chosen == Some(z) { 0xffffffff } else if m == self.month.1 { t.fg_strong } else { t.fg_faint };
            a.gfx.text(&d.to_string(), r, Font::Ui13, c, Align::Center);
            a.push_hit(r, hit);
        }
        let y = b.b() - 40.0;
        let label = if self.time { "Now" } else { "Today" };
        let w = a.button_w(label);
        a.ui_button(R::new(b.x + 16.0, y, w, 28.0), label, false, true, Hit::Dialog(NOW));
        let (cw, ow) = (a.button_w("Cancel"), a.button_w("OK"));
        a.ui_button(R::new(b.r() - 16.0 - cw, y, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
        a.ui_button(R::new(b.r() - 26.0 - cw - ow, y, ow, 28.0), "OK", true, true, Hit::Dialog(OK));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            FIELD => self.field.click(a, self.field_r, x, y, crate::win::input::mods().shift, clicks),
            BACK => self.turn(-1),
            FORWARD => self.turn(1),
            NOW => {
                let n = now();
                self.field.set(if self.time { &n } else { &n[..10] });
                if let Some(((y, m, _), _)) = split_date(&n) {
                    self.month = (y, m);
                }
            }
            OK => self.accept(a),
            CANCEL => self.done = true,
            DAY.. => {
                self.set_day(self.first() + i64::from(id - DAY));
                if clicks == 2 {
                    self.accept(a);
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let day = split_date(&self.field.text).map(|((y, m, d), _)| days(y, m, d));
        match (VIRTUAL_KEY(vk), day) {
            (VK_RETURN, _) => self.accept(a),
            (VK_PRIOR, _) => self.turn(-1),
            (VK_NEXT, _) => self.turn(1),
            (VK_UP, Some(z)) => self.set_day(z - 7),
            (VK_DOWN, Some(z)) => self.set_day(z + 7),
            _ => {
                let used = self.field.key(vk, m, a.hwnd);
                self.follow();
                return used;
            }
        }
        true
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        let used = self.field.char(ch);
        self.follow();
        used
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.turn(if lines > 0.0 { 1 } else { -1 });
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD
    }
}

impl DateDialog {
    /// The calendar shows the typed date.
    fn follow(&mut self) {
        if let Some(((y, m, _), _)) = split_date(&self.field.text) {
            self.month = (y, m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!((days(1970, 1, 1), days(2000, 3, 1), days(2026, 12, 30)), (0, 11017, 20817));
        for z in [-1_000_000, -1, 0, 59, 60, 11_016, 11_017, 20_817] {
            let (y, m, d) = date(z);
            assert_eq!(days(y, m, d), z);
        }
        assert_eq!(split_date("2026-02-28 10:00:00+07"), Some(((2026, 2, 28), " 10:00:00+07")));
        assert!(split_date("2026-02-30").is_none() && split_date("abc").is_none() && split_date("ngày mười hai").is_none());
        assert!(is_date("timestamp without time zone") && is_date("DATE") && !is_date("time") && !is_date("daterange"));
    }
}
