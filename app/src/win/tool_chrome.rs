//! Chrome shared by every tool window: the header (title, content tabs, buttons that fade in while
//! the pointer is over the window), its ⋮ options menu, Move To / Maximize, and the icon toolbars.

use super::app::{App, Focus, Hit, Tool};
use super::gfx::{Align, Font, R};
use super::menu::{Action, MenuItem};
use super::paint::HEADER_H;
use super::tools::Anchor;
use crate::icons::{self, Icon};
use std::sync::atomic::{AtomicU8, Ordering};

/// Session and content tabs are 22px pills in the 41px header.
pub const TAB_H: f32 = 22.0;
pub const TOOLBAR_H: f32 = 32.0;

/// Where the user moved each tool window: 0 default, 1 left, 2 bottom, 3 right.
static MOVED: [AtomicU8; Tool::ALL.len()] = [const { AtomicU8::new(0) }; Tool::ALL.len()];

pub fn moved(t: Tool) -> Option<Anchor> {
    match MOVED[t as usize].load(Ordering::Relaxed) {
        1 => Some(Anchor::Left),
        2 => Some(Anchor::Bottom),
        3 => Some(Anchor::Right),
        _ => None,
    }
}

/// Restores the saved places, once at startup.
pub fn load_anchors() {
    for part in crate::state::get("tool_anchors").unwrap_or_default().split(',') {
        if let Some((k, v)) = part.split_once('=')
            && let (Some(t), Ok(v @ 1..=3)) = (Tool::from_key(k), v.parse::<u8>())
            && movable(t)
        {
            MOVED[t as usize].store(v, Ordering::Relaxed);
        }
    }
}

/// Tool windows whose view is tied to their edge stay there: the Project tree, and the consoles,
/// which the shared Run / Debug / Terminal output code finds in the bottom slot.
pub fn movable(t: Tool) -> bool {
    !matches!(t, Tool::Project | Tool::Run | Tool::Debug | Tool::Terminal)
}

/// What an options-menu item does to the window (`Action::ToolView`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    MoveLeft,
    MoveBottom,
    MoveRight,
    Restore,
    Maximize,
    Hide,
}

impl App {
    pub fn tool_view(&mut self, t: Tool, v: View) {
        let to = match v {
            View::Hide => return self.hide_tool(t),
            View::Maximize => {
                self.menu_history.last_tool = Some(t);
                return super::actions::more::toggle_maximize(self);
            }
            View::MoveLeft => 1,
            View::MoveBottom => 2,
            View::MoveRight => 3,
            View::Restore => 0,
        };
        if v == View::Restore {
            for (i, a) in MOVED.iter().enumerate() {
                if a.load(Ordering::Relaxed) != 0 && self.is_tool_open(Tool::ALL[i]) {
                    let t = Tool::ALL[i];
                    self.hide_tool(t);
                    a.store(0, Ordering::Relaxed);
                    self.show_tool(t);
                }
                a.store(0, Ordering::Relaxed);
            }
            (self.project_w, self.right_w, self.bottom_h) = (240.0, 360.0, 280.0);
        } else if movable(t) {
            self.hide_tool(t);
            MOVED[t as usize].store(to, Ordering::Relaxed);
            self.show_tool(t);
        }
        let saved: Vec<String> = Tool::ALL.iter().filter_map(|t| match MOVED[*t as usize].load(Ordering::Relaxed) {
            0 => None,
            v => Some(format!("{}={v}", t.key())),
        }).collect();
        crate::state::set("tool_anchors", &saved.join(","));
    }

    pub fn tool_maximized(&self, t: Tool) -> bool {
        self.menu_history.max.is_some() && self.is_tool_open(t)
    }

    /// The window's own items: they also open from its title, like OpenIDEA's title chevron.
    pub fn tool_own_items(&mut self, t: Tool) -> Vec<MenuItem> {
        match t {
            Tool::Project => self.project_options(),
            // A panel painting its own header is out of the map; asking for it would put an empty
            // one in its place.
            _ if !self.panels.contains_key(&t) => Vec::new(),
            _ => self.with_panel(t, |p, app| p.actions(app).into_iter().map(|(id, icon, name)| MenuItem::new(name, Action::Panel(t,id)).icon(icon)).chain(p.options(app)).collect::<Vec<_>>()).unwrap_or_default(),
        }
    }

