//! Quick Definition (Ctrl+Shift+I): the declaration of the symbol at the caret in a popup over
//! the code, with a button (or Enter, F4) to go there.

use super::app::{App, Focus, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::panel::Dialog;
use crate::icons;
use crate::model::highlight::{self, Highlights};
use ropey::Rope;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const LH: f32 = 19.0;
const HEAD: f32 = 32.0;
const OPEN: u32 = 1;

pub struct QuickDefinition {
    path: PathBuf,
    line: usize,
    pub lines: Vec<String>,
    first: usize,
    hl: Highlights,
    at: (f32, f32),
    size: (f32, f32),
    scroll: f32,
    placed: bool,
    done: bool,
}

/// The declaration at `line`: its decorators and comment above, and its block below.
pub fn declaration(text: &str, line: usize) -> (usize, Vec<String>) {
    let all: Vec<&str> = text.lines().collect();
    let Some(head) = all.get(line) else { return (0, Vec::new()) };
    let lead = |s: &str| s.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
    let own = lead(head);
    let mut first = line;
    while first > 0 && lead(all[first - 1]) == own && ["@", "///", "//", "#", "/**", "*", "*/", "[["].iter().any(|p| all[first - 1].trim_start().starts_with(p)) {
        first -= 1;
    }
    let mut last = line;
    let mut depth = 0i32;
    let block = |s: &str| s.trim_end().ends_with([':', '{', '(', '[', ',']);
    let mut open = block(head);
    for c in head.chars() {
        depth += match c { '(' | '[' | '{' => 1, ')' | ']' | '}' => -1, _ => 0 };
    }
    for (i, l) in all.iter().enumerate().skip(line + 1).take(400) {
        let blank = l.trim().is_empty();
        if depth > 0 || !blank && lead(l) > own && open {
            last = i;
        } else if !blank {
            // A brace on its own line opens or closes the block.
            if lead(l) == own && l.trim_start().starts_with(['{', '}', ')', ']']) {
                last = i;
                open |= block(l);
            }
            if depth <= 0 && !l.trim_start().starts_with('{') {
                break;
            }
        }
        for c in l.chars() {
            depth += match c { '(' | '[' | '{' => 1, ')' | ']' | '}' => -1, _ => 0 };
        }
        open |= depth > 0;
        if depth <= 0 && block(l) {
            open = true;
        }
    }
    let lines = &all[first..=last];
    let cut = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    (first, lines.iter().map(|l| l.get(cut.min(l.len() - l.trim_start().len())..).unwrap_or(l).replace('\t', "    ")).collect())
}

pub fn open(app: &mut App, path: &Path, line: usize) {
    let text = app.docs.iter().find(|d| d.doc.path.as_deref() == Some(path)).map(|d| d.doc.rope.to_string()).or_else(|| std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).replace("\r\n", "\n")));
    let Some(text) = text else {
        app.flash("The definition can't be read");
        return;
    };
    let (first, lines) = declaration(&text, line);
    if lines.is_empty() {
        app.flash("No definition found");
        return;
    }
    let rope = Rope::from_str(&lines.join("\n"));
    let lang = highlight::languages().detect(path, None);
    let hl = Highlights::compute(&lang, &rope, 0);
    let e = app.editor_rect;
    let at = app.refactor.caret_xy.unwrap_or((e.x + 60.0, e.y + 20.0));
    app.ide.hover = None;
    app.mouse_hover = None;
    app.open_dialog(Box::new(QuickDefinition { path: path.to_owned(), line, lines, first, hl, at, size: (300.0, 100.0), scroll: 0.0, placed: false, done: false }));
}

impl QuickDefinition {
    fn go(&mut self, app: &mut App) {
        self.done = true;
        app.focus = Focus::Editor;
        let (path, line) = (self.path.clone(), self.line);
        let col = self.lines.get(line - self.first).map(|_| 0).unwrap_or(0);
        app.goto(&path, line, col);
    }
    fn max_scroll(&self) -> f32 {
        (self.lines.len() as f32 * LH + 12.0 - (self.size.1 - HEAD)).max(0.0)
    }
}

