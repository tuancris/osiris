//! Mouse text selection in the Run, Debug and Git consoles.
//!
//! OpenIDEA renders run output in an xterm view where any span can be dragged over and copied with
//! Ctrl+C; double-click selects a word and triple-click a line. Positions are (line index, byte offset)
//! into the console's lines, so selecting never copies the output.

use std::sync::Arc;

use super::app::{App, Drag, Focus, Tool};
use super::gfx::{Font, R};
use crate::model::run::Stream;

/// Where the last painted console sits, so mouse positions can be mapped back to text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConsoleView {
    pub body: R,
    pub scroll: f32,
    pub dx: f32,
    pub lh: f32,
}

pub const PAD_X: f32 = 12.0;
pub const PAD_Y: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConsoleSel {
    /// Identity of the console the selection belongs to; switching tabs hides it.
    pub id: usize,
    pub anchor: (usize, usize),
    pub caret: (usize, usize),
}

impl ConsoleSel {
    pub fn range(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.caret { (self.anchor, self.caret) } else { (self.caret, self.anchor) }
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.caret
    }
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte span of the word (or run of other non-space characters) around `at`.
pub fn word_at(s: &str, at: usize) -> (usize, usize) {
    let at = floor_boundary(s, at);
    let Some(c) = s[at..].chars().next().or_else(|| s[..at].chars().next_back()) else { return (at, at) };
    let class = |x: char| if word_char(x) { 0 } else if x.is_whitespace() { 1 } else { 2 };
    let k = class(c);
    let start = s[..at].char_indices().rev().take_while(|(_, x)| class(*x) == k).last().map_or(at, |(i, _)| i);
    let end = s[at..].char_indices().find(|(_, x)| class(*x) != k).map_or(s.len(), |(i, _)| at + i);
    (start, end)
}

/// Text covered by `sel`, lines joined with CRLF like the editor's clipboard.
pub fn selected_text(lines: &[(Stream, String)], sel: &ConsoleSel) -> String {
    let ((l0, b0), (l1, b1)) = sel.range();
    let mut out = String::new();
    for i in l0..=l1.min(lines.len().saturating_sub(1)) {
        let Some((_, s)) = lines.get(i) else { break };
        let a = if i == l0 { floor_boundary(s, b0) } else { 0 };
        let b = if i == l1 { floor_boundary(s, b1) } else { s.len() };
        if i > l0 {
            out.push_str("\r\n");
        }
        if a < b {
            out.push_str(&s[a..b]);
        }
    }
    out
}

impl App {
    /// Identity of the console shown in the bottom tool window, without locking it: painting
    /// already holds that console's lock, and the mutex is not re-entrant.
    pub fn console_id(&self) -> Option<usize> {
        match self.bottom_tool {
            Some(Tool::Run) if let Some(o) = self.test_output() => Some(o.id),
            Some(Tool::Run) => Some(match self.past_runs.get(self.run_tab.wrapping_sub(1 + self.sessions.len())) {
                Some((_, l)) => Arc::as_ptr(l) as *const u8 as usize,
                None => Arc::as_ptr(&self.runner.console) as *const u8 as usize,
            }),
            Some(Tool::Debug) if self.debug_console => self.ide.dap.as_ref().map(|d| Arc::as_ptr(&d.console) as *const u8 as usize),
            Some(Tool::Terminal) => Some(Arc::as_ptr(&self.terminal.console) as *const u8 as usize),
            _ => self.service_log().map(|l| l.id()),
        }
    }