    /// The header's ⋮ menu (also its right click): own items, Move To, Maximize, Hide.
    pub fn tool_options_menu(&mut self, t: Tool) -> Vec<MenuItem> {
        let mut v = self.tool_own_items(t);
        if !v.is_empty() {
            v.push(MenuItem::sep());
        }
        let at = t.anchor();
        let mv = |l: &str, a: Anchor, v: View| MenuItem::new(l, Action::ToolView(t, v)).checked(at == a);
        let mut to = Vec::new();
        if movable(t) {
            to = vec![mv("Left", Anchor::Left, View::MoveLeft), mv("Bottom", Anchor::Bottom, View::MoveBottom), mv("Right", Anchor::Right, View::MoveRight), MenuItem::sep()];
        }
        to.push(MenuItem::new("Restore Default Layout", Action::ToolView(t, View::Restore)));
        v.push(MenuItem::sub("Move To", to));
        v.push(MenuItem::new(if self.tool_maximized(t) { "Restore Size" } else { "Maximize" }, Action::ToolView(t, View::Maximize)).key("Ctrl+Shift+'"));
        v.push(MenuItem::sep());
        v.push(MenuItem::new("Hide", Action::ToolView(t, View::Hide)).key("Shift+Escape"));
        v
    }

    /// Mouse down on the empty part of a header: double click maximizes, Shift+click hides.
    pub fn tool_header_press(&mut self, t: Tool, clicks: u32, shift: bool) {
        if shift {
            self.hide_tool(t);
        } else if clicks == 2 {
            self.tool_view(t, View::Maximize);
        }
    }

    /// The part of the window's rect the pointer is in decides whether header buttons show.
    pub fn over_tool(&self, r: R) -> bool {
        r.contains(self.mouse.0, self.mouse.1)
    }

    pub fn panel_header(&mut self, r: R, tool: Tool, buttons: &[(Hit, Icon)]) {
        let t = self.theme;
        // Under everything else in the header: tabs and buttons registered later win.
        self.hit(R::new(r.x, r.y, r.w, HEADER_H), Hit::ToolHeader(tool));
        let custom = App::has_panel(tool) && self.with_panel(tool, |p, app| p.header(app, tool, r)).unwrap_or(false);
        if !custom {
            self.tool_title(r, tool);
        }
        // Header actions fade in on hover, like the original.
        let inside = self.over_tool(r) || self.focus == Focus::Panel(tool);
        let mut all: Vec<(Hit, Icon)> = buttons.to_vec();
        all.push((Hit::ToolOptions(tool), icons::MORE_V));
        all.push((Hit::PanelHide(tool), icons::HIDE));
        let open = self.menu.is_some();
        let mut bx = r.r() - 8.0 - 24.0;
        for (h, ic) in all.into_iter().rev() {
            let br = R::new(bx, r.y + 8.5, 24.0, 24.0);
            if inside || open || self.is_hover(h) {
                self.button_bg(br, h, 6.0);
                self.gfx.icon(ic, t.dark, bx + 4.0, br.y + 4.0, 16.0);
            }
            self.hit(br, h);
            bx -= 24.0 + 2.0;
        }
    }

