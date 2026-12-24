//! Image viewer: fit on open, zoom at the pointer, drag to pan, transparency chessboard and
//! pixel grid. Also draws the live preview of an SVG's source.

use super::{IMAGE, IMAGE_BAR, size_text};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, Picture, R};
use crate::win::input::Mods;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const MIN_ZOOM: f32 = 1.0 / 32.0;
const MAX_ZOOM: f32 = 64.0;
/// Longest side kept decoded: Direct2D's limit is 16384, and 8192² is already 256 MB.
const MAX_SIDE: u32 = 8192;
const BAR_H: f32 = 36.0;
const PAD: f32 = 32.0;

pub type Loaded = Result<(Picture, u64), String>;

/// Reads and decodes an image on a thread, then wakes the window.
pub fn load(app: &App, path: &Path, max: u32) -> Receiver<Loaded> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (path, notify) = (path.to_path_buf(), app.notify());
    std::thread::spawn(move || {
        let r = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| {
            let n = b.len() as u64;
            Picture::decode(&b, max).map(|p| (p, n)).ok_or_else(|| "the file is not a valid image".into())
        });
        if tx.send(r).is_ok() {
            notify();
        }
    });
    rx
}

enum Source {
    File(PathBuf),
    /// The open document's text.
    Svg { version: u64, text: String },
}

/// Top left of the picture relative to the canvas, and its scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub z: f32,
    pub x: f32,
    pub y: f32,
}

pub struct Image {
    source: Source,
    picture: Option<Picture>,
    rx: Option<Receiver<Loaded>>,
    pub error: Option<String>,
    pub natural: Option<(f32, f32)>,
    bytes: u64,
    pub place: Option<Place>,
    /// Keep fitting while the user has not zoomed or panned.
    fitted: bool,
    grab: (f32, f32),
    pub canvas: R,
    stale: bool,
    format: String,
}

pub fn chessboard() -> bool {
    crate::state::get("viewers.image.chessboard").as_deref() != Some("0")
}
pub fn grid() -> bool {
    crate::state::get("viewers.image.grid").as_deref() == Some("1")
}

pub fn clamp_zoom(z: f32) -> f32 {
    z.clamp(MIN_ZOOM, MAX_ZOOM)
}

/// The next step up or down, stopping at 100 % on the way.
pub fn step_zoom(z: f32, up: bool) -> f32 {
    let n = if up { z * 1.25 } else { z / 1.25 };
    if z < 1.0 && n > 1.0 || z > 1.0 && n < 1.0 { 1.0 } else { clamp_zoom(n) }
}

/// Zoom to `z` keeping what is at (`px`, `py`) of the canvas in place.
pub fn zoom_at(p: Place, z: f32, px: f32, py: f32) -> Place {
    let k = z / p.z;
    Place { z, x: px - (px - p.x) * k, y: py - (py - p.y) * k }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let rest = tag[from..].trim_start();
        if !tag[..at].ends_with(char::is_whitespace) || !rest.starts_with('=') {
            continue;
        }
        let v = rest[1..].trim_start();
        let q = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        return v[1..].split(q).next();
    }
    None
}

/// The size an SVG asks for: its width and height, else its viewBox, else 300×150 as in browsers.
pub fn svg_size(src: &str) -> Option<(f32, f32)> {
    let open = src.find("<svg")?;
    let tag = &src[open..open + src[open..].find('>')?];
    let len = |v: Option<&str>| -> Option<f32> {
        let v = v?.trim();
        let n = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let unit = match &v[n.len()..] { "" | "px" => 1.0, "pt" => 4.0 / 3.0, "mm" => 96.0 / 25.4, "cm" => 96.0 / 2.54, "in" => 96.0, "em" | "rem" => 16.0, _ => return None };
        n.parse::<f32>().ok().map(|n| n * unit).filter(|n| *n > 0.0 && n.is_finite())
    };
    let vb = attr(tag, "viewBox").map(|v| v.split([' ', ',', '\n', '\t']).filter_map(|n| n.parse::<f32>().ok()).collect::<Vec<_>>()).filter(|v| v.len() == 4 && v[2] > 0.0 && v[3] > 0.0);
    Some(match (len(attr(tag, "width")), len(attr(tag, "height")), vb) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(b)) => (w, w * b[3] / b[2]),
        (None, Some(h), Some(b)) => (h * b[2] / b[3], h),
        (None, None, Some(b)) => (b[2], b[3]),
        (w, h, None) => (w.unwrap_or(300.0), h.unwrap_or(150.0)),
    })
}

