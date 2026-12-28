//! What's New: an editor tab with the release notes of one version, rendered natively
//! (headings, paragraphs, bullets, bold/italic, inline code, code blocks and links).
//! Opened once on the first start of a different version (General › Updates › "Show
//! What's New after an update"), from Help › What's New at any time, and from the
//! "Release Notes" action of an update notification.
//!
//! Notes come from the `WHATS_NEW.md` embedded in the binary (one `## <version>` section
//! per release), else from notes handed over by the updater, else from the GitHub
//! release of that version (fetched in the background).

use super::app::{App, Focus, Hit, OpenDoc};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::tools::Tool;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::PCWSTR;

/// The release notes of every version, newest first.
pub const WHATS_NEW: &str = include_str!("../../../WHATS_NEW.md");
/// Page id prefix of a What's New tab (`whatsnew:<version>`).
pub const PREFIX: &str = "whatsnew:";

/// Hit ids of the page.
const CHECK: u32 = 1;
const RELEASE_PAGE: u32 = 2;
const LINK: u32 = 100;

// ------------------------------------------------------------------ Markdown

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    H1,
    H2,
    H3,
    Para,
    /// A list item and its nesting level (0 = top level).
    Bullet(u8),
    /// A numbered item: level and its marker (`1.`).
    Number(u8, String),
    Quote,
    Code,
    Rule,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Style {
    Bold,
    Italic,
    Code,
    Link(String),
}

/// A styled range of a block's text, in UTF-16 units (DirectWrite positions).
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub start: u32,
    pub len: u32,
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: Kind,
    pub text: String,
    pub spans: Vec<Span>,
}

fn u16len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// Inline Markdown of one block: `**bold**`, `*italic*`, `` `code` ``, `[text](url)`,
/// `<https://…>` and bare `https://…` links, `\` escapes.
pub fn inline(src: &str, out: &mut String, spans: &mut Vec<Span>) {
    let mut i = 0;
    'scan: while i < src.len() {
        let rest = &src[i..];
        let prev = src[..i].chars().next_back();
        let boundary = prev.is_none_or(|c| !c.is_alphanumeric());
        if let Some(esc) = rest.strip_prefix('\\')
            && let Some(c) = esc.chars().next().filter(|c| c.is_ascii_punctuation())
        {
            out.push(c);
            i += 1 + c.len_utf8();
            continue;
        }
        if let Some(code) = rest.strip_prefix('`')
            && let Some(end) = code.find('`')
        {
            let start = u16len(out);
            out.push_str(&code[..end]);
            spans.push(Span { start, len: u16len(&code[..end]), style: Style::Code });
            i += end + 2;
            continue;
        }
        for marker in ["**", "__"] {
            if let Some(inner) = rest.strip_prefix(marker)
                && (marker == "**" || boundary)
                && !inner.starts_with(' ')
                && let Some(end) = inner.find(marker).filter(|e| *e > 0)
            {
                let start = u16len(out);
                inline(&inner[..end], out, spans);
                spans.push(Span { start, len: u16len(out) - start, style: Style::Bold });
                i += end + 4;
                continue 'scan;
            }
        }
        for marker in ["*", "_"] {
            if let Some(inner) = rest.strip_prefix(marker)
                && (marker == "*" || boundary)
                && !inner.starts_with([' ', '*', '_'])
                && let Some(end) = inner.find(marker).filter(|e| *e > 0)
                && (marker == "*" || inner[end + 1..].chars().next().is_none_or(|c| !c.is_alphanumeric()))
            {
                let start = u16len(out);
                inline(&inner[..end], out, spans);
                spans.push(Span { start, len: u16len(out) - start, style: Style::Italic });
                i += end + 2;
                continue 'scan;
            }
        }
        if let Some(label) = rest.strip_prefix('[')
            && let Some(close) = label.find("](")
            && let Some(paren) = label[close + 2..].find(')')
        {
            let url = label[close + 2..close + 2 + paren].trim().to_string();
            let start = u16len(out);
            inline(&label[..close], out, spans);
            spans.push(Span { start, len: u16len(out) - start, style: Style::Link(url) });
            i += 1 + close + 2 + paren + 1;
            continue;
        }
        if let Some(auto) = rest.strip_prefix('<')
            && (auto.starts_with("https://") || auto.starts_with("http://"))
            && let Some(end) = auto.find('>')
        {
            let url = &auto[..end];
            spans.push(Span { start: u16len(out), len: u16len(url), style: Style::Link(url.into()) });
            out.push_str(url);
            i += end + 2;
            continue;
        }
        if (rest.starts_with("https://") || rest.starts_with("http://")) && boundary {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')']);
            spans.push(Span { start: u16len(out), len: u16len(url), style: Style::Link(url.into()) });
            out.push_str(url);
            i += url.len();
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
}