impl Dialog for QuickDefinition {
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(R::new(self.at.0.max(1.0), self.at.1.max(1.0), self.size.0, self.size.1))
    }
    fn title(&self) -> String {
        "Quick Definition".into()
    }
    fn size(&self) -> (f32, f32) {
        self.size
    }
    fn prepare(&mut self, app: &mut App) {
        if std::mem::replace(&mut self.placed, true) {
            return;
        }
        let w = self.lines.iter().take(400).map(|l| app.gfx.measure(l, Font::Code12)).fold(0.0, f32::max) + 32.0;
        let name = app.gfx.measure(&self.path.file_name().unwrap_or_default().to_string_lossy(), Font::Ui13) + 160.0;
        let h = (self.lines.len() as f32 * LH + 12.0 + HEAD).min(400.0).min(app.height - 80.0);
        self.size = (w.max(name).clamp(320.0, 860.0).min(app.width - 40.0), h);
        let below = self.at.1 + app.gfx.line_h + 4.0;
        self.at.1 = if below + h > app.height - 30.0 && self.at.1 - h - 4.0 > 0.0 { self.at.1 - h - 4.0 } else { below };
    }
    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let name = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        app.gfx.icon(icons::for_file(&name), t.dark, r.x + 10.0, r.y + 8.0, 16.0);
        let w = app.gfx.measure(&name, Font::Ui13);
        app.gfx.text(&name, R::new(r.x + 32.0, r.y, w + 2.0, HEAD), Font::Ui13, t.fg_strong, Align::Left);
        app.gfx.text(&format!("line {}", self.line + 1), R::new(r.x + 42.0 + w, r.y, 80.0, HEAD), Font::Ui12, t.fg_muted, Align::Left);
        app.ui_icon_button(r.r() - 30.0, r.y + 4.0, icons::EDIT, Hit::Dialog(OPEN), true);
        app.gfx.fill(R::new(r.x + 1.0, r.y + HEAD - 1.0, r.w - 2.0, 1.0), t.border_popup);
        let body = R::new(r.x + 1.0, r.y + HEAD, r.w - 2.0, r.h - HEAD - 1.0);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
        app.gfx.clip(body);
        for (i, l) in self.lines.iter().enumerate() {
            let y = body.y + 6.0 + i as f32 * LH - self.scroll;
            if y + LH < body.y || y > body.b() {
                continue;
            }
            let utf: Vec<u16> = l.encode_utf16().collect();
            let Some(layout) = app.gfx.layout(&utf, Font::Code12, LH) else { continue };
            let to16 = |col: u32| l.chars().take(col as usize).map(|c| c.len_utf16() as u32).sum::<u32>();
            for s in self.hl.lines.get(i).into_iter().flatten() {
                let (a, b) = (to16(s.start), to16(s.end));
                if b > a {
                    app.gfx.color_range(&layout, a, b - a, t.syntax(s.kind));
                }
            }
            app.gfx.draw_layout(&layout, body.x + 12.0, y, t.fg_editor);
        }
        app.gfx.unclip();
        app.ui_vscroll(body, self.lines.len() as f32 * LH + 12.0, self.scroll, None);
    }
    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        if id == OPEN {
            self.go(app);
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_RETURN | VK_F4 => self.go(app),
            VK_DOWN => self.scroll += LH,
            VK_UP => self.scroll -= LH,
            VK_NEXT => self.scroll += self.size.1 - HEAD - LH,
            VK_PRIOR => self.scroll -= self.size.1 - HEAD - LH,
            // The shortcut again closes it.
            VK_I if m.ctrl && m.shift => {
                self.done = true;
                app.focus = Focus::Editor;
            }
            _ => return false,
        }
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
        true
    }
    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, lines: f32) {
        self.scroll = (self.scroll + lines * LH).clamp(0.0, self.max_scroll());
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        (id == OPEN).then(|| ("Edit Source".into(), "F4"))
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[test]
fn a_declaration_is_cut_out_with_its_block() {
    let py = "x = 1\n\n@api.model\ndef f(a,\n      b):\n    y = 1\n\n    return y\n\ndef g(): pass\n";
    let (first, l) = declaration(py, 3);
    assert_eq!((first, l.len(), l[5].as_str()), (2, 6, "    return y"));
    assert_eq!(declaration(py, 0).1, ["x = 1"]);
    let c = "class A\n{\n    void F()\n    {\n        G();\n    }\n    int n;\n}\n";
    assert_eq!(declaration(c, 2).1, ["void F()", "{", "    G();", "}"]);
    assert_eq!(declaration(c, 0).1.len(), 8);
}
