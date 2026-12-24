//! Hex view of a binary (or very large) file: 16 bytes a row, read from disk in 64 KB pages as
//! they are scrolled to.

use super::{BODY, OPEN_WITH, VBAR, bar_to, size_text, vbar};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const PER_ROW: u64 = 16;
const PAGE: u64 = 64 * 1024;
/// Pages kept: 4 MB around what is shown.
const KEEP: usize = 64;
const ROW_H: f32 = 20.0;
const BAR_H: f32 = 36.0;

type Read = (u64, u64, Result<(u64, Vec<u8>), String>);

pub struct Hex {
    path: PathBuf,
    binary: bool,
    pub total: u64,
    /// Bumped by a reload, so that late reads of the old content are dropped.
    epoch: u64,
    pub pages: HashMap<u64, Vec<u8>>,
    asked: HashSet<u64>,
    chan: (Sender<Read>, Receiver<Read>),
    error: Option<String>,
    /// First visible row, with a fraction.
    pub top: f64,
    pub sel: Option<u64>,
    pub body: R,
    char_w: f32,
}

fn digits(total: u64) -> usize {
    format!("{:x}", total.saturating_sub(1)).len().max(8)
}

impl Hex {
    pub fn new(path: &Path, total: u64, binary: bool) -> Self {
        Self { path: path.to_path_buf(), binary, total, epoch: 0, pages: HashMap::new(), asked: HashSet::new(), chan: std::sync::mpsc::channel(), error: None, top: 0.0, sel: None, body: R::default(), char_w: 8.0 }
    }

    pub fn follow(&mut self, path: &Path) {
        if self.path != path {
            self.path = path.to_path_buf();
            self.reload();
        }
    }

    pub fn reload(&mut self) {
        self.epoch += 1;
        self.pages.clear();
        self.asked.clear();
        self.error = None;
        self.total = std::fs::metadata(&self.path).map_or(0, |m| m.len());
        self.sel = self.sel.filter(|s| *s < self.total);
    }

    fn rows(&self) -> u64 {
        self.total.div_ceil(PER_ROW)
    }
    fn visible(&self) -> f64 {
        (self.body.h / ROW_H) as f64
    }
    fn scroll_to(&mut self, top: f64) {
        self.top = top.clamp(0.0, (self.rows() as f64 - self.visible() + 0.5).max(0.0));
    }
    fn byte(&self, at: u64) -> Option<u8> {
        self.pages.get(&(at / PAGE))?.get((at % PAGE) as usize).copied()
    }

    fn sync(&mut self, app: &App) {
        while let Ok((epoch, page, r)) = self.chan.1.try_recv() {
            if epoch != self.epoch {
                continue;
            }
            self.asked.remove(&page);
            match r {
                Ok((total, bytes)) => {
                    self.total = total;
                    self.pages.insert(page, bytes);
                }
                Err(e) => self.error = Some(e),
            }
        }
        if self.error.is_some() || self.total == 0 {
            return;
        }
        let first = self.top as u64 * PER_ROW / PAGE;
        let last = ((self.top + self.visible() + 1.0) as u64 * PER_ROW).min(self.total - 1) / PAGE;
        if self.pages.len() > KEEP {
            self.pages.retain(|p, _| p.abs_diff(first) <= KEEP as u64 / 4);
        }
        for page in first..=last {
            if self.pages.contains_key(&page) || !self.asked.insert(page) {
                continue;
            }
            let (path, tx, notify, epoch) = (self.path.clone(), self.chan.0.clone(), app.notify(), self.epoch);
            std::thread::spawn(move || {
                use std::io::{Read, Seek, SeekFrom};
                let read = || -> std::io::Result<(u64, Vec<u8>)> {
                    let mut f = std::fs::File::open(&path)?;
                    let total = f.metadata()?.len();
                    f.seek(SeekFrom::Start(page * PAGE))?;
                    let mut out = Vec::new();
                    f.take(PAGE).read_to_end(&mut out)?;
                    Ok((total, out))
                };
                if tx.send((epoch, page, read().map_err(|e| e.to_string()))).is_ok() {
                    notify();
                }
            });
        }
    }

