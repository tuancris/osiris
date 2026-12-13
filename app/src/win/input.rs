//! Keyboard and mouse: IDEA's default Windows keymap for the parts that exist.

use super::app::{App, Drag, Focus, Hit, Tool};
use super::gfx::wide;
use super::paint::TITLE_H;
use super::sys;
use crate::model::editor::EditKind;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

pub fn mods() -> Mods {
    unsafe {
        Mods {
            ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
            shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
            alt: GetKeyState(VK_MENU.0 as i32) < 0,
        }
    }
}

pub enum Command {
    OpenProject,
    OpenFile,
    MainMenu,
    Repaint,
    None,
}

impl App {
    pub fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // Topmost first: the popup, then widgets painted later.
        if self.popup.is_some() {
            return self.hits.iter().rev().find(|(r, h)| r.contains(x, y) && matches!(h, Hit::PopupRow(_) | Hit::PopupInput | Hit::Popup)).map(|(_, h)| *h);
        }
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    /// Caret position for a point in the editor.
    fn pos_at(&self, x: f32, y: f32) -> Option<usize> {
        let d = &self.doc()?.doc;
        let body = self.editor_rect;
        let line_h = self.gfx.line_h;
        let line = ((y - body.y) / line_h + d.scroll_line).floor().max(0.0) as usize;
        let line = line.min(d.line_count().saturating_sub(1));
        let text = d.line_text(line);
        let layout = self.gfx.layout(&wide(&text), super::gfx::Font::Code, line_h)?;
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = layout.HitTestPoint(x - self.text_x + d.scroll_x, line_h / 2.0, &mut trailing, &mut inside, &mut m);
        }
        let pos16 = m.textPosition + if trailing.as_bool() { m.length } else { 0 };
        let mut col = 0;
        let mut acc = 0u32;
        for c in text.chars() {
            if acc >= pos16 {
                break;
            }
            acc += c.len_utf16() as u32;
            col += 1;
        }
        Some(d.pos(line, col))
    }

    pub fn ensure_caret_visible(&mut self) {
        let body = self.editor_rect;
        let line_h = self.gfx.line_h;
        let char_w = self.gfx.char_w;
        let text_x = self.text_x;
        let Some(od) = self.doc_mut() else { return };
        let d = &mut od.doc;
        let (line, col) = d.line_col(d.caret);
        let view = (body.h / line_h).max(1.0);
        let l = line as f32;
        if l < d.scroll_line {
            d.scroll_line = l;
        } else if l + 1.0 > d.scroll_line + view {
            d.scroll_line = l + 1.0 - view;
        }
        // Horizontal: approximate with the monospace cell (exact for ASCII).
        let text = d.line_text(line);
        let cols: usize = text.chars().take(col).map(|c| if c == '\t' { 4 } else { 1 }).sum();
        let cx = cols as f32 * char_w;
        let width = (body.r() - text_x - 16.0).max(char_w);
        if cx < d.scroll_x {
            d.scroll_x = (cx - char_w * 4.0).max(0.0);
        } else if cx > d.scroll_x + width {
            d.scroll_x = cx - width + char_w * 4.0;
        }
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.mouse = (x, y);
        match self.drag {
            Drag::Select => {
                if let Some(p) = self.pos_at(x, y)
                    && let Some(od) = self.doc_mut()
                {
                    od.doc.caret = p;
                }
                if y < self.editor_rect.y || y > self.editor_rect.b() {
                    self.ensure_caret_visible();
                }
                return true;
            }
            Drag::SplitProject { x0, w0 } => {
                self.project_w = (w0 + x - x0).max(120.0);
                return true;
            }
            Drag::SplitBottom { y0, h0 } => {
                self.bottom_h = (h0 - (y - y0)).max(90.0);
                return true;
            }
            Drag::VThumb { y0, s0 } => {
                let body = self.editor_rect;
                let lines = self.doc().map(|d| d.doc.line_count()).unwrap_or(1) as f32;
                let view = body.h / self.gfx.line_h;
                let content = lines + view - 1.0;
                let per_px = content / body.h;
                if let Some(od) = self.doc_mut() {
                    od.doc.scroll_line = (s0 + (y - y0) * per_px).clamp(0.0, (lines - 1.0).max(0.0));
                }
                return true;
            }
            Drag::None => {}
        }
        let h = self.hit_at(x, y);
        let header_hover_changed = true; // header buttons fade with the pointer
        if h != self.hover || header_hover_changed {
            self.hover = h;
            return true;
        }
        false
    }

    /// Returns a command the window must run outside the borrow (dialogs, menus).
    pub fn on_mouse_down(&mut self, x: f32, y: f32) -> Command {
        let now = Instant::now();
        let (t, lx, ly, n) = self.last_click;
        let clicks = if now.duration_since(t).as_millis() < 450 && (x - lx).abs() < 4.0 && (y - ly).abs() < 4.0 { n + 1 } else { 1 };
        self.last_click = (now, x, y, clicks);
        let h = self.hit_at(x, y);
        self.pressed = h;
        if self.popup.is_some() && !matches!(h, Some(Hit::PopupRow(_) | Hit::PopupInput | Hit::Popup)) {
            self.popup = None;
            self.focus = Focus::Editor;
        }
        match h {
            Some(Hit::TreeRow(i)) => {
                self.focus = Focus::Tree;
                self.tree_sel = i;
                let row_depth = self.rows[i].depth;
                let chevron_x = self.layout().left.map(|r| r.x + 12.0 + row_depth as f32 * 18.0).unwrap_or(0.0);
                let on_chevron = x >= chevron_x && x < chevron_x + 16.0;
                if clicks == 2 || (on_chevron && self.rows[i].is_dir) {
                    self.toggle_row(i);
                }
            }
            Some(Hit::TreeArea) => self.focus = Focus::Tree,
            Some(Hit::DebugVar(i)) => {
                if let Some(k) = self.ide.var_keys.get(i).cloned() {
                    self.debug_cmd(|d| d.toggle(&k));
                }
            }
            Some(Hit::DebugFrame(i)) => {
                let target = self.ide.dap.as_mut().and_then(|d| d.select_frame(i));
                if let Some((Some(p), line)) = target {
                    self.goto(&p, line, 0);
                }
            }
            Some(Hit::Problem(i)) => {
                if let Some((p, l, c)) = self.ide.problem_list.get(i).cloned() {
                    self.goto(&p, l, c);
                }
            }
            Some(Hit::EditorText) => {
                self.focus = Focus::Editor;
                self.ide.comp = None;
                self.ide.hover = None;
                if x < self.text_x - 4.0 && x > self.text_x - 26.0 {
                    if let Some(p) = self.pos_at(self.text_x, y) {
                        let line = self.doc().map(|d| d.doc.rope.char_to_line(p)).unwrap_or(0);
                        self.toggle_breakpoint_at(line);
                    }
                    return Command::Repaint;
                }
                if clicks == 1 && mods().ctrl && let Some(p) = self.pos_at(x, y) {
                    if let Some(od) = self.doc_mut() {
                        od.doc.caret = p;
                        od.doc.anchor = p;
                    }
                    self.goto_definition();
                    return Command::Repaint;
                }
                if let Some(p) = self.pos_at(x, y) {
                    let shift = mods().shift;
                    if let Some(od) = self.doc_mut() {
                        match clicks {
                            2 => od.doc.select_word_at(p),
                            3 => {
                                let line = od.doc.rope.char_to_line(p);
                                od.doc.select_line_at(line);
                            }
                            _ => {
                                od.doc.caret = p;
                                if !shift {
                                    od.doc.anchor = p;
                                }
                                od.doc.goal_col = None;
                            }
                        }
                    }
                    self.drag = if clicks == 1 { Drag::Select } else { Drag::None };
                    self.caret_on = true;
                }
            }
            Some(Hit::EditorVScroll) => {
                let s0 = self.doc().map(|d| d.doc.scroll_line).unwrap_or(0.0);
                self.drag = Drag::VThumb { y0: y, s0 };
            }
            Some(Hit::SplitProject) => self.drag = Drag::SplitProject { x0: x, w0: self.project_w },
            Some(Hit::SplitBottom) => self.drag = Drag::SplitBottom { y0: y, h0: self.bottom_h },
            Some(Hit::Tab(i)) => {
                self.active = i;
                self.focus = Focus::Editor;
            }
            Some(Hit::ConsoleInput) => self.focus = Focus::Console,
            Some(Hit::Console) => self.focus = Focus::Console,
            Some(Hit::PopupRow(i)) => {
                if let Some(p) = self.popup.as_mut() {
                    p.selected = i;
                }
                if clicks >= 1 {
                    self.accept_popup();
                }
            }
            Some(Hit::FindBar) => self.focus = Focus::Find,
            _ => {}
        }
        Command::Repaint
    }

    pub fn on_mouse_up(&mut self, x: f32, y: f32) -> Command {
        let was = self.pressed.take();
        self.drag = Drag::None;
        let h = self.hit_at(x, y);
        if was != h {
            return Command::Repaint;
        }
        match h {
            Some(Hit::MainMenu) => return Command::MainMenu,
            Some(Hit::ProjectWidget) | Some(Hit::WelcomeOpen) => return Command::OpenProject,
            Some(Hit::Run) => self.run_current(),
            Some(Hit::Debug) => {
                self.debug_current();
            }
            Some(Hit::Stop) | Some(Hit::BottomStop) => self.stop_all(),
            Some(Hit::BottomRerun) => self.run_current(),
            Some(Hit::Search) => self.open_popup(),
            Some(Hit::Settings) => self.toggle_theme(),
            Some(Hit::Stripe(t)) => self.toggle_tool(t),
            Some(Hit::PanelHide(t)) => self.hide_tool(t),
            Some(Hit::ProjLocate) => self.locate_active(),
            Some(Hit::ProjExpand) => self.expand_one_level(),
            Some(Hit::ProjCollapse) => self.collapse_all(),
            Some(Hit::TabClose(i)) => self.close_tab(i),
            Some(Hit::FindClose) => {
                self.find = None;
                self.focus = Focus::Editor;
            }
            Some(Hit::StatusSep) => {
                if let Some(od) = self.doc_mut() {
                    od.doc.crlf = !od.doc.crlf;
                    od.doc.version += 1;
                }
            }
            Some(Hit::RunConfig) => self.run_current(),
            Some(Hit::Branch) => self.flash("Git branches are not available in the native build yet"),
            _ => {}
        }
        Command::Repaint
    }

    pub fn on_wheel(&mut self, x: f32, y: f32, delta: f32, horizontal: bool) {
        let lines = -delta / 120.0 * 3.0;
        let lay = self.layout();
        if self.popup.is_some() {
            if let Some(p) = self.popup.as_mut() {
                let max = p.results.len().saturating_sub(14);
                p.scroll = ((p.scroll as f32 + lines).max(0.0) as usize).min(max);
            }
            return;
        }
        if lay.left.is_some_and(|r| r.contains(x, y)) {
            self.tree_scroll = (self.tree_scroll + lines * 24.0).max(0.0);
        } else if lay.bottom.is_some_and(|r| r.contains(x, y)) {
            self.console_scroll = (self.console_scroll + lines * 20.0).max(0.0);
            self.console_follow = false;
        } else if self.editor_rect.contains(x, y) || lay.editor.contains(x, y) {
            let shift = mods().shift;
            let char_w = self.gfx.char_w;
            if let Some(od) = self.doc_mut() {
                if horizontal || shift {
                    od.doc.scroll_x = (od.doc.scroll_x + lines * char_w * 3.0 * if horizontal { -1.0 } else { 1.0 }).max(0.0);
                } else {
                    let max = (od.doc.line_count() as f32 - 1.0).max(0.0);
                    od.doc.scroll_line = (od.doc.scroll_line + lines).clamp(0.0, max);
                }
            }
        }
    }

    pub fn toggle_tool(&mut self, t: Tool) {
        if t.is_bottom() {
            if self.bottom_tool == Some(t) {
                self.bottom_tool = None;
                if self.focus == Focus::Console {
                    self.focus = Focus::Editor;
                }
            } else {
                self.bottom_tool = Some(t);
                if t == Tool::Terminal {
                    self.focus = Focus::Console;
                }
            }
        } else if t == Tool::Notifications {
            self.flash("No notifications");
        } else if self.left_tool == Some(t) {
            self.left_tool = None;
            if self.focus == Focus::Tree {
                self.focus = Focus::Editor;
            }
        } else {
            self.left_tool = Some(t);
            if t == Tool::Project {
                self.focus = Focus::Tree;
            }
        }
    }

    fn hide_tool(&mut self, t: Tool) {
        if t.is_bottom() {
            self.bottom_tool = None;
        } else {
            self.left_tool = None;
        }
        self.focus = Focus::Editor;
    }

    pub fn toggle_theme(&mut self) {
        let dark = !self.theme.dark;
        self.theme = if dark { crate::theme::Theme::DARK } else { crate::theme::Theme::LIGHT };
        crate::state::set("theme", if dark { "dark" } else { "light" });
        super::set_dark_frame(self.hwnd, dark);
    }

    // ------------------------------------------------------------- keyboard

    /// WM_KEYDOWN. Returns a command, and whether the key was consumed.
    pub fn on_key(&mut self, vk: u16) -> (Command, bool) {
        let m = mods();
        let key = VIRTUAL_KEY(vk);
        self.caret_on = true;
        // Double Shift: Search Everywhere.
        if key == VK_SHIFT {
            let now = Instant::now();
            if self.last_shift.is_some_and(|t| now.duration_since(t).as_millis() < 400) {
                self.last_shift = None;
                if self.popup.is_none() {
                    self.open_popup();
                }
                return (Command::Repaint, true);
            }
            self.last_shift = Some(now);
            return (Command::None, false);
        }
        self.last_shift = None;

        // Global shortcuts.
        match (m.ctrl, m.shift, m.alt, key) {
            (true, true, false, VK_O) => return (Command::OpenProject, true),
            (true, false, false, VK_O) => return (Command::OpenFile, true),
            (true, true, false, VK_N) | (true, false, false, VK_E) => {
                self.open_popup();
                return (Command::Repaint, true);
            }
            (true, false, false, VK_S) => {
                self.save_all();
                self.flash("All files are saved");
                return (Command::Repaint, true);
            }
            (false, true, false, VK_F10) => {
                self.run_current();
                return (Command::Repaint, true);
            }
            (true, false, false, VK_F2) => {
                self.stop_all();
                return (Command::Repaint, true);
            }
            (false, true, false, VK_F9) => {
                self.debug_current();
                return (Command::Repaint, true);
            }
            (true, false, false, VK_F8) => {
                self.toggle_breakpoint();
                return (Command::Repaint, true);
            }
            (false, false, false, VK_F8) if self.ide.dap.is_some() => {
                self.debug_cmd(|d| d.step_over());
                return (Command::Repaint, true);
            }
            (false, false, false, VK_F7) if self.ide.dap.is_some() => {
                self.debug_cmd(|d| d.step_into());
                return (Command::Repaint, true);
            }
            (false, true, false, VK_F8) if self.ide.dap.is_some() => {
                self.debug_cmd(|d| d.step_out());
                return (Command::Repaint, true);
            }
            (false, false, false, VK_F9) if self.ide.dap.is_some() => {
                self.debug_cmd(|d| d.resume());
                return (Command::Repaint, true);
            }
            (false, false, true, VK_5) => {
                self.toggle_tool(Tool::Debug);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_6) => {
                self.toggle_tool(Tool::Problems);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_9) => {
                self.git_refresh(); self.toggle_tool(Tool::Git);
                return (Command::Repaint, true);
            }
            (true, false, false, VK_K) => {
                self.open_commit();
                return (Command::Repaint, true);
            }
            (true, true, false, VK_K) => {
                self.git_stream(&["push"]);
                return (Command::Repaint, true);
            }
            (true, false, false, VK_T) => {
                self.git_stream(&["pull", "--rebase"]);
                return (Command::Repaint, true);
            }
            (true, false, false, VK_B) | (false, false, false, VK_F12) if self.focus == Focus::Editor => {
                self.goto_definition();
                return (Command::Repaint, true);
            }
            (false, false, true, VK_F7) if self.focus == Focus::Editor => {
                self.find_usages();
                return (Command::Repaint, true);
            }
            (true, false, false, VK_Q) if self.focus == Focus::Editor => {
                self.quick_doc();
                return (Command::Repaint, true);
            }
            (true, false, false, VK_SPACE) if self.focus == Focus::Editor => {
                self.request_completion(None);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_1) => {
                self.toggle_tool(Tool::Project);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_4) => {
                self.toggle_tool(Tool::Run);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_F12) => {
                self.toggle_tool(Tool::Terminal);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_F1) => {
                self.locate_active();
                return (Command::Repaint, true);
            }
            (true, false, false, VK_F4) => {
                self.close_tab(self.active);
                return (Command::Repaint, true);
            }
            (true, _, false, VK_TAB) => {
                if !self.docs.is_empty() {
                    let n = self.docs.len();
                    self.active = if m.shift { (self.active + n - 1) % n } else { (self.active + 1) % n };
                    self.focus = Focus::Editor;
                }
                return (Command::Repaint, true);
            }
            (false, true, true, VK_LEFT) | (true, false, true, VK_LEFT) => {
                if !self.docs.is_empty() {
                    self.active = self.active.saturating_sub(1);
                }
                return (Command::Repaint, true);
            }
            (false, true, true, VK_RIGHT) | (true, false, true, VK_RIGHT) => {
                if self.active + 1 < self.docs.len() {
                    self.active += 1;
                }
                return (Command::Repaint, true);
            }
            (false, false, false, VK_ESCAPE) if self.focus != Focus::Popup && self.focus != Focus::Find => {
                if self.find.is_some() {
                    self.find = None;
                } else if !self.docs.is_empty() {
                    self.focus = Focus::Editor;
                }
                return (Command::Repaint, true);
            }
            _ => {}
        }

        if self.focus == Focus::Editor && self.ide.comp.is_some() && !m.ctrl && !m.alt {
            let n = self.ide.comp.as_ref().map(|c| c.shown.len()).unwrap_or(0).max(1);
            match key {
                VK_UP | VK_DOWN => {
                    if let Some(c) = self.ide.comp.as_mut() {
                        c.sel = if key == VK_DOWN { (c.sel + 1) % n } else { (c.sel + n - 1) % n };
                    }
                    return (Command::Repaint, true);
                }
                VK_RETURN | VK_TAB => {
                    self.accept_completion();
                    return (Command::Repaint, true);
                }
                VK_ESCAPE => {
                    self.ide.comp = None;
                    return (Command::Repaint, true);
                }
                VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => self.ide.comp = None,
                _ => {}
            }
        }
        if key == VK_ESCAPE {
            self.ide.hover = None;
        }
        let consumed = match self.focus {
            Focus::Popup => self.key_popup(key),
            Focus::Find => self.key_find(key, &m),
            Focus::Tree => self.key_tree(key, &m),
            Focus::Console => self.key_console(key),
            Focus::Editor => {
                let v = self.doc().map(|d| d.doc.version);
                let r = self.key_editor(key, &m);
                if self.doc().map(|d| d.doc.version) != v {
                    if key == VK_BACK && self.ide.comp.is_some() {
                        self.refilter_completion();
                    } else {
                        self.ide.comp = None;
                    }
                    self.after_edit();
                }
                r
            }
        };
        (Command::Repaint, consumed)
    }

    fn key_popup(&mut self, key: VIRTUAL_KEY) -> bool {
        let Some(p) = self.popup.as_mut() else { return false };
        match key {
            VK_ESCAPE => {
                self.popup = None;
                self.focus = if self.docs.is_empty() { Focus::Tree } else { Focus::Editor };
            }
            VK_RETURN => self.accept_popup(),
            VK_DOWN => {
                if p.selected + 1 < p.results.len() {
                    p.selected += 1;
                }
                if p.selected >= p.scroll + 14 {
                    p.scroll = p.selected + 1 - 14;
                }
            }
            VK_UP => {
                p.selected = p.selected.saturating_sub(1);
                if p.selected < p.scroll {
                    p.scroll = p.selected;
                }
            }
            VK_BACK => {
                p.query.pop();
                self.filter_popup();
            }
            _ => return false,
        }
        true
    }

    fn key_find(&mut self, key: VIRTUAL_KEY, m: &Mods) -> bool {
        match key {
            VK_ESCAPE => {
                self.find = None;
                self.focus = Focus::Editor;
            }
            VK_RETURN | VK_F3 => {
                let q = self.find.clone().unwrap_or_default();
                let fwd = !m.shift;
                if let Some(od) = self.doc_mut() {
                    od.doc.find(&q, fwd);
                }
                self.ensure_caret_visible();
            }
            VK_BACK => {
                if let Some(f) = self.find.as_mut() {
                    f.pop();
                }
            }
            _ => return false,
        }
        true
    }

    fn key_tree(&mut self, key: VIRTUAL_KEY, m: &Mods) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let n = self.rows.len();
        match key {
            VK_DOWN => self.tree_sel = (self.tree_sel + 1).min(n - 1),
            VK_UP => self.tree_sel = self.tree_sel.saturating_sub(1),
            VK_HOME => self.tree_sel = 0,
            VK_END => self.tree_sel = n - 1,
            VK_NEXT => self.tree_sel = (self.tree_sel + 20).min(n - 1),
            VK_PRIOR => self.tree_sel = self.tree_sel.saturating_sub(20),
            VK_RIGHT => {
                let r = &self.rows[self.tree_sel];
                if r.is_dir && !r.expanded {
                    self.set_expanded(self.tree_sel, true);
                } else if r.is_dir && self.tree_sel + 1 < n {
                    self.tree_sel += 1;
                }
            }
            VK_LEFT => {
                let r = &self.rows[self.tree_sel];
                if r.is_dir && r.expanded {
                    self.set_expanded(self.tree_sel, false);
                } else {
                    let depth = r.depth;
                    if let Some(parent) = (0..self.tree_sel).rev().find(|&i| self.rows[i].depth + 1 == depth) {
                        self.tree_sel = parent;
                    }
                }
            }
            VK_RETURN | VK_F4 => {
                let r = &self.rows[self.tree_sel];
                if r.is_dir {
                    self.toggle_row(self.tree_sel);
                } else {
                    let p = r.path.clone();
                    self.open_file(&p);
                }
            }
            VK_F5 if !m.ctrl => {
                if let Some(t) = self.tree.as_mut() {
                    t.refresh();
                }
                self.refresh_rows();
            }
            _ => return false,
        }
        self.scroll_tree_to_sel();
        true
    }

    fn key_console(&mut self, key: VIRTUAL_KEY) -> bool {
        if self.bottom_tool == Some(Tool::Git) {
            match key {
                VK_RETURN if mods().ctrl => self.git_commit(),
                VK_RETURN => self.ide.commit_msg.push('\n'),
                VK_BACK => {
                    self.ide.commit_msg.pop();
                }
                VK_F5 => self.git_refresh(),
                VK_ESCAPE => self.focus = Focus::Editor,
                _ => return false,
            }
            return true;
        }
        if self.bottom_tool != Some(Tool::Terminal) {
            return false;
        }
        match key {
            VK_RETURN => self.run_terminal_line(),
            VK_BACK => {
                self.term_input.pop();
            }
            VK_UP => {
                if let Some(last) = self.term_history.last() {
                    self.term_input = last.clone();
                }
            }
            VK_ESCAPE => self.focus = Focus::Editor,
            _ => return false,
        }
        true
    }

    fn key_editor(&mut self, key: VIRTUAL_KEY, m: &Mods) -> bool {
        let hwnd = self.hwnd;
        let page = (self.editor_rect.h / self.gfx.line_h).max(1.0) as isize;
        let Some(od) = self.docs.get_mut(self.active) else { return false };
        let d = &mut od.doc;
        let (c, s, a) = (m.ctrl, m.shift, m.alt);
        match key {
            VK_LEFT if c => d.move_word(false, s),
            VK_RIGHT if c => d.move_word(true, s),
            VK_LEFT => d.move_horizontal(-1, s),
            VK_RIGHT => d.move_horizontal(1, s),
            VK_UP if c && !s => d.scroll_line = (d.scroll_line - 1.0).max(0.0),
            VK_DOWN if c && !s => d.scroll_line += 1.0,
            VK_UP if s && a => d.move_lines(false),
            VK_DOWN if s && a => d.move_lines(true),
            VK_UP if c && s => d.move_lines(false),
            VK_DOWN if c && s => d.move_lines(true),
            VK_UP => d.move_vertical(-1, s),
            VK_DOWN => d.move_vertical(1, s),
            VK_PRIOR => {
                d.move_vertical(-page, s);
                d.scroll_line = (d.scroll_line - page as f32).max(0.0);
            }
            VK_NEXT => {
                d.move_vertical(page, s);
                d.scroll_line += page as f32;
            }
            VK_HOME if c => d.doc_start(s),
            VK_END if c => d.doc_end(s),
            VK_HOME => d.home(s),
            VK_END => d.end(s),
            VK_BACK if c => d.delete_word_left(),
            VK_DELETE if c => d.delete_word_right(),
            VK_BACK => d.backspace(),
            VK_DELETE if s => {
                let t = d.selected_text();
                if !t.is_empty() {
                    sys::clipboard_set(hwnd, &t);
                    d.insert("", EditKind::Other);
                }
            }
            VK_DELETE => d.delete(),
            VK_RETURN if s => {
                d.end(false);
                d.newline();
            }
            VK_RETURN => d.newline(),
            VK_TAB if s => d.unindent(),
            VK_TAB => d.indent_or_tab(),
            VK_A if c => d.select_all(),
            VK_C | VK_INSERT if c => {
                let t = if d.has_selection() {
                    d.selected_text()
                } else {
                    let line = d.line_col(d.caret).0;
                    format!("{}\n", d.line_text(line))
                };
                sys::clipboard_set(hwnd, &t);
            }
            VK_X if c => {
                if d.has_selection() {
                    sys::clipboard_set(hwnd, &d.selected_text());
                    d.insert("", EditKind::Other);
                } else {
                    let line = d.line_col(d.caret).0;
                    sys::clipboard_set(hwnd, &format!("{}\n", d.line_text(line)));
                    d.delete_line();
                }
            }
            VK_V if c => {
                if let Some(t) = sys::clipboard_get(hwnd) {
                    d.insert(&t, EditKind::Other);
                }
            }
            VK_Z if c && s => d.redo(),
            VK_Z if c => d.undo(),
            VK_Y if c => d.delete_line(),
            VK_D if c => d.duplicate(),
            VK_OEM_2 if c => {
                let prefix = od.comment.clone();
                od.doc.toggle_comment(&prefix);
            }
            VK_F if c => {
                let sel = d.selected_text();
                let q = if !sel.is_empty() && !sel.contains('\n') { sel } else { self.find.clone().unwrap_or_default() };
                self.find = Some(q);
                self.focus = Focus::Find;
                return true;
            }
            VK_F3 => {
                let q = self.find.clone().unwrap_or_default();
                d.find(&q, !s);
            }
            VK_W if c => {
                let (a0, b0) = d.selection();
                if a0 == b0 {
                    d.select_word_at(d.caret);
                } else {
                    let line = d.rope.char_to_line(a0);
                    d.select_line_at(line);
                }
            }
            VK_G if c => return false,
            _ => return false,
        }
        self.ensure_caret_visible();
        true
    }

    /// WM_CHAR: printable text for the focused field.
    pub fn on_char(&mut self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        let m = mods();
        if m.ctrl && !m.alt {
            return false;
        }
        match self.focus {
            Focus::Popup => {
                if let Some(p) = self.popup.as_mut() {
                    p.query.push(ch);
                }
                self.filter_popup();
            }
            Focus::Find => {
                if let Some(f) = self.find.as_mut() {
                    f.push(ch);
                }
                let q = self.find.clone().unwrap_or_default();
                if let Some(od) = self.doc_mut() {
                    let a = od.doc.selection().0;
                    od.doc.caret = a;
                    od.doc.anchor = a;
                    od.doc.find(&q, true);
                }
                self.ensure_caret_visible();
            }
            Focus::Console => {
                if self.bottom_tool == Some(Tool::Terminal) {
                    self.term_input.push(ch);
                } else if self.bottom_tool == Some(Tool::Git) {
                    self.ide.commit_msg.push(ch);
                }
            }
            Focus::Tree => {
                // Speed search: jump to the next row starting with the typed letter.
                let lc = ch.to_lowercase().next().unwrap_or(ch);
                let n = self.rows.len();
                for k in 1..=n {
                    let i = (self.tree_sel + k) % n;
                    if self.rows[i].name.to_lowercase().starts_with(lc) {
                        self.tree_sel = i;
                        self.scroll_tree_to_sel();
                        break;
                    }
                }
            }
            Focus::Editor => {
                let Some(od) = self.doc_mut() else { return false };
                od.doc.type_char(ch);
                self.ensure_caret_visible();
                self.on_typed(ch);
            }
        }
        self.caret_on = true;
        true
    }

    pub fn is_caption(&self, x: f32, y: f32) -> bool {
        y < TITLE_H && matches!(self.hit_at(x, y), Some(Hit::Caption) | None)
    }
}