    /// Runs `f` on the console currently shown in the bottom tool window, with an identity for it.
    pub fn with_console<T>(&self, f: impl FnOnce(usize, &[(Stream, String)]) -> T) -> Option<T> {
        match self.bottom_tool {
            Some(Tool::Run) => {
                if let Some(o) = self.test_output() {
                    return Some(f(o.id, &o.lines));
                }
                if let Some((_, l)) = self.past_runs.get(self.run_tab.wrapping_sub(1 + self.sessions.len())) {
                    return Some(f(Arc::as_ptr(l) as *const u8 as usize, l));
                }
                let c = self.runner.console.clone();
                let g = c.lock();
                Some(f(Arc::as_ptr(&c) as *const u8 as usize, &g.lines))
            }
            Some(Tool::Debug) if self.debug_console => {
                let c = self.ide.dap.as_ref()?.console.clone();
                let g = c.lock();
                Some(f(Arc::as_ptr(&c) as *const u8 as usize, &g.lines))
            }
            Some(Tool::Terminal) => {
                let c = self.terminal.console.clone();
                let g = c.lock();
                Some(f(Arc::as_ptr(&c) as *const u8 as usize, &g.lines))
            }
            _ => {
                let log = self.service_log()?.clone();
                Some(match &log {
                    super::console_view::ServiceLog::Live(c) => f(log.id(), &c.lock().lines),
                    super::console_view::ServiceLog::Saved(l) => f(log.id(), l),
                })
            }
        }
    }