    /// The bold title; with a chevron when the window has a menu of its own behind it. Returns the
    /// x where content tabs start.
    pub fn tool_title(&mut self, r: R, tool: Tool) -> f32 {
        let t = self.theme;
        let menu = tool == Tool::Project || !matches!(tool, Tool::Run | Tool::Debug) && !self.tool_own_items(tool).is_empty();
        let title = if tool == Tool::Project { self.project_view_title().to_string() } else { tool.title().to_string() };
        let tw = self.gfx.measure(&title, Font::Ui13Bold);
        let tr = R::new(r.x + 8.0, r.y + 8.5, tw + 8.0 + if menu { 16.0 } else { 0.0 }, 24.0);
        if menu {
            self.button_bg(tr, Hit::PanelHeader(tool), 4.0);
            self.gfx.icon(icons::CHEVRON_DOWN, t.dark, tr.x + 4.0 + tw + 2.0, tr.y + 6.0, 12.0);
        }
        self.gfx.text(&title, R::new(tr.x + 4.0, tr.y, tw + 2.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        self.hit(tr, Hit::PanelHeader(tool));
        tr.r() + 8.0
    }

    /// Fill and outline of a selected pill: blue while its window has the focus.
    pub fn tab_colors(&self, focused: bool) -> (u32, u32) {
        match (self.theme.dark, focused && self.active_window) {
            (true, true) => (0x233558ff, 0x2e4d89ff),
            (true, false) => (0x26282cff, 0x40434aff),
            (false, true) => (0xe3ebfeff, 0xa7c5ffff),
            (false, false) => (0xe9eaeeff, 0xd1d3d9ff),
        }
    }

    /// Width `session_tab` takes for a label.
    pub fn session_tab_w(&self, label: &str, suffix: &str, icon: bool, close: bool) -> f32 {
        let s = if suffix.is_empty() { 0.0 } else { self.gfx.measure(suffix, Font::Ui13) + 6.0 };
        10.0 + if icon { 20.0 } else { 0.0 } + self.gfx.measure(label, Font::Ui13) + s + if close { 20.0 } else { 0.0 } + if close { 4.0 } else { 10.0 }
    }

    /// One compact header tab (OpenIDEA's `Tabs variant="compact"`) of width `w`, centred on `cy`.
    #[allow(clippy::too_many_arguments)]
    pub fn session_tab(&mut self, x: f32, cy: f32, w: f32, icon: Option<Icon>, label: &str, suffix: &str, selected: bool, focused: bool, hit: Hit, close: Option<Hit>) {
        let t = self.theme;
        let r = R::new(x, cy - TAB_H / 2.0, w, TAB_H);
        if selected {
            let (bg, line) = self.tab_colors(focused);
            self.gfx.fill_round(r, 6.0, bg);
            self.gfx.stroke_round(r, 6.0, line, 1.0);
        } else if self.is_hover(hit) || close.is_some_and(|c| self.is_hover(c)) {
            self.gfx.fill_round(r, 6.0, t.toolbar_hover);
        }
        let mut lx = r.x + 10.0;
        if let Some(ic) = icon {
            self.gfx.icon(ic, t.dark, lx - 2.0, cy - 8.0, 16.0);
            lx += 18.0;
        }
        let right = r.r() - if close.is_some() { 22.0 } else { 8.0 };
        let lw = self.gfx.measure(label, Font::Ui13).min((right - lx).max(0.0));
        self.gfx.text(label, R::new(lx, r.y, lw + 1.0, r.h), Font::Ui13, t.fg_strong, Align::Left);
        if !suffix.is_empty() {
            self.gfx.text(suffix, R::new(lx + lw + 6.0, r.y, (right - lx - lw - 4.0).max(0.0), r.h), Font::Ui13, t.fg_muted, Align::Left);
        }
        self.hit(r, hit);
        if let Some(c) = close {
            // The close button shows on the selected tab and under the pointer.
            let cr = R::new(r.r() - 21.0, cy - 8.0, 16.0, 16.0);
            if selected || self.is_hover(hit) || self.is_hover(c) {
                self.button_bg(cr, c, 3.0);
                self.gfx.icon(icons::CLOSE, t.dark, cr.x + 2.0, cr.y + 2.0, 12.0);
            }
            self.hit(cr, c);
        }
    }

    /// A 26px toolbar button; a disabled one is faded and has no hit. Returns the next x.
    pub fn tool_button(&mut self, x: f32, y: f32, h: Hit, ic: Icon, enabled: bool, pressed: bool) -> f32 {
        let t = self.theme;
        let b = R::new(x, y, 26.0, 26.0);
        if pressed {
            self.gfx.fill_round(b, 6.0, self.tab_colors(true).0);
        }
        if enabled {
            if !pressed || self.is_hover(h) { self.button_bg(b, h, 6.0) }
            self.hit(b, h);
        }
        self.gfx.icon(ic, t.dark, x + 5.0, y + 5.0, 16.0);
        if !enabled {
            self.gfx.fill(R::new(x + 4.0, y + 4.0, 18.0, 18.0), (t.island & 0xffffff00) | 0x99);
        }
        x + 28.0
    }

    /// The thin rule between toolbar groups. Returns the next x.
    pub fn tool_rule(&mut self, x: f32, y: f32) -> f32 {
        self.gfx.fill(R::new(x + 4.0, y + 5.0, 1.0, 16.0), self.theme.border);
        x + 10.0
    }

    /// OpenIDEA's empty state for a list of hints: lines centred as one left-aligned block. A line
    /// is (text before, link, text after).
    pub fn hint_lines(&mut self, body: R, lines: &[(&str, Option<(&str, Hit)>, &str)]) {
        let t = self.theme;
        let width = |a: &App, l: &(&str, Option<(&str, Hit)>, &str)| a.gfx.measure(l.0, Font::Ui13) + l.1.map_or(0.0, |(s, _)| a.gfx.measure(s, Font::Ui13)) + a.gfx.measure(l.2, Font::Ui13);
        let w = lines.iter().map(|l| width(self, l)).fold(0.0, f32::max);
        let lh = 22.0;
        let mut y = (body.y + (body.h - lh * lines.len() as f32) / 2.0).max(body.y + 4.0).round();
        let x0 = (body.x + (body.w - w) / 2.0).max(body.x + 12.0).round();
        self.gfx.clip(body);
        for (a, link, b) in lines {
            let mut x = x0;
            let aw = self.gfx.measure(a, Font::Ui13);
            self.gfx.text(a, R::new(x, y, aw + 2.0, lh), Font::Ui13, t.fg_muted, Align::Left);
            x += aw;
            if let Some((s, h)) = link {
                let lw = self.gfx.measure(s, Font::Ui13);
                let lr = R::new(x, y, lw, lh);
                self.gfx.text(s, R::new(x, y, lw + 2.0, lh), Font::Ui13, t.link, Align::Left);
                if self.is_hover(*h) {
                    self.gfx.fill(R::new(x, y + lh - 4.0, lw, 1.0), t.link);
                }
                self.hit(lr, *h);
                x += lw;
            }
            self.gfx.text(b, R::new(x, y, self.gfx.measure(b, Font::Ui13) + 2.0, lh), Font::Ui13, t.fg_muted, Align::Left);
            y += lh;
        }
        self.gfx.unclip();
    }
}