/// The text of inline Markdown without its markers.
pub fn plain_inline(src: &str, out: &mut String) {
    inline(src, out, &mut Vec::new());
}

/// `- item`, `* item`, `+ item` or `1. item`: (marker, text).
fn list_item(t: &str) -> Option<(Option<String>, &str)> {
    for m in ["- ", "* ", "+ "] {
        if let Some(r) = t.strip_prefix(m) {
            return Some((None, r.trim()));
        }
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let (n, r) = t.split_at(digits);
        if let Some(r) = r.strip_prefix(". ").or_else(|| r.strip_prefix(") ")) {
            return Some((Some(format!("{n}.")), r.trim()));
        }
    }
    None
}

/// Block Markdown: ATX headings, paragraphs, nested `-`/`*`/`1.` lists, `>` quotes,
/// fenced code and rules.
pub fn parse(md: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cur: Option<(Kind, String)> = None;
    let mut code: Option<String> = None;
    fn flush(blocks: &mut Vec<Block>, cur: &mut Option<(Kind, String)>) {
        if let Some((kind, raw)) = cur.take() {
            let mut text = String::new();
            let mut spans = Vec::new();
            inline(raw.trim(), &mut text, &mut spans);
            blocks.push(Block { kind, text, spans });
        }
    }
    for line in md.lines() {
        let t = line.trim();
        if let Some(c) = code.as_mut() {
            if t.starts_with("```") {
                blocks.push(Block { kind: Kind::Code, text: c.trim_end_matches('\n').to_string(), spans: vec![] });
                code = None;
            } else {
                c.push_str(line.trim_end());
                c.push('\n');
            }
            continue;
        }
        if t.starts_with("```") {
            flush(&mut blocks, &mut cur);
            code = Some(String::new());
            continue;
        }
        if t.is_empty() {
            flush(&mut blocks, &mut cur);
            continue;
        }
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            flush(&mut blocks, &mut cur);
            let kind = match hashes {
                1 => Kind::H1,
                2 => Kind::H2,
                _ => Kind::H3,
            };
            cur = Some((kind, t[hashes..].trim().trim_end_matches('#').trim().to_string()));
            flush(&mut blocks, &mut cur);
            continue;
        }
        let compact: String = t.chars().filter(|c| *c != ' ').collect();
        if compact.len() >= 3 && ["-", "*", "_"].iter().any(|m| compact.chars().all(|c| c.to_string() == *m)) {
            flush(&mut blocks, &mut cur);
            blocks.push(Block { kind: Kind::Rule, text: String::new(), spans: vec![] });
            continue;
        }
        let indent = line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
        if let Some((marker, text)) = list_item(t) {
            flush(&mut blocks, &mut cur);
            let level = (indent / 2).min(3) as u8;
            let kind = match marker {
                Some(m) => Kind::Number(level, m),
                None => Kind::Bullet(level),
            };
            cur = Some((kind, text.to_string()));
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            if !matches!(cur, Some((Kind::Quote, _))) {
                flush(&mut blocks, &mut cur);
                cur = Some((Kind::Quote, String::new()));
            }
            if let Some((_, raw)) = cur.as_mut() {
                raw.push(' ');
                raw.push_str(q.trim());
            }
            continue;
        }
        match cur.as_mut() {
            Some((_, raw)) => {
                raw.push(' ');
                raw.push_str(t);
            }
            None => cur = Some((Kind::Para, t.to_string())),
        }
    }
    if let Some(c) = code {
        blocks.push(Block { kind: Kind::Code, text: c.trim_end_matches('\n').to_string(), spans: vec![] });
    }
    flush(&mut blocks, &mut cur);
    blocks
}

/// The version a `## …` heading names (`## 0.2.0`, `## v0.2.0 — 2026-12-19`, `## Osiris 0.2.0`).
pub fn heading_version(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("## ")?;
    rest.split(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | ',' | ':'))
        .map(|tok| tok.trim_start_matches(['v', 'V']))
        .find(|tok| {
            tok.contains('.')
                && tok.starts_with(|c: char| c.is_ascii_digit())
                && tok.ends_with(|c: char| c.is_ascii_digit())
                && tok.chars().all(|c| c.is_ascii_digit() || c == '.')
        })
        .map(str::to_string)
}

