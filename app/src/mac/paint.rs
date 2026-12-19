//! Painting and input for the Islands workbench chrome, ported from `win/paint.rs`: 40px title
//! bar (traffic lights, project and branch widgets, run widget, search, settings), 40px tool
//! window stripes with 30px buttons, 6px island gaps with 10px corners, 41px tool window
//! headers, a 40px editor tab strip and a 32px status bar.

use std::path::PathBuf;

use objc2::{DefinedClass, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSSize, NSString};

use super::{
    Controller,
    gfx::{self, Align, Font, R},
    menu::{self, Entry},
    tools::{Anchor, Tool},
    view::{Role, TITLE_H, TRAFFIC_LIGHTS_W},
};
use crate::icons;

pub(super) const STATUS_H: f64 = 32.0;
pub(super) const STRIPE_W: f64 = 40.0;
pub(super) const GAP: f64 = 6.0;
pub(super) const RADIUS: f64 = 10.0;
pub(super) const HEADER_H: f64 = 41.0;
pub(super) const TABS_H: f64 = 40.0;
pub(super) const ROW_H: f64 = 24.0;

const PROJECT_COLORS: [(u32, u32); 9] = [
    (0xe08855ff, 0xe9806fff),
    (0xb08b14ff, 0xbb7f19ff),
    (0xa1a359ff, 0x87aa59ff),
    (0x3b92b8ff, 0x6183ecff),
    (0x3574f0ff, 0x7a64f0ff),
    (0xc84d8fff, 0xa956cfff),
    (0x955ae0ff, 0xa84de0ff),
    (0x24a394ff, 0x279ccdff),
    (0x5fad65ff, 0x3d968bff),
];

/// The project badge's initials, as the original computes them.
fn initials(name: &str) -> String {
    let caps: Vec<char> = name.chars().filter(|c| c.is_uppercase()).collect();
    if caps.len() >= 2 && name.chars().next().is_some_and(|c| c.is_uppercase()) {
        return caps[..2].iter().collect();
    }
    let words: Vec<&str> = name.split([' ', ',', '-', '_', '.']).filter(|w| !w.is_empty()).collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('?');
        let b = words[words.len() - 1].chars().next().unwrap_or('?');
        return format!("{a}{b}").to_uppercase();
    }
    name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

