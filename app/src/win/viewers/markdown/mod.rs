//! The Markdown preview: blocks parsed on a thread (`parse`), laid out only while they are on
//! screen with the painter of the agents' replies (`agents::md`), scrolled together with the
//! source. The scroll position is a block and an offset in it, so that heights guessed for
//! blocks never seen do not move what is shown.

pub mod edit;
pub mod inline;
pub mod parse;
pub mod source;

use super::image::{self, Loaded, inline_css, svg_size};
use super::{BODY, VBAR, vbar};
use crate::icons;
use crate::model::editor::search::{MAX_MATCHES, Query};
use crate::win::agents::md::{self, Block, Kind, Look, Pos};
use crate::win::app::{App, Focus, Hit};
use crate::win::gfx::{Align, Font, Gfx, Picture, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::search::{Inline as Toggle, search_field};
use crate::win::ui::TextField;
use inline::len16;
use parse::{Body, Doc, Item};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

const PAD_X: f32 = 28.0;
const PAD_Y: f32 = 16.0;
/// Pictures are kept no larger than a big window.
const PICTURE: u32 = 2048;
const FIND_H: f32 = 36.0;

// Ids of `Hit::View`, after those of `viewers`.
const FIND: u32 = 100;
const FIND_CASE: u32 = 101;
const FIND_WORD: u32 = 102;
const FIND_REGEX: u32 = 103;
const FIND_CLEAR: u32 = 104;
const FIND_UP: u32 = 105;
const FIND_DOWN: u32 = 106;
const FIND_CLOSE: u32 = 107;
/// A visible code block, and its copy button.
const CODE: u32 = 1000;
const COPY: u32 = 2000;

fn range16(a: u32, n: u32) -> DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE { startPosition: a, length: n }
}

pub fn is_markdown(path: Option<&Path>) -> bool {
    path.is_some_and(|p| matches!(super::ext(p).as_str(), "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdwn" | "mdx"))
}

enum Pic {
    Loading(Receiver<Loaded>),
    /// None while it is far from the screen.
    Raster(Option<Picture>, (f32, f32)),
    Svg(String, (f32, f32)),
    Failed,
}

struct Find {
    field: TextField,
    case: bool,
    word: bool,
    regex: bool,
    focus: bool,
    rect: R,
    hits: Vec<(usize, u32, u32)>,
    at: usize,
    /// What `hits` belong to.
    of: Option<(Query, u64)>,
    error: bool,
}

/// A block as last painted.
struct Spot {
    item: usize,
    r: R,
}

pub struct Preview {
    doc: Doc,
    blocks: Vec<Option<Block>>,
    /// Real heights of blocks laid out once, guesses for the others.
    heights: Vec<f32>,
    /// The version `doc` was made of, and one being parsed.
    version: Option<u64>,
    rx: Option<(u64, Receiver<Doc>)>,
    /// Counts documents taken up.
    epoch: u64,
    look: Option<(f32, Look)>,
    pub zoom: f32,
    width: f32,
    /// First block on screen, and how much of it is above the edge.
    top: usize,
    off: f32,
    /// The source's scroll position the preview last agreed with.
    source: f32,
    moved: bool,
    body: R,
    spots: Vec<Spot>,
    links: Vec<(R, String)>,
    tasks: Vec<(R, usize)>,
    codes: Vec<usize>,
    copied: Option<usize>,
    pictures: HashMap<PathBuf, Pic>,
    sel: Option<(Pos, Pos)>,
    /// The preview has the keyboard rather than the source beside it.
    pub focus: bool,
    find: Option<Find>,
    /// An anchor to go to once the document is there.
    goto: Option<String>,
    pressed: Option<(f32, f32)>,
    /// The link its menu was opened on.
    link: Option<String>,
    /// Where a click leads, once this view is back in its document.
    pub leave: Option<Target>,
}

/// What a link leads to.
#[derive(Debug, PartialEq)]
pub enum Target {
    Web(String),
    File(PathBuf, Option<String>),
    Anchor(String),
    None,
}

pub fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Resolves a link or a picture of the file `from`.
pub fn resolve(from: Option<&Path>, root: Option<&Path>, url: &str) -> Target {
    let url = url.trim();
    let low = url.to_ascii_lowercase();
    if let Some(a) = url.strip_prefix('#') {
        return Target::Anchor(percent(a));
    }
    if ["http://", "https://", "mailto:"].iter().any(|p| low.starts_with(p)) {
        return Target::Web(url.to_string());
    }
    let local = if low.starts_with("file:") {
        match url::Url::parse(url).ok().and_then(|u| u.to_file_path().ok()) {
            Some(p) => return Target::File(p, None),
            None => return Target::None,
        }
    } else {
        url
    };
    // `C:\x` is a path; any other scheme is not opened.
    if local.find(':').is_some_and(|i| i > 1 && local[..i].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))) {
        return Target::None;
    }
    let (path, anchor) = local.split_once('#').map_or((local, None), |(p, a)| (p, Some(percent(a))));
    let path = percent(path.split('?').next().unwrap_or(path));
    if path.is_empty() || path.starts_with("//") || path.starts_with("\\\\") {
        return Target::None;
    }
    let dir = from.and_then(Path::parent);
    let base = if path.starts_with('/') { root.or(dir) } else { dir };
    let Some(base) = base else { return Target::None };
    let mut full = base.to_path_buf();
    for part in path.trim_start_matches('/').split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                full.pop();
            }
            p if p.ends_with(':') => full = PathBuf::from(format!("{p}\\")),
            p => full.push(p),
        }
    }
    Target::File(full, anchor)
}

/// Bold, italic and struck out text of the source line `line`.
pub fn fonts(hl: &crate::model::highlight::Highlights, l: &IDWriteTextLayout, line: usize, to16: impl Fn(u32) -> u32) {
    let line = line as u32;
    let from = hl.fonts.partition_point(|f| f.0 < line);
    for &(_, a, b, f) in hl.fonts[from..].iter().take_while(|f| f.0 == line) {
        let (a, b) = (to16(a), to16(b));
        if b <= a {
            continue;
        }
        let r = range16(a, b - a);
        unsafe {
            if f & source::BOLD != 0 {
                let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, r);
            }
            if f & source::ITALIC != 0 {
                let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r);
            }
            if f & source::STRIKE != 0 {
                let _ = l.SetStrikethrough(true, r);
            }
            if f & source::UNDERLINE != 0 {
                let _ = l.SetUnderline(true, r);
            }
        }
    }
}

