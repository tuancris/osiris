//! What a file tab shows besides plain text: images, a hex view for binaries, the preview of an
//! SVG or a Markdown file next to its source, and a CSV file as a table.
//!
//! The state lives in `OpenDoc::view`, so closing the tab frees it. While one of its methods
//! runs, the view is taken out of its document and gets full `&mut App` access. Files that are
//! not text have a `Document::locked`, which is empty and is never edited or saved.

pub mod csv;
pub mod hex;
pub mod image;
pub mod markdown;
#[cfg(test)]
mod tests;

use super::app::{App, Drag, Focus, Hit};
use super::gfx::R;
use super::input::Mods;
use super::menu::{Action, MenuItem};
use crate::icons::Icon;
use std::path::Path;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

macro_rules! icon {
    ($p:literal) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, ".svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/", $p, "_dark.svg"))),
        }
    };
    ($p:literal, own) => {
        Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/", $p, ".svg")), dark: None }
    };
}
const MODES: [(u32, Mode, Icon, &str, &str); 3] = [
    (EDITOR_ONLY, Mode::Editor, icon!("general/editorOnly"), "Editor Only", "markdown.editorOnly"),
    (EDITOR_PREVIEW, Mode::Split, icon!("general/editorPreview"), "Editor and Preview", "markdown.editorAndPreview"),
    (PREVIEW_ONLY, Mode::Preview, icon!("general/previewOnly"), "Preview Only", "markdown.previewOnly"),
];
const CHESSBOARD: Icon = icon!("chessboard", own);
const GRID: Icon = icon!("grid", own);
const ZOOM_IN: Icon = icon!("zoomIn", own);
const ZOOM_OUT: Icon = icon!("zoomOut", own);
const ACTUAL: Icon = icon!("actualZoom", own);
const FIT: Icon = icon!("image/fitContent");
const REFRESH: Icon = icon!("general/refresh");
const PICTURE_ICON: Icon = icon!("image", own);
const CHECK: Icon = icon!("general/greenCheckmark");

// Ids of `Hit::View`.
const EDITOR_ONLY: u32 = 1;
const EDITOR_PREVIEW: u32 = 2;
const PREVIEW_ONLY: u32 = 3;
const DIVIDER: u32 = 4;
/// The picture or the bytes: whatever fills the view.
pub const BODY: u32 = 5;
pub const VBAR: u32 = 6;
/// First of the image toolbar's buttons, in the order of `IMAGE`.
const IMAGE_BAR: u32 = 10;
pub const OPEN_WITH: u32 = 19;