/// Direct2D knows presentation attributes but not `<style>` sheets: copies the declarations of
/// simple selectors (`.a`, `#b`, `path`) into the elements they match.
pub fn inline_css(src: &str) -> std::borrow::Cow<'_, str> {
    let Some(a) = src.find("<style") else { return src.into() };
    let (Some(b), Some(e)) = (src[a..].find('>').map(|i| a + i + 1), src[a..].find("</style>").map(|i| a + i)) else { return src.into() };
    if b > e {
        return src.into();
    }
    let sheet = src[b..e].replace("<![CDATA[", "").replace("]]>", "");
    let mut rules: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for rule in sheet.split('}') {
        let Some((sel, decl)) = rule.split_once('{') else { continue };
        let decl: Vec<_> = decl.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().replace('"', "'"))).filter(|d| !d.0.is_empty()).collect();
        rules.extend(sel.split(',').map(|s| (s.trim().to_owned(), decl.clone())));
    }
    let mut out = String::with_capacity(src.len() * 2);
    out.push_str(&src[..a]);
    let mut rest = &src[e + "</style>".len()..];
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        let name = tag[1..].split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        if name.starts_with(char::is_alphabetic) {
            let classes: Vec<&str> = attr(tag, "class").unwrap_or("").split_whitespace().collect();
            let mut props: Vec<(&str, &str)> = Vec::new();
            for (sel, decl) in &rules {
                let hit = match sel.strip_prefix('.') { Some(c) => classes.contains(&c), None => sel.strip_prefix('#').map_or(sel == name, |id| attr(tag, "id") == Some(id)) };
                if hit {
                    for (k, v) in decl {
                        props.retain(|p| p.0 != k);
                        props.push((k, v));
                    }
                }
            }
            out.push('<');
            out.push_str(name);
            for (k, v) in props {
                if attr(tag, k).is_none() {
                    out.push_str(&format!(" {k}=\"{v}\""));
                }
            }
            out.push_str(&tag[1 + name.len()..]);
        } else {
            out.push_str(tag);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out.into()
}

impl Image {
    fn new(source: Source) -> Self {
        Self { source, picture: None, rx: None, error: None, natural: None, bytes: 0, place: None, fitted: true, grab: (0.0, 0.0), canvas: R::default(), stale: true, format: String::new() }
    }
    pub fn file(path: &Path) -> Self {
        let mut v = Self::new(Source::File(path.to_path_buf()));
        v.format = match super::ext(path).as_str() { "jpg" | "jfif" => "JPEG".into(), e => e.to_uppercase() };
        v
    }
    pub fn svg() -> Self {
        let mut v = Self::new(Source::Svg { version: 0, text: String::new() });
        v.format = "SVG".into();
        v
    }

    pub fn follow(&mut self, path: &Path) {
        if let Source::File(p) = &mut self.source
            && p != path
        {
            *p = path.to_path_buf();
            self.stale = true;
        }
    }

    pub fn reload(&mut self) {
        self.stale = true;
    }

    /// Takes up the source: starts a read, receives one, or follows the typed SVG.
    fn sync(&mut self, app: &App) {
        match &mut self.source {
            Source::File(p) => {
                if std::mem::take(&mut self.stale) {
                    self.rx = Some(load(app, p, MAX_SIDE));
                }
                let Some(r) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
                self.rx = None;
                match r {
                    Ok((p, n)) => {
                        self.natural = Some((p.size.0 as f32, p.size.1 as f32));
                        (self.picture, self.bytes, self.error) = (Some(p), n, None);
                    }
                    Err(e) => (self.picture, self.natural, self.error) = (None, None, Some(format!("Cannot show the image: {e}"))),
                }
            }
            Source::Svg { version, text } => {
                let Some(d) = app.doc().map(|d| &d.doc).filter(|d| d.version != *version) else { return };
                *version = d.version;
                let raw = d.rope.to_string();
                self.bytes = raw.len() as u64;
                self.natural = svg_size(&raw);
                *text = inline_css(&raw).into_owned();
            }
        }
    }

    fn centered(&self, z: f32) -> Place {
        let (w, h) = self.natural.unwrap_or_default();
        Place { z, x: (self.canvas.w - w * z) / 2.0, y: (self.canvas.h - h * z) / 2.0 }
    }