/// The notes of `version` in a WHATS_NEW.md: the lines below its `## <version>` heading,
/// up to the next `#`/`##` heading.
pub fn section(md: &str, version: &str) -> Option<String> {
    let want = version.trim().trim_start_matches(['v', 'V']);
    let mut out: Option<Vec<&str>> = None;
    for line in md.lines() {
        let top = line.starts_with("# ") || line.starts_with("## ");
        match out.as_mut() {
            Some(_) if top => break,
            Some(o) => o.push(line.trim_end()),
            None if heading_version(line).as_deref() == Some(want) => out = Some(Vec::new()),
            None => {}
        }
    }
    let lines = out?;
    let text = lines.join("\n");
    let text = text.trim_matches('\n').trim_end();
    (!text.trim().is_empty()).then(|| text.to_string())
}

/// What a start of `current` does: (record it as the last run version, open What's New).
/// A different version opens the page; the very first start has nothing to compare with,
/// except a profile from a version older than this feature (it has no last-run record).
pub fn decide(previous: Option<&str>, current: &str, existing_profile: bool, enabled: bool) -> (bool, bool) {
    match previous {
        Some(p) if p == current => (false, false),
        Some(_) => (true, enabled),
        None => (true, enabled && existing_profile),
    }
}

// ------------------------------------------------------------------ the page

#[derive(Default)]
struct Page {
    notes: Option<String>,
    url: Option<String>,
    loading: bool,
    scroll: f32,
    view_h: f32,
    content_h: f32,
    blocks: Option<std::rc::Rc<Vec<Block>>>,
    /// Laid-out blocks for (column width, UI text format), reused between frames.
    laid: Option<(f32, usize, Vec<Laid>)>,
}

struct Laid {
    layout: Option<IDWriteTextLayout>,
    h: f32,
}

thread_local! {
    static PAGES: RefCell<HashMap<String, Page>> = RefCell::new(HashMap::new());
    /// Link targets of the painted page, indexed by `Hit::Page(LINK + i)`.
    static LINKS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static DWRITE: Option<IDWriteFactory> = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok() };
}

/// Notes fetched from GitHub: (version, notes, release page).
static FETCHED: parking_lot::Mutex<Vec<(String, Option<String>, Option<String>)>> = parking_lot::const_mutex(Vec::new());

pub fn is_page(page: &str) -> bool {
    page.starts_with(PREFIX)
}

fn version_of(page: &str) -> &str {
    page.trim_start_matches(PREFIX)
}

pub fn tab_title(page: &str) -> String {
    format!("What's New in Osiris {}", version_of(page))
}

/// The What's New page of the active tab, if it is one.
pub fn active(app: &App) -> Option<String> {
    app.doc().and_then(|d| d.page.clone()).filter(|p| is_page(p))
}

fn notes_cache(version: &str) -> Option<std::path::PathBuf> {
    crate::state::data_dir().map(|d| d.join("release-notes").join(format!("{version}.md")))
}

fn release_url(version: &str) -> String {
    format!("https://github.com/{}/releases/tag/v{version}", super::update::repo())
}

/// Opens (or shows) the What's New tab of `version`. `notes`: the release body the updater
/// already has; `url`: its release page.
pub fn open(app: &mut App, version: &str, notes: Option<String>, url: Option<String>) {
    let notes = notes.filter(|n| !n.trim().is_empty());
    if let (Some(n), Some(path)) = (&notes, notes_cache(version)) {
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
        let _ = std::fs::write(&path, n);
    }
    let embedded = section(WHATS_NEW, version);
    let cached = || notes_cache(version).and_then(|p| std::fs::read_to_string(p).ok()).filter(|n| !n.trim().is_empty());
    let found = embedded.or(notes).or_else(cached);
    let fetch = found.is_none();
    PAGES.with(|p| {
        let mut pages = p.borrow_mut();
        let page = pages.entry(version.to_string()).or_default();
        if found.is_some() && page.notes != found {
            page.notes = found;
            page.blocks = None;
            page.laid = None;
        }
        if url.is_some() {
            page.url = url;
        }
        page.loading = fetch && page.notes.is_none();
    });
    if fetch {
        let notify = app.notify();
        let version = version.to_string();
        std::thread::spawn(move || {
            let r = super::update::release_of(&version).ok();
            let (notes, url) = r.map(|r| (Some(r.notes).filter(|n| !n.trim().is_empty()), Some(r.page).filter(|u| !u.is_empty()))).unwrap_or((None, None));
            FETCHED.lock().push((version, notes, url));
            notify();
        });
    }
    let id = format!("{PREFIX}{version}");
    if let Some(i) = app.docs.iter().position(|d| d.page.as_deref() == Some(id.as_str())) {
        app.active = i;
    } else {
        let doc = crate::model::editor::Document::from_text(None, "");
        let lang = crate::model::highlight::languages().detect(std::path::Path::new("notes.txt"), None);
        let hl = crate::model::highlight::Highlights::compute(&lang, &doc.rope, doc.version);
        let od = OpenDoc { tab: Default::default(), pinned: false, secondary: app.tab_group(), blame: None, lang_name: String::new(), comment: String::new(), lang, doc, hl, page: Some(id), view: None };
        let at = if app.docs.is_empty() { 0 } else { app.active + 1 };
        app.docs.insert(at, od);
        app.active = at;
    }
    // Pages take the keyboard while their tab is active (see paint.rs).
    app.focus = Focus::Panel(Tool::Agents);
    app.refresh_title();
}