    /// Left edges of the hex and the text columns.
    fn columns(&self) -> (f32, f32) {
        let hex = self.body.x + 12.0 + digits(self.total) as f32 * self.char_w + 16.0;
        (hex, hex + 49.0 * self.char_w + 16.0)
    }
    /// Left edge of byte `i` of a row in the hex column; a gap splits the row in halves.
    pub fn cell(&self, i: u64) -> f32 {
        self.columns().0 + (i * 3 + (i >= 8) as u64) as f32 * self.char_w
    }

    pub fn paint(&mut self, app: &mut App, area: R) {
        let t = app.theme;
        self.char_w = app.gfx.char_w;
        let cw = self.char_w;
        self.body = R::new(area.x, area.y + BAR_H + ROW_H, area.w, (area.h - BAR_H - ROW_H).max(0.0));
        self.sync(app);
        self.scroll_to(self.top);
        // Toolbar.
        let bar = R::new(area.x, area.y, area.w, BAR_H);
        app.gfx.clip(area);
        app.gfx.fill(R::new(bar.x, bar.b() - 1.0, bar.w, 1.0), t.border);
        let info = format!("{} · {} · read-only", if self.binary { "Binary file" } else { "Large file" }, size_text(self.total));
        let iw = app.gfx.measure(&info, Font::Ui12);
        app.gfx.text(&info, R::new(bar.x + 14.0, bar.y, iw + 2.0, BAR_H), Font::Ui12, t.fg_secondary, Align::Left);
        let label = "Open in Associated Application";
        let lw = app.gfx.measure(label, Font::Ui12);
        let mut right = bar.r() - 8.0;
        if bar.w > iw + lw + 60.0 {
            let b = R::new(right - lw - 16.0, bar.y + 6.0, lw + 16.0, 24.0);
            app.button_bg(b, Hit::View(OPEN_WITH), 4.0);
            app.gfx.text(label, b, Font::Ui12, t.link, Align::Center);
            app.hit(b, Hit::View(OPEN_WITH));
            right = b.x - 8.0;
        }
        if let Some(s) = self.sel {
            let mut text = format!("Offset 0x{s:X} ({s})");
            if let Some(b) = self.byte(s) {
                text += &format!(" · 0x{b:02X} = {b}");
            }
            let x = bar.x + iw + 24.0;
            if app.gfx.measure(&text, Font::Ui12) < right - x {
                app.gfx.text(&text, R::new(x, bar.y, right - x, BAR_H), Font::Ui12, t.fg_secondary, Align::Right);
            }
        }
        if let Some(e) = &self.error {
            app.gfx.text(&format!("Cannot read the file: {e}"), self.body, Font::Ui13, t.fg_muted, Align::Center);
            app.gfx.unclip();
            return;
        }
        // Column header.
        let (_, text_x) = self.columns();
        let hy = area.y + BAR_H;
        for i in 0..PER_ROW {
            app.gfx.text(&format!("{i:02X}"), R::new(self.cell(i), hy, 3.0 * cw, ROW_H), Font::Code, t.fg_faint, Align::Left);
        }
        app.gfx.text("Decoded text", R::new(text_x, hy, 140.0, ROW_H), Font::Code, t.fg_faint, Align::Left);
        app.gfx.fill(R::new(area.x, hy + ROW_H - 1.0, area.w, 1.0), t.border);
        // Rows.
        let body = self.body;
        app.gfx.clip(body);
        app.hit(body, Hit::View(BODY));
        let n = digits(self.total);
        let first = self.top as u64;
        let shift = (self.top - first as f64) as f32 * ROW_H;
        for k in 0..(body.h / ROW_H) as u64 + 2 {
            let row = first + k;
            if row >= self.rows() {
                break;
            }
            let y = body.y + k as f32 * ROW_H - shift;
            let base = row * PER_ROW;
            app.gfx.text(&format!("{base:0n$X}"), R::new(body.x + 12.0, y, n as f32 * cw + 4.0, ROW_H), Font::Code, t.line_number, Align::Left);
            if let Some(s) = self.sel.filter(|s| s / PER_ROW == row) {
                let i = s % PER_ROW;
                app.gfx.fill(R::new(self.cell(i) - 2.0, y, 2.0 * cw + 4.0, ROW_H), t.selection);
                app.gfx.fill(R::new(text_x + i as f32 * cw, y, cw, ROW_H), t.selection);
            }
            // One text run per colour keeps a full page at a few draws a row.
            let (mut hex, mut zero, mut text) = (String::new(), String::new(), String::new());
            let mut loaded = false;
            for i in 0..PER_ROW {
                if i == 8 {
                    hex.push(' ');
                    zero.push(' ');
                }
                match self.byte(base + i) {
                    Some(b) => {
                        loaded = true;
                        hex.push_str(&if b == 0 { "   ".into() } else { format!("{b:02X} ") });
                        zero.push_str(if b == 0 { "00 " } else { "   " });
                        text.push(if (0x20..0x7f).contains(&b) { b as char } else { '.' });
                    }
                    None if base + i < self.total && !loaded => zero.push_str("·· "),
                    None => {}
                }
            }
            let hr = R::new(self.cell(0), y, 50.0 * cw, ROW_H);
            app.gfx.text(&hex, hr, Font::Code, t.fg_editor, Align::Left);
            app.gfx.text(&zero, hr, Font::Code, t.fg_faint, Align::Left);
            app.gfx.text(&text, R::new(text_x, y, 17.0 * cw, ROW_H), Font::Code, t.fg_secondary, Align::Left);
        }
        // The bar works in viewport units: pixel counts of a huge file lose precision in f32.
        let pages = (self.rows() as f64 + 0.5) / self.visible().max(1.0);
        if pages > 1.0 {
            let content = (pages * body.h as f64) as f32;
            let at = (self.top / (self.rows() as f64 + 0.5 - self.visible())) as f32;
            vbar(app, body, content, at * (content - body.h));
        }
        app.gfx.unclip();
        app.gfx.unclip();
    }