    fn fit(&self) -> f32 {
        let (w, h) = self.natural.unwrap_or((1.0, 1.0));
        clamp_zoom(((self.canvas.w - PAD).max(1.0) / w).min((self.canvas.h - PAD).max(1.0) / h))
    }

    pub fn paint(&mut self, app: &mut App, body: R) {
        self.sync(app);
        let live = matches!(self.source, Source::Svg { .. });
        self.canvas = R::new(body.x, body.y + BAR_H, body.w, (body.h - BAR_H).max(0.0));
        if self.fitted && self.natural.is_some() {
            self.place = Some(self.centered(self.fit().min(1.0)));
        }
        let c = self.canvas;
        let t = app.theme;
        app.gfx.clip(c);
        app.hit(c, Hit::View(super::BODY));
        let mut error = self.error.clone();
        if let (Some((w, h)), Some(p)) = (self.natural, self.place) {
            let dst = R::new(c.x + p.x, c.y + p.y, w * p.z, h * p.z);
            if chessboard() {
                board(app, c, dst);
            }
            match (&self.source, &self.picture) {
                (Source::Svg { text, .. }, _) => {
                    if !app.gfx.svg(text, (w, h), dst) {
                        app.gfx.fill(c, t.island);
                        error = Some("The SVG source is not valid.".into());
                    }
                }
                (_, Some(pic)) => app.gfx.draw_picture(pic, dst),
                _ => {}
            }
            if error.is_none() {
                let edge = R::new(dst.x - 0.5, dst.y - 0.5, dst.w + 1.0, dst.h + 1.0);
                app.gfx.stroke_round(edge, 0.0, t.border_popup, 1.0);
                if grid() && p.z >= 3.0 {
                    lines(app, c, dst, p.z);
                }
            }
        } else if live {
            error = Some("The SVG source is not valid.".into());
        }
        if let Some(e) = error {
            app.gfx.text(&e, c, Font::Ui13, t.fg_muted, Align::Center);
        }
        app.gfx.unclip();
        self.toolbar(app, R::new(body.x, body.y, body.w, BAR_H), live);
    }

    fn toolbar(&self, app: &mut App, r: R, live: bool) {
        let t = app.theme;
        app.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
        let mut x = r.x + 8.0;
        for (n, (ic, ..)) in IMAGE.into_iter().enumerate() {
            if n == 2 && live {
                continue;
            }
            if n == 3 {
                app.gfx.fill(R::new(x + 1.0, r.y + 10.0, 1.0, 16.0), t.border_popup);
                x += 6.0;
            }
            if n == 0 && chessboard() || n == 1 && grid() {
                app.gfx.fill_round(R::new(x, r.y + 6.0, 24.0, 24.0), 4.0, t.stripe_selected);
            }
            app.ui_icon_button(x, r.y + 6.0, ic, Hit::View(IMAGE_BAR + n as u32), true);
            x += 26.0;
        }
        let mut info = Vec::new();
        if let Some((w, h)) = self.natural {
            info.push(format!("{} × {}", w.round(), h.round()));
        }
        if self.natural.is_some() || self.error.is_some() {
            info.push(self.format.clone());
        }
        if self.bytes > 0 {
            info.push(size_text(self.bytes));
        }
        if let Some(p) = self.place.filter(|_| self.natural.is_some()) {
            info.push(format!("{}%", (p.z * 100.0).round()));
        }
        // The rightmost items are kept when the pane is narrow.
        let mut right = r.r() - 12.0;
        for s in info.iter().rev() {
            let w = app.gfx.measure(s, Font::Ui13) + 1.0;
            if right - w < x + 8.0 {
                break;
            }
            app.gfx.text(s, R::new(right - w, r.y, w, r.h), Font::Ui13, t.fg_secondary, Align::Left);
            right -= w + 12.0;
        }
    }

    fn set(&mut self, p: Place) {
        self.fitted = false;
        self.place = Some(p);
    }

    pub fn command(&mut self, _app: &App, c: &str) {
        let flip = |k: &str, on: bool| crate::state::set(k, if on { "0" } else { "1" });
        match c {
            "image.toggleChessboard" => flip("viewers.image.chessboard", chessboard()),
            "image.toggleGrid" => flip("viewers.image.grid", grid()),
            "image.reload" => self.reload(),
            _ => {
                let Some(p) = self.place else { return };
                let (cx, cy) = (self.canvas.w / 2.0, self.canvas.h / 2.0);
                self.set(match c {
                    "image.zoomIn" => zoom_at(p, step_zoom(p.z, true), cx, cy),
                    "image.zoomOut" => zoom_at(p, step_zoom(p.z, false), cx, cy),
                    "image.actualSize" => self.centered(1.0),
                    _ => self.centered(self.fit()),
                });
            }
        }
    }