/// Help › What's New: the version that runs.
pub fn open_current(app: &mut App) {
    open(app, env!("CARGO_PKG_VERSION"), None, None);
}

/// Startup: records the version and opens What's New on the first start of a new one.
pub fn after_start(app: &mut App) {
    let current = env!("CARGO_PKG_VERSION");
    let previous = crate::state::get("update.last_run");
    // `window` is written on every exit: a profile without a last-run record comes from
    // a version older than this page.
    let existing = crate::state::get("window").is_some();
    let (record, show) = decide(previous.as_deref(), current, existing, crate::state::options().general.show_whats_new_after_update);
    if record {
        crate::state::set("update.last_run", current);
    }
    if show {
        open_current(app);
    }
}

/// Picks up notes fetched from GitHub.
pub fn poll(_app: &mut App) {
    let done: Vec<_> = std::mem::take(&mut *FETCHED.lock());
    if done.is_empty() {
        return;
    }
    PAGES.with(|p| {
        let mut pages = p.borrow_mut();
        for (version, notes, url) in done {
            let page = pages.entry(version.clone()).or_default();
            page.loading = false;
            if page.notes.is_none() && notes.is_some() {
                if let (Some(n), Some(path)) = (&notes, notes_cache(&version)) {
                    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
                    let _ = std::fs::write(&path, n);
                }
                page.notes = notes;
                page.blocks = None;
                page.laid = None;
            }
            if page.url.is_none() {
                page.url = url;
            }
        }
    });
}

fn with_page<T>(version: &str, f: impl FnOnce(&mut Page) -> T) -> T {
    PAGES.with(|p| f(p.borrow_mut().entry(version.to_string()).or_default()))
}

fn show_after_update() -> bool {
    crate::state::options().general.show_whats_new_after_update
}

fn set_show_after_update(app: &mut App, show: bool) {
    let Some(dir) = crate::state::data_dir() else { return };
    let store = ide_workspace::settings::SettingsStore::load(&dir, app.project.as_deref());
    match store.set(ide_workspace::settings::SettingsScope::Global, "general.showWhatsNewAfterUpdate", serde_json::Value::Bool(show)) {
        Ok(_) => crate::state::load_options(app.project.as_deref()),
        Err(e) => app.flash(format!("Could not save the setting: {e}")),
    }
}

pub fn click(app: &mut App, id: u32) {
    let Some(page) = active(app) else { return };
    let version = version_of(&page).to_string();
    match id {
        CHECK => set_show_after_update(app, !show_after_update()),
        RELEASE_PAGE => {
            let url = with_page(&version, |p| p.url.clone()).unwrap_or_else(|| release_url(&version));
            super::update::open_url(&url);
        }
        _ if id >= LINK => {
            let url = LINKS.with(|l| l.borrow().get((id - LINK) as usize).cloned());
            // Links in the notes belong in the browser, not in the IDE's window.
            if let Some(url) = url.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
                super::update::open_url(&url);
            }
        }
        _ => {}
    }
}

pub fn wheel(app: &mut App, lines: f32) {
    if let Some(page) = active(app) {
        with_page(version_of(&page), |p| p.scroll = clamp_scroll(p, p.scroll + lines * 40.0));
    }
}

pub fn key(app: &mut App, vk: u16, m: &Mods) -> bool {
    let Some(page) = active(app) else { return false };
    if m.alt || m.shift {
        return false;
    }
    let k = VIRTUAL_KEY(vk);
    with_page(version_of(&page), |p| {
        let step = (p.view_h - 40.0).max(40.0);
        let to = match k {
            VK_UP => p.scroll - 40.0,
            VK_DOWN => p.scroll + 40.0,
            VK_PRIOR => p.scroll - step,
            VK_NEXT | VK_SPACE => p.scroll + step,
            VK_HOME => 0.0,
            VK_END => f32::MAX,
            _ => return false,
        };
        p.scroll = clamp_scroll(p, to);
        true
    })
}

fn clamp_scroll(p: &Page, s: f32) -> f32 {
    s.min((p.content_h - p.view_h).max(0.0)).max(0.0)
}

fn dwrite() -> Option<IDWriteFactory> {
    DWRITE.with(|d| d.clone())
}