    pub fn press(&mut self, id: u32, x: f32, y: f32) -> bool {
        match id {
            VBAR => self.drag(y),
            BODY => {
                let row = (self.top + ((y - self.body.y) / ROW_H) as f64) as u64;
                let text_x = self.columns().1;
                let i = if x >= text_x { ((x - text_x) / self.char_w) as u64 } else { (0..PER_ROW).rev().find(|&i| x >= self.cell(i) - 2.0).unwrap_or(0) };
                let at = row * PER_ROW + i.min(PER_ROW - 1);
                if at < self.total {
                    self.sel = Some(at);
                }
                return false;
            }
            _ => return false,
        }
        true
    }

    pub fn drag(&mut self, y: f32) {
        let pages = (self.rows() as f64 + 0.5) / self.visible().max(1.0);
        let at = bar_to(self.body, (pages * self.body.h as f64) as f32, y);
        self.scroll_to(at as f64 * (self.rows() as f64 + 0.5 - self.visible()));
    }

    pub fn wheel(&mut self, lines: f32) {
        self.scroll_to(self.top + lines as f64);
    }

    pub fn key(&mut self, _app: &App, vk: u16, m: &Mods) -> bool {
        if m.alt || self.total == 0 {
            return false;
        }
        let at = self.sel.unwrap_or(0) as i64;
        let row = PER_ROW as i64;
        let page = (self.visible() as i64 - 1).max(1) * row;
        let next = match (m.ctrl, VIRTUAL_KEY(vk)) {
            (false, VK_LEFT) => at - 1,
            (false, VK_RIGHT) => at + 1,
            (false, VK_UP) => at - row,
            (false, VK_DOWN) => at + row,
            (false, VK_PRIOR) => at - page,
            (false, VK_NEXT) => at + page,
            (false, VK_HOME) => at - at % row,
            (false, VK_END) => at - at % row + row - 1,
            (true, VK_HOME) => 0,
            (true, VK_END) => i64::MAX,
            _ => return false,
        }
        .clamp(0, self.total as i64 - 1) as u64;
        self.sel = Some(next);
        let r = (next / PER_ROW) as f64;
        let full = (self.visible().floor() - 1.0).max(0.0);
        if r < self.top {
            self.scroll_to(r);
        } else if r > self.top + full {
            self.scroll_to(r - full);
        }
        true
    }
}