fn project_color(root: Option<&std::path::Path>, name: &str) -> u32 {
    if let Some(root) = root
        && let Some(v) = crate::state::get(&format!("project.color.{}", root.display()))
    {
        let v = v.trim().to_ascii_lowercase();
        if let Some(hex) = v.strip_prefix('#')
            && hex.len() == 6
            && let Ok(c) = u32::from_str_radix(hex, 16)
        {
            return (c << 8) | 0xff;
        }
        if let Ok(n) = v.parse::<usize>()
            && (1..=9).contains(&n)
        {
            return PROJECT_COLORS[n - 1].0;
        }
    }
    let mut h: i32 = 0;
    for c in name.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    PROJECT_COLORS[(h.unsigned_abs() % 9) as usize].0
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Hit {
    Caption,
    ProjectWidget,
    Branch,
    RunConfig,
    Run,
    Debug,
    Stop,
    RunMore,
    Search,
    Settings,
    Stripe(Tool),
    More,
    PanelHide(Tool),
    ProjLocate,
    ProjCollapse,
    TreeArea,
    TreeRow(usize),
    WelcomeOpen,
    WelcomeNew,
    WelcomeOpenFile,
    StartPage(usize),
    Recent(usize),
    Tab(usize),
    TabClose(usize),
    SplitProject,
    SplitRight,
    SplitBottom,
    StatusCrumb(usize),
    StatusPos,
    StatusSep,
    StatusEnc,
    StatusIndent,
    RunRerun,
    RunStop,
    // Overlay.
    Popup,
    PopupRow(usize),
    PopupTab(usize),
    Backdrop,
}

impl Hit {
    fn tooltip(self) -> Option<String> {
        Some(match self {
            Hit::ProjectWidget => "Projects".into(),
            Hit::Branch => "Git Branch".into(),
            Hit::RunConfig => "Run Configurations".into(),
            Hit::Run => "Run  ⌃R".into(),
            Hit::Debug => "Debug  ⌃D".into(),
            Hit::Stop => "Stop  ⌘F2".into(),
            Hit::RunMore => "More Actions".into(),
            Hit::Search => "Search Everywhere  ⇧⇧".into(),
            Hit::Settings => "IDE and Project Settings".into(),
            Hit::Stripe(tool) => {
                let key = tool.shortcut();
                if key.is_empty() { tool.title().into() } else { format!("{}  {key}", tool.title()) }
            }
            Hit::More => "More Tool Windows".into(),
            Hit::PanelHide(_) => "Hide  ⇧⎋".into(),
            Hit::ProjLocate => "Select Opened File".into(),
            Hit::ProjCollapse => "Collapse All".into(),
            Hit::RunRerun => "Rerun  ⌃R".into(),
            Hit::RunStop => "Stop  ⌘F2".into(),
            Hit::StatusPos => "Go to Line:Column  ⌘L".into(),
            Hit::StatusSep => "Line Separator".into(),
            Hit::StatusEnc => "File Encoding".into(),
            Hit::StatusIndent => "Indentation".into(),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Drag {
    None,
    Project { x: f64, w: f64 },
    Right { x: f64, w: f64 },
    Bottom { y: f64, h: f64 },
    TreeThumb { y: f64, scroll: f64 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Focus {
    Tree,
    Editor,
}

pub(super) struct Layout {
    pub left: Option<R>,
    pub right: Option<R>,
    pub editor: R,
    pub bottom: Option<R>,
}

impl Controller {
    fn size(&self) -> (f64, f64) {
        let size = self.ui().chrome.bounds().size;
        (size.width, size.height)
    }

    fn full_screen(&self) -> bool {
        self.ui().window.styleMask().contains(NSWindowStyleMask::FullScreen)
    }

    pub(super) fn layout(&self, w: f64, h: f64) -> Layout {
        let s = self.ivars();
        let x0 = STRIPE_W;
        let x1 = w - STRIPE_W;
        let y0 = TITLE_H;
        let mut y1 = h - STATUS_H;
        let mut bottom = None;
        if s.bottom_tool.get().is_some() {
            let bh = s.bottom_h.get().clamp(90.0, (y1 - y0 - 120.0).max(90.0));
            bottom = Some(R::new(x0, y1 - bh, x1 - x0, bh));
            y1 -= bh + GAP;
        }
        let mut ex = x0;
        let mut ex1 = x1;
        let mut left = None;
        if s.left_tool.get().is_some() {
            let lw = s.project_w.get().clamp(120.0, (x1 - x0 - 200.0).max(120.0));
            left = Some(R::new(x0, y0, lw, y1 - y0));
            ex += lw + GAP;
        }
        let mut right = None;
        if s.right_tool.get().is_some() {
            let rw = s.right_w.get().clamp(160.0, (ex1 - ex - 200.0).max(160.0));
            right = Some(R::new(x1 - rw, y0, rw, y1 - y0));
            ex1 -= rw + GAP;
        }
        Layout { left, right, editor: R::new(ex, y0, (ex1 - ex).max(0.0), (y1 - y0).max(0.0)), bottom }
    }

    /// Places the AppKit subviews (active editor, console) inside their islands.
    pub(super) fn layout_views(&self) {
        let Some(ui) = self.ivars().ui.get() else { return };
        let (w, h) = self.size();
        let lay = self.layout(w, h);
        if let Some(editor) = self.active_editor() {
            let r = lay.editor;
            let body = R::new(r.x + 2.0, r.y + TABS_H + 1.0, (r.w - 4.0).max(0.0), (r.h - TABS_H - 1.0 - RADIUS / 2.0).max(0.0));
            editor.scroll.setFrame(body.ns());
            editor.scroll.setHidden(false);
        }
        let console = &ui.console.scroll;
        match (lay.bottom, self.ivars().bottom_tool.get()) {
            (Some(b), Some(Tool::Run)) if self.ivars().runner.get().is_some() => {
                let body = R::new(b.x + 2.0, b.y + HEADER_H, (b.w - 4.0).max(0.0), (b.h - HEADER_H - RADIUS / 2.0).max(0.0));
                console.setFrame(body.ns());
                if console.isHidden() {
                    console.setHidden(false);
                    ui.console.revision.set(None);
                    self.update_console();
                }
            }
            _ => console.setHidden(true),
        }
        self.layout_quick_field();
        self.repaint();
    }

    fn hit(&self, r: R, h: Hit) {
        let list = if self.ivars().painting.get() == Role::Title { &self.ivars().title_hits } else { &self.ivars().hits };
        list.borrow_mut().push((r, h));
    }

    fn is_hover(&self, h: Hit) -> bool {
        self.ivars().hover.get() == Some(h)
    }

    fn button_bg(&self, r: R, h: Hit, radius: f64) {
        let t = self.theme();
        if self.ivars().pressed.get() == Some(h) && self.is_hover(h) {
            gfx::fill_round(r, radius, t.toolbar_pressed);
        } else if self.is_hover(h) {
            gfx::fill_round(r, radius, t.toolbar_hover);
        }
    }

    fn project_label(&self) -> String {
        self.ivars().root.borrow().as_ref().map(|root| root.name.clone()).unwrap_or_else(|| "Osiris".into())
    }

    // ------------------------------------------------------------------ frame

    pub(super) fn paint(&self, size: NSSize) {
        let (w, h) = (size.width, size.height);
        let t = self.theme();
        self.ivars().painting.set(Role::Base);
        self.ivars().hits.borrow_mut().clear();
        gfx::fill(R::new(0.0, 0.0, w, h), t.frame);
        self.paint_project_tint(w);
        // In full screen AppKit hides its title bar; the widgets move into the content view.
        if self.full_screen() {
            self.paint_titlebar(w);
        }
        let lay = self.layout(w, h);
        self.paint_stripes(w, h);
        if let Some(r) = lay.left {
            self.paint_left(r);
            self.hit(R::new(r.r(), r.y, GAP, r.h), Hit::SplitProject);
        }
        if let Some(r) = lay.right {
            gfx::fill_round(r, RADIUS, t.island);
            let tool = self.ivars().right_tool.get().unwrap_or(Tool::Notifications);
            self.paint_placeholder(r, tool);
            self.hit(R::new(r.x - GAP, r.y, GAP, r.h), Hit::SplitRight);
        }
        self.paint_editor(lay.editor);
        if let Some(r) = lay.bottom {
            self.paint_bottom(r);
            self.hit(R::new(r.x, r.y - GAP, r.w, GAP), Hit::SplitBottom);
        }
        self.paint_status(w, h);
    }

    /// The project colour glow under the title bar and stripes (Settings › Appearance ›
    /// "Use project colors in main toolbar"), centred on the project badge.
    fn paint_project_tint(&self, w: f64) {
        let o = crate::state::options();
        if !o.appearance.project_colors_in_toolbar {
            return;
        }
        let root = self.ivars().root.borrow().as_ref().map(|root| root.path.clone());
        let Some(root) = root else { return };
        let c = project_color(Some(&root), &self.project_label());
        let strength = (o.appearance.project_color_strength.clamp(10, 70) as f64 / 100.0 * 255.0).round() as u32;
        let cx = self.title_left() + 20.0;
        gfx::radial(R::new(0.0, 0.0, w, 300.0), cx, 0.0, 600.0, 300.0, (c & 0xffffff00) | strength);
    }

    /// The title bar widgets, drawn over the content view's title bar background.
    pub(super) fn paint_title_view(&self, size: NSSize) {
        self.ivars().title_hits.borrow_mut().clear();
        if self.full_screen() {
            return;
        }
        self.ivars().painting.set(Role::Title);
        self.paint_titlebar(size.width);
        self.ivars().painting.set(Role::Base);
    }

    fn title_left(&self) -> f64 {
        if self.full_screen() { 10.0 } else { TRAFFIC_LIGHTS_W }
    }

    // --------------------------------------------------------------- titlebar

    fn paint_titlebar(&self, w: f64) {
        let t = self.theme();
        let dark = t.dark;
        self.hit(R::new(0.0, 0.0, w, TITLE_H), Hit::Caption);
        let by = 5.0;
        let mut x = self.title_left();

        // Project widget: badge, name, chevron.
        let name = self.project_label();
        let tw = gfx::measure(&name, Font::Ui13Bold);
        let pw = 8.0 + 20.0 + 8.0 + tw + 2.0 + 16.0 + 4.0;
        let pr = R::new(x, by, pw, 30.0);
        self.button_bg(pr, Hit::ProjectWidget, 6.0);
        let root = self.ivars().root.borrow().as_ref().map(|root| root.path.clone());
        let badge = R::new(x + 8.0, by + 5.0, 20.0, 20.0);
        gfx::fill_round(badge, 4.0, project_color(root.as_deref(), &name));
        gfx::text(&initials(&name), badge, Font::Badge, 0xffffffff, Align::Center);
        gfx::text(&name, R::new(x + 36.0, by, tw + 2.0, 30.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        gfx::icon(icons::CHEVRON_DOWN, dark, x + 36.0 + tw + 2.0, by + 7.0, 16.0);
        self.hit(pr, Hit::ProjectWidget);
        x += pw + 6.0;

        let branch = self.ivars().branch.borrow().clone();
        if let Some(branch) = branch {
            let tw = gfx::measure(&branch, Font::Ui13);
            let bw = 8.0 + 16.0 + 6.0 + tw + 2.0 + 16.0 + 4.0;
            let br = R::new(x, by, bw, 30.0);
            self.button_bg(br, Hit::Branch, 6.0);
            gfx::icon(icons::BRANCH, dark, x + 8.0, by + 7.0, 16.0);
            gfx::text(&branch, R::new(x + 30.0, by, tw + 2.0, 30.0), Font::Ui13, t.fg_strong, Align::Left);
            gfx::icon(icons::CHEVRON_DOWN, dark, x + 30.0 + tw + 2.0, by + 7.0, 16.0);
            self.hit(br, Hit::Branch);
        }

        // Right side: settings, search, run widget.
        let mut rx = w - 10.0 - 30.0;
        let sr = R::new(rx, by, 30.0, 30.0);
        self.button_bg(sr, Hit::Settings, 6.0);
        gfx::icon(icons::SETTINGS, dark, rx + 5.0, by + 5.0, 20.0);
        self.hit(sr, Hit::Settings);
        rx -= 6.0 + 30.0;
        let qr = R::new(rx, by, 30.0, 30.0);
        self.button_bg(qr, Hit::Search, 6.0);
        gfx::icon(icons::SEARCH, dark, rx + 5.0, by + 5.0, 20.0);
        self.hit(qr, Hit::Search);

        let running = self.is_running();
        rx -= 10.0 + 30.0;
        let mr = R::new(rx, by, 30.0, 30.0);
        self.button_bg(mr, Hit::RunMore, 6.0);
        gfx::icon(icons::MORE_V, dark, rx + 7.0, by + 7.0, 16.0);
        self.hit(mr, Hit::RunMore);
        rx -= 34.0;
        if running {
            let st = R::new(rx, by, 30.0, 30.0);
            gfx::fill_round(st, 6.0, if self.is_hover(Hit::Stop) { (t.danger & 0xffffff00) | 0xd0 } else { t.danger });
            gfx::stroke_round(R::new(rx + 8.5, by + 8.5, 13.0, 13.0), 2.0, 0xffffffff, 1.4);
            self.hit(st, Hit::Stop);
        } else {
            let dr = R::new(rx, by, 30.0, 30.0);
            self.button_bg(dr, Hit::Debug, 6.0);
            gfx::icon(icons::DEBUG, dark, rx + 7.0, by + 7.0, 16.0);
            self.hit(dr, Hit::Debug);
        }
        rx -= 34.0;
        let rr = R::new(rx, by, 30.0, 30.0);
        if running {
            gfx::fill_round(rr, 6.0, if self.is_hover(Hit::Run) { (t.success & 0xffffff00) | 0xd0 } else { t.success });
            gfx::icon(icons::RERUN, true, rx + 7.0, by + 7.0, 16.0);
        } else {
            self.button_bg(rr, Hit::Run, 6.0);
            gfx::icon(icons::RUN, dark, rx + 7.0, by + 7.0, 16.0);
        }
        self.hit(rr, Hit::Run);

        let editor = self.active_editor();
        let title = self
            .ivars()
            .run_title
            .borrow()
            .clone()
            .filter(|_| running)
            .or_else(|| editor.as_ref().map(|e| e.name()))
            .unwrap_or_else(|| "Current File".into());
        let tw = gfx::measure(&title, Font::Ui13).min(220.0);
        let cw = 8.0 + 16.0 + 6.0 + tw + 2.0 + 16.0 + 4.0;
        rx -= 6.0 + cw;
        let left_limit = x + 8.0;
        if rx > left_limit {
            let cr = R::new(rx, by, cw, 30.0);
            self.button_bg(cr, Hit::RunConfig, 6.0);
            let ic = if title == "Current File" { icons::FT_TEXT } else { icons::for_file(&title) };
            gfx::icon(ic, dark, rx + 8.0, by + 7.0, 16.0);
            gfx::text(&title, R::new(rx + 30.0, by, tw + 2.0, 30.0), Font::Ui13, t.fg_strong, Align::Left);
            gfx::icon(icons::CHEVRON_DOWN, dark, rx + 30.0 + tw + 2.0, by + 7.0, 16.0);
            if running {
                gfx::ellipse(rx + 22.0, by + 8.5, 3.5, t.success);
            }
            self.hit(cr, Hit::RunConfig);
        }
    }

    // ---------------------------------------------------------------- stripes

    fn tool_open(&self, tool: Tool) -> bool {
        let s = self.ivars();
        s.left_tool.get() == Some(tool) || s.right_tool.get() == Some(tool) || s.bottom_tool.get() == Some(tool)
    }

    fn on_stripe(&self, tool: Tool) -> bool {
        !matches!(tool, Tool::Commit | Tool::Git) || self.ivars().branch.borrow().is_some()
    }

    fn paint_stripes(&self, w: f64, h: f64) {
        let t = self.theme();
        let mut y = TITLE_H + 6.0;
        let left: Vec<Tool> = Tool::LEFT.into_iter().filter(|tool| self.on_stripe(*tool)).collect();
        for (i, tool) in left.iter().enumerate() {
            let prev = i.checked_sub(1).map(|p| left[p]);
            if matches!(prev, Some(Tool::Project | Tool::Commit)) && !matches!(tool, Tool::Commit) {
                gfx::fill(R::new(8.0, y - 5.0, 24.0, 1.0), t.border_popup);
                y += 1.0;
            }
            self.stripe_button(5.0, y, *tool);
            y += 40.0;
        }
        let more = R::new(5.0, y, 30.0, 30.0);
        self.button_bg(more, Hit::More, 6.0);
        gfx::icon(icons::MORE_H, t.dark, 10.0, y + 5.0, 20.0);
        self.hit(more, Hit::More);

        let mut y = h - STATUS_H - 6.0 - 30.0;
        for tool in Tool::BOTTOM.into_iter().rev().filter(|tool| self.on_stripe(*tool)) {
            if y < more.b() + 8.0 {
                break;
            }
            self.stripe_button(5.0, y, tool);
            y -= 40.0;
        }
        let rx = w - STRIPE_W + 5.0;
        let mut y = TITLE_H + 6.0;
        for tool in Tool::RIGHT {
            if y + 30.0 > h - STATUS_H {
                break;
            }
            self.stripe_button(rx, y, tool);
            y += 40.0;
        }
    }

    fn stripe_button(&self, x: f64, y: f64, tool: Tool) {
        let t = self.theme();
        let r = R::new(x, y, 30.0, 30.0);
        if self.tool_open(tool) {
            gfx::fill_round(r, 6.0, t.stripe_selected);
        } else {
            self.button_bg(r, Hit::Stripe(tool), 6.0);
        }
        gfx::icon(tool.icon(), t.dark, x + 5.0, y + 5.0, 20.0);
        if tool == Tool::Run && self.is_running() {
            gfx::ellipse(x + 24.0, y + 7.0, 3.5, t.success);
        }
        self.hit(r, Hit::Stripe(tool));
    }

    // ----------------------------------------------------------------- panels

    fn panel_header(&self, r: R, tool: Tool, buttons: &[(Hit, icons::Icon)]) -> f64 {
        let t = self.theme();
        let title = tool.title();
        let tw = gfx::measure(title, Font::Ui13Bold);
        let tr = R::new(r.x + 8.0, r.y + 8.5, tw + 8.0, 24.0);
        gfx::text(title, R::new(tr.x + 4.0, tr.y, tw + 2.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        // Header actions fade in on hover, like the original.
        let (mx, my) = self.ivars().mouse.get();
        let inside = r.contains(mx, my) && my < r.y + HEADER_H;
        let mut bx = r.r() - 8.0 - 24.0;
        let mut all: Vec<(Hit, icons::Icon)> = buttons.to_vec();
        all.push((Hit::PanelHide(tool), icons::HIDE));
        for (h, ic) in all.into_iter().rev() {
            let br = R::new(bx, r.y + 8.5, 24.0, 24.0);
            if inside || self.is_hover(h) || matches!(h, Hit::RunStop | Hit::RunRerun) {
                self.button_bg(br, h, 6.0);
                gfx::icon(ic, t.dark, bx + 4.0, br.y + 4.0, 16.0);
            }
            self.hit(br, h);
            bx -= 24.0 + 4.0;
        }
        tr.r()
    }

    fn paint_left(&self, r: R) {
        let t = self.theme();
        gfx::fill_round(r, RADIUS, t.island);
        let tool = self.ivars().left_tool.get().unwrap_or(Tool::Project);
        if tool != Tool::Project {
            self.paint_placeholder(r, tool);
            return;
        }
        self.panel_header(r, Tool::Project, &[(Hit::ProjLocate, icons::LOCATE), (Hit::ProjCollapse, icons::COLLAPSE_ALL)]);
        let body = R::new(r.x, r.y + HEADER_H, r.w, r.h - HEADER_H - 4.0);
        self.hit(body, Hit::TreeArea);
        let rows = self.ivars().rows.borrow();
        if rows.is_empty() {
            let br = R::new(body.x + 24.0, body.y + 24.0, body.w - 48.0, 28.0);
            self.ui_button(br, "Open Project…", true, Hit::WelcomeOpen);
            return;
        }
        let max_scroll = (rows.len() as f64 * ROW_H + 8.0 - body.h).max(0.0);
        let scroll = self.ivars().tree_scroll.get().clamp(0.0, max_scroll);
        self.ivars().tree_scroll.set(scroll);
        gfx::clip(body);
        let first = (scroll / ROW_H) as usize;
        let visible = (body.h / ROW_H) as usize + 2;
        let focused = self.ivars().focus.get() == Focus::Tree && self.ui().window.isKeyWindow();
        let selected = self.ivars().tree_sel.get();
        for (i, row) in rows.iter().enumerate().skip(first).take(visible) {
            let y = body.y + 4.0 + i as f64 * ROW_H - scroll;
            let row_r = R::new(r.x + 6.0, y, r.w - 12.0, ROW_H);
            if selected == Some(i) {
                gfx::fill_round(row_r, 4.0, if focused { t.tree_selected } else { t.tree_selected_inactive });
            } else if self.is_hover(Hit::TreeRow(i)) {
                gfx::fill_round(row_r, 4.0, t.tree_hover);
            }
            let x = r.x + 12.0 + row.depth as f64 * 18.0;
            if row.is_dir || row.nested {
                gfx::icon(if row.expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, y + 4.0, 16.0);
            }
            let ic = if row.depth == 0 { icons::MODULE } else if row.is_dir { icons::FOLDER } else { icons::for_file(&row.name) };
            gfx::icon(ic, t.dark, x + 18.0, y + 4.0, 16.0);
            let label_x = x + 18.0 + 16.0 + 5.0;
            let font = if row.depth == 0 { Font::Ui13Bold } else { Font::Ui13 };
            let lw = gfx::measure(&row.name, font);
            gfx::text(&row.name, R::new(label_x, y, (r.r() - 8.0 - label_x).max(0.0), ROW_H), font, t.fg_strong, Align::Left);
            if row.depth == 0 {
                let path = tilde(&row.path);
                let px = label_x + lw + 6.0;
                gfx::text(&path, R::new(px, y, (r.r() - 8.0 - px).max(0.0), ROW_H), Font::Ui13, t.fg_muted, Align::Left);
            }
            self.hit(row_r, Hit::TreeRow(i));
        }
        gfx::unclip();
        let content = rows.len() as f64 * ROW_H + 8.0;
        drop(rows);
        self.vscroll(body, content, scroll);
    }

    fn vscroll(&self, r: R, content: f64, scroll: f64) {
        if content <= r.h {
            return;
        }
        let t = self.theme();
        let th = (r.h * r.h / content).max(24.0).min(r.h * 0.95);
        let ty = r.y + (r.h - th) * (scroll / (content - r.h)).clamp(0.0, 1.0);
        let (mx, my) = self.ivars().mouse.get();
        let hot = R::new(r.r() - 12.0, r.y, 12.0, r.h).contains(mx, my) || matches!(self.ivars().drag.get(), Drag::TreeThumb { .. });
        if !hot && !r.contains(mx, my) {
            return;
        }
        let w = if hot { 8.0 } else { 6.0 };
        gfx::fill_round(R::new(r.r() - w - 3.0, ty, w, th), w / 2.0, if hot { t.scrollbar_thumb_hover } else { t.scrollbar_thumb });
    }

    /// Tool windows the macOS preview doesn't have yet keep their island and say so.
    fn paint_placeholder(&self, r: R, tool: Tool) {
        let t = self.theme();
        self.panel_header(r, tool, &[]);
        let body = R::new(r.x + 16.0, r.y + HEADER_H, r.w - 32.0, r.h - HEADER_H);
        let message = format!("{} is coming to the macOS preview", tool.title());
        gfx::text(&message, R::new(body.x, body.y + body.h / 2.0 - 30.0, body.w, 20.0), Font::Ui13, t.fg_muted, Align::Center);
        gfx::text("It works in the Windows build today.", R::new(body.x, body.y + body.h / 2.0 - 8.0, body.w, 20.0), Font::Ui12, t.fg_faint, Align::Center);
    }

    fn ui_button(&self, r: R, label: &str, primary: bool, hit: Hit) {
        let t = self.theme();
        let hot = self.is_hover(hit);
        if primary {
            gfx::fill_round(r, 4.0, if hot { (t.accent & 0xffffff00) | 0xe0 } else { t.accent });
            gfx::text(label, r, Font::Ui13, 0xffffffff, Align::Center);
        } else {
            gfx::fill_round(r, 4.0, if hot { t.toolbar_hover } else { t.button_bg });
            gfx::stroke_round(r, 4.0, t.border_popup, 1.0);
            gfx::text(label, r, Font::Ui13, t.fg_strong, Align::Center);
        }
        self.hit(r, hit);
    }

    // ----------------------------------------------------------------- editor

    fn paint_editor(&self, r: R) {
        let t = self.theme();
        gfx::fill_round(r, RADIUS, t.island);
        if self.ivars().editors.borrow().is_empty() {
            self.paint_welcome(r);
            return;
        }
        self.paint_tabs(R::new(r.x, r.y, r.w, TABS_H));
        gfx::fill(R::new(r.x, r.y + TABS_H, r.w, 1.0), t.border);
    }

    fn paint_welcome(&self, r: R) {
        let t = self.theme();
        let cx = r.x + r.w / 2.0;
        if self.ivars().root.borrow().is_none() && r.w >= 520.0 && r.h >= 200.0 {
            let left = (cx - 355.0).max(r.x + 12.0);
            let top = (r.y + r.h * 0.25 - 60.0).max(r.y + 10.0);
            let x = left + 162.0;
            let width = (r.r() - x - 12.0).min(540.0);
            gfx::text("Osiris", R::new(left + 10.0, top, 130.0, 30.0), Font::Ui13Bold, t.fg_strong, Align::Left);
            for (i, label) in ["Projects", "Customize", "Plugins"].iter().enumerate() {
                let row = R::new(left, top + 46.0 + i as f64 * 34.0, 144.0, 32.0);
                let hit = Hit::StartPage(i);
                if i == 0 {
                    gfx::fill_round(row, 5.0, t.tab_selected);
                } else if self.is_hover(hit) {
                    gfx::fill_round(row, 5.0, t.toolbar_hover);
                }
                gfx::text(label, row.inset(10.0, 0.0), Font::Ui13, t.fg_strong, Align::Left);
                if i != 0 {
                    self.hit(row, hit);
                }
            }
            let bw = width / 3.0;
            for (i, (label, hit)) in [("New Project", Hit::WelcomeNew), ("Open", Hit::WelcomeOpen), ("Open File", Hit::WelcomeOpenFile)]
                .into_iter()
                .enumerate()
            {
                self.ui_button(R::new(x + i as f64 * bw, top, bw - 6.0, 30.0), label, i == 0, hit);
            }
            gfx::text("Recent Projects", R::new(x, top + 42.0, width, 24.0), Font::Ui12, t.fg_muted, Align::Left);
            let recent = crate::state::recent_projects();
            if recent.is_empty() {
                gfx::text("Projects you open appear here.", R::new(x, top + 72.0, width, 24.0), Font::Ui13, t.fg_faint, Align::Left);
            }
            for (i, path) in recent.iter().enumerate() {
                let row = R::new(x, top + 72.0 + i as f64 * 49.0, width, 47.0);
                if row.b() > r.b() {
                    break;
                }
                let hit = Hit::Recent(i);
                if self.is_hover(hit) {
                    gfx::fill_round(row, 5.0, t.toolbar_hover);
                }
                let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let badge = R::new(x + 8.0, row.y + 12.0, 24.0, 24.0);
                gfx::fill_round(badge, 5.0, project_color(Some(path), &name));
                gfx::text(&initials(&name), badge, Font::Badge, 0xffffffff, Align::Center);
                gfx::text(&name, R::new(x + 42.0, row.y + 4.0, width - 50.0, 20.0), Font::Ui13, t.fg_strong, Align::Left);
                gfx::text(&tilde(path), R::new(x + 42.0, row.y + 23.0, width - 50.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
                self.hit(row, hit);
            }
            return;
        }
        let cy = r.y + r.h / 2.0 - 60.0;
        let rows: &[(&str, &str)] = if self.ivars().root.borrow().is_some() {
            &[
                ("Search Everywhere", "Double ⇧"),
                ("Go to File", "⇧⌘O"),
                ("Recent Files", "⌘E"),
                ("Run", "⌃R"),
                ("Drop files here to open them", ""),
            ]
        } else {
            &[("Open", "⌘O"), ("Open File", "⇧⌘O"), ("Drop a folder here to open it", "")]
        };
        for (i, (a, b)) in rows.iter().enumerate() {
            let y = cy + i as f64 * 28.0;
            if b.is_empty() {
                gfx::text(a, R::new(r.x, y, r.w, 24.0), Font::Ui13, t.fg_muted, Align::Center);
            } else {
                gfx::text(a, R::new(r.x, y, cx - r.x - 8.0, 24.0), Font::Ui13, t.fg_muted, Align::Right);
                gfx::text(b, R::new(cx + 8.0, y, r.w / 2.0 - 8.0, 24.0), Font::Ui13, t.link, Align::Left);
            }
        }
    }

    fn tab_width(&self, title: &str) -> f64 {
        8.0 + 20.0 + gfx::measure(title, Font::Ui13) + 18.0 + 2.0
    }

    fn tab_title(&self, index: usize) -> (String, bool) {
        let editors = self.ivars().editors.borrow();
        let editor = &editors[index];
        let mut title = editor.name();
        let duplicate = editors.iter().enumerate().any(|(j, other)| j != index && other.path.file_name() == editor.path.file_name());
        if duplicate && let Some(parent) = editor.path.parent().and_then(|p| p.file_name()) {
            title.push_str(&format!(" ({})", parent.to_string_lossy()));
        }
        (title, editor.dirty.get())
    }

    pub(super) fn ensure_tab_visible(&self, index: usize) {
        let (w, h) = self.size();
        let strip = self.layout(w, h).editor;
        let mut x = 4.0;
        for i in 0..self.ivars().editors.borrow().len() {
            let (title, _) = self.tab_title(i);
            let tw = self.tab_width(&title);
            if i == index {
                let scroll = self.ivars().tab_scroll.get();
                if x < scroll {
                    self.ivars().tab_scroll.set(x - 4.0);
                } else if x + tw > scroll + strip.w - 8.0 {
                    self.ivars().tab_scroll.set(x + tw - strip.w + 8.0);
                }
                break;
            }
            x += tw + 4.0;
        }
    }

    fn paint_tabs(&self, strip: R) {
        let t = self.theme();
        let count = self.ivars().editors.borrow().len();
        let total: f64 = (0..count).map(|i| self.tab_width(&self.tab_title(i).0) + 4.0).sum::<f64>() + 4.0;
        let scroll = self.ivars().tab_scroll.get().clamp(0.0, (total - strip.w).max(0.0));
        self.ivars().tab_scroll.set(scroll);
        let mut x = strip.x + 4.0 - scroll;
        let active = self.ivars().active.get();
        let focused = self.ivars().focus.get() == Focus::Editor && self.ui().window.isKeyWindow();
        gfx::clip(R::new(strip.x + 1.0, strip.y, strip.w - 2.0, strip.h));
        for i in 0..count {
            let (title, dirty) = self.tab_title(i);
            let w = self.tab_width(&title);
            let tr = R::new(x, strip.y + 6.0, w, 28.0);
            if tr.r() >= strip.x && tr.x <= strip.r() {
                if i == active {
                    let (bg, edge) = match (focused, t.dark) {
                        (true, false) => (t.tab_selected, 0xa7c5ffff),
                        (true, true) => (t.tab_selected, 0x2e4d89ff),
                        (false, false) => (t.tab_selected_inactive, 0xd1d3d9ff),
                        (false, true) => (t.tab_selected_inactive, 0x393b40ff),
                    };
                    gfx::fill_round(tr, 6.0, bg);
                    gfx::stroke_round(tr, 6.0, edge, 1.0);
                } else if self.is_hover(Hit::Tab(i)) || self.is_hover(Hit::TabClose(i)) {
                    gfx::fill_round(tr, 6.0, t.toolbar_hover);
                }
                let name = self.ivars().editors.borrow()[i].name();
                gfx::icon(icons::for_file(&name), t.dark, x + 8.0, tr.y + 7.0, 14.0);
                gfx::text(&title, R::new(x + 28.0, tr.y, gfx::measure(&title, Font::Ui13) + 2.0, 28.0), Font::Ui13, t.fg_strong, Align::Left);
                let close = R::new(tr.r() - 20.0, tr.y + 6.0, 16.0, 16.0);
                let show_close = i == active || self.is_hover(Hit::Tab(i)) || self.is_hover(Hit::TabClose(i));
                if show_close {
                    if self.is_hover(Hit::TabClose(i)) {
                        gfx::fill_round(close, 4.0, t.toolbar_hover);
                    }
                    gfx::icon(icons::CLOSE, t.dark, close.x + 2.5, close.y + 2.5, 11.0);
                } else if dirty {
                    gfx::ellipse(close.x + 8.0, close.y + 8.0, 3.0, t.fg_muted);
                }
                if dirty && show_close {
                    gfx::ellipse(x + 6.0, tr.y + 6.0, 2.5, t.accent);
                }
                let left = tr.x.max(strip.x);
                let right = tr.r().min(strip.r());
                if right > left {
                    self.hit(R::new(left, tr.y, right - left, tr.h), Hit::Tab(i));
                }
                if close.x >= strip.x && close.r() <= strip.r() {
                    self.hit(close, Hit::TabClose(i));
                }
            }
            x += w + 4.0;
        }
        gfx::unclip();
    }

    // ----------------------------------------------------------------- bottom

    fn paint_bottom(&self, r: R) {
        let t = self.theme();
        gfx::fill_round(r, RADIUS, t.island);
        let tool = self.ivars().bottom_tool.get().unwrap_or(Tool::Run);
        if tool != Tool::Run {
            self.paint_placeholder(r, tool);
            return;
        }
        let running = self.is_running();
        let buttons: Vec<(Hit, icons::Icon)> = if self.ivars().runner.get().is_some() {
            vec![(Hit::RunRerun, icons::RERUN), (Hit::RunStop, icons::STOP)]
        } else {
            Vec::new()
        };
        let after = self.panel_header(r, Tool::Run, &buttons);
        let title = self.ivars().run_title.borrow().clone();
        if let Some(title) = title {
            let tw = gfx::measure(&title, Font::Ui13);
            let chip = R::new(after + 6.0, r.y + 8.5, 8.0 + 16.0 + 6.0 + tw + 10.0, 24.0);
            gfx::fill_round(chip, 6.0, t.tab_selected_inactive);
            gfx::icon(icons::for_file(&title), t.dark, chip.x + 8.0, chip.y + 4.0, 16.0);
            gfx::text(&title, R::new(chip.x + 30.0, chip.y, tw + 2.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
            if running {
                gfx::ellipse(chip.x + 22.0, chip.y + 5.0, 3.0, t.success);
            }
        } else {
            let body = R::new(r.x, r.y + HEADER_H, r.w, r.h - HEADER_H);
            gfx::text("Run a file with ⌃R to see its output here.", R::new(body.x, body.y + body.h / 2.0 - 20.0, body.w, 20.0), Font::Ui13, t.fg_muted, Align::Center);
        }
        if !running && buttons.len() == 2 {
            // Stop is dimmed when nothing runs; cover it with the island colour.
            let stop = self.ivars().hits.borrow().iter().rev().find(|(_, h)| *h == Hit::RunStop).map(|(r, _)| *r);
            if let Some(stop) = stop {
                gfx::fill((stop).inset(2.0, 2.0), (t.island & 0xffffff00) | 0x99);
            }
        }
    }

    // ----------------------------------------------------------------- status

    fn paint_status(&self, w: f64, h: f64) {
        let t = self.theme();
        let y = h - STATUS_H;
        let sh = STATUS_H - 3.0;
        let editor = self.active_editor();
        let right = if editor.is_some() { w - 360.0 } else { w - 12.0 };
        let status = self.ivars().status.borrow().clone();
        if let Some((message, at)) = status.filter(|(_, at)| at.elapsed() < super::FLASH) {
            let _ = at;
            gfx::text(&message, R::new(12.0, y, (right - 12.0).max(0.0), sh), Font::Ui13, t.fg_secondary, Align::Left);
        } else {
            self.paint_crumbs(y, right);
        }
        let Some(editor) = editor else { return };
        let (line, column, selected) = editor.caret();
        let indent = if crate::state::options().editor.insert_spaces {
            format!("{} spaces", crate::state::options().editor.tab_size)
        } else {
            "Tab".into()
        };
        let position = if selected > 0 { format!("{line}:{column} ({selected} chars)") } else { format!("{line}:{column}") };
        let items = [
            (Hit::StatusPos, position),
            (Hit::StatusSep, editor.line_separator().to_owned()),
            (Hit::StatusEnc, editor.encoding().to_owned()),
            (Hit::StatusIndent, indent),
        ];
        let lang = editor.language.borrow().clone();
        let mut rx = w - 10.0;
        if !lang.is_empty() {
            let lw = gfx::measure(&lang, Font::Ui13);
            rx -= lw + 8.0;
            gfx::text(&lang, R::new(rx + 4.0, y, lw + 2.0, sh), Font::Ui13, t.fg_muted, Align::Left);
        }
        for (hit, s) in items.into_iter().rev() {
            let sw = gfx::measure(&s, Font::Ui13);
            rx -= sw + 8.0 + 4.0;
            let r = R::new(rx, y + 4.0, sw + 8.0, sh - 8.0);
            if self.is_hover(hit) {
                gfx::fill_round(r, 4.0, t.toolbar_hover);
            }
            gfx::text(&s, R::new(rx + 4.0, y, sw + 2.0, sh), Font::Ui13, t.fg_muted, Align::Left);
            self.hit(r, hit);
        }
    }

    fn crumbs(&self) -> Vec<(String, PathBuf)> {
        let root = self.ivars().root.borrow();
        let Some(root) = root.as_ref() else { return Vec::new() };
        let mut crumbs = vec![(root.name.clone(), root.path.clone())];
        let target = self
            .active_editor()
            .map(|editor| editor.path.clone())
            .or_else(|| self.ivars().tree_sel.get().and_then(|i| self.ivars().rows.borrow().get(i).map(|row| row.path.clone())));
        if let Some(target) = target
            && let Ok(rel) = target.strip_prefix(&root.path)
        {
            let mut path = root.path.clone();
            for part in rel.components() {
                path.push(part);
                crumbs.push((part.as_os_str().to_string_lossy().into_owned(), path.clone()));
            }
        }
        crumbs
    }

    fn paint_crumbs(&self, y: f64, right: f64) {
        let t = self.theme();
        let h = STATUS_H - 3.0;
        let mut x = 10.0;
        for (i, (name, _)) in self.crumbs().iter().enumerate() {
            let cw = gfx::measure(name, Font::Ui13);
            if x + cw + 24.0 > right {
                break;
            }
            if i > 0 {
                gfx::icon(icons::CHEVRON_RIGHT, t.dark, x, y + (h - 16.0) / 2.0, 16.0);
                x += 16.0;
            }
            let r = R::new(x, y + 4.0, cw + 8.0, h - 8.0);
            if self.is_hover(Hit::StatusCrumb(i)) {
                gfx::fill_round(r, 4.0, t.toolbar_hover);
            }
            gfx::text(name, R::new(x + 4.0, y, cw + 2.0, h), Font::Ui13, t.fg_secondary, Align::Left);
            self.hit(r, Hit::StatusCrumb(i));
            x += cw + 8.0;
        }
    }

    // ------------------------------------------------------------------ input

    fn hit_at(&self, role: Role, (x, y): (f64, f64)) -> Option<Hit> {
        let hits = match role {
            Role::Base => self.ivars().hits.borrow(),
            Role::Title => self.ivars().title_hits.borrow(),
            Role::Overlay => self.ivars().overlay_hits.borrow(),
        };
        // Later hits paint on top of earlier ones.
        hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    pub(super) fn mouse_moved(&self, role: Role, p: Option<(f64, f64)>) {
        let s = self.ivars();
        // The title view tracks the title bar; the base view sees the same moves underneath.
        if role == Role::Base && !self.full_screen() && p.is_some_and(|p| p.1 < TITLE_H) {
            return;
        }
        if role == Role::Title && p.is_none() && s.mouse.get().1 >= TITLE_H {
            return;
        }
        s.mouse.set(p.unwrap_or((-1.0, -1.0)));
        let hover = p.and_then(|p| self.hit_at(role, p));
        let old = s.hover.replace(hover);
        let cursor_split = matches!(hover, Some(Hit::SplitProject | Hit::SplitRight | Hit::SplitBottom));
        #[allow(deprecated)] // The replacements need macOS 15; these work from macOS 11.
        if matches!(hover, Some(Hit::SplitBottom)) {
            NSCursor::resizeUpDownCursor().set();
        } else if cursor_split {
            NSCursor::resizeLeftRightCursor().set();
        } else if matches!(old, Some(Hit::SplitProject | Hit::SplitRight | Hit::SplitBottom)) {
            NSCursor::arrowCursor().set();
        }
        if old != hover {
            let tooltip = hover.and_then(Hit::tooltip);
            let view = match role {
                Role::Base => &self.ui().chrome,
                Role::Title => &self.ui().title,
                Role::Overlay => &self.ui().overlay,
            };
            view.setToolTip(tooltip.as_deref().map(NSString::from_str).as_deref());
            self.repaint();
        } else if role == Role::Base && p.is_some() {
            // Header actions and the tree scrollbar follow the pointer inside their island.
            self.repaint_hover_regions();
        }
    }

    fn repaint_hover_regions(&self) {
        let (w, h) = self.size();
        let lay = self.layout(w, h);
        for r in [lay.left, lay.bottom, lay.right].into_iter().flatten() {
            self.ui().chrome.setNeedsDisplayInRect(R::new(r.x, r.y, r.w, HEADER_H).ns());
        }
        if let Some(left) = lay.left {
            self.ui().chrome.setNeedsDisplayInRect(R::new(left.r() - 16.0, left.y, 16.0, left.h).ns());
        }
    }

    pub(super) fn mouse_down(&self, role: Role, p: (f64, f64), event: &NSEvent) {
        if role == Role::Overlay {
            self.quick_mouse_down(p, event.clickCount());
            return;
        }
        let s = self.ivars();
        s.mouse.set(p);
        let hit = self.hit_at(role, p);
        s.pressed.set(hit);
        s.hover.set(hit);
        let clicks = event.clickCount();
        match hit {
            None => {}
            Some(Hit::Caption) => {
                if clicks == 2 {
                    self.title_double_click();
                } else {
                    self.ui().window.performWindowDragWithEvent(event);
                }
            }
            Some(Hit::SplitProject) => s.drag.set(Drag::Project { x: p.0, w: s.project_w.get() }),
            Some(Hit::SplitRight) => s.drag.set(Drag::Right { x: p.0, w: s.right_w.get() }),
            Some(Hit::SplitBottom) => s.drag.set(Drag::Bottom { y: p.1, h: s.bottom_h.get() }),
            Some(Hit::TreeRow(i)) => self.tree_click(i, p, clicks),
            Some(Hit::TreeArea) => {
                self.focus_tree();
                let (w, h) = self.size();
                if let Some(left) = self.layout(w, h).left
                    && p.0 > left.r() - 14.0
                {
                    s.drag.set(Drag::TreeThumb { y: p.1, scroll: s.tree_scroll.get() });
                }
            }
            Some(Hit::Tab(i)) => {
                if clicks == 2 {
                    self.toggle_maximize_editor();
                } else {
                    self.activate_editor(i);
                }
            }
            _ => {}
        }
        self.repaint();
    }

    pub(super) fn mouse_dragged(&self, p: (f64, f64)) {
        let s = self.ivars();
        s.mouse.set(p);
        match s.drag.get() {
            Drag::Project { x, w } => {
                s.project_w.set((w + p.0 - x).max(120.0));
                self.layout_views();
            }
            Drag::Right { x, w } => {
                s.right_w.set((w - (p.0 - x)).max(160.0));
                self.layout_views();
            }
            Drag::Bottom { y, h } => {
                s.bottom_h.set((h - (p.1 - y)).max(90.0));
                self.layout_views();
            }
            Drag::TreeThumb { y, scroll } => {
                let (w, h) = self.size();
                if let Some(left) = self.layout(w, h).left {
                    let body_h = left.h - HEADER_H - 4.0;
                    let content = s.rows.borrow().len() as f64 * ROW_H + 8.0;
                    if content > body_h {
                        let thumb = (body_h * body_h / content).max(24.0).min(body_h * 0.95);
                        let ratio = (content - body_h) / (body_h - thumb).max(1.0);
                        s.tree_scroll.set((scroll + (p.1 - y) * ratio).clamp(0.0, content - body_h));
                        self.repaint();
                    }
                }
            }
            Drag::None => {
                let role = if p.1 < TITLE_H && !self.full_screen() { Role::Title } else { Role::Base };
                let hover = self.hit_at(role, p);
                if s.hover.replace(hover) != hover {
                    self.repaint();
                }
            }
        }
    }

    pub(super) fn mouse_up(&self, role: Role, p: (f64, f64)) {
        if role == Role::Overlay {
            return;
        }
        let s = self.ivars();
        let drag = s.drag.replace(Drag::None);
        match drag {
            Drag::Project { .. } => crate::state::set("mac.project_w", &format!("{:.0}", s.project_w.get())),
            Drag::Right { .. } => crate::state::set("right_w", &format!("{:.0}", s.right_w.get())),
            Drag::Bottom { .. } => crate::state::set("mac.bottom_h", &format!("{:.0}", s.bottom_h.get())),
            _ => {}
        }
        let pressed = s.pressed.replace(None);
        let hit = self.hit_at(role, p);
        if drag == Drag::None
            && let Some(hit) = hit.filter(|h| Some(*h) == pressed)
        {
            self.activate_hit(hit);
        }
        self.repaint();
    }

    fn title_double_click(&self) {
        let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
        let action = defaults.stringForKey(&NSString::from_str("AppleActionOnDoubleClick")).map(|v| v.to_string());
        match action.as_deref() {
            Some("Minimize") => self.ui().window.performMiniaturize(None),
            Some("None") => {}
            _ => self.ui().window.performZoom(None),
        }
    }

    fn activate_hit(&self, hit: Hit) {
        let s = self.ivars();
        match hit {
            Hit::ProjectWidget => self.project_menu(),
            Hit::Branch => {
                let branch = s.branch.borrow().clone().unwrap_or_default();
                let entries = vec![
                    Entry::header(&format!("Current branch: {branch}")),
                    Entry::separator(),
                    Entry::new("Refresh", sel!(refreshProject:)),
                    Entry::new("Git Branches…", sel!(unavailable:)),
                ];
                self.popup_under(entries, Hit::Branch);
            }
            Hit::RunConfig => {
                let name = self.active_editor().map(|editor| editor.name());
                let mut entries = Vec::new();
                if let Some(name) = name {
                    entries.push(Entry::new(&format!("Run '{name}'"), sel!(runFile:)).key("r", NSEventModifierFlags::Control));
                } else {
                    entries.push(Entry::header("Open a file to run it"));
                }
                entries.push(Entry::separator());
                entries.push(Entry::new("Edit Configurations…", sel!(unavailable:)));
                self.popup_under(entries, Hit::RunConfig);
            }
            Hit::Run => {
                if self.is_running() {
                    self.rerun_last();
                } else {
                    self.run_current_file();
                }
            }
            Hit::Debug => self.flash("Debugging is not in the macOS preview yet. Use Run (⌃R)."),
            Hit::Stop | Hit::RunStop => self.stop_runner(),
            Hit::RunRerun => self.rerun_last(),
            Hit::RunMore => {
                let entries = vec![
                    Entry::new("Run", sel!(runFile:)).key("r", NSEventModifierFlags::Control),
                    Entry::new("Stop", sel!(stopRun:)).enabled(self.is_running()),
                    Entry::separator(),
                    Entry::new("Show Run Window", sel!(toggleTool:)).tag(menu::tool_tag(Tool::Run)),
                ];
                self.popup_under(entries, Hit::RunMore);
            }
            Hit::Search => self.show_quick_open(super::quick::Mode::Files),
            Hit::Settings => self.popup_under(menu::settings_entries(self.theme()), Hit::Settings),
            Hit::StartPage(1) => self.popup_at(menu::settings_entries(self.theme()), s.mouse.get()),
            Hit::StartPage(_) => self.flash("Plugins are not in the macOS preview yet."),
            Hit::Stripe(tool) => self.toggle_tool(tool),
            Hit::More => {
                let entries = Tool::LEFT
                    .into_iter()
                    .chain(Tool::RIGHT)
                    .chain(Tool::BOTTOM)
                    .filter(|tool| self.on_stripe(*tool))
                    .map(|tool| Entry::new(tool.title(), sel!(toggleTool:)).tag(menu::tool_tag(tool)).checked(self.tool_open(tool)))
                    .collect();
                self.popup_under(entries, Hit::More);
            }
            Hit::PanelHide(tool) => self.toggle_tool(tool),
            Hit::ProjLocate => {
                if let Some(editor) = self.active_editor() {
                    if let Some(root) = s.root.borrow_mut().as_mut() {
                        root.reveal(&editor.path);
                    }
                    self.reload_tree(Some(&editor.path));
                }
            }
            Hit::ProjCollapse => {
                if let Some(root) = s.root.borrow_mut().as_mut() {
                    collapse(root);
                    root.expanded = true;
                }
                s.tree_scroll.set(0.0);
                s.tree_sel.set(Some(0));
                self.reload_tree(None);
            }
            Hit::WelcomeOpen => {
                if let Some(path) = self.choose_path(true, true) {
                    self.open_path(path);
                }
            }
            Hit::WelcomeNew => self.create_project(),
            Hit::WelcomeOpenFile => {
                if let Some(path) = self.choose_path(false, true) {
                    self.open_path(path);
                }
            }
            Hit::Recent(i) => {
                if let Some(path) = crate::state::recent_projects().get(i) {
                    self.open_project_path(path.clone());
                }
            }
            Hit::TabClose(i) => {
                self.close_editor(i);
            }
            Hit::StatusCrumb(i) => {
                if let Some((_, path)) = self.crumbs().get(i) {
                    if s.left_tool.get().is_none() {
                        s.left_tool.set(Some(Tool::Project));
                    }
                    if let Some(root) = s.root.borrow_mut().as_mut() {
                        root.reveal(path);
                    }
                    self.reload_tree(Some(path));
                    self.layout_views();
                }
            }
            Hit::StatusPos => self.go_to_line(),
            _ => {}
        }
    }

    fn hit_rect(&self, hit: Hit) -> Option<R> {
        let s = self.ivars();
        let found = s.title_hits.borrow().iter().chain(s.hits.borrow().iter()).find(|(_, h)| *h == hit).map(|(r, _)| *r);
        found
    }

    fn popup_under(&self, entries: Vec<Entry>, hit: Hit) {
        let r = self.hit_rect(hit).unwrap_or_default();
        self.popup_at(entries, (r.x, r.b() + 4.0));
    }

    fn popup_at(&self, entries: Vec<Entry>, (x, y): (f64, f64)) {
        let menu = menu::build(self, entries);
        self.ivars().pressed.set(None);
        self.ivars().hover.set(None);
        self.repaint();
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(x, y), Some(&self.ui().chrome));
    }

    fn project_menu(&self) {
        let mut entries = vec![
            Entry::new("New Project…", sel!(newProject:)),
            Entry::new("Open…", sel!(openAny:)).key("o", NSEventModifierFlags::Command),
        ];
        let recent = crate::state::recent_projects();
        if !recent.is_empty() {
            entries.push(Entry::separator());
            entries.push(Entry::header("Recent Projects"));
            for (i, path) in recent.iter().enumerate().take(12) {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let current = self.ivars().root.borrow().as_ref().is_some_and(|root| root.path == *path);
                entries.push(Entry::new(&name, sel!(openRecentProject:)).tag(i as isize).checked(current).subtitle(&tilde(path)));
            }
        }
        if self.ivars().root.borrow().is_some() {
            entries.push(Entry::separator());
            entries.push(Entry::new("Close Project", sel!(closeProject:)));
        }
        self.popup_under(entries, Hit::ProjectWidget);
    }

    pub(super) fn context_menu(&self, p: (f64, f64), _: &NSEvent) {
        let hit = self.hit_at(Role::Base, p);
        let path = match hit {
            Some(Hit::TreeRow(i)) => {
                self.ivars().tree_sel.set(Some(i));
                self.focus_tree();
                self.ivars().rows.borrow().get(i).map(|row| row.path.clone())
            }
            Some(Hit::Tab(i) | Hit::TabClose(i)) => {
                self.activate_editor(i);
                self.ivars().editors.borrow().get(i).map(|editor| editor.path.clone())
            }
            _ => None,
        };
        let Some(path) = path else { return };
        let is_tab = matches!(hit, Some(Hit::Tab(_) | Hit::TabClose(_)));
        self.ivars().context_path.replace(Some(path.clone()));
        let mut entries = Vec::new();
        if is_tab {
            entries.push(Entry::new("Close", sel!(closeTab:)).key("w", NSEventModifierFlags::Command));
            entries.push(Entry::new("Close Other Tabs", sel!(closeOtherTabs:)));
            entries.push(Entry::separator());
        } else if path.is_file() {
            entries.push(Entry::new("Open", sel!(openContextPath:)));
            entries.push(Entry::separator());
        } else {
            entries.push(Entry::new("New File…", sel!(newFile:)));
            entries.push(Entry::separator());
        }
        entries.push(Entry::new("Copy Path", sel!(copyPath:)));
        entries.push(Entry::new("Reveal in Finder", sel!(revealContextPath:)));
        self.repaint();
        self.popup_at(entries, p);
        // The menu ran modally and has sent its action by now.
        self.ivars().context_path.replace(None);
    }

    pub(super) fn context_path(&self) -> Option<PathBuf> {
        self.ivars().context_path.borrow().clone()
    }

    pub(super) fn middle_click(&self, p: (f64, f64)) {
        if let Some(Hit::Tab(i) | Hit::TabClose(i)) = self.hit_at(Role::Base, p) {
            self.close_editor(i);
        }
    }

    pub(super) fn scroll(&self, role: Role, p: (f64, f64), dx: f64, dy: f64) {
        if role == Role::Overlay {
            self.quick_scroll(dy);
            return;
        }
        let (w, h) = self.size();
        let lay = self.layout(w, h);
        if let Some(left) = lay.left
            && left.contains(p.0, p.1)
        {
            let s = self.ivars();
            s.tree_scroll.set((s.tree_scroll.get() - dy).max(0.0));
            self.repaint();
            return;
        }
        if lay.editor.contains(p.0, p.1) && p.1 < lay.editor.y + TABS_H {
            let s = self.ivars();
            let delta = if dx.abs() > dy.abs() { dx } else { dy };
            s.tab_scroll.set((s.tab_scroll.get() - delta).max(0.0));
            self.repaint();
        }
    }

    // --------------------------------------------------------------- the tree

    fn focus_tree(&self) {
        self.ivars().focus.set(Focus::Tree);
        self.ui().chrome.allow_focus();
        self.ui().window.makeFirstResponder(Some(&*self.ui().chrome));
    }

    pub(super) fn chrome_focus(&self, focused: bool) {
        self.ivars().focus.set(if focused { Focus::Tree } else { Focus::Editor });
        self.repaint();
    }

    fn tree_click(&self, i: usize, p: (f64, f64), clicks: isize) {
        self.focus_tree();
        self.ivars().tree_sel.set(Some(i));
        let (depth, folder) = match self.ivars().rows.borrow().get(i) {
            Some(row) => (row.depth, row.is_dir || row.nested),
            None => return,
        };
        let (w, h) = self.size();
        let chevron_x = self.layout(w, h).left.map(|left| left.x + 12.0 + depth as f64 * 18.0).unwrap_or(0.0);
        let on_chevron = folder && p.0 >= chevron_x - 4.0 && p.0 < chevron_x + 18.0;
        if on_chevron || (clicks == 2 && folder) {
            self.toggle_row(i, None);
        } else if clicks == 2 {
            self.open_row(i);
        }
    }

    fn open_row(&self, i: usize) {
        let path = self.ivars().rows.borrow().get(i).map(|row| row.path.clone());
        if let Some(path) = path {
            self.open_path(path);
        }
    }

    /// Expands (`Some(true)`), collapses (`Some(false)`) or toggles a folder row.
    fn toggle_row(&self, i: usize, expand: Option<bool>) -> bool {
        let row = self.ivars().rows.borrow().get(i).map(|row| (row.index.clone(), row.path.clone(), row.expanded, row.is_dir));
        let Some((indices, path, expanded, is_dir)) = row else { return false };
        if expand == Some(expanded) {
            return false;
        }
        if let Some(node) = self.ivars().root.borrow_mut().as_mut().and_then(|root| root.at_mut(&indices)) {
            node.toggle();
            if !is_dir {
                // Nested files (x_test.go under x.go) expand without listing a directory.
                node.expanded = !node.expanded;
            }
        }
        self.reload_tree(Some(&path));
        true
    }

    pub(super) fn scroll_tree_to(&self, row: usize) {
        let (w, h) = self.size();
        let Some(left) = self.layout(w, h).left else { return };
        let body_h = left.h - HEADER_H - 4.0;
        let top = row as f64 * ROW_H;
        let scroll = self.ivars().tree_scroll.get();
        if top < scroll {
            self.ivars().tree_scroll.set(top);
        } else if top + ROW_H + 8.0 > scroll + body_h {
            self.ivars().tree_scroll.set(top + ROW_H + 8.0 - body_h);
        }
    }

    pub(super) fn key_down(&self, event: &NSEvent) -> bool {
        if self.ivars().focus.get() != Focus::Tree {
            return false;
        }
        let count = self.ivars().rows.borrow().len();
        if count == 0 {
            return false;
        }
        let page = 15usize;
        let sel = self.ivars().tree_sel.get().unwrap_or(0).min(count - 1);
        let next = match event.keyCode() {
            125 => Some((sel + 1).min(count - 1)),
            126 => Some(sel.saturating_sub(1)),
            121 => Some((sel + page).min(count - 1)),
            116 => Some(sel.saturating_sub(page)),
            115 => Some(0),
            119 => Some(count - 1),
            124 => {
                let folder = self.ivars().rows.borrow().get(sel).is_some_and(|row| row.is_dir || row.nested);
                if folder && !self.toggle_row(sel, Some(true)) {
                    Some((sel + 1).min(count - 1))
                } else {
                    None
                }
            }
            123 => {
                if !self.toggle_row(sel, Some(false)) {
                    let depth = self.ivars().rows.borrow().get(sel).map(|row| row.depth).unwrap_or(0);
                    let parent = self.ivars().rows.borrow()[..sel].iter().rposition(|row| row.depth < depth);
                    parent.or(Some(sel))
                } else {
                    None
                }
            }
            36 | 76 => {
                let folder = self.ivars().rows.borrow().get(sel).is_some_and(|row| row.is_dir || row.nested);
                if folder {
                    self.toggle_row(sel, None);
                } else {
                    self.open_row(sel);
                }
                None
            }
            53 => {
                if let Some(editor) = self.active_editor() {
                    self.ui().window.makeFirstResponder(Some(&*editor.view));
                }
                None
            }
            _ => return false,
        };
        if let Some(next) = next {
            self.ivars().tree_sel.set(Some(next));
            self.scroll_tree_to(next);
        }
        self.repaint();
        true
    }

    // ------------------------------------------------------------ tool windows

    pub(super) fn toggle_tool(&self, tool: Tool) {
        if self.tool_open(tool) {
            let s = self.ivars();
            match tool.anchor() {
                Anchor::Left => s.left_tool.set(None),
                Anchor::Right => s.right_tool.set(None),
                Anchor::Bottom => s.bottom_tool.set(None),
            }
            if tool == Tool::Project {
                crate::state::set("mac.left", "none");
                if let Some(editor) = self.active_editor() {
                    self.ui().window.makeFirstResponder(Some(&*editor.view));
                }
            }
            self.layout_views();
        } else {
            self.show_tool(tool);
            if tool == Tool::Project {
                self.focus_tree();
            }
        }
    }

    pub(super) fn show_tool(&self, tool: Tool) {
        let s = self.ivars();
        match tool.anchor() {
            Anchor::Left => s.left_tool.set(Some(tool)),
            Anchor::Right => s.right_tool.set(Some(tool)),
            Anchor::Bottom => s.bottom_tool.set(Some(tool)),
        }
        if tool == Tool::Project {
            crate::state::set("mac.left", "project");
        }
        self.layout_views();
    }

    fn toggle_maximize_editor(&self) {
        let s = self.ivars();
        let any = s.left_tool.get().is_some() || s.right_tool.get().is_some() || s.bottom_tool.get().is_some();
        if any {
            s.left_tool.set(None);
            s.right_tool.set(None);
            s.bottom_tool.set(None);
        } else {
            s.left_tool.set(Some(Tool::Project));
        }
        self.layout_views();
    }

    // --------------------------------------------------------- double ⇧ search

    pub(super) fn flags_changed(&self, event: &NSEvent) {
        let flags = event.modifierFlags();
        let shift_only = flags.contains(NSEventModifierFlags::Shift)
            && !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option);
        // Left (56) or right (60) shift went down.
        if !shift_only || !matches!(event.keyCode(), 56 | 60) {
            return;
        }
        let now = std::time::Instant::now();
        let last = self.ivars().last_shift.replace(Some(now));
        if last.is_some_and(|last| now.duration_since(last) < std::time::Duration::from_millis(350)) {
            self.ivars().last_shift.set(None);
            if self.ivars().quick.borrow().is_none() {
                self.show_quick_open(super::quick::Mode::Files);
            }
        }
    }

    pub(super) fn any_key(&self) {
        self.ivars().last_shift.set(None);
    }
}

fn collapse(node: &mut crate::model::tree::Node) {
    node.expanded = false;
    if let Some(children) = node.children.as_mut() {
        for child in children {
            collapse(child);
        }
    }
}

/// `~/…` for paths under the home folder.
pub(super) fn tilde(path: &std::path::Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    path.display().to_string()
}