fn family(f: &IDWriteTextFormat) -> Vec<u16> {
    unsafe {
        let n = f.GetFontFamilyNameLength() as usize;
        let mut buf = vec![0u16; n + 1];
        let _ = f.GetFontFamilyName(&mut buf);
        buf
    }
}

fn range(start: u32, len: u32) -> DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE { startPosition: start, length: len }
}

/// Lays out one block `w` wide: its fonts, sizes and inline styles (colours are set per frame).
fn lay_out(app: &App, b: &Block, w: f32) -> Laid {
    let (base, size, weight, line) = match b.kind {
        Kind::H1 => (Font::Ui13, 19.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 1.35),
        Kind::H2 => (Font::Ui13, 16.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 1.4),
        Kind::H3 => (Font::Ui13, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 1.45),
        Kind::Code => (Font::Code12, 0.0, DWRITE_FONT_WEIGHT_NORMAL, 1.5),
        Kind::Rule => return Laid { layout: None, h: 1.0 },
        _ => (Font::Ui13, 0.0, DWRITE_FONT_WEIGHT_NORMAL, 1.65),
    };
    let Some(dw) = dwrite() else { return Laid { layout: None, h: 0.0 } };
    let fmt = app.gfx.format(base);
    let text: Vec<u16> = b.text.encode_utf16().collect();
    unsafe {
        let Ok(l) = dw.CreateTextLayout(&text, fmt, w.max(20.0), 100000.0) else { return Laid { layout: None, h: 0.0 } };
        let all = range(0, text.len() as u32);
        let ui_size = fmt.GetFontSize();
        let size = if size > 0.0 { size + (ui_size - 13.0) } else { fmt.GetFontSize() };
        let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let none = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_NONE, delimiter: 0, delimiterCount: 0 };
        let _ = l.SetTrimming(&none, None::<&IDWriteInlineObject>);
        let _ = l.SetFontSize(size, all);
        let _ = l.SetFontWeight(weight, all);
        let lh = (size * line).round();
        let _ = l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, (lh * 0.78).round());
        let code = family(app.gfx.format(Font::Code12));
        let code_size = app.gfx.format(Font::Code12).GetFontSize();
        for s in &b.spans {
            let r = range(s.start, s.len);
            match &s.style {
                Style::Bold => {
                    let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, r);
                }
                Style::Italic => {
                    let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r);
                }
                Style::Code => {
                    let _ = l.SetFontFamilyName(PCWSTR(code.as_ptr()), r);
                    let _ = l.SetFontSize(code_size.min(size), r);
                }
                Style::Link(_) => {}
            }
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        Laid { h: m.height.max(lh), layout: Some(l) }
    }
}

/// Space above a block and its left indent.
fn margins(kind: &Kind, first: bool, prev: Option<&Kind>) -> (f32, f32) {
    let list = |k: Option<&Kind>| matches!(k, Some(Kind::Bullet(_) | Kind::Number(..)));
    let top = match kind {
        _ if first => 0.0,
        Kind::H1 | Kind::H2 => 24.0,
        Kind::H3 => 18.0,
        Kind::Bullet(_) | Kind::Number(..) if list(prev) => 4.0,
        Kind::Rule => 16.0,
        _ if matches!(prev, Some(Kind::H1 | Kind::H2 | Kind::H3)) => 8.0,
        _ => 12.0,
    };
    let indent = match kind {
        Kind::Bullet(l) | Kind::Number(l, _) => 22.0 * (*l as f32 + 1.0),
        Kind::Quote => 16.0,
        Kind::Code => 12.0,
        _ => 0.0,
    };
    (top, indent)
}

