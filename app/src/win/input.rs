//! Keyboard and mouse: IDEA's default Windows keymap for the parts that exist.

use super::app::{Anchor, App, Drag, Focus, Hit, Tool};
use super::menu::Action;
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
    Action(Action),
    Repaint,
    None,
}

impl App {
    pub fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // Topmost first: menus, the dialog, the popup, then widgets painted later.
        if self.menu.is_some() {
            return self.hits.iter().rev().find(|(r, h)| r.contains(x, y) && matches!(h, Hit::MenuItem(..) | Hit::MenuArea(_) | Hit::MenuTitle(_))).map(|(_, h)| *h);
        }
        if self.dialog.is_some() {
            return self.hits.iter().rev().find(|(r, h)| r.contains(x, y) && matches!(h, Hit::Dialog(_) | Hit::DialogClose | Hit::DialogArea | Hit::DialogFrame(_))).map(|(_, h)| *h);
        }
        if self.popup.is_some() {
            return self.hits.iter().rev().find(|(r, h)| r.contains(x, y) && matches!(h, Hit::SearchTab(_) | Hit::SearchOpt(_) | Hit::PopupRow(_) | Hit::PopupInput | Hit::Popup)).map(|(_, h)| *h);
        }
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    /// Caret position for a point in the editor.
    pub(super) fn pos_at(&self, x: f32, y: f32) -> Option<usize> {
        let d = &self.doc()?.doc;
        let body = self.editor_rect;
        if body.w <= 0. || body.h <= 0. { return None; }
        let line_h = self.gfx.line_h;
        let line = ((y - body.y) / line_h + d.scroll_line).floor().max(0.0) as usize;
        let wrap=d.path.as_deref().is_some_and(super::actions::gaps::soft_wrap);
        let (line,start,end)=if wrap{super::actions::gaps::wrap_row(line.saturating_sub(d.scroll_line as usize))?}else{(d.row_to_line(line),0,usize::MAX)};
        if line>=d.line_count(){return None}
        let text = d.line_text(line);
        let text=if wrap{text.chars().skip(start).take(end-start).collect::<String>()}else{text};
        let layout = self.gfx.layout(&wide(&text), super::gfx::Font::Code, line_h)?;
        super::inlays::space(&self.gfx, &layout, &text, &super::inlays::line(d, line, start, end));
        let cols = ((body.r() - self.text_x - 14.) / self.gfx.char_w) as usize;
        let dx = if wrap { if start > 0 { -(super::actions::gaps::wrap_indent(&d.line_text(line), cols) as f32) * self.gfx.char_w } else { 0. } } else { d.scroll_x };
        let col = col_at(&layout, &text, x - self.text_x + dx);
        Some(d.pos(line, start+col))
    }