    /// Byte offset in `text` nearest to `rel` pixels from the line start.
    fn console_byte_at(&self, text: &str, rel: f32) -> usize {
        if rel <= 0.0 || text.is_empty() {
            return 0;
        }
        let idx: Vec<usize> = text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())).collect();
        let w = |k: usize| self.gfx.measure(&text[..idx[k]], Font::Code);
        let (mut lo, mut hi) = (0, idx.len() - 1);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if w(mid) < rel { lo = mid + 1 } else { hi = mid }
        }
        if lo > 0 && rel - w(lo - 1) < w(lo) - rel { idx[lo - 1] } else { idx[lo] }
    }

    fn console_pos(&self, x: f32, y: f32, lines: &[(Stream, String)]) -> Option<(usize, usize)> {
        let v = self.console_view?;
        if lines.is_empty() {
            return None;
        }
        let row = ((y - v.body.y - PAD_Y + v.scroll) / v.lh).floor();
        let rows = &self.con.rows;
        if !rows.is_empty() {
            // Soft wraps, the level filter or a folded command line: rows are parts of lines.
            let rel = x - (v.body.x + PAD_X - v.dx);
            let i = (row.max(0.0) as usize).min(rows.len() - 1);
            let r = rows[i];
            let text = lines.get(r.line)?.1.get(r.start..r.end)?;
            let past = row >= rows.len() as f32;
            return Some((r.line, r.start + if past { text.len() } else { self.console_byte_at(text, rel) }));
        }
        if row >= lines.len() as f32 {
            let last = lines.len() - 1;
            return Some((last, lines[last].1.len()));
        }
        let row = if row < 0.0 { 0 } else { row as usize };
        let rel = x - (v.body.x + PAD_X - v.dx);
        Some((row, self.console_byte_at(&lines[row].1, rel)))
    }

    /// Mouse press on console text: start, extend (Shift) or word/line select (double/triple click).
    pub fn console_press(&mut self, x: f32, y: f32, clicks: u32, shift: bool) {
        self.focus = Focus::Console;
        if let Some(f) = self.con.find.as_mut() { f.focused = false }
        let prev = self.console_sel;
        let r = self.with_console(|id, lines| {
            let p = self.console_pos(x, y, lines)?;
            Some(match clicks {
                2 => {
                    let (a, b) = word_at(&lines[p.0].1, p.1);
                    ConsoleSel { id, anchor: (p.0, a), caret: (p.0, b) }
                }
                n if n >= 3 => ConsoleSel { id, anchor: (p.0, 0), caret: (p.0, lines[p.0].1.len()) },
                _ => match prev {
                    Some(s) if shift && s.id == id => ConsoleSel { caret: p, ..s },
                    _ => ConsoleSel { id, anchor: p, caret: p },
                },
            })
        });
        self.console_sel = r.flatten();
        if clicks <= 1 && self.console_sel.is_some() {
            self.drag = Drag::ConsoleSelect;
        }
    }

    /// Drag over console text; past the top or bottom edge the console scrolls a line.
    pub fn console_drag(&mut self, x: f32, y: f32) {
        let Some(v) = self.console_view else { return };
        if y < v.body.y {
            self.console_scroll = (self.console_scroll - v.lh).max(0.0);
            self.console_follow = false;
        } else if y > v.body.b() {
            self.console_scroll += v.lh;
        }
        let v = ConsoleView { scroll: self.console_scroll, ..v };
        self.console_view = Some(v);
        let y = y.clamp(v.body.y, v.body.b() - 1.0);
        let Some(sel) = self.console_sel else { return };
        if let Some(Some(p)) = self.with_console(|id, lines| if id == sel.id { self.console_pos(x, y, lines) } else { None }) {
            self.console_sel = Some(ConsoleSel { caret: p, ..sel });
            // Reading earlier output while selecting must not be pulled back to the end.
            if !sel.is_empty() || p != sel.anchor {
                self.console_follow = false;
            }
        }
    }

    /// The selection in the visible console, if it has any text.
    pub fn console_selection_text(&self) -> Option<String> {
        let sel = self.console_sel.filter(|s| !s.is_empty())?;
        self.with_console(|id, lines| (id == sel.id).then(|| selected_text(lines, &sel))).flatten().filter(|s| !s.is_empty())
    }

    pub fn console_select_all(&mut self) {
        self.console_sel = self
            .with_console(|id, lines| {
                let last = lines.len().checked_sub(1)?;
                Some(ConsoleSel { id, anchor: (0, 0), caret: (last, lines[last].1.len()) })
            })
            .flatten();
    }

    pub(super) fn typing_into_run(&self) -> bool {
        self.bottom_tool == Some(Tool::Run) && self.run_tab == 0 && self.test_output().is_none() && self.runner.accepts_input()
    }

    /// A character typed into the Run console goes to the program's input line.
    pub fn console_char(&mut self, ch: char) -> bool {
        if !self.typing_into_run() {
            return false;
        }
        self.run_input.push(ch);
        self.console_follow = true;
        true
    }

    /// Keys while a console has focus: Enter sends the typed line to stdin, Ctrl+D sends EOF,
    /// Ctrl+V pastes into the input line, Ctrl+C / Ctrl+Insert copy, Ctrl+A selects all, Esc clears.
    pub fn key_console(&mut self, key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY, ctrl: bool) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_BACK, VK_C, VK_D, VK_ESCAPE, VK_INSERT, VK_RETURN, VK_V};
        if self.typing_into_run() {
            match key {
                VK_RETURN => {
                    let line = std::mem::take(&mut self.run_input);
                    // Echo like OpenIDEA's console: typed input stays visible in the output.
                    self.runner.echo(Stream::System, line.clone());
                    if !self.runner.write_line(&line) {
                        self.flash("The process no longer accepts input");
                    }
                    self.console_follow = true;
                    return true;
                }
                VK_BACK => {
                    if ctrl { self.run_input.clear() } else { self.run_input.pop(); }
                    return true;
                }
                VK_D if ctrl => {
                    self.runner.close_stdin();
                    self.run_input.clear();
                    self.flash("EOF sent to the process");
                    return true;
                }
                VK_V if ctrl => {
                    if let Some(t) = super::sys::clipboard_get(self.hwnd) {
                        // A multi-line paste sends every complete line, keeping the rest typed.
                        let t = t.replace("\r\n", "\n");
                        let mut parts: Vec<&str> = t.split('\n').collect();
                        let rest = parts.pop().unwrap_or_default().to_string();
                        for p in parts {
                            let line = std::mem::take(&mut self.run_input) + p;
                            self.runner.echo(Stream::System, line.clone());
                            self.runner.write_line(&line);
                        }
                        self.run_input.push_str(&rest);
                    }
                    return true;
                }
                _ => {}
            }
        }
        match key {
            VK_C | VK_INSERT if ctrl => match self.console_selection_text() {
                Some(t) => {
                    super::sys::clipboard_set(self.hwnd, &t);
                    true
                }
                None => false,
            },
            VK_A if ctrl => {
                self.console_select_all();
                true
            }
            VK_ESCAPE if self.console_sel.is_some() => {
                self.console_sel = None;
                true
            }
            _ => false,
        }
    }

    /// Selected byte range of line `i`, and whether the selection continues past its end.
    pub fn console_sel_bytes(&self, id: usize, i: usize, text: &str) -> Option<(usize, usize, bool)> {
        let sel = self.console_sel.filter(|s| s.id == id && !s.is_empty())?;
        let ((l0, b0), (l1, b1)) = sel.range();
        if i < l0 || i > l1 {
            return None;
        }
        let a = if i == l0 { floor_boundary(text, b0) } else { 0 };
        let b = if i == l1 { floor_boundary(text, b1) } else { text.len() };
        // The line break is part of the selection, as in the editor.
        Some((a, b.max(a), i < l1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(s: &[&str]) -> Vec<(Stream, String)> {
        s.iter().map(|x| (Stream::Out, x.to_string())).collect()
    }

    #[test]
    fn copies_partial_and_multiline_unicode() {
        let lines = l(&["File \"/srv/odoo/đơn_hàng.py\", line 12", "  raise UserError('Không hợp lệ')", "done"]);
        let s = ConsoleSel { id: 1, anchor: (0, 6), caret: (0, 6 + "/srv/odoo/đơn_hàng.py".len()) };
        assert_eq!(selected_text(&lines, &s), "/srv/odoo/đơn_hàng.py");
        // Reversed drag, across lines, ending inside a multibyte char rounds down to a boundary.
        let s = ConsoleSel { id: 1, anchor: (2, 2), caret: (1, 2) };
        assert_eq!(selected_text(&lines, &s), "raise UserError('Không hợp lệ')\r\ndo");
        let s = ConsoleSel { id: 1, anchor: (0, 16), caret: (0, 18) };
        assert_eq!(selected_text(&lines, &s), "đ");
        let s = ConsoleSel { id: 1, anchor: (0, 16), caret: (0, 17) };
        assert_eq!(selected_text(&lines, &s), "");
        // Out of range after Clear: no panic.
        let s = ConsoleSel { id: 1, anchor: (0, 0), caret: (9, 9) };
        assert_eq!(selected_text(&l(&[]), &s), "");
    }

    #[test]
    fn word_boundaries() {
        let s = "odoo.exceptions.UserError: Thiếu_dữ liệu";
        assert_eq!(&s[word_at(s, 1).0..word_at(s, 1).1], "odoo");
        let p = s.find("UserError").unwrap() + 3;
        assert_eq!(&s[word_at(s, p).0..word_at(s, p).1], "UserError");
        let p = s.find("Thiếu").unwrap() + 3;
        assert_eq!(&s[word_at(s, p).0..word_at(s, p).1], "Thiếu_dữ");
        assert_eq!(word_at("", 0), (0, 0));
        assert_eq!(word_at("abc", 3), (0, 3));
    }
}

/// Drag-select and copy in a real Run console, then type a line into a running Python program.
#[test]
fn select_copy_and_type_into_run_console() {
    use super::gfx::Gfx;
    use crate::model::run::Stream;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_C, VK_D, VK_RETURN};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;
    let tmp = tempfile::tempdir().unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("console"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        a.project = Some(tmp.path().into());
        a.bottom_tool = Some(Tool::Run);
        {
            let mut c = a.runner.console.lock();
            c.push(Stream::Out, "2026 \x1b[32mINFO\x1b[0m hrm odoo.modules.loading: Đã tải 120 module".into());
            c.push(Stream::Err, "odoo.exceptions.UserError: Thiếu dữ liệu".into());
        }
        a.paint();
        let v = a.console_view.unwrap();
        let y0 = v.body.y + PAD_Y + v.lh * 0.5;
        let x_of = |a: &App, line: &str, byte: usize| v.body.x + PAD_X + a.gfx.measure(&line[..byte], Font::Code);
        let l0 = "2026 INFO hrm odoo.modules.loading: Đã tải 120 module";
        // ANSI codes are gone from the text and kept as a colour run.
        assert_eq!(a.runner.console.lock().lines[0].1, l0);
        let (sa, sb) = (l0.find("Đã").unwrap(), l0.find(" 120").unwrap());
        a.on_mouse_down(x_of(&a, l0, sa) + 1., y0);
        assert_eq!(a.drag, Drag::ConsoleSelect);
        a.on_mouse_move(x_of(&a, l0, sb) + 1., y0);
        a.on_mouse_up(x_of(&a, l0, sb) + 1., y0);
        assert_eq!(a.focus, Focus::Console);
        assert_eq!(a.console_selection_text().as_deref(), Some("Đã tải"));
        assert!(a.key_console(VK_C, true));
        assert_eq!(super::sys::clipboard_get(h).as_deref(), Some("Đã tải"));
        a.paint();
        let menu = a.output_menu(false);
        assert!(menu[0].label == "Copy" && menu[0].enabled && matches!(&menu[0].action, super::menu::Action::CopyText(t) if t == "Đã tải"));
        // Double click selects a word on the second line; triple click the whole line.
        let l1 = "odoo.exceptions.UserError: Thiếu dữ liệu";
        let xw = x_of(&a, l1, l1.find("UserError").unwrap() + 2);
        let y1 = y0 + v.lh;
        a.console_press(xw, y1, 2, false);
        assert_eq!(a.console_selection_text().as_deref(), Some("UserError"));
        a.console_press(xw, y1, 3, false);
        assert_eq!(a.console_selection_text().as_deref(), Some(l1));
        // Drag from the first line past the bottom: both lines, CRLF joined.
        a.console_press(v.body.x + PAD_X, y0, 1, false);
        a.on_mouse_move(v.body.r() - 20., v.body.b() + 40.);
        a.on_mouse_up(v.body.r() - 20., v.body.b() + 40.);
        assert_eq!(a.console_selection_text().unwrap(), format!("{l0}\r\n{l1}"));
        a.output_command("output.clear");
        assert!(a.console_sel.is_none());

        // stdin: the program echoes what is typed, reversed.
        let script = tmp.path().join("ask.py");
        std::fs::write(&script, "import sys\nname = input()\nprint('xin chào ' + name[::-1], flush=True)\nprint('eof' if sys.stdin.read() == '' else 'more', flush=True)\n").unwrap();
        a.runner.start_opts("ask".into(), "python".into(), vec![script.to_string_lossy().into_owned()], tmp.path(), &[], true, std::sync::Arc::new(|| {}));
        let t0 = std::time::Instant::now();
        while !a.runner.accepts_input() && t0.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(a.runner.accepts_input());
        a.paint();
        assert!(a.hit_rect(super::app::Hit::ConsoleInput).w > 0.);
        a.focus = Focus::Console;
        for ch in "maN".chars() {
            assert!(a.console_char(ch));
        }
        assert_eq!(a.run_input, "maN");
        assert!(a.key_console(VK_RETURN, false));
        assert!(a.run_input.is_empty());
        assert!(a.key_console(VK_D, true));
        let t0 = std::time::Instant::now();
        let done = |a: &App| a.runner.console.lock().lines.iter().any(|(_, l)| l == "eof");
        while !done(&a) && t0.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let lines: Vec<String> = a.runner.console.lock().lines.iter().map(|(_, l)| l.clone()).collect();
        assert!(lines.contains(&"maN".to_string()), "{lines:?}");
        assert!(lines.contains(&"xin chào Nam".to_string()), "{lines:?}");
        assert!(done(&a), "{lines:?}");
        a.runner.stop();
        drop(a);
        let _ = DestroyWindow(h);
    }
}


impl App {
    /// Up / Down the Stack Trace (IDEA's Previous / Next Occurrence in a console): selects the
    /// next `file:line` reference above or below the current one, scrolls to it and opens it.
    pub fn console_step_link(&mut self, down: bool) {
        let root = self.project.clone();
        let from = self.console_sel.map(|s| s.range().0.0);
        let found = self.with_console(|id, lines| {
            let at = |i: usize| crate::model::nav::links::find(&lines[i].1, root.as_deref()).map(|l| (id, i, l));
            if down {
                let start = from.map_or(0, |l| l + 1);
                (start..lines.len()).find_map(at)
            } else {
                let start = from.unwrap_or(lines.len());
                (0..start.min(lines.len())).rev().find_map(at)
            }
        }).flatten();
        let Some((id, line, link)) = found else {
            self.flash(if down { "No next stack trace line" } else { "No previous stack trace line" });
            return;
        };
        self.console_sel = Some(ConsoleSel { id, anchor: (line, link.start), caret: (line, link.end) });
        self.console_reveal(line, link.start);
        let focus = self.focus;
        self.goto(&link.path, link.line, 0);
        self.ensure_caret_visible();
        self.focus = focus;
    }
}