/// Paints a What's New page in the editor area.
pub fn paint(app: &mut App, page: &str, body: R) {
    let t = app.theme;
    let version = version_of(page).to_string();
    app.gfx.fill(body, t.island);
    let cw = body.w.min(820.0);
    let col = R::new(body.x + ((body.w - cw) / 2.0).max(0.0) + 32.0, body.y, (cw - 64.0).max(160.0), body.h);

    // Header: title, version and the release page.
    let title = tab_title(page);
    app.gfx.text(&title, R::new(col.x, body.y + 20.0, col.w, 28.0), Font::Ui18Bold, t.fg_strong, Align::Left);
    app.gfx.text(&format!("Version {version}"), R::new(col.x, body.y + 48.0, col.w, 20.0), Font::Ui12, t.fg_muted, Align::Left);
    let label = "Release page on GitHub";
    let lw = app.gfx.measure(label, Font::Ui12);
    let lr = R::new(col.r() - lw, body.y + 48.0, lw, 20.0);
    let hot = app.is_hover(Hit::Page(RELEASE_PAGE));
    app.gfx.text(label, lr, Font::Ui12, t.link, Align::Left);
    if hot {
        app.gfx.fill(R::new(lr.x, lr.b() - 3.0, lw, 1.0), t.link);
    }
    app.hit(lr, Hit::Page(RELEASE_PAGE));
    let head_b = body.y + 82.0;
    app.gfx.fill(R::new(body.x, head_b, body.w, 1.0), t.border);

    // Footer: the setting that opens this page after an update.
    let foot_h = 46.0;
    let foot_y = body.b() - foot_h;
    app.gfx.fill(R::new(body.x, foot_y, body.w, 1.0), t.border);
    app.ui_checkbox(col.x, foot_y + 11.0, "Show this page after every update", show_after_update(), Hit::Page(CHECK));

    // Notes.
    let view = R::new(body.x, head_b + 1.0, body.w, (foot_y - head_b - 1.0).max(0.0));
    let (notes, loading) = with_page(&version, |p| (p.notes.is_some(), p.loading));
    LINKS.with(|l| l.borrow_mut().clear());
    if !notes {
        let msg = if loading { "Fetching release notes…" } else { "There are no release notes for this version." };
        app.gfx.text(msg, R::new(view.x, view.y + view.h / 2.0 - 30.0, view.w, 22.0), Font::Ui13, t.fg_muted, Align::Center);
        if !loading {
            let label = "Open Release Page";
            let w = app.gfx.measure(label, Font::Ui13);
            let r = R::new(view.x + (view.w - w) / 2.0, view.y + view.h / 2.0 - 4.0, w, 22.0);
            app.gfx.text(label, r, Font::Ui13, t.link, Align::Left);
            if app.is_hover(Hit::Page(RELEASE_PAGE)) {
                app.gfx.fill(R::new(r.x, r.b() - 3.0, w, 1.0), t.link);
            }
            app.hit(r, Hit::Page(RELEASE_PAGE));
        }
        return;
    }
    let fmt_key = app.gfx.format(Font::Ui13) as *const _ as usize;
    let blocks = with_page(&version, |p| {
        p.blocks.get_or_insert_with(|| std::rc::Rc::new(parse(p.notes.as_deref().unwrap_or_default()))).clone()
    });
    let fresh = with_page(&version, |p| !p.laid.as_ref().is_some_and(|(w, f, _)| *w == col.w && *f == fmt_key));
    if fresh {
        let mut laid = Vec::with_capacity(blocks.len());
        for b in blocks.iter() {
            let (_, indent) = margins(&b.kind, false, None);
            let pad = if b.kind == Kind::Code { 24.0 } else { 0.0 };
            laid.push(lay_out(app, b, col.w - indent - pad));
        }
        with_page(&version, |p| p.laid = Some((col.w, fmt_key, laid)));
    }
    let scroll = with_page(&version, |p| {
        p.view_h = view.h;
        p.scroll = clamp_scroll(p, p.scroll);
        p.scroll
    });
    app.gfx.clip(view);
    let top = view.y + 20.0 - scroll;
    let mut y = top;
    let hover = match app.hover {
        Some(Hit::Page(id)) if id >= LINK => Some(id - LINK),
        _ => None,
    };
    let mut links = Vec::new();
    let mut hits = Vec::new();
    let body_lh = unsafe { (app.gfx.format(Font::Ui13).GetFontSize() * 1.65).round() };
    PAGES.with(|p| {
        let pages = p.borrow();
        let Some((_, _, laid)) = pages.get(&version).and_then(|p| p.laid.as_ref()) else { return };
        let mut prev: Option<&Kind> = None;
        for (i, (b, l)) in blocks.iter().zip(laid).enumerate() {
            let (gap, indent) = margins(&b.kind, i == 0, prev);
            y += gap;
            let x = col.x + indent;
            let h = l.h + if b.kind == Kind::Code { 20.0 } else { 0.0 };
            let visible = y + h >= view.y && y <= view.b();
            if visible {
                let color = match b.kind {
                    Kind::H1 | Kind::H2 | Kind::H3 => t.fg_strong,
                    Kind::Quote => t.fg_muted,
                    _ => t.fg,
                };
                match &b.kind {
                    Kind::Rule => app.gfx.fill(R::new(col.x, y, col.w, 1.0), t.border),
                    Kind::Code => app.gfx.fill_round(R::new(x - 12.0, y, col.w - indent + 12.0, h), 4.0, t.input_bg),
                    Kind::Quote => app.gfx.fill(R::new(col.x + 2.0, y + 2.0, 3.0, h - 4.0), t.border_popup),
                    Kind::Bullet(level) => {
                        let (cx, cy) = (x - 12.0, y + body_lh / 2.0);
                        if *level == 0 {
                            app.gfx.ellipse(cx, cy, 2.5, t.fg_muted);
                        } else {
                            app.gfx.stroke_round(R::new(cx - 2.5, cy - 2.5, 5.0, 5.0), 2.5, t.fg_muted, 1.0);
                        }
                    }
                    Kind::Number(_, marker) => {
                        app.gfx.text(marker, R::new(x - 30.0, y, 24.0, body_lh), Font::Ui13, t.fg_muted, Align::Right);
                    }
                    _ => {}
                }
                if let Some(layout) = &l.layout {
                    let (lx, ly) = if b.kind == Kind::Code { (x, y + 10.0) } else { (x, y) };
                    for s in &b.spans {
                        let Style::Link(url) = &s.style else {
                            if s.style == Style::Code && b.kind != Kind::Code {
                                app.gfx.color_range(layout, s.start, s.len, t.fg_strong);
                            }
                            continue;
                        };
                        let id = links.len() as u32;
                        links.push(url.clone());
                        app.gfx.color_range(layout, s.start, s.len, t.link);
                        unsafe {
                            let _ = layout.SetUnderline(hover == Some(id), range(s.start, s.len));
                            let mut n = 0u32;
                            let _ = layout.HitTestTextRange(s.start, s.len, lx, ly, None, &mut n);
                            let mut rects = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
                            if n > 0 && layout.HitTestTextRange(s.start, s.len, lx, ly, Some(&mut rects), &mut n).is_ok() {
                                for m in rects.iter().take(n as usize) {
                                    hits.push((R::new(m.left, m.top, m.width, m.height), Hit::Page(LINK + id)));
                                }
                            }
                        }
                    }
                    app.gfx.draw_layout(layout, lx, ly, color);
                }
            } else {
                for s in &b.spans {
                    if let Style::Link(url) = &s.style {
                        links.push(url.clone());
                    }
                }
            }
            y += h;
            prev = Some(&b.kind);
        }
    });
    app.gfx.unclip();
    for (r, h) in hits {
        if r.b() > view.y && r.y < view.b() {
            app.hit(r, h);
        }
    }
    LINKS.with(|l| *l.borrow_mut() = links);
    let content = y - top + 32.0;
    with_page(&version, |p| p.content_h = content);
    // A thin scroll bar when the notes are taller than the page.
    if content > view.h && view.h > 40.0 {
        let th = (view.h * view.h / content).max(30.0);
        let ty = view.y + (view.h - th) * (scroll / (content - view.h)).clamp(0.0, 1.0);
        app.gfx.fill_round(R::new(view.r() - 8.0, ty + 2.0, 5.0, th - 4.0), 2.5, t.scrollbar_thumb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(md: &str) -> Vec<Kind> {
        parse(md).into_iter().map(|b| b.kind).collect()
    }

    #[test]
    fn parses_blocks() {
        let md = "# Title\n\nIntro line one\ncontinues here.\n\n### Sub\n- one\n- two\n  - nested\n  wrapped\n1. first\n2) second\n\n> quoted\n> more\n\n---\n```\nlet x = 1;\n\n```\n";
        assert_eq!(
            kinds(md),
            vec![Kind::H1, Kind::Para, Kind::H3, Kind::Bullet(0), Kind::Bullet(0), Kind::Bullet(1), Kind::Number(0, "1.".into()), Kind::Number(0, "2.".into()), Kind::Quote, Kind::Rule, Kind::Code]
        );
        let b = parse(md);
        assert_eq!(b[1].text, "Intro line one continues here.");
        assert_eq!(b[5].text, "nested wrapped");
        assert_eq!(b[8].text, "quoted more");
        assert_eq!(b[10].text, "let x = 1;");
        assert!(kinds("Text\n***\n").ends_with(&[Kind::Rule]));
    }

    #[test]
    fn parses_inline_styles() {
        let b = &parse("**Bold** and *it* with `code`, [a link](https://x.y/z) and https://github.com/tuancris/osiris.")[0];
        assert_eq!(b.text, "Bold and it with code, a link and https://github.com/tuancris/osiris.");
        assert_eq!(b.spans[0], Span { start: 0, len: 4, style: Style::Bold });
        assert_eq!(b.spans[1], Span { start: 9, len: 2, style: Style::Italic });
        assert_eq!(b.spans[2], Span { start: 17, len: 4, style: Style::Code });
        assert_eq!(b.spans[3], Span { start: 23, len: 6, style: Style::Link("https://x.y/z".into()) });
        assert_eq!(b.spans[4].style, Style::Link("https://github.com/tuancris/osiris".into()));
        // Nested styles, snake_case, escapes and unmatched markers stay text.
        let b = &parse("**[Docs](https://d)** snake_case_name \\*not\\* 2 * 3 a**")[0];
        assert_eq!(b.text, "Docs snake_case_name *not* 2 * 3 a**");
        assert_eq!(b.spans, vec![Span { start: 0, len: 4, style: Style::Link("https://d".into()) }, Span { start: 0, len: 4, style: Style::Bold }]);
        // UTF-16 offsets.
        let b = &parse("ghi chú **đậm** 😀 `x`")[0];
        assert_eq!(b.spans[0], Span { start: 8, len: 3, style: Style::Bold });
        assert_eq!(b.spans[1], Span { start: 15, len: 1, style: Style::Code });
        let mut plain = String::new();
        plain_inline("**Native** [UI](https://x)", &mut plain);
        assert_eq!(plain, "Native UI");
    }

    #[test]
    fn finds_version_sections() {
        let md = "# What's New in Osiris\n\nIntro.\n\n## v0.3.0 — 2027-01-02\n\n### Fixes\n- c\n\n## 0.2.0\n\n- a\n- b\n\n## Osiris 0.1.0 (first)\n- z\n";
        assert_eq!(section(md, "0.3.0").unwrap(), "### Fixes\n- c");
        assert_eq!(section(md, "v0.2.0").unwrap(), "- a\n- b");
        assert_eq!(section(md, "0.1.0").unwrap(), "- z");
        assert_eq!(section(md, "0.2"), None);
        assert_eq!(section("## 1.0.0\n\n## 0.9.0\n- x", "1.0.0"), None);
        assert_eq!(heading_version("## Unreleased"), None);
        assert_eq!(heading_version("## [0.2.0](https://x) - 2026").as_deref(), Some("0.2.0"));
    }

    #[test]
    fn embedded_notes_cover_0_2_0() {
        let notes = section(WHATS_NEW, "0.2.0").expect("WHATS_NEW.md has a 0.2.0 section");
        let blocks = parse(&notes);
        assert!(blocks.iter().any(|b| matches!(b.kind, Kind::H3)));
        assert!(blocks.iter().filter(|b| matches!(b.kind, Kind::Bullet(_))).count() >= 8);
        assert!(!WHATS_NEW.contains("OpenIDEA"));
    }

    #[test]
    fn current_notes_are_embedded() {
        let notes = section(WHATS_NEW, env!("CARGO_PKG_VERSION")).expect("missing release notes");
        assert!(!parse(&notes).is_empty());
    }

    #[test]
    fn what_s_new_trigger() {
        // Same version: nothing to do.
        assert_eq!(decide(Some("0.2.0"), "0.2.0", true, true), (false, false));
        // Updated (or downgraded): record, show when enabled.
        assert_eq!(decide(Some("0.1.59"), "0.2.0", true, true), (true, true));
        assert_eq!(decide(Some("0.3.0"), "0.2.0", true, true), (true, true));
        assert_eq!(decide(Some("0.1.59"), "0.2.0", true, false), (true, false));
        // Very first install: record only.
        assert_eq!(decide(None, "0.2.0", false, true), (true, false));
        // A profile from before last-run records existed: an update.
        assert_eq!(decide(None, "0.2.0", true, true), (true, true));
    }

    /// `OSIRIS_SNAPSHOT_DIR=<dir> cargo test -p osiris whats_new_snapshot -- --ignored`.
    #[test]
    #[ignore = "writes PNGs to OSIRIS_SNAPSHOT_DIR"]
    fn whats_new_snapshot() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP};
        use windows::core::w;
        let out = std::path::PathBuf::from(std::env::var_os("OSIRIS_SNAPSHOT_DIR").expect("OSIRIS_SNAPSHOT_DIR"));
        std::fs::create_dir_all(&out).unwrap();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris What's New"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
            for (theme, dark) in [("dark", true), ("light", false)] {
                let mut a = App::new(h, super::super::gfx::Gfx::new(h, 96.).unwrap(), dark);
                a.theme = crate::theme::Theme::by_id(theme);
                a.width = 1440.;
                a.height = 900.;
                a.left_tool = None;
                a.bottom_tool = None;
                open_current(&mut a);
                a.paint();
                a.snapshot(&out.join(format!("whats-new-{theme}.png"))).unwrap();
                assert!(a.hits.iter().any(|(_, h)| matches!(h, Hit::Page(CHECK))));
                // Scrolled to the end.
                wheel(&mut a, 1000.0);
                a.paint();
                a.snapshot(&out.join(format!("whats-new-{theme}-end.png"))).unwrap();
                wheel(&mut a, -1000.0);
            }
            let _ = DestroyWindow(h);
        }
    }
}