fn anchors_line(text: &str, anchor: &str) -> Option<usize> {
    let d = parse::parse(text, false);
    d.anchors.get(anchor).or_else(|| d.anchors.get(&anchor.to_lowercase())).and_then(|&i| d.items.get(i)).map(|i| i.line)
}

/// Opens a link of the file `from`.
pub fn follow(app: &mut App, t: Target) {
    match t {
        Target::Web(u) => {
            #[cfg(test)]
            app.flash(u);
            #[cfg(not(test))]
            crate::win::update::open_url(&u);
        }
        Target::File(p, anchor) => {
            if !p.is_file() {
                return app.flash(format!("Cannot find {}", p.display()));
            }
            app.open_file(&p);
            let Some(a) = anchor else { return };
            let Some(d) = app.doc_mut().filter(|d| d.doc.path.as_deref() == Some(&*p) && !d.doc.locked) else { return };
            let line = a.strip_prefix('L').and_then(|n| n.split('-').next()?.parse::<usize>().ok()).map(|n| n.saturating_sub(1));
            if let Some(line) = line.or_else(|| is_markdown(Some(&p)).then(|| anchors_line(&d.doc.rope.to_string(), &a)).flatten()) {
                let at = d.doc.pos(line.min(d.doc.line_count().saturating_sub(1)), 0);
                (d.doc.caret, d.doc.anchor) = (at, at);
                d.doc.reveal(at);
                d.doc.scroll_line = d.doc.line_to_row(line) as f32;
            }
        }
        Target::Anchor(_) | Target::None => {}
    }
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            doc: Doc::default(),
            blocks: Vec::new(),
            heights: Vec::new(),
            version: None,
            rx: None,
            epoch: 0,
            look: None,
            zoom: 0.0,
            width: 0.0,
            top: 0,
            off: 0.0,
            source: f32::NAN,
            moved: false,
            body: R::default(),
            spots: Vec::new(),
            links: Vec::new(),
            tasks: Vec::new(),
            codes: Vec::new(),
            copied: None,
            pictures: HashMap::new(),
            sel: None,
            focus: false,
            find: None,
            goto: None,
            pressed: None,
            link: None,
            leave: None,
        }
    }
}

impl Preview {
    /// Frees the document and its layouts, keeping the zoom.
    pub fn clear(&mut self) {
        *self = Self { zoom: self.zoom, ..Default::default() };
    }

    #[cfg(test)]
    pub fn ready(&self, version: u64) -> bool {
        self.version == Some(version)
    }

    fn em(&self) -> f32 {
        self.look.as_ref().map_or(14.0, |l| l.0)
    }

    fn font_size(&self, gfx: &Gfx) -> f32 {
        let base = crate::state::options().languages.markdown.preview_font_size.map_or(gfx.code_size, |s| s as f32);
        (base + self.zoom).clamp(4.0, 72.0)
    }

    // ------------------------------------------------------------ document