    pub fn ensure_caret_visible(&mut self) {
        let body = self.editor_rect;
        // The first result can open before the first editor paint.
        if body.w <= 0. || body.h <= 0. { return; }
        let line_h = self.gfx.line_h;
        let char_w = self.gfx.char_w;
        let text_x = self.text_x;
        let Some(od) = self.doc_mut() else { return };
        od.doc.reveal(od.doc.caret);
        let (line, col) = od.doc.line_col(od.doc.caret);
        let (sticky, margin) = (super::sticky::lines(od).len(), super::sticky::margin(od, line));
        let d = &mut od.doc;
        let view = (body.h / line_h).max(1.0);
        let l = d.line_to_row(line) as f32;
        let center = crate::state::options().editor.general.caret_scroll == "center" && (l < d.scroll_line || l + 1.0 > d.scroll_line + view);
        if center { d.scroll_line = (l - view / 2.0 + 0.5).max(0.0); }
        // Coming from below, a declaration shows with the row above it.
        if l < d.scroll_line + sticky as f32 {
            // Below the headers that will stick, or with a declaration's own row above it.
            d.scroll_line = (l - margin.max(d.lens_above(line) as usize) as f32).max(0.0);
        } else if l + 1.0 > d.scroll_line + view {
            d.scroll_line = l + 1.0 - view;
        }
        if d.path.as_deref().is_some_and(super::actions::gaps::soft_wrap) {
            // Wrapped rows above the caret take room too.
            let cols = ((body.r() - text_x - 14.) / char_w) as usize;
            let rows: Vec<usize> = (d.scroll_line.max(0.) as usize..=l as usize).map(|r| super::actions::gaps::wrap_segments(&d.line_text(d.row_to_line(r)), cols).len()).collect();
            let mut sum: usize = rows.iter().sum();
            for n in &rows[..rows.len() - 1] {
                if sum as f32 <= view { break; }
                sum -= n;
                d.scroll_line = d.scroll_line.floor() + 1.0;
            }
        }
        // Horizontal: approximate with the monospace cell (exact for ASCII).
        let text = d.line_text(line);
        let cols = crate::model::editor::carets::cells_for_col(&text,col,crate::state::options().editor.tab_size.clamp(1,16) as usize);
        let hints: f32 = super::inlays::line(d, line, 0, col).iter().map(|h| h.2).sum();
        let cx = cols as f32 * char_w + hints;
        let width = (body.r() - text_x - 16.0).max(char_w);
        if cx < d.scroll_x {
            d.scroll_x = (cx - char_w * 4.0).max(0.0);
        } else if cx > d.scroll_x + width {
            d.scroll_x = cx - width + char_w * 4.0;
        }
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.pressed_url.is_some() && (x-self.last_click.1).hypot(y-self.last_click.2)>4. {
            self.pressed_url=None;
        }
        self.mouse = (x, y);
        match self.drag {
            Drag::HThumb { index, grab } => {
                let track = self.hit_rect(Hit::EditorHScroll(index));
                if let Some(&(_,len,max)) = self.editor_thumbs.get(&index)
                    && track.w > len && let Some(od) = self.docs.get_mut(index) {
                    od.doc.scroll_x = max*((x-track.x-grab*len)/(track.w-len)).clamp(0.,1.);
                }
                return true;
            }
            Drag::Select => {
                let left = self.text_x;
                let right = (self.editor_rect.r()-16.).max(left);
                let edge = x-x.clamp(left,right);
                if edge != 0. && let Some(&(_,_,max)) = self.editor_thumbs.get(&self.active)
                    && let Some(od) = self.doc_mut() {
                    od.doc.scroll_x = (od.doc.scroll_x+edge.clamp(-64.,64.)).clamp(0.,max);
                }
                if let Some(p) = self.pos_at(x.clamp(left,right), y)
                    && let Some(od) = self.doc_mut()
                {
                    if super::actions::gaps::column_mode() && let Some((l,c))=super::actions::gaps::pivot(){
                        let (y,x)=od.doc.line_col(p);
                        od.doc.column_select(l,c,y,x,4);
                    }else{od.doc.caret=p;}
                }
                if y < self.editor_rect.y || y > self.editor_rect.b() {
                    self.ensure_caret_visible();
                }
                return true;
            }
            Drag::Text { x0, y0, to } => {
                if to.is_some() || (x - x0).hypot(y - y0) > 4.0 {
                    let area = self.editor_rect;
                    let to = self.pos_at(x.clamp(self.text_x, area.r().max(self.text_x)), y.clamp(area.y, (area.b() - 1.0).max(area.y))).or(to);
                    self.drag = Drag::Text { x0, y0, to };
                    if y < area.y { if let Some(d) = self.doc_mut() { d.doc.scroll_line = (d.doc.scroll_line - 1.0).max(0.0); } }
                    else if y > area.b() { if let Some(d) = self.doc_mut() { d.doc.scroll_line += 1.0; } }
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
            Drag::SplitRight { x0, w0 } => {
                self.right_w = (w0 - (x - x0)).max(160.0);
                return true;
            }
            Drag::Panel(t) => {
                self.with_panel(t, |p, app| p.drag(app, x, y));
                return true;
            }
            Drag::View => {
                super::viewers::drag(self, x, y);
                return true;
            }
            Drag::Dialog => {
                self.with_dialog(|d, app| d.drag(app, x, y));
                return true;
            }
            Drag::DialogFrame { edges, x0, y0, r0 } => {
                if let Some(d) = self.dialog.as_ref() {
                    let min = d.min_size();
                    self.dialog_rect = Some(super::paint::frame_dragged(r0, edges, x - x0, y - y0, self.width, self.height, min));
                }
                return true;
            }
            Drag::TreeMove { .. } => {
                self.tree_drag(x, y);
                return true;
            }
            Drag::DebugThumb { .. } | Drag::DebugSplit { .. } => {
                self.debug_drag(x, y);
                return true;
            }
            Drag::TestThumb { .. } | Drag::TestSplit { .. } => {
                self.test_drag(x, y);
                return true;
            }
            Drag::ConsoleThumb { grab } => {
                let track = self.hit_rect(Hit::ConsoleVScroll);
                let (_, height, max) = self.console_thumb;
                if track.h > height {
                    let travel = track.h - height;
                    let offset = (y - track.y - grab * height).clamp(0., travel);
                    self.console_follow = offset >= travel - 0.5;
                    self.console_scroll = if self.console_follow { max } else { max * (offset / travel) };
                }
                return true;
            }
            Drag::TreeThumb { grab } => {
                let track = self.hit_rect(Hit::TreeVScroll);
                let (_, height, max) = self.tree_thumb;
                if track.h > height {
                    let travel = track.h - height;
                    let offset = (y - track.y - grab * height).clamp(0., travel);
                    self.tree_scroll = max * (offset / travel);
                }
                return true;
            }
            Drag::ConsoleSelect => {
                self.console_drag(x, y);
                return true;
            }
            Drag::VThumb { y0, s0 } => {
                let body = self.editor_rect;
                let view = body.h / self.gfx.line_h;
                let max = self.doc().map_or(0.0, |d| super::decor::scroll_max(&d.doc, view));
                let per_px = (max + view) / body.h;
                if let Some(od) = self.doc_mut() {
                    od.doc.scroll_line = (s0 + (y - y0) * per_px).clamp(0.0, max);
                }
                return true;
            }
            Drag::None => {}
        }
        let h = self.hit_at(x, y);
        if let Some(Hit::MenuTitle(i)) = h {
            if self.menu.as_ref().and_then(|m| m.title) != Some(i) { self.open_title(i); }
        }
        if let Some(Hit::MenuItem(d, i)) = h {
            self.menu_hover(d, i as usize);
        }
        let header_hover_changed = true; // header buttons fade with the pointer
        if h != self.hover && h == Some(Hit::Stripe(Tool::Terminal)) {
            // Start the shell while the pointer travels to the click.
            self.panel::<super::terminal::Terminal, _>(Tool::Terminal, |t, a| t.prewarm(a));
        }
        let hover_changed = self.hover_track(x, y, h == Some(Hit::EditorText)) | self.to_cursor_moved();
        if h != self.hover || header_hover_changed {
            if h != self.hover { self.tip_track(h); }
            self.hover = h;
            return true;
        }
        hover_changed
    }

    /// Returns a command the window must run outside the borrow (dialogs, menus).
    pub fn on_mouse_down(&mut self, x: f32, y: f32) -> Command {
        let now = Instant::now();
        let (t, lx, ly, n) = self.last_click;
        let clicks = if now.duration_since(t).as_millis() < 450 && (x - lx).abs() < 4.0 && (y - ly).abs() < 4.0 { n + 1 } else { 1 };
        self.last_click = (now, x, y, clicks);
        let h = self.hit_at(x, y);
        self.pressed_url = match h {
            Some(Hit::WebLink(i)) => self.web_links.get(i).cloned(),
            _ => None,
        };
        self.pressed = h;
        if let Some(Hit::Assist(i)) = h {
            self.pressed = None;
            self.assist_click(i, x, y);
            return Command::Repaint;
        }
        if self.dialog.is_none() && !matches!(h, Some(Hit::Dbg(i)) if i >= super::expr::PANEL_ROW - 1) { self.dbg.expr.close() }
        if h == Some(Hit::HoverPopup) && let Some(url) = self.card_link(x, y) {
            if !super::vcs::blame::follow_link(self, &url) { super::update::open_url(&url); }
            return Command::Repaint;
        }
        self.mouse_hover = None;
        self.ide.comp = None;
        self.ide.hover = None;
        self.ide.signature = None;
        if let Some(Hit::MenuTitle(i)) = h {
            if self.menu.as_ref().and_then(|m|m.title)==Some(i) { self.menu=None; } else { self.open_title(i); }
            self.pressed=None;
            return Command::Repaint;
        }
        if self.menu.is_some() && !matches!(h, Some(Hit::MenuItem(..) | Hit::MenuArea(_))) {
            // A click outside closes the menu and does nothing else.
            self.menu = None;
            self.pressed = None;
            return Command::Repaint;
        }
        if self.dialog.is_some() && matches!(h, None | Some(Hit::DialogArea | Hit::DialogClose | Hit::DialogFrame(_))) {
            if self.dialog.as_mut().is_some_and(|d| d.dismiss_child()) {
                self.pressed = None;
                self.last_click.3 = 0;
                return Command::Repaint;
            }
            if h.is_none() {
                if !self.dialog.as_ref().is_some_and(|d| d.dismiss_outside()) {
                    return Command::Repaint;
                }
                self.close_dialog();
                self.last_click.3 = 0;
                return Command::Repaint;
            }
        }
        if self.popup.is_some() && !matches!(h, Some(Hit::SearchTab(_) | Hit::SearchOpt(_) | Hit::PopupRow(_) | Hit::PopupInput | Hit::Popup)) {
            self.popup = None;
            self.focus = Focus::Editor;
        }
        match h {
            Some(Hit::StatusCrumb(n)) => {
                if let Some(root)=self.project.clone(){
                    let target=self.doc().and_then(|d|d.doc.path.clone()).or_else(||self.rows.get(self.tree_sel).map(|r|r.path.clone())).unwrap_or(root.clone());
                    let mut p=root.clone();
                    self.show_tool(Tool::Project);
                    if let Ok(rel)=target.strip_prefix(&root){
                        for c in rel.components().take(n){
                            if let Some(i)=self.rows.iter().position(|r|r.path==p && !r.expanded && r.is_dir){self.set_expanded(i,true);}
                            p.push(c);
                        }
                    }
                    if let Some(i)=self.rows.iter().position(|r|r.path==p){
                        self.select_tree_row(i,false);
                        self.scroll_tree_to_sel();
                        self.focus=Focus::Tree;
                    }
                }
            }
            Some(Hit::TreeRow(i)) => {
                self.focus = Focus::Tree;
                let extend = mods().shift;
                if self.tree_press(i, x, y, clicks) { return Command::Repaint; }
                self.select_tree_row(i, extend);
                if extend { return Command::Repaint; }
                let row_depth = self.rows[i].depth;
                let chevron_x = self.layout().left.map(|r| r.x + 12.0 + row_depth as f32 * super::shell::tree_step()).unwrap_or(0.0);
                let on_chevron = x >= chevron_x && x < chevron_x + 16.0;
                if on_chevron && self.rows[i].nested{self.set_expanded(i,!self.rows[i].expanded);}
                else if on_chevron && self.rows[i].is_dir {
                    self.toggle_row(i);
                } else {
                    use crate::model::tree;
                    let single = tree::options() & if self.rows[i].is_dir { tree::CLICK_EXPAND } else { tree::CLICK_OPEN } != 0;
                    let look = !self.rows[i].is_dir && crate::state::options().editor.tabs.preview_tab;
                    if clicks == if single && !look { 1 } else { 2 } { self.toggle_row(i); }
                    else if clicks == 1 { self.drag = Drag::TreeMove { x0: x, y0: y }; }
                }
            }
            Some(Hit::TreeArea) => self.focus = Focus::Tree,
            Some(Hit::Panel(t, id)) => {
                self.focus = Focus::Panel(t);
                self.drag = Drag::Panel(t);
                self.with_panel(t, |p, app| p.click(app, id, x, y, clicks));
            }
            Some(Hit::DialogFrame(edges)) => {
                self.drag = Drag::DialogFrame { edges, x0: x, y0: y, r0: self.hit_rect(Hit::DialogArea) };
            }
            Some(Hit::Dialog(id)) => {
                self.drag = Drag::Dialog;
                self.dialog_pressed(id);
                self.with_dialog(|d, app| d.click(app, id, x, y, clicks));
            }
            Some(Hit::SplitRight) => self.drag = Drag::SplitRight { x0: x, w0: self.right_w },
            Some(Hit::DebugVar(i)) => {
                self.debug_var_click(i, clicks);
            }
            Some(Hit::DebugVarArrow(i)) => {
                self.debug_var_click(i, 1);
                if let Some(k) = self.ide.var_keys.get(i).cloned() { self.debug_cmd(|d| d.toggle(&k)); }
            }
            Some(Hit::DebugVarShow(i)) => self.debug_var_show(i, false),
            Some(Hit::Dbg(id)) => self.debug_press(id, x, y, clicks),
            Some(Hit::Test(id)) => self.test_press(id, x, y, clicks),
            Some(Hit::DebugThread)=>{
                if let Some(d)=&self.ide.dap && !d.threads.is_empty(){
                    let items=d.threads.iter().map(|(id,name)|super::menu::MenuItem::new(format!("{name}  #{id}"),Action::Thread(*id)).checked(Some(*id)==d.thread)).collect();
                    self.open_menu(items,x,y);
                }
            }
            Some(Hit::DebugFrame(i)) => {
                self.debug_focus(super::debug_view::Pane::Frames);
                self.debug_frame_go(i, clicks == 2);
            }
            Some(Hit::Problem(i)) => {
                self.click_problem(i);
            }
            Some(Hit::ProblemAct(i)) => self.problem_action(i),
            Some(Hit::Sticky(line)) => super::sticky::click(self, line, x, y),
            Some(Hit::Vision(kind, line)) => super::code_vision::click(self, kind, line),
            Some(Hit::InlineBlame) => super::vcs::blame::press_inline(self),
            Some(Hit::Gutter) if super::vcs::blame::press(self, x, y) => {}
            Some(Hit::Gutter) => {
                self.ide.comp = None;
                self.ide.hover = None;
                self.click_gutter(x, y);
            }
            Some(Hit::EditorText) => {
                self.focus = Focus::Editor;
                super::viewers::text_focus(self);
                self.ide.comp = None;
                self.ide.hover = None;
                if clicks==1 && mods().alt && mods().shift && let Some(p)=self.pos_at(x,y) && let Some(od)=self.doc_mut(){od.doc.toggle_caret(p);return Command::Repaint;}
                if clicks == 1 && !mods().shift && !mods().alt && !super::actions::gaps::column_mode() && self.pos_at(x, y).is_some_and(|p| self.text_grab(p)) {
                    self.drag = Drag::Text { x0: x, y0: y, to: None };
                    return Command::Repaint;
                }
                if let Some(od)=self.doc_mut(){od.doc.collapse_carets(); od.doc.whole_words=false;}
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
                        super::actions::gaps::set_pivot(Some(od.doc.line_col(p)));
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
            Some(Hit::Crumb(i)) => super::decor::click_crumb(self, i),
            Some(Hit::Unfold(line)) => if let Some(d) = self.doc_mut() { d.doc.toggle_fold(line) },
            Some(Hit::ConsoleVScroll) => {
                let (top, height, _) = self.console_thumb;
                let inside = (top..=top + height).contains(&y);
                let grab = if inside { (y - top) / height } else { 0.5 };
                self.drag = Drag::ConsoleThumb { grab };
                if !inside { self.on_mouse_move(x, y); }
            }
            Some(Hit::TreeVScroll) => {
                // The thumb is grabbed where it was pressed; a press on the track jumps there.
                let (top, height, _) = self.tree_thumb;
                let inside = (top..=top + height).contains(&y);
                let grab = if inside { (y - top) / height.max(1.0) } else { 0.5 };
                self.drag = Drag::TreeThumb { grab };
                if !inside { self.on_mouse_move(x, y); }
            }
            Some(Hit::EditorHScroll(index)) => {
                if let Some(&(left,len,_)) = self.editor_thumbs.get(&index) {
                    let inside = (left..=left+len).contains(&x);
                    let grab = if inside { (x-left)/len } else { 0.5 };
                    self.drag = Drag::HThumb { index, grab };
                    if !inside { self.on_mouse_move(x,y); }
                }
            }
            Some(Hit::EditorVScroll) => {
                let s0 = self.doc().map(|d| d.doc.scroll_line).unwrap_or(0.0);
                self.drag = Drag::VThumb { y0: y, s0 };
            }
            Some(Hit::SplitProject) => self.drag = Drag::SplitProject { x0: x, w0: self.project_w },
            Some(Hit::ToolHeader(t)) => self.tool_header_press(t, clicks, mods().shift),
            Some(Hit::ConsoleFind(i)) => self.console_find_click(i, x, y, clicks),
            Some(Hit::SplitBottom) => self.drag = Drag::SplitBottom { y0: y, h0: self.bottom_h },
            Some(Hit::DebugSession(i))=>self.switch_debug(i),
            Some(Hit::OtherPane(i))=>{
                if i<self.docs.len(){
                    self.other_rect=self.hit_rect(Hit::OtherPane(i));
                    self.active=i;self.focus=Focus::Editor;
                    self.editor_rect=self.other_rect;
                    self.text_x=self.editor_rect.x+self.gutter_width()+5.;
                    let pos=if super::viewers::over_view(self,x){None}else{self.pos_at(x,y)};
                    if let Some(p)=pos && let Some(d)=self.doc_mut(){d.doc.caret=p;d.doc.anchor=p;d.doc.goal_col=None;self.drag=Drag::Select;}
                    self.refresh_title();
                }
            }
            Some(Hit::View(id)) => super::viewers::press(self, id, x, y),
            Some(Hit::SearchOpt(i)) => self.click_search_option(i),
            Some(Hit::PopupInput) => self.click_search_input(x, y, clicks),
            Some(Hit::SearchTab(i))=>{if let Some(p)=&mut self.popup{p.tab=i;}self.filter_popup();}
            Some(Hit::Tab(i)) => {
                self.active = i;
                if clicks == 2 { self.keep_tab(i); }
                self.focus = if self.agent_page().is_some_and(|p| !super::panels::database::is_page(&p)) { Focus::Panel(Tool::Agents) } else { Focus::Editor };
                self.refresh_title();
            }
            Some(Hit::ConsoleInput) => self.console_press(x, y, clicks, mods().shift),
            Some(Hit::Console) => self.console_press(x, y, clicks, mods().shift),
            Some(Hit::PopupRow(i)) => {
                if let Some(p) = self.popup.as_mut() {
                    p.selected = i;
                }
                if clicks >= 1 {
                    self.accept_popup();
                }
            }
            Some(h @ (Hit::FindBar | Hit::FindReplace)) => self.click_find(h, x, y, clicks),
            _ => {}
        }
        Command::Repaint
    }

    pub fn on_mouse_up(&mut self, x: f32, y: f32) -> Command {
        self.tree_release();
        if self.proj.drop.is_some() {
            self.drag = Drag::None;
            self.pressed = None;
            self.tree_drop(mods().ctrl);
            return Command::Repaint;
        }
        if matches!(self.drag, Drag::HThumb { .. } | Drag::ConsoleThumb { .. } | Drag::TreeThumb { .. }) {
            self.on_mouse_move(x, y);
        }
        let was = self.pressed.take();
        let clicked = matches!(self.drag, Drag::TreeMove { .. });
        if let Drag::Text { to, .. } = self.drag {
            self.drag = Drag::None;
            if let Some(p) = to.or_else(|| self.pos_at(x, y)) { self.text_drop(p, to.is_some(), mods().ctrl); }
            if to.is_none() && mods().ctrl { self.goto_definition(); }
            return Command::Repaint;
        }
        if let Drag::Panel(t) = self.drag { self.with_panel(t, |p, app| p.release(app, x, y)); }
        let selected = std::mem::replace(&mut self.drag, Drag::None) == Drag::Select;
        let h = self.hit_at(x, y);
        // The value of what was just selected.
        if selected { self.hover_track(x, y, h == Some(Hit::EditorText)); }
        let tab_drag = mods().alt || !crate::state::options().appearance.dnd_with_alt_only;
        if let Some(Hit::Tab(i))=was && tab_drag && (x<0.||y<0.||x>=self.width||y>=self.height)
            && let Some(d)=self.docs.get(i) && let Some(path)=d.doc.path.as_ref(){
            if d.doc.dirty(){self.flash("Save changes before moving to a new window");}
            else if let Err(e)=super::open_workbench(path.clone(), self.project.clone()){self.flash(e.to_string())}
            else{self.close_tab(i)}
            return Command::Repaint
        }
        if let (Some(Hit::Tab(i)),Some(Hit::Tab(j)))=(was,h) && tab_drag && i!=j && i<self.docs.len() && j<self.docs.len(){
            if self.split.is_some(){self.docs[i].secondary=self.docs[j].secondary;}let doc=self.docs.remove(i);self.docs.insert(j,doc);self.active=j;
        }
        if was != h {
            return Command::Repaint;
        }
        match h {
            Some(Hit::TreeRow(i)) if clicked => self.tree_look(i),
            Some(Hit::DebugConsole(value))=>{self.debug_console=value;self.console_follow=true;}
            Some(Hit::RunPage(i))=>self.run_page=i,
            Some(Hit::Test(id))=>self.test_release(id),
            Some(Hit::RunTab(i))=>self.select_run_tab(i),

            Some(Hit::DebugClose(i))=>self.debug_close(i, false),
            Some(Hit::Dbg(id))=>if let Some(c)=self.debug_release(id){return Command::Action(Action::Cmd(c))},
            Some(Hit::MenuItem(d, i)) => {
                if let Some(a) = self.menu_click(d, i as usize) {
                    return Command::Action(a);
                }
            }
            Some(Hit::More) => {
                let items = self.more_tools_menu();
                if !items.is_empty() {
                    self.open_menu(items, 40.0, y - 10.0);
                }
            }
            Some(Hit::PanelAction(t, id)) => {
                self.with_panel(t, |p, app| p.action(app, id));
            }
            Some(Hit::DialogClose) => if self.with_dialog(|d, a| d.closing(a)) != Some(false) { self.close_dialog() },
            Some(Hit::BalloonClose) => self.balloon = None,
            Some(Hit::Page(id)) => super::whatsnew::click(self, id),
            Some(Hit::View(id)) => super::viewers::click(self, id, x, y),
            Some(Hit::BalloonAction(k)) => {
                let a = self.balloon.and_then(|(i, _)| self.notices.get(i)).and_then(|n| n.actions.get(k as usize)).map(|(_, a)| a.clone());
                self.balloon = None;
                if let Some(a) = a {
                    return Command::Action(a);
                }
            }
            Some(Hit::Balloon) => {
                self.balloon = None;
                self.show_tool(Tool::Notifications);
            }
            Some(Hit::MainMenu) => return Command::MainMenu,
            Some(Hit::StartPage(id)) => match id {
                0 => return Command::Action(Action::Cmd("file.newProject")),
                1 => return Command::Action(Action::Settings(Some("Appearance".into()))),
                2 => return Command::Action(Action::Plugins),
                3 => return Command::OpenFile,
                _ => if let Some(p)=crate::state::get("recent").and_then(|s|s.split('|').filter(|x|!x.is_empty()).nth(id-4).map(std::path::PathBuf::from)){
                    return Command::Action(Action::OpenRecent(p))
                }
            },
            Some(Hit::WelcomeOpen) => return Command::OpenProject,
            Some(Hit::ProjectWidget) => {
                let r = self.hit_rect(Hit::ProjectWidget);
                let items = self.project_menu();
                self.open_menu_below(items, r);
            }
            Some(Hit::Run) => {
                let name=self.run_widget().map(|w|w.0).unwrap_or_else(||self.run_title());
                if self.run_live(&name) {
                    super::runopts::confirm_rerun(self, &name.clone(), move |a| { a.stop_run_named(&name,true); a.run_selected(false); });
                } else { self.run_selected(false); }
            }
            Some(Hit::Debug) => {
                self.run_selected(true);
            }
            Some(Hit::RunWidgetMore) => {
                use super::menu::{Action, MenuItem};
                let name = self.run_widget().map(|w| w.0).unwrap_or_else(|| self.run_title());
                let r = self.hit_rect(Hit::RunWidgetMore);
                let items = vec![
                    MenuItem::new(format!("Run '{name}'"), Action::Menu(super::actions::id::RUN)).icon(crate::icons::RUN).key("Shift+F10"),
                    MenuItem::new(format!("Debug '{name}'"), Action::Cmd("run.debug")).icon(crate::icons::DEBUG).key("Shift+F9"),
                    MenuItem::sep(),
                    MenuItem::new("Edit Configurations…", Action::Cmd("run.configs")),
                ];
                self.open_menu(items, (r.r() - 240.0).max(0.0), r.b() + 4.0);
            }
            Some(Hit::BottomStop) if self.bottom_tool==Some(Tool::Run)=>{if self.run_tab==0{self.runner.stop()}},
            Some(Hit::BottomStop) if self.bottom_tool==Some(Tool::Debug)=>self.debug_cmd(|d|d.stop()),
            Some(Hit::Stop) => {
                let name=self.run_widget().map(|w|w.0).unwrap_or_else(||self.run_title());
                if self.run_live(&name) { self.stop_run_named(&name,false); }
                else { self.show_tool(Tool::Run); self.flash("Select the running configuration to stop it"); }
            }
            Some(Hit::BottomStop) => self.stop_all(),
            Some(Hit::BottomRerun) => self.rerun_console(),
            Some(Hit::CloseRun(i)) => self.close_run(i,false),
            Some(Hit::RunTop) => { self.console_follow=false; self.console_scroll=0.; }
            Some(Hit::RunFollow) => { self.console_follow=!self.console_follow; }
            Some(Hit::RunDebug) => self.rerun_console_as(true),
            Some(Hit::RunStep(down)) => self.console_step_link(down),
            Some(Hit::ConsoleFold) => self.console_toggle_fold(),
            Some(Hit::RunMore) => {
                let r=self.hit_rect(Hit::RunMore);
                self.open_menu_below(vec![super::menu::MenuItem::new("Edit Configurations…",super::menu::Action::Cmd("run.configs"))],r);
            }
            Some(Hit::ClearRun) => {self.output_command("output.clear");
                self.console_follow=true;
            }
            Some(Hit::Search) => self.open_popup(),
            Some(Hit::NewTask) => super::agents::new_task(self),
            Some(Hit::NewTaskMenu) => {
                let r = self.hit_rect(Hit::NewTaskMenu);
                super::agents::choose_agent_menu(self, r.x - 120.0, r.b() + 4.0);
            }
            Some(Hit::Settings) => {
                let r = self.hit_rect(Hit::Settings);
                let items = self.settings_menu();
                self.open_menu(items, r.r() - 260.0, r.b() + 4.0);
            }
            Some(Hit::Stripe(t)) => self.toggle_tool(t),
            Some(Hit::PanelHide(t)) => self.hide_tool(t),
            Some(Hit::ToolOptions(t)) => {
                let r = self.hit_rect(Hit::ToolOptions(t));
                let v = self.tool_options_menu(t);
                self.open_menu_below(v, r);
            }
            Some(Hit::PanelHeader(t)) => {
                let r = self.hit_rect(Hit::PanelHeader(t));
                let v = if t == Tool::Project { self.project_view_menu() } else { self.tool_own_items(t) };
                if !v.is_empty() { self.open_menu_below(v, r); }
            }
            Some(Hit::RunBar(i)) => self.run_bar(i),
            Some(Hit::ProjLocate) => self.locate_active(),
            Some(Hit::ProjExpand) => self.tree_expand_selected(),
            Some(Hit::ProjCollapse) => self.collapse_all(),
            Some(Hit::TabClose(i)) => self.close_tab(i),
            Some(Hit::FindClose) => self.close_find(),
            Some(Hit::WebLink(i)) => {
                if let Some(url)=self.pressed_url.take()
                    && self.web_links.get(i)==Some(&url)
                    && (x-self.last_click.1).hypot(y-self.last_click.2)<=4. {
                    super::update::open_url(&url);
                }
            }
            Some(Hit::ConsoleLink(i)) => {
                if let Some((p, line)) = self.console_links.get(i as usize).cloned() {
                    self.goto(&p, line, 0);
                    self.ensure_caret_visible();
                }
            }
            Some(h @ (Hit::FindOpt(_) | Hit::FindAct(_))) => self.click_find(h, x, y, 1),
            Some(Hit::StatusSep) => {
                if let Some(d) = self.doc() {
                    let (crlf, cr) = (d.doc.crlf, d.doc.cr);
                    let items = vec![
                        super::menu::MenuItem::new("CRLF - Windows (\\r\\n)", Action::Cmd("file.lineSeparators.crLf")).checked(crlf),
                        super::menu::MenuItem::new("LF - Unix and macOS (\\n)", Action::Cmd("file.lineSeparators.lf")).checked(!crlf && !cr),
                        super::menu::MenuItem::new("CR - Classic Mac OS (\\r)", Action::Cmd("file.lineSeparators.cr")).checked(cr),
                    ];
                    self.open_menu(items, x, y - 90.0);
                }
            }
            Some(h @ (Hit::Chrome(_) | Hit::StatusPos | Hit::StatusEnc | Hit::StatusIndent)) => self.click_chrome(h),
            Some(Hit::RunConfig) => {
                self.open_config_chooser(super::runchooser::Mode::Select);
            }
            Some(Hit::Branch) => {
                if self.vcs_root.is_some() { super::vcs::branches::open(self); } else {
                    let r = self.hit_rect(Hit::Branch);
                    let items = self.branch_menu();
                    self.open_menu_below(items, r);
                }
            }
            _ => {}
        }
        Command::Repaint
    }

    pub fn on_wheel(&mut self, x: f32, y: f32, delta: f32, horizontal: bool) {
        let lines = -delta / 120.0 * 3.0;
        if self.menu.is_none() && self.dialog.is_none() && self.assist_wheel(x, y, lines) {
            return;
        }
        self.mouse_hover = None;
        self.ide.comp = None;
        self.ide.hover = None;
        if self.menu.is_none() && self.dialog.is_none() && self.dbg.expr.open() {
            if matches!(self.hit_at(x, y), Some(Hit::Dbg(i)) if i >= super::expr::PANEL_ROW - 1) { return self.dbg.expr.wheel(lines) }
            self.dbg.expr.close();
        }
        if let Some(menu) = self.menu.as_mut() {
            menu.scroll(x,y,lines);
            return;
        }
        if self.dialog.is_some() {
            self.with_dialog(|d, app| d.wheel(app, x, y, lines));
            return;
        }
        if matches!(self.hit_at(x, y), Some(Hit::Tab(_) | Hit::TabClose(_))) {
            self.scroll_tabs(lines);
            return;
        }
        let lay = self.layout();
        let panel_at = [(lay.left, self.left_tool), (lay.right, self.right_tool), (lay.bottom, self.bottom_tool)]
            .into_iter()
            .find(|(r, _)| r.is_some_and(|r| r.contains(x, y)))
            .and_then(|(_, t)| t)
            .filter(|t| App::has_panel(*t));
        if let Some(t) = panel_at {
            let l = if horizontal { -lines } else { lines };
            self.with_panel(t, |p, app| p.wheel(app, x, y, l));
            return;
        }
        if super::whatsnew::active(self).is_some() && lay.editor.contains(x, y) && self.popup.is_none() {
            super::whatsnew::wheel(self, lines);
            return;
        }
        if self.agent_page().is_some_and(|p| super::panels::database::is_page(&p)) && lay.editor.contains(x, y) && self.popup.is_none() {
            super::panels::database::page_wheel(self, x, y, lines, horizontal);
            return;
        }
        if self.agent_page().is_some() && lay.editor.contains(x, y) && self.popup.is_none() {
            self.with_panel(Tool::Agents, |p, app| p.wheel(app, x, y, lines));
            return;
        }
        if super::viewers::wheel(self, x, y, lines, horizontal) { return; }
        if self.popup.is_some() {
            if let Some(p) = self.popup.as_mut() {
                let max = p.results.len().saturating_sub(super::search::everywhere::ROWS);
                p.scroll = ((p.scroll as f32 + lines).max(0.0) as usize).min(max);
            }
            return;
        }
        if lay.left.is_some_and(|r| r.contains(x, y)) {
            self.tree_scroll = (self.tree_scroll + lines * self.project_row_height()).max(0.0);
        } else if lay.bottom.is_some_and(|r| r.contains(x, y)) {
            if self.bottom_tool == Some(Tool::Run) && self.test_wheel(x, lines) { return }
            if self.bottom_tool==Some(Tool::Run) && (horizontal || mods().shift) {
                self.run_horizontal=(self.run_horizontal + if horizontal {-lines*24.} else {lines*24.}).max(0.);
                return;
            }
            if self.bottom_tool == Some(Tool::Debug) && !self.debug_console {
                return self.debug_wheel(x, lines);
            }
            if self.bottom_tool == Some(Tool::Problems) {
                return self.problem_wheel(lines);
            }
            self.console_scroll = (self.console_scroll + lines * 20.0).max(0.0);
            self.console_follow = false;
        } else if self.editor_rect.contains(x, y) || lay.editor.contains(x, y) {
            let shift = mods().shift;
            let char_w = self.gfx.char_w;
            let idx=self.hits.iter().find_map(|(r,h)|match h{Hit::OtherPane(i) if r.contains(x,y)=>Some(*i),_=>None}).unwrap_or(self.active);
            if mods().ctrl && !horizontal && crate::state::options().editor.general.wheel_zoom {
                return self.wheel_zoom(-lines);
            }
            let view = self.editor_rect.h / self.gfx.line_h;
            if let Some(od) = self.docs.get_mut(idx) {
                if horizontal || shift {
                    od.doc.scroll_x = (od.doc.scroll_x + lines * char_w * 3.0 * if horizontal { -1.0 } else { 1.0 }).max(0.0);
                } else {
                    let max = super::decor::scroll_max(&od.doc, view);
                    od.doc.scroll_line = (od.doc.scroll_line + lines).clamp(0.0, max);
                }
            }
        }
    }

    pub fn slot(&mut self, a: Anchor) -> &mut Option<Tool> {
        match a {
            Anchor::Left => &mut self.left_tool,
            Anchor::Right => &mut self.right_tool,
            Anchor::Bottom => &mut self.bottom_tool,
        }
    }

    pub fn hit_rect(&self, h: Hit) -> super::gfx::R {
        self.hits.iter().find(|(_, x)| *x == h).map(|(r, _)| *r).unwrap_or_default()
    }

    pub fn toggle_tool(&mut self, t: Tool) {
        if *self.slot(t.anchor()) == Some(t) {
            self.hide_tool(t);
        } else {
            self.show_tool(t);
        }
    }

    /// Shows a tool window (adding it to its stripe) and focuses it.
    pub fn show_tool(&mut self, t: Tool) {
        self.menu_history.last_tool=Some(t);
        self.tool_sizes(t.anchor(), Some(t));
        if t==Tool::Terminal && crate::state::options().files.auto_save && self.docs.iter().any(|d|d.doc.dirty()) {self.save_all();}
        if !t.default_on_stripe() && !self.stripe_extra.contains(&t) {
            self.stripe_extra.push(t);
            let v: Vec<String> = self.stripe_extra.iter().map(|t| t.key()).collect();
            crate::state::set("stripe_extra", &v.join(","));
        }
        *self.slot(t.anchor()) = Some(t);
        self.focus = match t {
            Tool::Project => Focus::Tree,

            Tool::Problems => Focus::Panel(t),
            Tool::Run | Tool::Debug => self.focus,
            _ if App::has_panel(t) => Focus::Panel(t),
            _ => self.focus,
        };
        if t == Tool::Notifications {
            self.balloon = None;
        }
        self.with_panel(t, |p, app| p.opened(app));
    }

    pub fn hide_tool(&mut self, t: Tool) {
        if *self.slot(t.anchor()) == Some(t) {
            self.tool_sizes(t.anchor(), None);
            *self.slot(t.anchor()) = None;
        }
        if matches!(self.focus, Focus::Panel(_) | Focus::Console | Focus::Tree) {
            self.focus = if self.docs.is_empty() { Focus::Tree } else { Focus::Editor };
        }
    }

    /// Removes a tool opened from the ... menu from its stripe.
    pub fn remove_from_stripe(&mut self, t: Tool) {
        self.hide_tool(t);
        self.stripe_extra.retain(|x| *x != t);
        let v: Vec<String> = self.stripe_extra.iter().map(|t| t.key()).collect();
        crate::state::set("stripe_extra", &v.join(","));
    }

    pub fn toggle_theme(&mut self) {
        let dark = !self.theme.dark;
        self.set_theme(if dark { "dark" } else { "light" });
    }

    // ------------------------------------------------------------- keyboard

    /// WM_KEYDOWN. Returns a command, and whether the key was consumed.
    pub fn on_key(&mut self, vk: u16) -> (Command, bool) {
        let mut m = mods();
        let mut key = VIRTUAL_KEY(vk);
        self.caret_on = true;
        if self.mouse_hover.is_some() && !matches!(key, VK_SHIFT | VK_CONTROL | VK_MENU) {
            if key == VK_RETURN && m.alt && m.shift && !m.ctrl && self.mouse_hover.as_ref().is_some_and(|h| !h.fixes.is_empty()) {
                self.apply_hover_fix();
                return (Command::Repaint, true);
            }
            self.mouse_hover = None;
        }
        if self.console_key_first(vk, &m) || self.debug_key(vk, &m) || self.test_key(vk, &m) || self.drag_files_key(vk) { return (Command::Repaint, true); }
        if self.menu.is_some() {
            if matches!(key, VK_SHIFT | VK_CONTROL | VK_MENU) {
                return (Command::None, true);
            }
            return match self.menu_key(vk) {
                Some(a) => (Command::Action(a), true),
                None => (Command::Repaint, true),
            };
        }
        if self.dialog.is_some() {
            // Tab inserts from an open completion list instead of leaving its field.
            let types = key == VK_TAB && self.dialog.as_ref().is_some_and(|d| d.takes_tab());
            if !types && !self.dbg.expr.open() && self.dialog_focus_key(vk, &m) {
                return (Command::Repaint, true);
            }
            let used = self.with_dialog(|d, app| d.key(app, vk, &m)).unwrap_or(false);
            if !used && key == VK_ESCAPE {
                self.close_dialog();
            } else if !used && self.dialog.is_some() {
                self.dialog_default_key(vk, &m);
            }
            return (Command::Repaint, true);
        }
        if self.rename_key(vk, &m) { return (Command::Repaint, true); }
        let vk=if self.popup.is_none() && matches!(self.focus,Focus::Editor|Focus::Tree) && super::settings::extra_action(vk,&m).is_none(){
            super::keymap::remap(vk,&mut m,self.focus==Focus::Tree)
        }else{vk};
        key=VIRTUAL_KEY(vk);
        if super::viewers::key(self, vk, &m) { return (Command::Repaint, true); }
        if self.popup.is_none() && super::settings::extra_action(vk,&m).is_none() && let Some(c)=super::search::commands::key(self,vk,&m){return (Command::Action(Action::Cmd(c)),true)}
        if !(m.ctrl&&m.alt&&unsafe{GetKeyState(VK_RMENU.0 as i32)}<0) && super::settings::extra_action(vk,&m).is_none() && let Some(c)=super::navwin::key(self,vk,&m){return (Command::Action(Action::Cmd(c)),true)}
        if self.popup.is_none() && let Some(c)=super::actions::gaps::shortcut(self,vk,m.ctrl,m.shift,m.alt){return (if c.is_empty(){Command::Repaint}else{Command::Action(Action::Cmd(c))},true)}
        if let Some(r) = super::vim::key(self, vk) { return r; }
        if let Some(r)=self.tree_file_key(key,&m){return r}
        if self.focus==Focus::Tree && self.popup.is_none() && m.alt && m.ctrl && !m.shift && matches!(key,VK_L|VK_Y) && let Some(r)=self.rows.get(self.tree_sel){
            return (Command::Action(Action::PathCmd(if key==VK_L{"project.format"}else{"project.reload"},r.path.clone())),true);
        }
        if self.focus == Focus::Tree && self.popup.is_none() && !m.alt && !self.rows.is_empty() {
            if let Some(r)=self.rows.get(self.tree_sel) {
                let c=match (key,m.ctrl,m.shift) {
                    (VK_C,true,true)=>"tree.copypath",
                    (VK_F,true,true)=>"project.find",
                    (VK_R,true,true)=>"project.replace",
                    (VK_D,true,false)=>"project.compare",
                    _=>""
                };
                if !c.is_empty(){
                    return (Command::Action(Action::PathCmd(c,r.path.clone())),true);
                }
            }
            if matches!(key,VK_UP|VK_DOWN|VK_HOME|VK_END|VK_PRIOR|VK_NEXT) {
                self.key_tree(key,&m);
                return (Command::Repaint,true);
            }
        }
        // Double Ctrl: Run Anything.
        if key == VK_CONTROL {
            let now = Instant::now();
            if self.last_ctrl.is_some_and(|t| now.duration_since(t).as_millis() < 400) {
                self.last_ctrl = None;
                if self.double_ctrl() { return (Command::None, true); }
                return (Command::Action(Action::RunAnything), true);
            }
            self.last_ctrl = Some(now);
            return (Command::None, false);
        }
        self.last_ctrl = None;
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

        if key==VK_ESCAPE && self.focus==Focus::Editor && self.ide.comp.is_none() && self.clear_sticky_usages(){return (Command::Repaint,true)}
        if key==VK_ESCAPE && self.focus==Focus::Editor && self.ide.comp.is_none() && self.doc_mut().is_some_and(|d|d.doc.collapse_carets()){self.ide.assist.snippet=None;return (Command::Repaint,true)}
        let mut vk=vk;
        // Extra shortcuts never take keys from text input: the terminal, the find bar, a dialog.
        // AltGr arrives as Ctrl+Alt; on layouts like German or Polish it types characters, so it never triggers extra shortcuts.
        let altgr=m.ctrl&&m.alt&&unsafe{windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_RMENU.0 as i32)}<0;
        if self.focus == Focus::Editor && self.popup.is_none() && !altgr &&
            m.ctrl && m.alt && m.shift && matches!(key,VK_LEFT|VK_RIGHT)
            && self.doc().is_some_and(|od|od.doc.has_selection() && od.doc.extra.is_empty()) {
            self.doc_mut().unwrap().doc.slide_selection(key==VK_RIGHT);
            self.after_edit();
            self.ensure_caret_visible();
            return (Command::Repaint,true);
        }
        let typing=altgr||matches!(self.focus,Focus::Panel(Tool::Terminal)|Focus::Find|Focus::Dialog|Focus::Popup|Focus::Console);
        if self.popup.is_none() && !typing && let Some(action)=super::settings::extra_action(vk,&m){
            let mapped=match action.as_str(){
                "Find"=>Some(VK_F),"Find Next"|"Find Previous"=>Some(VK_F3),"Go to Declaration"=>Some(VK_B),
                "Find Usages"|"Step Into"=>Some(VK_F7),"Step Over"|"Step Out"=>Some(VK_F8),
                "Quick Documentation"=>Some(VK_Q),"Code Completion"=>Some(VK_SPACE),"Comment with Line Comment"=>Some(VK_OEM_2),
                "Duplicate Line or Selection"=>Some(VK_D),"Delete Line"=>Some(VK_Y),"Move Line Up"=>Some(VK_UP),"Move Line Down"=>Some(VK_DOWN),
                "Extend Selection"=>Some(VK_W),"Undo"|"Redo"=>Some(VK_Z),"Close Tab"=>Some(VK_F4),"Switch Tabs"=>Some(VK_TAB),
                "Toggle Bookmark"=>Some(VK_F11),"Commit"|"Push"=>Some(VK_K),"Update Project"=>Some(VK_T),
                "Execute SQL Statement"=>Some(VK_RETURN),"Select in Project View"=>Some(VK_F1),_=>None
            };
            if let Some(k)=mapped{
                let shortcut=super::settings::KEYMAP.iter().find(|v|v.0==action).unwrap().1.split(',').next().unwrap();
                m=Mods{ctrl:shortcut.contains("Ctrl+"),alt:shortcut.contains("Alt+"),shift:shortcut.contains("Shift+")};
                key=k;vk=k.0;
            }else{
            match action.as_str(){
                "Search Everywhere"|"Recent Files"|"Go to File"=>self.open_popup(),
                "Run Anything"=>return (Command::Action(Action::RunAnything),true),
                "Find in Files"=>self.open_find_in_files(false),
                "Save All"=>self.explicit_save(),
                "Run"|"Debug"=>self.run_selected(action=="Debug"),
                "Stop"=>self.stop_all(),
                "Toggle Line Breakpoint"=>self.toggle_breakpoint(),
                "Resume Program"=>self.debug_cmd(|d|d.resume()),
                "Settings"=>return (Command::Action(Action::Settings(None)),true),
                "Project Structure"=>return (Command::Action(Action::ProjectStructure),true),
                "Open File"=>return (Command::OpenFile,true),
                "Open Project"=>return (Command::OpenProject,true),
                label=>if let Some(t)=Tool::ALL.iter().find(|t|t.title()==label.trim_end_matches(" tool window")){self.tool_shortcut(*t)},
            }
            return (Command::Repaint,true)
            }
        }
        if let Focus::Panel(t @ (Tool::Terminal | Tool::DatabaseOutput))=self.focus && (key==VK_ESCAPE || t==Tool::Terminal && super::terminal::claims(vk,&m,self.ide.dap.is_some())) && self.popup.is_none() && self.with_panel(t,|p,a|p.key(a,vk,&m)).unwrap_or(false){
            return (Command::Repaint,true)
        }
        // Global shortcuts.
        match (m.ctrl, m.shift, m.alt, key) {
            (true, false, true, VK_S) => return (Command::Action(Action::Settings(None)), true),
            (true, true, true, VK_S) => return (Command::Action(Action::ProjectStructure), true),
            (false, false, true, VK_2) => {
                self.tool_shortcut(Tool::Bookmarks);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_3) => {
                self.tool_shortcut(Tool::Find);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_7) => {
                self.tool_shortcut(Tool::Structure);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_8) => {
                self.tool_shortcut(Tool::Services);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_0) => {
                self.tool_shortcut(Tool::Commit);
                return (Command::Repaint, true);
            }
            (true, true, false, VK_O) => return (Command::OpenProject, true),
            (true, false, false, VK_O) => return (Command::OpenFile, true),
            (true, _, false, VK_E) => {
                if m.shift { self.open_recent_places(false); } else { self.open_recent_files(false); }
                return (Command::Repaint, true);
            }
            (true, true, false, VK_N) => {
                self.open_popup();
                return (Command::Repaint, true);
            }
            (false,false,false,VK_F10) => return (Command::MainMenu,true),
            (true,true,false,VK_S) => return (Command::Action(Action::Cmd("file.saveAs")),true),
            (true,false,false,VK_F9) => return (Command::Action(Action::Cmd("build.buildProject")),true),
            (true, false, false, VK_S) => {
                self.explicit_save();
                self.flash("All files are saved");
                return (Command::Repaint, true);
            }
            (false,true,true,VK_F9 | VK_F10) => {
                use super::runchooser::Mode;
                self.open_config_chooser(if key==VK_F9{Mode::Debug}else{Mode::Run});
                return (Command::Repaint,true)
            }
            #[cfg(target_os = "macos")]
            (true, true, false, VK_F9 | VK_F10) => {
                if key == VK_F9 { self.debug_current(); } else { self.run_current(); }
                return (Command::Repaint, true);
            }
            (false, true, false, VK_F10) => {
                self.run_selected(false);
                return (Command::Repaint, true);
            }
            (true, false, false, VK_F2) => {
                self.stop_all();
                return (Command::Repaint, true);
            }
            (false, true, false, VK_F9) => {
                self.run_selected(true);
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
            (false, false, true, VK_F9) if self.ide.dap.is_some() => {
                self.run_to_cursor();
                return (Command::Repaint, true);
            }
            (false, false, true, VK_F8) if !self.docs.is_empty() || self.ide.dap.is_some() => {
                self.evaluate_dialog(false);
                return (Command::Repaint, true);
            }
            (false, false, false, VK_F9) if self.ide.dap.is_some() => {
                self.debug_cmd(|d| d.resume());
                return (Command::Repaint, true);
            }
            (false, false, true, VK_5) => {
                self.tool_shortcut(Tool::Debug);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_6) => {
                self.tool_shortcut(Tool::Problems);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_9) => {
                self.tool_shortcut(Tool::Git);
                return (Command::Repaint, true);
            }
            (true, false, false, VK_K) => {
                self.show_tool(Tool::Commit);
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
            (false, false, true, VK_RETURN) if self.focus == Focus::Editor && !self.docs.is_empty() => {
                self.request_code_actions();
                return (Command::Repaint, true);
            }
            (false, true, false, VK_F6) if self.focus == Focus::Editor && !self.docs.is_empty() => {
                self.rename_inline();
                return (Command::Repaint, true);
            }
            (true, false, true, VK_L) if self.focus == Focus::Editor && !self.docs.is_empty() => {
                self.reformat();
                return (Command::Repaint, true);
            }
            (true, false, false, VK_F12) if !self.docs.is_empty() && self.focus != Focus::Panel(Tool::DatabaseOutput) => {
                self.show_tool(Tool::Structure);
                return (Command::Repaint, true);
            }
            (true, false, false, VK_P) if self.focus == Focus::Editor && !self.docs.is_empty() => {
                self.parameter_info(None);
                return (Command::Repaint, true);
            }
            (true, false, false, VK_Q) if self.focus == Focus::Editor => {
                if self.ide.comp.is_some() { self.toggle_completion_docs(); } else { self.quick_doc(); }
                return (Command::Repaint, true);
            }
            (true, false, false, VK_SPACE) if self.focus == Focus::Editor => {
                self.request_completion(None);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_1) => {
                self.tool_shortcut(Tool::Project);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_4) => {
                self.tool_shortcut(Tool::Run);
                return (Command::Repaint, true);
            }
            (false, false, true, VK_F12) => {
                self.tool_shortcut(Tool::Terminal);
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
                self.open_switcher(m.shift);
                return (Command::Repaint, true);
            }
            (true, false, true, VK_LEFT) | (true, false, true, VK_RIGHT) if !altgr => {
                self.nav_go(key == VK_LEFT);
                return (Command::Repaint, true);
            }
            (false, true, true, VK_LEFT) => {
                if !self.docs.is_empty() {
                    self.active = self.active.saturating_sub(1);
                }
                return (Command::Repaint, true);
            }
            (false, true, true, VK_RIGHT) => {
                if self.active + 1 < self.docs.len() {
                    self.active += 1;
                }
                return (Command::Repaint, true);
            }
            (false, false, false, VK_ESCAPE) if self.focus != Focus::Popup && self.focus != Focus::Find => {
                // An editor popup (completion, Parameter Info, documentation) closes first.
                if self.focus == Focus::Editor && (self.ide.comp.is_some() || self.ide.signature.is_some() || self.ide.hover.is_some()) {
                    self.ide.comp = None;
                    self.ide.signature = None;
                    self.ide.hover = None;
                } else if self.focus == Focus::Editor && self.ide.assist.snippet.is_some() {
                    self.ide.assist.snippet = None;
                    if let Some(od) = self.doc_mut() { od.doc.extra.clear(); od.doc.anchor = od.doc.caret; }
                } else if self.find.is_some() {
                    self.find = None;
                } else if !self.docs.is_empty() {
                    self.focus = Focus::Editor;
                }
                return (Command::Repaint, true);
            }
            _ => {}
        }

        if self.focus == Focus::Editor && !m.ctrl && !m.alt {
            let accept = matches!(key, VK_RETURN | VK_TAB);
            if self.ide.comp.is_some() && !(m.shift && accept) && self.completion_key(key) {
                return (Command::Repaint, true);
            }
            let field = self.ide.assist.snippet.is_some() && (key == VK_TAB || key == VK_RETURN && !m.shift && self.ide.assist.template.is_some());
            if field && self.snippet_step(m.shift) || key == VK_TAB && !m.shift && self.template_tab() {
                return (Command::Repaint, true);
            }
        }
        if !matches!(key, VK_SHIFT | VK_CONTROL | VK_MENU) {
            self.ide.hover = None;
        }
        if self.ide.signature.is_some() && matches!(key, VK_ESCAPE | VK_UP | VK_DOWN | VK_RETURN | VK_PRIOR | VK_NEXT) {
            self.ide.signature = None;
        }
        if self.focus == Focus::Panel(Tool::Agents) && super::whatsnew::active(self).is_some() {
            let used = super::whatsnew::key(self, vk, &m);
            if !used && key == VK_ESCAPE {
                self.focus = Focus::Editor;
            }
            return (Command::Repaint, used || key == VK_ESCAPE);
        }
        if let Focus::Panel(t) = self.focus {
            let used = if t == Tool::Problems { !m.ctrl && !m.alt && self.problem_key(vk) } else { self.with_panel(t, |p, app| p.key(app, vk, &m)).unwrap_or(false) };
            if !used && key == VK_ESCAPE {
                self.focus = if self.docs.is_empty() { Focus::Tree } else { Focus::Editor };
            }
            return (Command::Repaint, used || key == VK_ESCAPE);
        }
        if self.focus == Focus::Editor {
            if m.ctrl && !m.shift && !m.alt && key == VK_RETURN && (super::http::run_at_caret(self) || super::panels::database::run_console(self)) {
                return (Command::Repaint, true);
            }
            // Tool windows may claim editor keys (Ctrl+Enter in a SQL console, F11 bookmarks...).
            let tools: Vec<Tool> = self.panels.keys().copied().collect();
            for t in tools {
                if self.with_panel(t, |p, app| p.editor_key(app, vk, &m)).unwrap_or(false) {
                    return (Command::Repaint, true);
                }
            }
        }
        let consumed = match self.focus {
            Focus::Panel(_) | Focus::Dialog => false,
            Focus::Popup => self.key_popup(key, &m),
            Focus::Find => self.key_find(key, &m),
            Focus::Tree => self.key_tree(key, &m),
            Focus::Console => self.key_console(key, m.ctrl),
            Focus::Editor => {
                let v = self.doc().map(|d| d.doc.version);
                let r = self.key_editor(key, &m);
                if self.ide.signature.is_some() && matches!(key, VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_BACK | VK_DELETE) {
                    self.parameter_info(None);
                }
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

    fn key_tree(&mut self, key: VIRTUAL_KEY, m: &Mods) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let n = self.rows.len();
        let dest = match key {
            VK_DOWN => (self.tree_sel + 1).min(n - 1),
            VK_UP => self.tree_sel.saturating_sub(1),
            VK_HOME => 0,
            VK_END => n - 1,
            VK_NEXT => (self.tree_sel + 20).min(n - 1),
            VK_PRIOR => self.tree_sel.saturating_sub(20),
            _ => n,
        };
        if dest < n {
            self.select_tree_row(dest, m.shift);
            return true;
        }
        self.tree_anchor = None;
        self.proj.picked = None;
        match key {
            VK_RIGHT => {
                let r = &self.rows[self.tree_sel];
                if (r.is_dir||r.nested) && !r.expanded {
                    self.set_expanded(self.tree_sel, true);
                } else if (r.is_dir||r.nested) && self.tree_sel + 1 < n {
                    self.tree_sel += 1;
                }
            }
            VK_LEFT => {
                let r = &self.rows[self.tree_sel];
                if (r.is_dir||r.nested) && r.expanded {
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
            _ => return false,
        }
        self.scroll_tree_to_sel();
        true
    }

    pub(super) fn key_editor(&mut self, key: VIRTUAL_KEY, m: &Mods) -> bool {
        self.macros.key(key,m);
        if let Some(used) = self.editing_key(key, m) { return used }
        let ctrl_only = m.ctrl && !m.alt && !m.shift;
        match key {
            VK_C | VK_INSERT if ctrl_only => { self.clip_copy(false); self.ensure_caret_visible(); return true }
            VK_X if ctrl_only => { self.clip_copy(true); self.ensure_caret_visible(); return true }
            VK_DELETE if m.shift && !m.ctrl && !m.alt => { self.clip_copy(true); self.ensure_caret_visible(); return true }
            VK_V if ctrl_only => { self.clip_paste(false); return true }
            VK_INSERT if m.shift && !m.ctrl && !m.alt => { self.clip_paste(false); return true }
            _ => {}
        }
        let lang = self.doc().map(|d| d.lang.0.to_string()).unwrap_or_default();
        let tags = !m.ctrl && crate::state::options().editor.smart_keys.simultaneous_tag_editing;
        let page = (self.editor_rect.h / self.gfx.line_h).max(1.0) as isize;
        let Some(od) = self.docs.get_mut(self.active) else { return false };
        let d = &mut od.doc;
        let (c, s, a) = (m.ctrl, m.shift, m.alt);
        let humps = crate::state::options().editor.smart_keys.camel_humps;
        match key {
            VK_SUBTRACT | VK_OEM_MINUS if c => { d.refresh_regions(); if s {d.collapse_all()}else{d.collapse_at_caret()} }
            VK_ADD | VK_OEM_PLUS if c => {if s {d.expand_all()}else{d.expand_at_caret()}}
            VK_J if a && c && s => {d.select_all_occurrences();}
            VK_J if a && s => {d.unselect_occurrence();}
            VK_J if a => {d.add_next_occurrence();}
            VK_LEFT | VK_RIGHT if c && humps => d.for_each_caret(|d,_| d.move_hump(key == VK_RIGHT, s)),
            VK_LEFT if c => d.for_each_caret(|d,_| d.move_word(false, s)),
            VK_RIGHT if c => d.for_each_caret(|d,_| d.move_word(true, s)),
            VK_LEFT => d.for_each_caret(|d,_| d.move_horizontal(-1, s)),
            VK_RIGHT => d.for_each_caret(|d,_| d.move_horizontal(1, s)),
            VK_UP if c && !s => d.scroll_line = (d.scroll_line - 1.0).max(0.0),
            VK_DOWN if c && !s => d.scroll_line += 1.0,
            VK_UP if s && a => d.move_lines(false),
            VK_DOWN if s && a => d.move_lines(true),
            VK_UP if c && s => d.move_lines(false),
            VK_DOWN if c && s => d.move_lines(true),
            VK_UP => d.for_each_caret(|d,_| d.move_vertical(-1, s)),
            VK_DOWN => d.for_each_caret(|d,_| d.move_vertical(1, s)),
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
            VK_HOME => d.for_each_caret(|d,_| d.home(s)),
            VK_END => d.for_each_caret(|d,_| d.end(s)),
            VK_BACK | VK_DELETE if c && humps => d.for_each_caret(|d,_| d.delete_hump(key == VK_DELETE)),
            VK_BACK if c => d.for_each_caret(|d,_| d.delete_word_left()),
            VK_DELETE if c => d.for_each_caret(|d,_| d.delete_word_right()),
            VK_BACK if tags && !s && d.edit_tags(&lang, |d,_| d.backspace()) => {}
            VK_DELETE if tags && !s && d.edit_tags(&lang, |d,_| d.delete()) => {}
            VK_BACK => d.for_each_caret(|d,_| d.backspace()),
            VK_DELETE => d.for_each_caret(|d,_| d.delete()),
            VK_RETURN if s => {
                d.end(false);
                d.newline();
            }
            VK_RETURN => d.for_each_caret(|d,_| if !super::viewers::markdown::edit::newline(d) { d.newline() }),
            VK_TAB if s => d.unindent(),
            VK_TAB => d.indent_or_tab(),
            VK_A if c => d.select_all(),
            VK_Z if c && s => d.redo(),
            VK_Z if c => d.undo(),
            VK_Y if c => d.delete_line(),
            VK_D if c => d.duplicate(),
            VK_OEM_2 if c => {
                let prefix = od.comment.clone();
                od.doc.toggle_comment(&prefix);
            }
            VK_F if c && !m.alt => {
                self.open_find(false);
                return true;
            }
            VK_R if c && !m.alt => {
                self.open_find(true);
                return true;
            }
            VK_F3 => {
                if self.find.is_none() {
                    let w = d.selected_text();
                    if w.is_empty() || w.contains('\n') {
                        return true;
                    }
                    self.find = Some(super::find::FindBar::new(&w));
                }
                self.find_step(!s, false);
                return true;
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
            VK_G if c && !m.alt && !s => {
                self.goto_line_dialog();
                return true;
            }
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
        if let Some(menu)=self.menu.as_mut() {return menu.project_search(Some(ch));}
        if self.dialog.is_some() {
            // A focused button or check box takes no text.
            if self.dlg.focus.is_some() && self.dlg.ring { return true; }
            self.dlg.focus = None;
            let r = self.with_dialog(|d, app| d.char(app, ch)).unwrap_or(false);
            self.caret_on = true;
            return r;
        }
        if super::viewers::char(self, ch) { return true; }
        if super::vim::char(self, ch) { return true; }
        match self.focus {
            Focus::Panel(Tool::Agents) if super::whatsnew::active(self).is_some() => return false,
            Focus::Panel(Tool::Debug) => return self.debug_char(ch),
            Focus::Panel(t) => {
                let r = self.with_panel(t, |p, app| p.char(app, ch)).unwrap_or(false);
                self.caret_on = true;
                return r;
            }
            Focus::Dialog => return false,
            Focus::Popup => {
                self.char_popup(ch);
            }
            Focus::Find => {
                self.char_find(ch);
            }
            Focus::Console => return self.console_find_char(ch) || self.console_char(ch),
            Focus::Tree => {
                // Speed search: jump to the next row starting with the typed letter.
                let lc = ch.to_lowercase().next().unwrap_or(ch);
                let n = self.rows.len();
                for k in 1..=n {
                    let i = (self.tree_sel + k) % n;
                    if self.rows[i].name.to_lowercase().starts_with(lc) {
                        self.select_tree_row(i, false);
                        self.scroll_tree_to_sel();
                        break;
                    }
                }
            }
            Focus::Editor => {
                if self.doc().is_none() { return false }
                if self.completion_commit(ch) { return true }
                self.type_text(ch);
                self.macros.text(ch);self.mark_edit();
                self.ensure_caret_visible();
                self.on_typed(ch);
            }
        }
        self.caret_on = true;
        true
    }

    pub fn is_caption(&self, x: f32, y: f32) -> bool {
        // While a menu or dialog is open the title bar must still deliver clicks (to close it).
        if self.menu.is_some() || self.dialog.is_some() || self.popup.is_some() {
            return false;
        }
        y < TITLE_H && matches!(self.hit_at(x, y), Some(Hit::Caption) | None)
    }
}

#[test]
fn project_range_and_python_dialog() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::Win32::System::Com::*;
    use windows::core::w;
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    for name in ["alpha","beta","gamma"] {std::fs::create_dir(root.join(name)).unwrap();}
    std::fs::write(root.join("alpha/file.txt"),"text").unwrap();
    unsafe {
        let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
        let h=CreateWindowExW(WINDOW_EX_STYLE::default(),w!("STATIC"),w!("range"),WS_POPUP,0,0,1440,900,None,None,None,None).unwrap();
        let mut a=App::new(h,super::gfx::Gfx::new(h,96.).unwrap(),true);
        a.project=Some(root.into());
        let mut tree=crate::model::tree::Node::new(root.into(),true);
        tree.toggle(); a.tree=Some(tree); a.refresh_rows();
        a.width=1440.; a.height=900.; a.left_tool=Some(Tool::Project);
        a.paint();
        let start=a.rows.iter().position(|r|r.path.ends_with("alpha")).unwrap();
        a.select_tree_row(start,false);
        let single=a.tree_context_menu(&root.join("alpha"),true);
        for label in ["Rename…","Local History","Compare With…","Build Module","File Color"]{
            assert!(single.iter().any(|i|i.label==label),"missing {label}");
        }
        let file=root.join("alpha/file.txt");
        let preview=||super::diff::DiffSet{files:vec![super::diff::DiffRequest{
            path:file.clone(),left:super::diff::DiffSide{text:"text".into(),..Default::default()},
            right:super::diff::DiffSide{text:"đã sửa".into(),..Default::default()},..Default::default()
        }],..Default::default()};
        super::diff::open_preview(&mut a,preview());
        a.with_dialog(|d,app|d.click(app,5,0.,0.,1));
        assert_eq!(std::fs::read_to_string(&file).unwrap(),"đã sửa");
        std::fs::write(&file,"changed").unwrap();
        super::diff::open_preview(&mut a,preview());
        a.with_dialog(|d,app|d.click(app,5,0.,0.,1));
        assert_eq!(std::fs::read_to_string(&file).unwrap(),"changed");
        let shift=Mods{ctrl:false,alt:false,shift:true};
        for key in [VK_DOWN,VK_DOWN,VK_UP] {assert!(a.key_tree(key,&shift));}
        assert_eq!(a.tree_range(),start..=start+1);
        a.paint();
        let r=a.hit_rect(Hit::TreeRow(start));
        assert!(r.w>0.);
        a.on_right_click(r.x+40.,r.y+10.);
        a.paint();
        let menu=a.menu.take().unwrap();
        for label in ["New","Cut","Copy","Copy Path/Reference…","Paste","Find in Files…","Replace in Files…","Refactor","Delete…","Reformat Code","Add Bookmark","Send to Agent","Open In","Git","Reload from Disk","Compare Directories","Mark Directory as"]{
            assert!(menu.items.iter().any(|i|i.label==label),"missing {label}");
        }
        assert!(!menu.items.iter().any(|i|i.label=="Rename…"||i.label=="Local History"));
        assert!(menu.items.iter().any(|i|i.label=="File Color"));
        a.project_command("project.tint",root.join("alpha/Blue"));
        assert!(a.tree_tint(&file).is_some());
        assert_eq!(a.tree_tint(&file),a.tree_tint(&root.join("beta")));
        assert!(a.tree_tint(&root.join("gamma")).is_none());
        assert!(menu.rect.b()<=a.height);
        a.project_command("project.copy",root.join("alpha"));
        assert_eq!(a.tree_clipboard.as_ref().unwrap().0.len(),2);
        a.project_command("project.relative",root.join("alpha"));
        assert_eq!(sys::clipboard_get(h).unwrap(),"alpha\nbeta");
        assert_eq!(a.tree_range(),start..=start+1);
        a.copy_tree_paths();
        assert_eq!(sys::clipboard_get(h).unwrap().lines().count(),2);
        a.on_key(VK_DELETE.0);
        assert!(a.dialog.is_some());
        a.close_dialog();
        assert!(root.join("alpha/file.txt").exists());
        a.on_key(VK_DELETE.0); a.on_key(VK_RETURN.0);
        super::file_ops::tests::settle(&mut a);
        assert!(!root.join("alpha").exists() && !root.join("beta").exists());
        assert!(root.join("gamma").is_dir());
        std::fs::create_dir_all(root.join(".venv/Scripts")).unwrap();
        std::fs::write(root.join(".venv/Scripts/python.exe"),"").unwrap();
        let file=root.join("first.txt");
        std::fs::write(&file,"first").unwrap();
        a.open_file(&file);
        let another=root.join("other.rs");
        std::fs::write(&another,"fn main() {}").unwrap();
        a.open_file(&another);
        a.split_editor(false);
        let third=root.join("third.txt");
        std::fs::write(&third,"test").unwrap();
        a.open_file(&third);
        for label in ["Close Tabs to the Left","File Color","Git","Local History","Pin Tab","Compare with Clipboard"]{
            assert!(a.tab_menu().iter().any(|i|i.label==label),"missing {label}");
        }
        assert!(a.editor_context_menu().iter().any(|i|i.label=="Folding" && i.children.len()==4));
        let active=a.active;
        a.docs[active].pinned=true;
        a.close_group("tabs.unpinned");
        assert_eq!(a.docs.len(),2);
        assert!(a.docs.iter().any(|d|d.doc.path.as_ref()==Some(&another)));
        a.close_group("tabs.closeall");
        assert_eq!(a.docs.len(),1);
        a.close_tab(0);
        a.split=None;
        a.bottom_tool=Some(Tool::Run);
        a.runner.console.lock().title="hrm".into();
        for name in ["first","hrm (tail)","last"] {
            a.past_runs.push((name.into(),Default::default()));
        }
        a.run_tab=2;
        a.past_runs[1].1=std::sync::Arc::new(vec![(crate::model::run::Stream::Out,"Tiếng Việt".into())]);
        a.output_command("output.copy");
        assert_eq!(super::sys::clipboard_get(a.hwnd).as_deref(),Some("Tiếng Việt"));
        a.output_command("output.clear");
        assert!(a.past_runs[1].1.is_empty());
        a.paint();
        let close=a.hit_rect(Hit::CloseRun(1));
        assert!(close.w>=16.);
        let (x,y)=(close.x+8.,close.y+8.);
        assert_eq!(a.hit_at(x,y),Some(Hit::CloseRun(1)));
        a.on_mouse_down(x,y); a.on_mouse_up(x,y);
        assert_eq!(a.run_tab,1);
        assert_eq!(a.past_runs[0].0,"hrm (tail)");
        a.close_run(1,false);
        a.runner.console.lock().lines.push((crate::model::run::Stream::Out,"wide ".repeat(200)));
        a.paint();
        let console=a.hit_rect(Hit::Console);
        a.on_wheel(console.x+20.,console.y+10.,120.,true);
        a.paint();
        assert!(a.run_horizontal>0.);
        a.runner.console.lock().lines.extend((0..2000).map(|i| (crate::model::run::Stream::Out,i.to_string())));
        a.paint();
        let track = a.hit_rect(Hit::ConsoleVScroll);
        let x = track.x + 6.;
        let (top, thumb_height, max) = a.console_thumb;
        assert_eq!(thumb_height, 24.);
        assert_eq!(a.hit_at(x, top+4.), Some(Hit::ConsoleVScroll));
        a.on_mouse_down(x, top+4.);
        a.on_mouse_move(x-50., track.y + (track.h-thumb_height)*0.5 + 4.);
        assert!((a.console_scroll-max*0.5).abs()<0.1 && !a.console_follow);
        a.on_mouse_move(x, track.y-20.);
        a.on_mouse_up(x, track.y-20.);
        a.runner.console.lock().lines.push((crate::model::run::Stream::Out,"new".into()));
        a.paint();
        assert_eq!(a.console_scroll,0.);
        a.on_mouse_down(x, track.y+track.h*0.5);
        assert!((a.console_scroll-a.console_thumb.2*0.5).abs()<0.1);
        a.on_mouse_move(x,track.b()+30.);
        a.on_mouse_up(x,track.b()+30.);
        assert!(a.console_follow && a.console_scroll==a.console_thumb.2);
        a.paint();
        let clear=a.hit_rect(Hit::ClearRun);
        a.on_mouse_down(clear.x+10.,clear.y+10.);
        a.on_mouse_up(clear.x+10.,clear.y+10.);
        assert!(a.runner.console.lock().lines.is_empty());
        assert_eq!(a.run_tab,0);
        a.runner.console.lock().running=true;
        a.close_run(0,false);
        assert!(a.dialog.is_some());
        a.close_dialog();
        assert!(a.runner.is_running());
        a.runner.console.lock().running=false;
        a.close_run(0,false);
        assert_eq!(a.runner.console.lock().title,"last");
        a.close_run(0,false);
        assert!(a.runner.console.lock().title.is_empty());
        super::runconfigs::check_python_dialog(&mut a);
        drop(a);
        let _=DestroyWindow(h);
    }
}

/// Pressing on the Project tree's scrollbar drags the thumb instead of clicking the row under it.
#[test]
fn project_tree_scrollbar_drags() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::Win32::System::Com::*;
    use windows::core::w;
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    for i in 0..200 {std::fs::create_dir(root.join(format!("module_{i:03}"))).unwrap();}
    unsafe {
        let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
        let h=CreateWindowExW(WINDOW_EX_STYLE::default(),w!("STATIC"),w!("tree"),WS_POPUP,0,0,1440,900,None,None,None,None).unwrap();
        let mut a=App::new(h,super::gfx::Gfx::new(h,96.).unwrap(),true);
        a.project=Some(root.into());
        let mut tree=crate::model::tree::Node::new(root.into(),true);
        tree.toggle(); a.tree=Some(tree); a.refresh_rows();
        a.width=1440.; a.height=900.; a.left_tool=Some(Tool::Project);
        a.paint();
        let track=a.hit_rect(Hit::TreeVScroll);
        assert!(track.h>100.,"no scrollbar for 200 rows");
        let (top,height,max)=a.tree_thumb;
        assert!(max>0.);
        let x=track.x+track.w-6.;
        // The thumb sits over a row: the press must hit the scrollbar, not the row.
        assert_eq!(a.hit_at(x,top+height/2.),Some(Hit::TreeVScroll));
        let selected=a.tree_range();
        a.on_mouse_down(x,top+height/2.);
        let travel=track.h-height;
        for k in 1..=20 {
            a.on_mouse_move(x,top+height/2.+travel*0.5*k as f32/20.);
            a.paint();
        }
        assert!((a.tree_scroll-max*0.5).abs()<1.,"scroll {} of {max}",a.tree_scroll);
        // Off the track sideways and past its end still drags, clamped to the bottom.
        a.on_mouse_move(x-300.,track.b()+80.);
        a.on_mouse_up(x-300.,track.b()+80.);
        a.paint();
        assert!((a.tree_scroll-max).abs()<1.);
        assert_eq!(a.tree_range(),selected,"dragging the scrollbar selected a row");
        assert!(a.docs.iter().all(|d|d.doc.path.is_none()),"dragging the scrollbar opened a file");
        // A press on the empty track jumps there.
        a.on_mouse_down(x,track.y+2.);
        a.on_mouse_up(x,track.y+2.);
        assert!(a.tree_scroll<max*0.1);
        // The mouse wheel still scrolls.
        let body=a.hit_rect(Hit::TreeArea);
        a.on_wheel(body.x+40.,body.y+40.,-120.,false);
        a.paint();
        assert!(a.tree_scroll>0.);
        let _=DestroyWindow(h);
    }
}

#[test]
fn editor_horizontal_drag_keeps_selection() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::Win32::System::Com::*;
    use windows::core::w;
    let tmp=tempfile::tempdir().unwrap();
    let path=tmp.path().join("long.py");
    std::fs::write(&path,"x".repeat(800)).unwrap();
    unsafe {
        let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
        let h=CreateWindowExW(WINDOW_EX_STYLE::default(),w!("STATIC"),w!("long"),WS_POPUP,0,0,1440,900,None,None,None,None).unwrap();
        let mut a=App::new(h,super::gfx::Gfx::new(h,96.).unwrap(),true);
        a.width=1440.; a.height=900.;
        a.open_file(&path);
        a.paint();
        let i=a.active;
        let track=a.hit_rect(Hit::EditorHScroll(i));
        let (left,len,max)=a.editor_thumbs[&i];
        a.docs[i].doc.anchor=4;
        a.docs[i].doc.caret=20;
        let y=track.y+5.;
        assert_eq!(a.hit_at(left+4.,y),Some(Hit::EditorHScroll(i)));
        a.on_mouse_down(left+4.,y);
        a.on_mouse_move(track.r()+100.,y-60.);
        a.on_mouse_up(track.r()+100.,y-60.);
        assert_eq!(a.docs[i].doc.scroll_x,max);
        assert_eq!(a.docs[i].doc.selection(),(4,20));
        a.paint();
        a.on_mouse_down(track.x+1.,y);
        a.on_mouse_up(track.x+1.,y);
        assert_eq!(a.docs[i].doc.scroll_x,0.);
        assert!(len<track.w);
        a.drag=Drag::Select;
        a.on_mouse_move(track.r()+60.,a.editor_rect.y+5.);
        assert!(a.docs[i].doc.scroll_x>0.);
        a.on_mouse_move(track.x-80.,a.editor_rect.y+5.);
        assert_eq!(a.docs[i].doc.scroll_x,0.);
        a.drag=Drag::None;
        let d=&mut a.docs[i].doc;
        d.anchor=0; d.caret=800;
        d.insert("short",EditKind::Other);
        a.paint();
        assert!(!a.editor_thumbs.contains_key(&i));
        a.docs[i].doc.undo();
        a.paint();
        assert_eq!(a.editor_thumbs[&i].2,max);
        drop(a);
        let _=DestroyWindow(h);
    }
}

/// The column of `text` at `x` in its layout.
pub(super) fn col_at(layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout, text: &str, x: f32) -> usize {
    let mut trailing = windows::core::BOOL(0);
    let mut inside = windows::core::BOOL(0);
    let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = layout.HitTestPoint(x, 2.0, &mut trailing, &mut inside, &mut m);
    }
    let pos16 = m.textPosition + if trailing.as_bool() { m.length } else { 0 };
    let mut acc = 0u32;
    text.chars().take_while(|c| (acc < pos16, acc += c.len_utf16() as u32).0).count()
}