const IMAGE: [(Icon, &str, &str, &str); 7] = [
    (CHESSBOARD, "Show Chessboard", "", "image.toggleChessboard"),
    (GRID, "Show Grid", "", "image.toggleGrid"),
    (REFRESH, "Reload from Disk", "", "image.reload"),
    (ZOOM_IN, "Zoom In", "Ctrl+=", "image.zoomIn"),
    (ZOOM_OUT, "Zoom Out", "Ctrl+-", "image.zoomOut"),
    (ACTUAL, "Actual Size", "Ctrl+/", "image.actualSize"),
    (FIT, "Fit Zoom to Window", "", "image.fitToWindow"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Editor,
    Split,
    Preview,
}

/// Source and preview side by side (IDEA's TextEditorWithPreview).
pub struct Split {
    pub mode: Mode,
    pub preview: Pane,
    /// The view area of the last paint, and the preview's part of it.
    all: R,
    pane: R,
}

pub enum Pane {
    Svg(image::Image),
    Md(Box<markdown::Preview>),
}

thread_local! {
    /// The layout last chosen for each Markdown file.
    static LAYOUTS: std::cell::RefCell<std::collections::HashMap<std::path::PathBuf, Mode>> = Default::default();
}

pub enum View {
    Image(image::Image),
    Hex(hex::Hex),
    Split(Split),
    Csv(Box<csv::Csv>),
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// The viewer for `path`, looking at its first bytes; `None` for plain text and unreadable files.
pub fn of_file(path: &Path) -> Option<Box<View>> {
    use std::io::Read;
    let len = std::fs::metadata(path).ok().filter(|m| m.is_file())?.len();
    if matches!(ext(path).as_str(), "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "bmp" | "ico" | "cur") {
        return Some(Box::new(View::Image(image::Image::file(path))));
    }
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(8192).read_to_end(&mut head).ok()?;
    let binary = head.contains(&0) || head.starts_with(b"%PDF-");
    if binary || len > 64 * 1024 * 1024 {
        return Some(Box::new(View::Hex(hex::Hex::new(path, len, binary))));
    }
    of_text(Some(path))
}

/// The preview that belongs to a text file.
pub fn of_text(path: Option<&Path>) -> Option<Box<View>> {
    let path = path?;
    let last = |key: &str| match crate::state::get(key).as_deref() {
        Some("editor") => Mode::Editor,
        Some("preview") => Mode::Preview,
        _ => Mode::Split,
    };
    let (mode, preview) = if ext(path) == "svg" {
        (last("viewers.svg.mode"), Pane::Svg(image::Image::svg()))
    } else if markdown::is_markdown(Some(path)) {
        let mode = LAYOUTS.with_borrow(|l| l.get(path).copied()).unwrap_or_else(|| last("viewers.markdown.mode"));
        (mode, Pane::Md(Box::new({ let mut p = markdown::Preview::default(); p.focus = mode == Mode::Preview; p })))
    } else if csv::is_csv(path) {
        return Some(Box::new(View::Csv(Box::new(csv::Csv::new()))));
    } else {
        return None;
    };
    Some(Box::new(View::Split(Split { mode, preview, all: R::default(), pane: R::default() })))
}

impl View {
    /// The tab has no text at all.
    pub fn replaces_text(&self) -> bool {
        matches!(self, View::Image(_) | View::Hex(_))
    }
    /// The text exists but is not on screen.
    pub fn hides_text(&self) -> bool {
        match self {
            View::Split(s) => s.mode == Mode::Preview,
            View::Csv(c) => c.data,
            _ => true,
        }
    }
    /// A Markdown preview has the keyboard, not the text beside it.
    pub fn preview_focus(&self) -> bool {
        matches!(self, View::Split(Split { mode, preview: Pane::Md(p), .. }) if *mode == Mode::Preview || *mode == Mode::Split && p.focus)
    }
    fn markdown(&mut self) -> Option<&mut markdown::Preview> {
        match self {
            View::Split(Split { mode, preview: Pane::Md(p), .. }) if *mode != Mode::Editor => Some(p),
            _ => None,
        }
    }
    /// Keeps reading the document's file after a rename or a move.
    fn follow(&mut self, path: Option<&Path>) {
        let Some(path) = path else { return };
        match self {
            View::Image(v) => v.follow(path),
            View::Hex(v) => v.follow(path),
            View::Split(_) | View::Csv(_) => {}
        }
    }
    pub fn disk_changed(&mut self) {
        match self {
            View::Image(v) => v.reload(),
            View::Hex(v) => v.reload(),
            _ => {}
        }
    }
    fn image(&mut self) -> Option<&mut image::Image> {
        match self {
            View::Image(v) => Some(v),
            View::Split(Split { preview: Pane::Svg(v), mode, .. }) if *mode != Mode::Editor => Some(v),
            _ => None,
        }
    }

    fn paint(&mut self, app: &mut App, body: R, secondary: bool) -> Option<R> {
        self.follow(app.doc().and_then(|d| d.doc.path.as_deref()));
        match self {
            View::Image(v) => v.paint(app, body),
            View::Hex(v) => v.paint(app, body),
            View::Split(s) => return s.paint(app, body, secondary),
            View::Csv(c) => {
                let rest = c.paint(app, body);
                if let Some(r) = rest.filter(|_| !secondary) {
                    app.editor_rect = r;
                }
                return rest;
            }
        }
        None
    }
}

fn split_ratio() -> f32 {
    crate::state::get("viewers.split").and_then(|v| v.parse().ok()).unwrap_or(0.5f32).clamp(0.1, 0.9)
}

impl Split {
    fn paint(&mut self, app: &mut App, body: R, secondary: bool) -> Option<R> {
        self.all = body;
        let below = self.stacked();
        let part = match self.mode {
            Mode::Editor => {
                self.pane = R::default();
                return Some(body);
            }
            Mode::Split => ((if below { body.h } else { body.w }) * split_ratio()).round(),
            Mode::Preview => 0.0,
        };
        let pane = if below { R::new(body.x, body.y + part, body.w, body.h - part) } else { R::new(body.x + part, body.y, body.w - part, body.h) };
        self.pane = pane;
        app.gfx.clip(pane);
        match &mut self.preview {
            Pane::Svg(v) => v.paint(app, pane),
            Pane::Md(p) => p.paint(app, pane),
        }
        app.gfx.unclip();
        if part == 0.0 {
            return None;
        }
        let (line, grip, rest) = if below {
            (R::new(pane.x, pane.y, pane.w, 1.0), R::new(pane.x, pane.y - 1.0, pane.w, 5.0), R::new(body.x, body.y, body.w, part - 1.0))
        } else {
            (R::new(pane.x, pane.y, 1.0, pane.h), R::new(pane.x - 1.0, pane.y, 6.0, pane.h), R::new(body.x, body.y, part - 1.0, body.h))
        };
        app.gfx.fill(line, app.theme.border);
        app.hit(grip, Hit::View(DIVIDER));
        if !secondary {
            app.editor_rect = rest;
        }
        Some(rest)
    }

    /// The preview is under the text, not beside it.
    fn stacked(&self) -> bool {
        matches!(self.preview, Pane::Md(_)) && crate::state::options().languages.markdown.preview_layout == ide_core::settings::MarkdownPreviewLayout::Stacked
    }
}

/// Runs `f` on the view of document `i`, which is out of the document meanwhile.
fn with<T>(app: &mut App, i: usize, f: impl FnOnce(&mut View, &mut App) -> T) -> Option<T> {
    let mut v = app.docs.get_mut(i)?.view.take()?;
    let r = f(&mut v, app);
    app.docs[i].view = Some(v);
    Some(r)
}

fn active<T>(app: &mut App, f: impl FnOnce(&mut View, &mut App) -> T) -> Option<T> {
    let i = app.active;
    with(app, i, f)
}

/// Opens the file or page a clicked link leads to, now that the view is back in its document.
fn leave(app: &mut App) {
    if let Some(t) = active(app, |v, _| v.markdown().and_then(|p| p.leave.take())).flatten() {
        markdown::follow(app, t);
    }
}

/// Paints the active document's view into `body`; returns the part left for its text, if any.
pub fn paint(app: &mut App, body: R, secondary: bool) -> Option<R> {
    let rest = active(app, |v, a| v.paint(a, body, secondary)).unwrap_or(Some(body));
    if rest.is_none() && !secondary {
        app.editor_rect = R::default();
        app.refactor.caret_xy = None;
    }
    // Fenced code gets its colours when it is shown.
    if let Some(r) = rest
        && let line_h = app.gfx.line_h
        && let Some(d) = app.doc_mut().filter(|d| !d.hl.fences.is_empty())
    {
        let top = d.doc.scroll_line.max(0.0) as usize;
        let last = d.doc.row_count().saturating_sub(1);
        let (a, b) = (d.doc.row_to_line(top.min(last)), d.doc.row_to_line((top + (r.h / line_h) as usize + 2).min(last)));
        markdown::source::color(&mut d.hl, &d.doc.rope, a, b);
    }
    rest
}

fn mode_of(app: &App) -> Option<Mode> {
    match app.doc()?.view.as_deref()? {
        View::Split(s) => Some(s.mode),
        _ => None,
    }
}

/// Room for the layout buttons in the tab strip.
pub fn tab_buttons_w(app: &App) -> f32 {
    if mode_of(app).is_some() { 76.0 } else { 0.0 }
}

/// Editor Only / Editor and Preview / Preview Only, left of the buttons at `right`.
pub fn paint_tab_buttons(app: &mut App, right: f32, y: f32) {
    let Some(mode) = mode_of(app) else { return };
    for (n, (id, m, ic, ..)) in MODES.into_iter().enumerate() {
        let b = R::new(right - 70.0 + n as f32 * 24.0, y, 22.0, 22.0);
        if m == mode {
            app.gfx.fill_round(b, 4.0, app.theme.stripe_selected);
        }
        app.button_bg(b, Hit::View(id), 4.0);
        app.gfx.icon(ic, app.theme.dark, b.x + 3.0, b.y + 3.0, 16.0);
        app.hit(b, Hit::View(id));
    }
}

fn set_mode(app: &mut App, mode: Mode) {
    let path = app.doc().and_then(|d| d.doc.path.clone());
    active(app, |v, _| {
        let View::Split(s) = v else { return };
        s.mode = mode;
        let key = match &mut s.preview {
            Pane::Svg(_) => "viewers.svg.mode",
            Pane::Md(p) => {
                if mode == Mode::Editor {
                    p.clear();
                }
                p.focus = mode == Mode::Preview;
                if let Some(path) = path {
                    LAYOUTS.with_borrow_mut(|l| l.insert(path, mode));
                }
                "viewers.markdown.mode"
            }
        };
        crate::state::set(key, match mode { Mode::Editor => "editor", Mode::Split => "split", Mode::Preview => "preview" });
    });
    app.ide.comp = None;
    app.focus = Focus::Editor;
}

/// The menu/keymap commands of the viewers: whether `c` is one, and can run now.
pub fn supports(app: &App, c: &str) -> Option<bool> {
    if MODES.iter().any(|m| m.4 == c) {
        return Some(mode_of(app).is_some());
    }
    if c.starts_with("markdown.preview.") {
        return Some(app.doc().and_then(|d| d.view.as_deref()).is_some_and(|v| matches!(v, View::Split(Split { mode, preview: Pane::Md(_), .. }) if *mode != Mode::Editor)));
    }
    if let Some(on) = markdown::edit::supports(app, c) {
        return Some(on);
    }
    IMAGE.iter().any(|b| b.3 == c).then(|| match app.doc().and_then(|d| d.view.as_deref()) {
        Some(View::Image(_)) => true,
        Some(View::Split(Split { mode, preview: Pane::Svg(_), .. })) => *mode != Mode::Editor && c != "image.reload",
        _ => false,
    })
}

pub fn command(app: &mut App, c: &str) -> bool {
    if let Some(m) = MODES.iter().find(|m| m.4 == c) {
        set_mode(app, m.1);
        return true;
    }
    if c.starts_with("markdown.preview.") {
        active(app, |v, a| if let Some(p) = v.markdown() { p.command(a, c) });
        leave(app);
        return true;
    }
    if c.starts_with("csv.") {
        active(app, |v, a| if let View::Csv(t) = v { t.command(a, c) });
        return true;
    }
    if markdown::edit::command(app, c) {
        return true;
    }
    if !IMAGE.iter().any(|b| b.3 == c) {
        return false;
    }
    active(app, |v, a| if let Some(i) = v.image() { i.command(a, c) });
    true
}

pub fn tip(id: u32) -> Option<(String, &'static str)> {
    if let Some(t) = super::panels::database::sql_tip(id) {
        return Some(t);
    }
    if id == super::runopts::TO_CURSOR_HIT {
        return Some(("Run to Cursor".into(), "Alt+F9"));
    }
    if let Some(m) = MODES.iter().find(|m| m.0 == id) {
        return Some((m.3.into(), ""));
    }
    if let Some((l, k)) = markdown::Preview::tip(id).or_else(|| markdown::edit::tip(id)).or_else(|| csv::tip(id)) {
        return Some((l.into(), k));
    }
    let (label, key) = IMAGE.get(id.checked_sub(IMAGE_BAR)? as usize).map(|b| (b.1, b.2))?;
    Some((label.into(), key))
}

pub fn cursor(app: &App, id: u32) -> PCWSTR {
    let (x, y) = app.mouse;
    match app.doc().and_then(|d| d.view.as_deref()) {
        Some(View::Split(s)) if id == DIVIDER => if s.stacked() { IDC_SIZENS } else { IDC_SIZEWE },
        Some(View::Split(Split { preview: Pane::Md(p), .. })) => p.cursor(id, x, y),
        Some(View::Image(_) | View::Split(_)) if id == BODY => IDC_SIZEALL,
        Some(View::Csv(c)) => c.cursor(id, x, y),
        _ => IDC_ARROW,
    }
}

/// Whether the mouse at `x` in the just activated pane is over a view rather than its text.
pub fn over_view(app: &App, x: f32) -> bool {
    match app.doc().and_then(|d| d.view.as_deref()) {
        Some(View::Split(s)) => s.mode != Mode::Editor && s.pane.contains(x, app.mouse.1),
        Some(v) => v.hides_text(),
        None => false,
    }
}

pub fn press(app: &mut App, id: u32, x: f32, y: f32) {
    app.focus = Focus::Editor;
    if (EDITOR_ONLY..=PREVIEW_ONLY).contains(&id) || id >= markdown::edit::BAR {
        return;
    }
    let grabbed = id == DIVIDER
        || active(app, |v, a| match v {
            View::Image(i) => i.press(id, x, y),
            View::Hex(h) => h.press(id, x, y),
            View::Split(Split { preview: Pane::Svg(i), .. }) => i.press(id, x, y),
            View::Split(Split { preview: Pane::Md(p), .. }) => p.press(a, id, x, y),
            View::Csv(c) => c.press(a, id, x, y),
        })
        .unwrap_or(false);
    if grabbed {
        app.drag = Drag::View;
    }
}

pub fn drag(app: &mut App, x: f32, y: f32) {
    let divider = app.pressed == Some(Hit::View(DIVIDER));
    let bar = app.pressed == Some(Hit::View(VBAR));
    active(app, |v, a| match v {
        View::Image(i) => i.drag(x, y),
        View::Hex(h) => h.drag(y),
        View::Split(s) if divider => {
            if s.all.w > 0.0 && s.all.h > 0.0 {
                let at = if s.stacked() { (y - s.all.y) / s.all.h } else { (x - s.all.x) / s.all.w };
                crate::state::set("viewers.split", &format!("{:.3}", at.clamp(0.1, 0.9)));
            }
        }
        View::Split(Split { preview: Pane::Svg(i), .. }) => i.drag(x, y),
        View::Split(Split { preview: Pane::Md(p), .. }) => p.drag(a, bar, x, y),
        View::Csv(c) => c.drag(x, y),
    });
}

/// Mouse released on the control it was pressed on.
pub fn click(app: &mut App, id: u32, x: f32, y: f32) {
    if super::panels::database::sql_click(app, id) {
        return;
    }
    if id == super::runopts::TO_CURSOR_HIT {
        return app.click_to_cursor();
    }
    if let Some(m) = MODES.iter().find(|m| m.0 == id) {
        return set_mode(app, m.1);
    }
    if id >= markdown::edit::BAR {
        return markdown::edit::click(app, id);
    }
    let own = active(app, |v, a| match v {
        View::Split(Split { preview: Pane::Md(p), .. }) => {
            p.click(a, id, x, y);
            true
        }
        View::Csv(c) => {
            c.click(a, id);
            true
        }
        _ => false,
    });
    if own == Some(true) {
        return leave(app);
    }
    if id == OPEN_WITH {
        if let Some(p) = app.doc().and_then(|d| d.doc.path.clone()) {
            app.dispatch_project("project.associated", p, true);
        }
        return;
    }
    if (IMAGE_BAR..OPEN_WITH).contains(&id) {
        if let Some(b) = IMAGE.get((id - IMAGE_BAR) as usize) {
            command(app, b.3);
        }
    }
}

pub fn wheel(app: &mut App, x: f32, y: f32, lines: f32, horizontal: bool) -> bool {
    if app.popup.is_some() {
        return false;
    }
    let i = app.hits.iter().rev().find_map(|(r, h)| match h { Hit::OtherPane(i) if r.contains(x, y) => Some(*i), _ => None }).unwrap_or(app.active);
    let ctrl = super::input::mods().ctrl;
    let sideways = horizontal || super::input::mods().shift;
    // A tilt wheel reports right as positive, unlike the other axis.
    let lines = if horizontal { -lines } else { lines };
    // The view asks for its own document.
    let old = std::mem::replace(&mut app.active, i);
    let used = active(app, |v, a| {
        match v {
            View::Image(v) if v.canvas.contains(x, y) => v.wheel(x, y, lines, sideways, ctrl),
            View::Hex(v) if v.body.contains(x, y) => v.wheel(lines),
            View::Split(s) if s.mode != Mode::Editor && s.pane.contains(x, y) => match &mut s.preview {
                Pane::Svg(v) => v.wheel(x, y, lines, sideways, ctrl),
                Pane::Md(p) => p.wheel(a, lines, ctrl),
            },
            View::Csv(c) => return c.wheel(x, y, lines, sideways),
            _ => return false,
        }
        true
    });
    app.active = old;
    used.unwrap_or(false)
}

/// Ctrl+F in what has the keyboard: a preview or a table. False: search the text.
pub fn open_find(app: &mut App) -> bool {
    active(app, |v, a| {
        if v.preview_focus() {
            v.markdown().map(|p| p.open_find(a)).is_some()
        } else if let View::Csv(c) = v
            && c.data
        {
            c.open_find();
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}

/// The text was clicked: the keyboard is no longer the preview's.
pub fn text_focus(app: &mut App) {
    active(app, |v, _| if let Some(p) = v.markdown() { p.focus = false });
}

/// The keyboard belongs to a view.
fn has_keys(app: &App) -> bool {
    app.focus == Focus::Editor && app.popup.is_none() && app.doc().and_then(|d| d.view.as_deref()).is_some_and(|v| v.hides_text() || v.preview_focus())
}

/// Keys of the editor area while a view replaces the text. Commands (Ctrl+S, Ctrl+Tab…) go on.
pub fn key(app: &mut App, vk: u16, m: &Mods) -> bool {
    if !has_keys(app) {
        return markdown::edit::key(app, vk, m);
    }
    let used = active(app, |v, a| match v {
        View::Image(i) => i.key(a, vk, m),
        View::Hex(h) => h.key(a, vk, m),
        View::Split(Split { preview: Pane::Svg(i), .. }) => i.key(a, vk, m),
        View::Split(Split { preview: Pane::Md(p), .. }) => p.key(a, vk, m),
        View::Csv(c) => c.key(a, vk, m),
    })
    .unwrap_or(false);
    if used {
        return true;
    }
    let locked = app.doc().is_some_and(|d| d.doc.locked);
    // A clicked check box and a changed cell can be undone.
    let undo = matches!(app.doc().and_then(|d| d.view.as_deref()), Some(View::Csv(_) | View::Split(Split { preview: Pane::Md(_), .. })));
    // What would edit, or search, text nobody sees.
    match VIRTUAL_KEY(vk) {
        VK_BACK | VK_DELETE | VK_INSERT | VK_RETURN | VK_TAB => !m.alt && !(m.ctrl && VIRTUAL_KEY(vk) == VK_TAB),
        VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_SPACE => !m.ctrl && !m.alt,
        VK_Z | VK_Y if undo => false,
        VK_X | VK_V | VK_Z | VK_Y | VK_D | VK_J | VK_W | VK_OEM_2 => m.ctrl && !m.alt,
        VK_F | VK_R | VK_G | VK_A | VK_C => m.ctrl && !m.alt && !m.shift && locked,
        VK_F3 => locked,
        _ => false,
    }
}

/// Typing goes to the view, never to text nobody sees.
pub fn char(app: &mut App, ch: char) -> bool {
    if !has_keys(app) {
        return false;
    }
    active(app, |v, a| match v {
        View::Split(Split { preview: Pane::Md(p), .. }) => {
            p.char(a, ch);
        }
        View::Csv(c) => c.char(a, ch),
        _ => {}
    });
    true
}

pub fn context(app: &mut App, x: f32, y: f32) {
    app.focus = Focus::Editor;
    let path = app.doc().and_then(|d| d.doc.path.clone());
    let items = active(app, |v, _| match v {
        View::Split(Split { mode, preview: Pane::Md(p), .. }) => {
            p.focus = true;
            let mut items = p.menu(x, y);
            items.push(MenuItem::sep());
            items.extend(MODES.into_iter().map(|(_, m, _, label, c)| MenuItem::new(label, Action::Cmd(c)).checked(m == *mode)));
            items
        }
        View::Csv(c) => c.menu(x, y),
        View::Image(_) | View::Split(_) => {
            let reload = matches!(v, View::Image(_));
            let mut items = Vec::new();
            for (n, (ic, label, key, c)) in IMAGE.into_iter().enumerate() {
                if n == 2 {
                    if reload {
                        items.push(MenuItem::new(label, Action::Cmd(c)).icon(ic));
                    }
                    items.push(MenuItem::sep());
                    continue;
                }
                let on = n == 0 && image::chessboard() || n == 1 && image::grid();
                items.push(if n < 2 { MenuItem::new(label, Action::Cmd(c)).checked(on) } else { MenuItem::new(label, Action::Cmd(c)).icon(ic).key(key) });
            }
            items
        }
        View::Hex(_) => path.map(|p| MenuItem::new("Open in Associated Application", Action::SinglePath("project.associated", p))).into_iter().collect(),
    });
    if let Some(items) = items.filter(|i| !i.is_empty()) {
        app.open_menu(items, x, y);
    }
}

pub fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let (mut v, mut i) = (bytes as f64 / 1024.0, 0);
    while v >= 1024.0 && i < 3 {
        v /= 1024.0;
        i += 1;
    }
    let unit = ["KB", "MB", "GB", "TB"][i];
    if v >= 100.0 { format!("{v:.0} {unit}") } else { format!("{v:.1} {unit}") }
}

/// A vertical scroll bar over the right edge of `r`; clicking and dragging it is [`bar_to`].
fn vbar(app: &mut App, r: R, content: f32, scroll: f32) {
    app.ui_vscroll(r, content, scroll, Some(Hit::View(VBAR)));
}

/// The scroll position (0..1) that puts the middle of the thumb at `y`.
fn bar_to(r: R, content: f32, y: f32) -> f32 {
    let thumb = (r.h * r.h / content.max(1.0)).max(24.0);
    ((y - r.y - thumb / 2.0) / (r.h - thumb).max(1.0)).clamp(0.0, 1.0)
}