    pub fn press(&mut self, id: u32, x: f32, y: f32) -> bool {
        self.grab = (x, y);
        id == super::BODY
    }

    pub fn drag(&mut self, x: f32, y: f32) {
        let Some(p) = self.place else { return };
        let (dx, dy) = (x - self.grab.0, y - self.grab.1);
        self.grab = (x, y);
        if dx != 0.0 || dy != 0.0 {
            self.set(Place { z: p.z, x: p.x + dx, y: p.y + dy });
        }
    }

    pub fn wheel(&mut self, x: f32, y: f32, lines: f32, sideways: bool, ctrl: bool) {
        let Some(p) = self.place else { return };
        self.set(if ctrl {
            let k = (-lines * 0.05).exp().clamp(2.0 / 3.0, 1.5);
            zoom_at(p, clamp_zoom(p.z * k), x - self.canvas.x, y - self.canvas.y)
        } else if sideways {
            Place { x: p.x - lines * 20.0, ..p }
        } else {
            Place { y: p.y - lines * 20.0, ..p }
        });
    }

    pub fn key(&mut self, app: &App, vk: u16, m: &Mods) -> bool {
        if m.alt || m.shift && !m.ctrl {
            return false;
        }
        let pan = |s: &mut Self, dx: f32, dy: f32| {
            if let Some(p) = s.place {
                s.set(Place { x: p.x + dx, y: p.y + dy, ..p });
            }
        };
        match (m.ctrl, VIRTUAL_KEY(vk)) {
            (_, VK_ADD) | (true, VK_OEM_PLUS) => self.command(app, "image.zoomIn"),
            (_, VK_SUBTRACT) | (true, VK_OEM_MINUS) => self.command(app, "image.zoomOut"),
            (_, VK_DIVIDE) | (true, VK_OEM_2) => self.command(app, "image.actualSize"),
            (false, VK_LEFT) => pan(self, 40.0, 0.0),
            (false, VK_RIGHT) => pan(self, -40.0, 0.0),
            (false, VK_UP) => pan(self, 0.0, 40.0),
            (false, VK_DOWN) => pan(self, 0.0, -40.0),
            _ => return false,
        }
        true
    }
}

/// The visible part of `dst` in canvas `c`.
fn cut(c: R, dst: R) -> R {
    let (x, y) = (dst.x.max(c.x), dst.y.max(c.y));
    R::new(x, y, (dst.r().min(c.r()) - x).max(0.0), (dst.b().min(c.b()) - y).max(0.0))
}

/// 8px squares under a transparent image.
fn board(app: &App, c: R, dst: R) {
    let v = cut(c, dst);
    let t = app.theme;
    app.gfx.fill(v, t.elev);
    let dark = if t.dark { 0xffffff17 } else { 0x00000014 };
    let (c0, r0) = (((v.x - dst.x) / 8.0) as i32, ((v.y - dst.y) / 8.0) as i32);
    app.gfx.clip(v);
    for row in r0..=r0 + (v.h / 8.0) as i32 + 1 {
        for col in c0..=c0 + (v.w / 8.0) as i32 + 1 {
            if (row + col) % 2 == 0 {
                app.gfx.fill(R::new(dst.x + col as f32 * 8.0, dst.y + row as f32 * 8.0, 8.0, 8.0), dark);
            }
        }
    }
    app.gfx.unclip();
}

/// Lines on the pixel edges.
fn lines(app: &App, c: R, dst: R, z: f32) {
    let v = cut(c, dst);
    let color = if app.theme.dark { 0xffffff50 } else { 0x00000050 };
    for i in ((v.x - dst.x) / z).ceil() as i32..=((v.r() - dst.x) / z) as i32 {
        app.gfx.fill(R::new((dst.x + i as f32 * z).round(), v.y, 1.0, v.h), color);
    }
    for i in ((v.y - dst.y) / z).ceil() as i32..=((v.b() - dst.y) / z) as i32 {
        app.gfx.fill(R::new(v.x, (dst.y + i as f32 * z).round(), v.w, 1.0), color);
    }
}