    fn sync(&mut self, app: &App) {
        if let Some((v, rx)) = &self.rx {
            match rx.try_recv() {
                Ok(d) => {
                    let v = *v;
                    self.rx = None;
                    self.take(d, v);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rx = None,
                Err(_) => {}
            }
        }
        let Some(d) = app.doc().map(|d| &d.doc) else { return };
        if self.rx.is_some() || self.version == Some(d.version) {
            return;
        }
        let (rope, version, notify) = (d.rope.clone(), d.version, app.notify());
        let breaks = crate::state::options().languages.markdown.soft_line_breaks == ide_core::settings::MarkdownSoftLineBreaks::Break;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let doc = parse::parse(&rope.to_string(), breaks);
            if tx.send(doc).is_ok() {
                notify();
            }
        });
        // Usually done at once: no empty first frame, and no second one while typing.
        match rx.recv_timeout(std::time::Duration::from_millis(4)) {
            Ok(d) => self.take(d, version),
            Err(_) => self.rx = Some((version, rx)),
        }
    }

    /// Takes up a new document; blocks that did not change keep their layouts.
    fn take(&mut self, new: Doc, version: u64) {
        let old = &self.doc.items;
        let head = old.iter().zip(&new.items).take_while(|(a, b)| a.key == b.key).count();
        let most = old.len().min(new.items.len()) - head;
        let tail = old.iter().rev().zip(new.items.iter().rev()).take(most).take_while(|(a, b)| a.key == b.key).count();
        let mut blocks: Vec<Option<Block>> = Vec::with_capacity(new.items.len());
        let mut heights = Vec::with_capacity(new.items.len());
        let cut = old.len() - tail;
        let changed = new.items.len() - head - tail;
        let mut rest = self.blocks.split_off(cut);
        blocks.extend(self.blocks.drain(..head));
        blocks.extend((0..changed).map(|_| None));
        blocks.append(&mut rest);
        heights.extend_from_slice(&self.heights[..head]);
        heights.extend(new.items[head..head + changed].iter().map(|i| self.guess(i)));
        heights.extend_from_slice(&self.heights[cut..]);
        // What is on screen stays there.
        if self.top >= cut {
            self.top = self.top + new.items.len() - old.len();
        } else if self.top >= head + changed.max(1) {
            self.top = (head + changed).saturating_sub(1);
            self.off = 0.0;
        }
        if self.sel.is_some_and(|(a, b)| a.0.max(b.0) >= head) {
            self.sel = None;
        }
        self.top = self.top.min(new.items.len().saturating_sub(1));
        (self.doc, self.blocks, self.heights) = (new, blocks, heights);
        self.version = Some(version);
        self.epoch += 1;
    }

    fn guess(&self, i: &Item) -> f32 {
        let em = self.em();
        let w = (self.width - i.x * em).max(em * 8.0);
        let lines = |s: &str, k: f32| s.lines().map(|l| (l.len() as f32 * em * 0.5 * k / w).ceil().max(1.0)).sum::<f32>().max(1.0);
        match &i.body {
            Body::Text(t) => lines(&t.text, 1.0) * em * 1.6,
            Body::Heading(_, t) => lines(&t.text, 1.5) * em * 2.0,
            Body::Code { text, .. } => lines(text, 1.1) * em * 1.35 + 20.0,
            Body::Table { cells, .. } => cells.len() as f32 * (em * 1.6 + 8.0),
            Body::Images(_) => 120.0,
            Body::Rule => 1.0,
        }
    }

    // -------------------------------------------------------------- layout

    /// Space above item `i`.
    fn gap(&self, i: usize) -> f32 {
        if i == 0 {
            return PAD_Y;
        }
        let v = &self.doc.items;
        (v[i - 1].bottom.max(v[i].top) * self.em()).round()
    }

    fn slot(&self, i: usize) -> f32 {
        self.gap(i) + self.heights[i]
    }

    fn lay(&mut self, app: &App, i: usize) {
        let Some((em, look)) = self.look.clone() else { return };
        if self.blocks[i].is_none() {
            let it = &self.doc.items[i];
            let w = (self.width - it.x * em).max(60.0);
            let gfx = &app.gfx;
            let b = match &it.body {
                Body::Text(t) => md::text_block(gfx, Kind::Para, t.clone(), &look.body, 0.0, w, &look),
                Body::Heading(n, t) => {
                    let mut b = md::text_block(gfx, Kind::Heading, t.clone(), look.head(*n), 0.0, w, &look);
                    if *n < 3 {
                        // The line under it.
                        b.h += (em * 0.3).round() + 1.0;
                    }
                    b
                }
                Body::Code { lang, text, first, last } => {
                    let mut b = md::code_block(gfx, text.clone(), lang.clone(), (if *first { 10.0 } else { 0.0 }, if *last { 10.0 } else { 0.0 }), w, &look);
                    if let Some(l) = source::language(lang) {
                        b.syntax = crate::model::highlight::utf16_spans(&l, text);
                    }
                    b
                }
                Body::Table { cells, sides, head, chars } => md::table_block(gfx, cells.clone(), sides, *head, chars.as_ref().map(|c| c.as_slice()), w, &look),
                Body::Rule => md::text_block(gfx, Kind::Rule, Default::default(), &look.body, 0.0, w, &look),
                Body::Images(_) => md::text_block(gfx, Kind::Para, Default::default(), &look.body, 0.0, w, &look),
            };
            if it.center && let Some(l) = &b.layout {
                unsafe {
                    let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                }
            }
            self.heights[i] = if matches!(it.body, Body::Rule) { 1.0 } else { b.h };
            self.blocks[i] = Some(b);
        }
        if matches!(self.doc.items[i].body, Body::Images(_)) {
            // Pictures grow when they arrive.
            self.heights[i] = self.flow(app, i).1;
        }
    }

    /// Where the pictures of item `i` go, relative to its top left, and their height.
    fn flow(&mut self, app: &App, i: usize) -> (Vec<R>, f32) {
        let em = self.em();
        let it = &self.doc.items[i];
        let Body::Images(images) = &it.body else { return (Vec::new(), 0.0) };
        let w = (self.width - it.x * em).max(60.0);
        let file = app.doc().and_then(|d| d.doc.path.clone());
        let mut sizes = Vec::new();
        for im in images {
            let path = match resolve(file.as_deref(), app.project.as_deref(), &im.src) {
                Target::File(p, _) => Some(p),
                _ => None,
            };
            let natural = path.and_then(|p| {
                match self.pictures.entry(p.clone()).or_insert_with(|| start(app, &p)) {
                    Pic::Raster(_, s) | Pic::Svg(_, s) => Some(*s),
                    Pic::Loading(_) | Pic::Failed => None,
                }
            });
            sizes.push(match natural {
                Some((nw, nh)) => {
                    let px = |v: f32| if v < 0.0 { -v * w } else { v };
                    let (iw, ih) = match (im.w.map(px), im.h.map(|h| if h < 0.0 { nh } else { h })) {
                        (Some(iw), Some(ih)) => (iw, ih),
                        (Some(iw), None) => (iw, iw * nh / nw),
                        (None, Some(ih)) => (ih * nw / nh, ih),
                        _ => (nw, nh),
                    };
                    let k = (w / iw).min(1.0);
                    (iw * k, ih * k)
                }
                None => ((app.gfx.measure(&alt(im), Font::Ui13) + 30.0).min(w), 24.0),
            });
        }
        // Rows, bottoms aligned.
        let (mut out, mut y, mut from) = (Vec::new(), 0.0, 0);
        while from < sizes.len() {
            let mut to = from;
            let mut x = 0.0;
            while to < sizes.len() && (to == from || x + sizes[to].0 <= w) {
                x += sizes[to].0 + 6.0;
                to += 1;
            }
            let h = sizes[from..to].iter().map(|s| s.1).fold(0.0, f32::max);
            let mut x = if it.center { ((w - x + 6.0) / 2.0).max(0.0) } else { 0.0 };
            for s in &sizes[from..to] {
                out.push(R::new(x.round(), y + h - s.1, s.0, s.1));
                x += s.0 + 6.0;
            }
            y += h + 6.0;
            from = to;
        }
        (out, (y - 6.0).max(0.0))
    }

    /// Takes finished pictures; those far from the screen are freed, keeping their size.
    fn poll_pictures(&mut self, app: &App, near: &std::collections::HashSet<PathBuf>) {
        for (path, p) in &mut self.pictures {
            match p {
                Pic::Loading(rx) => {
                    if let Ok(r) = rx.try_recv() {
                        *p = r.map_or(Pic::Failed, |(p, _)| {
                            let s = (p.size.0 as f32, p.size.1 as f32);
                            Pic::Raster(Some(p), s)
                        });
                    }
                }
                Pic::Raster(data @ Some(_), _) if !near.contains(path) => *data = None,
                Pic::Raster(None, _) if near.contains(path) => *p = start(app, path),
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------ scrolling

    /// Moves by `dy` pixels, laying out what is passed.
    fn shift(&mut self, app: &App, dy: f32) {
        self.off += dy;
        let n = self.doc.items.len();
        while self.off < 0.0 && self.top > 0 {
            self.top -= 1;
            self.lay(app, self.top);
            self.off += self.slot(self.top);
        }
        if n > 0 {
            self.lay(app, self.top);
            while self.off >= self.slot(self.top) && self.top + 1 < n {
                self.off -= self.slot(self.top);
                self.top += 1;
                self.lay(app, self.top);
            }
        }
        self.off = self.off.max(0.0);
        // The end stops 60% down the page.
        let view = self.body.h;
        let tail = view * 0.4;
        loop {
            let mut left = tail - self.off;
            for i in self.top..n {
                left += self.slot(i);
                if left > view * 3.0 {
                    return;
                }
            }
            let mut new = false;
            for i in self.top..n {
                let h = self.heights[i];
                self.lay(app, i);
                new |= (self.heights[i] - h).abs() > 0.5;
            }
            if new {
                continue;
            }
            if left >= view || (self.top == 0 && self.off == 0.0) {
                return;
            }
            // Up by what is missing, or to the top.
            let up = view - left;
            if self.off >= up {
                self.off -= up;
                return;
            }
            if self.top == 0 {
                self.off = 0.0;
                return;
            }
            self.top -= 1;
            self.lay(app, self.top);
            self.off += self.slot(self.top);
        }
    }

    fn scroll_by(&mut self, app: &App, dy: f32) {
        self.shift(app, dy);
        self.moved = true;
    }

    /// The source line at the top edge.
    fn line_at_top(&self) -> f32 {
        let Some(it) = self.doc.items.get(self.top) else { return 0.0 };
        let gap = self.gap(self.top);
        if self.off < gap {
            let before = if self.top == 0 { 0 } else { self.doc.items[self.top - 1].end.min(it.line) };
            return before as f32 + (it.line - before) as f32 * self.off / gap.max(1.0);
        }
        it.line as f32 + (it.end - it.line) as f32 * ((self.off - gap) / self.heights[self.top].max(1.0)).min(1.0)
    }

    fn to_line(&mut self, app: &App, line: f32) {
        let v = &self.doc.items;
        if v.is_empty() {
            return;
        }
        // Notes stand after the text they belong to: only what is in order counts.
        let mut i = v.partition_point(|i| i.line as f32 <= line);
        i = i.saturating_sub(1);
        // Several blocks can come from one line: take the first.
        while i > 0 && v[i - 1].line == v[i].line {
            i -= 1;
        }
        let (a, b) = (v[i].line as f32, v[i].end as f32);
        self.lay(app, i);
        if line <= a && i == 0 {
            (self.top, self.off) = (0, if a > 0.0 { self.gap(0) * line / a } else { 0.0 });
        } else if line < b || i + 1 == self.doc.items.len() {
            (self.top, self.off) = (i, self.gap(i) + self.heights[i] * ((line - a) / (b - a).max(1.0)).clamp(0.0, 1.0));
        } else {
            let next = self.doc.items[i + 1].line as f32;
            (self.top, self.off) = (i + 1, self.gap(i + 1) * ((line - b) / (next - b).max(1.0)).clamp(0.0, 1.0));
        }
        self.shift(app, 0.0);
    }

    fn to_item(&mut self, app: &App, i: usize, above: f32) {
        if i < self.doc.items.len() {
            self.lay(app, i);
            (self.top, self.off) = (i, self.gap(i));
            self.scroll_by(app, -above);
        }
    }

    fn content(&self) -> (f32, f32) {
        let before: f32 = (0..self.top).map(|i| self.slot(i)).sum();
        let all = before + (self.top..self.doc.items.len()).map(|i| self.slot(i)).sum::<f32>();
        (before + self.off, all + self.body.h * 0.4)
    }

    pub fn wheel(&mut self, app: &App, lines: f32, ctrl: bool) {
        if ctrl {
            return self.zoom_by(if lines < 0.0 { 1.0 } else { -1.0 });
        }
        self.scroll_by(app, lines * 32.0);
    }

    fn zoom_by(&mut self, d: f32) {
        self.zoom = if d == 0.0 { 0.0 } else { (self.zoom + d).clamp(-10.0, 48.0) };
    }

    // ------------------------------------------------------------- painting

    pub fn paint(&mut self, app: &mut App, pane: R) {
        app.hit(pane, Hit::View(BODY));
        let mut body = pane;
        if self.find.is_some() {
            body = R::new(pane.x, pane.y + FIND_H, pane.w, (pane.h - FIND_H).max(0.0));
        }
        self.body = body;
        let size = self.font_size(&app.gfx);
        let width = (body.w - 2.0 * PAD_X).max(60.0);
        if self.look.as_ref().is_none_or(|l| l.0 != size) || (self.width - width).abs() > 0.5 {
            let share = if self.doc.items.is_empty() { 0.0 } else { self.off / self.slot(self.top).max(1.0) };
            if self.look.as_ref().is_none_or(|l| l.0 != size) {
                self.look = Look::doc(&app.gfx, size).map(|l| (size, l));
            }
            self.width = width;
            self.blocks.iter_mut().for_each(|b| *b = None);
            self.heights = self.doc.items.iter().map(|i| self.guess(i)).collect();
            if !self.doc.items.is_empty() {
                self.lay(app, self.top);
                self.off = share * self.slot(self.top);
            }
        }
        self.sync(app);
        if self.version.is_none() {
            return;
        }
        self.follow_source(app);
        self.shift(app, 0.0);
        self.push_source(app);
        self.search();
        app.gfx.clip(body);
        self.spots.clear();
        self.links.clear();
        self.tasks.clear();
        self.codes.clear();
        let mut near = std::collections::HashSet::new();
        let (mut y, mut i) = (body.y - self.off, self.top);
        while i < self.doc.items.len() && y < body.b() + 200.0 {
            self.lay(app, i);
            y += self.gap(i);
            if y < body.b() {
                self.paint_item(app, i, y, &mut near);
            } else if let Body::Images(_) = &self.doc.items[i].body {
                // Fetch the next pictures early.
                self.near(app, i, &mut near);
            }
            y += self.heights[i];
            i += 1;
        }
        app.gfx.unclip();
        // Layouts of blocks far from the screen are dropped; their heights stay.
        let keep = self.top.saturating_sub(60)..i + 60;
        for (k, b) in self.blocks.iter_mut().enumerate() {
            if !keep.contains(&k) {
                *b = None;
            }
        }
        self.poll_pictures(app, &near);
        if self.doc.items.is_empty() {
            return self.paint_find(app, pane);
        }
        let (at, all) = self.content();
        if all > body.h * 1.4 + 1.0 || at > 0.0 {
            vbar(app, body, all, at);
        }
        self.paint_find(app, pane);
    }

    fn near(&self, app: &App, i: usize, near: &mut std::collections::HashSet<PathBuf>) {
        let Body::Images(v) = &self.doc.items[i].body else { return };
        let file = app.doc().and_then(|d| d.doc.path.as_deref());
        near.extend(v.iter().filter_map(|im| match resolve(file, app.project.as_deref(), &im.src) {
            Target::File(p, _) => Some(p),
            _ => None,
        }));
    }

    fn paint_item(&mut self, app: &mut App, i: usize, y: f32, near: &mut std::collections::HashSet<PathBuf>) {
        let t = app.theme;
        let em = self.em();
        let it = &self.doc.items[i];
        let left = self.body.x + PAD_X;
        let x = left + it.x * em;
        let w = (self.width - it.x * em).max(60.0);
        let h = self.heights[i];
        let r = R::new(x, y, w, h);
        for (qx, id) in &it.quotes {
            let joined = i > 0 && self.doc.items[i - 1].quotes.iter().any(|q| q.1 == *id);
            let up = if joined { self.gap(i) } else { 0.0 };
            app.gfx.fill(R::new(left + qx * em, y - up, 3.0, h + up), t.border_popup);
        }
        let fg = if it.quotes.is_empty() { t.fg_editor } else { t.fg_secondary };
        let line = em * 1.6;
        if let Some((no, on)) = it.task {
            let s = (em * 0.95).round();
            let b = R::new((x - s - 7.0).round(), (y + (line - s) / 2.0).round(), s, s);
            if on {
                app.gfx.fill_round(b, 3.0, t.accent);
                let (cx, cy) = (b.x + s * 0.24, b.y + s * 0.52);
                for k in [0.0, 0.7] {
                    app.gfx.segment(cx, cy + k, cx + s * 0.2, cy + s * 0.2 + k, 0xffffffff);
                    app.gfx.segment(cx + s * 0.2, cy + s * 0.2 + k, cx + s * 0.55, cy - s * 0.22 + k, 0xffffffff);
                }
            } else {
                app.gfx.stroke_round(b, 3.0, t.fg_muted, 1.0);
            }
            self.tasks.push((R::new(b.x - 3.0, b.y - 3.0, s + 6.0, s + 6.0), no));
        } else if it.marker == "•" {
            let c = (x - em * 0.75, y + line / 2.0);
            if it.x < 3.0 { app.gfx.ellipse(c.0, c.1, em * 0.19, fg) } else { app.gfx.stroke_round(R::new(c.0 - em * 0.19, c.1 - em * 0.19, em * 0.38, em * 0.38), em * 0.19, fg, 1.0) }
        } else if !it.marker.is_empty() {
            let m = md::text_block(&app.gfx, Kind::Para, inline::Inline::plain(it.marker.clone()), &self.look.as_ref().unwrap().1.body, 0.0, em * 4.0, &self.look.as_ref().unwrap().1);
            if let Some(l) = &m.layout {
                unsafe {
                    let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                }
                app.gfx.draw_layout(l, x - em * 4.45, y, fg);
            }
        }
        self.spots.push(Spot { item: i, r });
        if matches!(it.body, Body::Images(_)) {
            self.near(app, i, near);
            return self.paint_images(app, i, x, y);
        }
        let mut marks: Vec<(u32, u32, u32)> = Vec::new();
        if let Some(f) = &self.find {
            let from = f.hits.partition_point(|m| m.0 < i);
            for (k, m) in f.hits.iter().enumerate().skip(from).take_while(|(_, m)| m.0 == i) {
                marks.push((m.1, m.2, if k == f.at { (t.accent & 0xffffff00) | 0xb0 } else { t.search_result }));
            }
        }
        if let Some((a, b)) = self.selection()
            && (a.0..=b.0).contains(&i)
        {
            let e = if i == b.0 { b.1 } else { u32::MAX };
            let n = self.blocks[i].as_ref().map_or(0, |b| len16(&b.text));
            marks.push((if i == a.0 { a.1 } else { 0 }, e.min(n), if self.focus && app.focus == Focus::Editor { t.selection } else { t.selection_inactive }));
        }
        let Some(b) = &self.blocks[i] else { return };
        md::paint_block(&app.gfx, b, x, y, w, fg, &t, &marks);
        if let Body::Heading(1 | 2, _) = it.body {
            app.gfx.fill(R::new(x, y + h - 1.0, w, 1.0), t.border_popup);
        }
        if let Body::Code { first: true, .. } = it.body {
            let n = self.codes.len() as u32;
            self.codes.push(i);
            app.hit(r, Hit::View(CODE + n));
            let c = R::new(r.r() - 28.0, y + 5.0, 22.0, 22.0);
            let over = app.hover_is(Hit::View(CODE + n)) || app.hover_is(Hit::View(COPY + n));
            if over || self.copied == Some(i) {
                app.gfx.fill_round(c, 4.0, t.elev);
                app.button_bg(c, Hit::View(COPY + n), 4.0);
                app.gfx.icon(if self.copied == Some(i) { super::CHECK } else { icons::COPY }, t.dark, c.x + 3.0, c.y + 3.0, 16.0);
            }
            app.hit(c, Hit::View(COPY + n));
        }
    }

    fn paint_images(&mut self, app: &mut App, i: usize, x: f32, y: f32) {
        let t = app.theme;
        let (rects, _) = self.flow(app, i);
        let Body::Images(images) = &self.doc.items[i].body else { return };
        let file = app.doc().and_then(|d| d.doc.path.clone());
        let picked = self.selection().is_some_and(|(a, b)| a.0 < i && i < b.0);
        for (im, r) in images.iter().zip(rects) {
            let r = R::new(x + r.x, y + r.y, r.w, r.h);
            let target = resolve(file.as_deref(), app.project.as_deref(), &im.src);
            let pic = match &target {
                Target::File(p, _) => self.pictures.get(p),
                _ => None,
            };
            let drawn = match pic {
                Some(Pic::Raster(Some(p), _)) => {
                    app.gfx.draw_picture(p, r);
                    true
                }
                Some(Pic::Raster(None, _)) => true,
                Some(Pic::Svg(s, size)) => app.gfx.svg(s, *size, r),
                _ => false,
            };
            if !drawn {
                let c = R::new(r.x, r.y, r.w, r.h.min(24.0));
                app.gfx.fill_round(c, 4.0, t.elev);
                app.gfx.stroke_round(c, 4.0, t.border_popup, 1.0);
                app.gfx.icon(super::PICTURE_ICON, t.dark, c.x + 5.0, c.y + 4.0, 16.0);
                app.gfx.text(&alt(im), R::new(c.x + 25.0, c.y, (c.w - 28.0).max(0.0), c.h), Font::Ui13, if im.link.is_some() { t.link } else { t.fg_muted }, Align::Left);
            }
            if picked {
                app.gfx.fill(r, (t.accent & 0xffffff00) | 0x50);
            }
            // A picture on the web can still be looked at.
            if let Some(l) = im.link.clone().or_else(|| matches!(target, Target::Web(_)).then(|| im.src.clone())) {
                self.links.push((r, l));
            }
        }
    }

    // --------------------------------------------------- source and preview

    /// Goes where the source was scrolled to.
    fn follow_source(&mut self, app: &App) {
        if let Some(a) = self.goto.take() {
            self.anchor(app, &a);
            return;
        }
        let Some(d) = app.doc().map(|d| &d.doc) else { return };
        if self.moved || d.scroll_line == self.source {
            return;
        }
        self.source = d.scroll_line;
        let rows = d.row_count() as f32;
        let shown = app.editor_rect.h / app.gfx.line_h;
        if d.scroll_line > 0.0 && app.editor_rect.h > 0.0 && d.scroll_line + shown >= rows && d.scroll_line + shown < rows + 1.0 {
            // The end of the source shows the end of the text.
            self.top = self.doc.items.len().saturating_sub(1);
            self.off = f32::MAX / 4.0;
            return self.shift(app, 0.0);
        }
        let row = d.scroll_line.max(0.0);
        let line = d.row_to_line((row as usize).min(d.row_count().saturating_sub(1))) as f32 + row.fract();
        self.to_line(app, line);
    }

    /// Scrolls the source to what the preview shows.
    fn push_source(&mut self, app: &mut App) {
        if !std::mem::take(&mut self.moved) {
            return;
        }
        let line = self.line_at_top();
        let Some(d) = app.doc_mut().map(|d| &mut d.doc) else { return };
        let row = d.line_to_row((line as usize).min(d.line_count().saturating_sub(1))) as f32 + line.fract();
        d.scroll_line = row;
        self.source = row;
    }

    fn anchor(&mut self, app: &App, a: &str) -> bool {
        let at = self.doc.anchors.get(a).or_else(|| self.doc.anchors.get(&a.to_lowercase())).copied();
        if a.is_empty() || a == "top" && at.is_none() {
            (self.top, self.off) = (0, 0.0);
            self.moved = true;
            return true;
        }
        if let Some(i) = at {
            self.to_item(app, i, 8.0);
        }
        at.is_some()
    }

    // ------------------------------------------------------------ selection

    fn selection(&self) -> Option<(Pos, Pos)> {
        self.sel.map(|(a, b)| (a.min(b), a.max(b))).filter(|(a, b)| a != b)
    }

    fn place(&self, x: f32, y: f32) -> Option<Pos> {
        let s = self.spots.iter().find(|s| y < s.r.b()).or(self.spots.last())?;
        let Some(b) = self.blocks.get(s.item)?.as_ref() else { return Some((s.item, 0)) };
        Some((s.item, if y < s.r.y { 0 } else if y >= s.r.b() { len16(&b.text) } else { md::block_offset(b, x - s.r.x, y - s.r.y) }))
    }

    pub fn copied_text(&self) -> Option<String> {
        let (a, b) = self.selection()?;
        let mut out = String::new();
        for i in a.0..=b.0.min(self.doc.items.len().saturating_sub(1)) {
            let it = &self.doc.items[i];
            let s = if i == a.0 { a.1 } else { 0 };
            let part = md::part(&it.text(), s, if i == b.0 { b.1 } else { u32::MAX });
            if i > a.0 {
                out.push('\n');
                // An empty line between paragraphs, none between parts of one block.
                if self.doc.items[i - 1].bottom.max(it.top) > 0.0 {
                    out.push('\n');
                }
            }
            if s == 0 && !it.marker.is_empty() {
                out.push_str(&it.marker);
                out.push(' ');
            }
            out.push_str(&part);
        }
        Some(out)
    }

    fn select_all(&mut self) {
        if let Some(l) = self.doc.items.last() {
            self.sel = Some(((0, 0), (self.doc.items.len() - 1, len16(&l.text()))));
        }
    }

    pub fn link_at(&self, x: f32, y: f32) -> Option<String> {
        if !self.body.contains(x, y) {
            return None;
        }
        if let Some((_, l)) = self.links.iter().find(|(r, _)| r.contains(x, y)) {
            return Some(l.clone());
        }
        let s = self.spots.iter().find(|s| s.r.contains(x, y))?;
        md::block_link(self.blocks.get(s.item)?.as_ref()?, x - s.r.x, y - s.r.y)
    }

    // ---------------------------------------------------------------- input

    pub fn cursor(&self, id: u32, x: f32, y: f32) -> PCWSTR {
        match id {
            BODY | CODE..COPY if self.link_at(x, y).is_some() || self.tasks.iter().any(|t| t.0.contains(x, y)) => IDC_HAND,
            BODY | CODE..COPY | FIND => IDC_IBEAM,
            _ => IDC_ARROW,
        }
    }

    pub fn press(&mut self, app: &mut App, id: u32, x: f32, y: f32) -> bool {
        self.focus = true;
        self.copied = None;
        if let Some(f) = &mut self.find {
            f.focus = (FIND..=FIND_CLEAR).contains(&id);
            if id == FIND {
                let (r, clicks) = (f.rect, app.last_click.3);
                let shift = crate::win::input::mods().shift;
                f.field.click(app, r, x, y, shift, clicks);
            }
        }
        self.pressed = None;
        match id {
            BODY | CODE..COPY => {
                if self.tasks.iter().any(|t| t.0.contains(x, y)) {
                    self.pressed = Some((x, y));
                    return false;
                }
                let Some(p) = self.place(x, y) else { return true };
                self.pressed = Some((x, y));
                let clicks = app.last_click.3;
                self.sel = if clicks >= 2 {
                    let (s, e) = md::word(&self.doc.items[p.0].text(), p.1, clicks >= 3);
                    Some(((p.0, s), (p.0, e)))
                } else if crate::win::input::mods().shift {
                    Some((self.sel.map_or(p, |s| s.0), p))
                } else {
                    Some((p, p))
                };
                clicks < 2
            }
            VBAR => {
                self.drag_bar(app, y);
                true
            }
            _ => false,
        }
    }

    fn drag_bar(&mut self, app: &App, y: f32) {
        let (_, all) = self.content();
        let k = super::bar_to(self.body, all, y);
        let mut at = k * (all - self.body.h).max(0.0);
        let mut i = 0;
        while i + 1 < self.doc.items.len() && at >= self.slot(i) {
            at -= self.slot(i);
            i += 1;
        }
        (self.top, self.off) = (i, at);
        self.scroll_by(app, 0.0);
    }

    pub fn drag(&mut self, app: &App, bar: bool, x: f32, y: f32) {
        if bar {
            return self.drag_bar(app, y);
        }
        if y < self.body.y {
            self.scroll_by(app, (y - self.body.y).max(-60.0));
        } else if y > self.body.b() {
            self.scroll_by(app, (y - self.body.b()).min(60.0));
        }
        if let (Some(p), Some(s)) = (self.place(x, y), &mut self.sel) {
            s.1 = p;
        }
    }

    /// Mouse released where it was pressed: links, check boxes and buttons.
    pub fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32) {
        match id {
            BODY | CODE..COPY => {
                if self.pressed.take().is_none() {
                    return;
                }
                if let Some((_, line)) = self.tasks.iter().find(|t| t.0.contains(x, y)) {
                    return edit::toggle_task(app, *line);
                }
                if self.selection().is_none()
                    && let Some(u) = self.link_at(x, y)
                {
                    self.open(app, &u);
                }
            }
            COPY..3000 => {
                let Some(&i) = self.codes.get((id - COPY) as usize) else { return };
                let mut text = String::new();
                for it in &self.doc.items[i..] {
                    let Body::Code { text: t, last, .. } = &it.body else { break };
                    text.push_str(t);
                    text.push('\n');
                    if *last {
                        break;
                    }
                }
                crate::win::sys::clipboard_set(app.hwnd, text.trim_end_matches('\n'));
                self.copied = Some(i);
            }
            FIND_CLOSE => self.close_find(),
            FIND_UP | FIND_DOWN => self.step(app, id == FIND_DOWN),
            FIND_CASE | FIND_WORD | FIND_REGEX | FIND_CLEAR => {
                if let Some(f) = &mut self.find {
                    f.focus = true;
                    match id {
                        FIND_CASE => f.case ^= true,
                        FIND_WORD => f.word ^= true,
                        FIND_REGEX => f.regex ^= true,
                        _ => f.field.set(""),
                    }
                }
                self.refind(app);
            }
            _ => {}
        }
    }

    fn open(&mut self, app: &mut App, url: &str) {
        let file = app.doc().and_then(|d| d.doc.path.clone());
        match resolve(file.as_deref(), app.project.as_deref(), url) {
            Target::Anchor(a) => {
                if !self.anchor(app, &a) {
                    app.flash(format!("No heading #{a}"));
                }
            }
            Target::None => app.flash(format!("Cannot open {url}")),
            Target::File(p, a) if Some(&p) == file.as_ref() => {
                self.anchor(app, &a.unwrap_or_default());
            }
            // After this view is back in its document.
            t => self.leave = Some(t),
        }
    }

    pub fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if m.alt {
            return false;
        }
        if key == VK_F && m.ctrl && !m.shift {
            self.open_find(app);
            return true;
        }
        if let Some(f) = &mut self.find {
            match key {
                VK_ESCAPE => {
                    self.close_find();
                    return true;
                }
                VK_F3 => {
                    self.step(app, !m.shift);
                    return true;
                }
                VK_RETURN if f.focus => {
                    self.step(app, !m.shift);
                    return true;
                }
                _ if f.focus => {
                    let hwnd = app.hwnd;
                    let old = f.field.text.clone();
                    let used = f.field.key(vk, m, hwnd);
                    if f.field.text != old {
                        self.refind(app);
                    }
                    return used || !m.ctrl;
                }
                _ => {}
            }
        }
        let page = (self.body.h - 40.0).max(40.0);
        match (m.ctrl, key) {
            (true, VK_ADD | VK_OEM_PLUS) => self.zoom_by(1.0),
            (true, VK_SUBTRACT | VK_OEM_MINUS) => self.zoom_by(-1.0),
            (true, VK_0 | VK_NUMPAD0) => self.zoom_by(0.0),
            (true, VK_A) => self.select_all(),
            (true, VK_C | VK_INSERT) => {
                if let Some(t) = self.copied_text() {
                    crate::win::sys::clipboard_set(app.hwnd, &t);
                }
            }
            (false, VK_UP) => self.scroll_by(app, -40.0),
            (false, VK_DOWN) => self.scroll_by(app, 40.0),
            (false, VK_PRIOR) => self.scroll_by(app, -page),
            (false, VK_NEXT) => self.scroll_by(app, page),
            (false, VK_SPACE) => self.scroll_by(app, if m.shift { -page } else { page }),
            (_, VK_HOME) => {
                (self.top, self.off) = (0, 0.0);
                self.moved = true;
            }
            (_, VK_END) => {
                self.top = self.doc.items.len().saturating_sub(1);
                self.off = f32::MAX / 4.0;
                self.scroll_by(app, 0.0);
            }
            (false, VK_ESCAPE) if self.selection().is_some() => self.sel = None,
            _ => return false,
        }
        true
    }

    /// A typed character: only the find field takes text.
    pub fn char(&mut self, app: &App, ch: char) -> bool {
        if let Some(f) = self.find.as_mut().filter(|f| f.focus) {
            f.field.char(ch);
            self.refind(app);
        }
        true
    }

    pub fn menu(&mut self, x: f32, y: f32) -> Vec<MenuItem> {
        let cmd = |l: &str, c: &'static str| MenuItem::new(l, Action::Cmd(c));
        let mut v = Vec::new();
        self.pressed = None;
        if let Some(u) = self.link_at(x, y) {
            v.push(cmd("Open Link", "markdown.preview.openLink"));
            self.link = Some(u.clone());
            v.push(MenuItem::new("Copy Link Address", Action::CopyText(u)));
            v.push(MenuItem::sep());
        }
        v.push(cmd("Copy", "markdown.preview.copy").icon(icons::COPY).key("Ctrl+C").enabled(self.selection().is_some()));
        v.push(cmd("Select All", "markdown.preview.selectAll").key("Ctrl+A"));
        v.push(cmd("Find in Preview…", "markdown.preview.find").key("Ctrl+F"));
        v.push(MenuItem::sep());
        v.push(cmd("Increase Preview Font Size", "markdown.preview.increaseFontSize").key("Ctrl+="));
        v.push(cmd("Decrease Preview Font Size", "markdown.preview.decreaseFontSize").key("Ctrl+-"));
        v.push(cmd(&format!("Reset Preview Font Size ({} px)", self.em()), "markdown.preview.resetFontSize").key("Ctrl+0").enabled(self.zoom != 0.0));
        v
    }

    pub fn command(&mut self, app: &mut App, c: &str) {
        match c {
            "markdown.preview.copy" => {
                if let Some(t) = self.copied_text() {
                    crate::win::sys::clipboard_set(app.hwnd, &t);
                }
            }
            "markdown.preview.selectAll" => self.select_all(),
            "markdown.preview.find" => self.open_find(app),
            "markdown.preview.openLink" => {
                if let Some(u) = self.link.take() {
                    self.open(app, &u);
                }
            }
            "markdown.preview.increaseFontSize" => self.zoom_by(1.0),
            "markdown.preview.decreaseFontSize" => self.zoom_by(-1.0),
            _ => self.zoom_by(0.0),
        }
        self.focus = true;
    }

    pub fn tip(id: u32) -> Option<(&'static str, &'static str)> {
        Some(match id {
            FIND_CASE => ("Match Case", ""),
            FIND_WORD => ("Words", ""),
            FIND_REGEX => ("Regex", ""),
            FIND_UP => ("Previous Occurrence", "Shift+F3"),
            FIND_DOWN => ("Next Occurrence", "F3"),
            FIND_CLOSE => ("Close", "Escape"),
            COPY..3000 => ("Copy", ""),
            _ => return None,
        })
    }

    // ----------------------------------------------------------------- find

    pub fn open_find(&mut self, app: &App) {
        let seed = self.copied_text().filter(|s| !s.contains('\n'));
        let f = self.find.get_or_insert_with(|| Find { field: TextField::new(""), case: false, word: false, regex: false, focus: true, rect: R::default(), hits: Vec::new(), at: 0, of: None, error: false });
        if let Some(s) = seed {
            f.field.set(s);
        }
        f.focus = true;
        f.field.anchor = 0;
        f.field.caret = f.field.text.len();
        self.focus = true;
        self.refind(app);
    }

    fn close_find(&mut self) {
        self.find = None;
    }

    /// Collects the matches when the query or the document changed.
    fn search(&mut self) {
        let Some(f) = &mut self.find else { return };
        let q = Query { text: f.field.text.clone(), case: f.case, word: f.word, regex: f.regex };
        if f.of.as_ref().is_some_and(|o| o.0 == q && o.1 == self.epoch) {
            return;
        }
        f.hits.clear();
        f.error = false;
        if !q.text.is_empty() {
            match q.compile() {
                Err(_) => f.error = true,
                Ok(re) => 'all: for (i, it) in self.doc.items.iter().enumerate() {
                    let text = it.text();
                    let (mut b, mut u) = (0, 0);
                    for m in re.find_iter(&text).filter(|m| m.end() > m.start()) {
                        let s = u + len16(&text[b..m.start()]);
                        let e = s + len16(m.as_str());
                        (b, u) = (m.end(), e);
                        f.hits.push((i, s, e));
                        if f.hits.len() >= MAX_MATCHES {
                            break 'all;
                        }
                    }
                },
            }
        }
        f.at = f.at.min(f.hits.len().saturating_sub(1));
        f.of = Some((q, self.epoch));
    }

    /// Searches again and shows the first match from here on.
    fn refind(&mut self, app: &App) {
        self.search();
        let top = self.top;
        let Some(f) = &mut self.find else { return };
        f.at = f.hits.iter().position(|h| h.0 >= top).unwrap_or(0);
        self.reveal(app);
    }

    fn step(&mut self, app: &App, down: bool) {
        self.search();
        let Some(f) = self.find.as_mut().filter(|f| !f.hits.is_empty()) else { return };
        let n = f.hits.len();
        f.at = if down { (f.at + 1) % n } else { (f.at + n - 1) % n };
        self.reveal(app);
    }

    fn reveal(&mut self, app: &App) {
        let Some(&(i, a, b)) = self.find.as_ref().and_then(|f| f.hits.get(f.at)) else { return };
        self.lay(app, i);
        let y = self.blocks[i].as_ref().and_then(|bl| md::block_rects(bl, a, b, 0.0, 0.0).first().copied()).map_or(0.0, |r| r.y);
        let seen = self.spots.iter().find(|s| s.item == i).is_some_and(|s| s.r.y + y >= self.body.y && s.r.y + y + 24.0 <= self.body.b());
        if !seen {
            self.to_item(app, i, self.body.h * 0.3 - y);
        }
    }

    fn paint_find(&mut self, app: &mut App, pane: R) {
        let on = self.focus && app.focus == Focus::Editor;
        let Some(f) = &mut self.find else { return };
        let t = app.theme;
        let r = R::new(pane.x, pane.y, pane.w, FIND_H);
        app.gfx.fill(r, t.elev);
        app.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
        app.hit(r, Hit::View(FIND_CLEAR + 100));
        let wrap = |id: u32| Hit::View(FIND + id);
        let toggles = [Toggle::new(1, icons::MATCH_CASE, f.case), Toggle::new(2, icons::EXACT_WORDS, f.word), Toggle::new(3, icons::REGEX, f.regex)];
        let field = R::new(r.x + 8.0, r.y + 4.0, (r.w - 190.0).clamp(150.0, 362.0), 28.0);
        f.rect = search_field(app, &mut f.field, field, on && f.focus, &wrap, 0, None, Some(4), &toggles);
        let label = match f.hits.len() {
            _ if f.error => "Bad pattern".into(),
            _ if f.field.text.is_empty() => String::new(),
            0 => "0 results".into(),
            n => format!("{}/{n}{}", f.at + 1, if n >= MAX_MATCHES { "+" } else { "" }),
        };
        let mut x = field.r() + 8.0;
        let w = app.gfx.measure(&label, Font::Ui12);
        app.gfx.text(&label, R::new(x, r.y, w + 4.0, FIND_H), Font::Ui12, if f.hits.is_empty() { t.danger } else { t.fg_muted }, Align::Left);
        x += w + 8.0;
        for (id, ic) in [(FIND_UP, icons::ARROW_UP), (FIND_DOWN, icons::ARROW_DOWN)] {
            app.ui_icon_button(x, r.y + 6.0, ic, Hit::View(id), !f.hits.is_empty());
            x += 26.0;
        }
        app.ui_icon_button((r.r() - 30.0).max(x), r.y + 6.0, icons::CLOSE, Hit::View(FIND_CLOSE), true);
    }
}

fn alt(im: &inline::Img) -> String {
    let s = im.alt.split_whitespace().collect::<Vec<_>>().join(" ");
    if !s.is_empty() {
        return s;
    }
    let s = im.src.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    if s.is_empty() || im.src.starts_with("data:") { "Image".into() } else { percent(s) }
}

fn start(app: &App, p: &Path) -> Pic {
    if super::ext(p) == "svg" {
        let small = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() < 4 * 1024 * 1024);
        let src = small.then(|| std::fs::read_to_string(p).ok()).flatten();
        return match src.and_then(|s| svg_size(&s).map(|z| (s, z))) {
            Some((s, z)) => Pic::Svg(inline_css(&s).into_owned(), z),
            None => Pic::Failed,
        };
    }
    Pic::Loading(image::load(app, p, PICTURE))
}
