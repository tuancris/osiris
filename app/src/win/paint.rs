//! Painting the Islands workbench. Metrics follow the original workbench
//! (40px titlebar, 40px stripes with 30px buttons, 6px island gaps with 10px
//! corners, 41px tool window headers, 40px editor tab strip, 32px status bar).

use std::path::PathBuf;
use super::app::{Anchor, App, Focus, Hit, Tool};
use super::gfx::{Align, Font, R, wide};
use crate::icons;
use crate::model::run::Stream;

/// Debug tool window toolbar: label and command, as in OpenIDEA's DebugToolWindow.
pub const DEBUG_BUTTONS: [(&str, &str); 7] = [
    ("Step Over  F8", "debug.over"),
    ("Step Into  F7", "debug.into"),
    ("Step Out  Shift+F8", "debug.out"),
    ("Run to Cursor  Alt+F9", "debug.runtocursor"),
    ("Pause", "debug.pause"),
    ("Stop", "debug.stop"),
    ("Resume  F9", "debug.resume"),
];

pub const TITLE_H: f32 = 40.0;
pub const STATUS_H: f32 = 32.0;
pub const STRIPE_W: f32 = 40.0;
pub const GAP: f32 = 6.0;
pub const RADIUS: f32 = 10.0;
pub const HEADER_H: f32 = 41.0;
pub const TABS_H: f32 = 40.0;
pub const ROW_H: f32 = 24.0;
pub const CAPTION_W: f32 = 46.0;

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
pub fn initials(name: &str) -> String {
    let caps: Vec<char> = name.chars().filter(|c| c.is_uppercase()).collect();
    if caps.len() >= 2 && name.chars().next().is_some_and(|c| c.is_uppercase()) {
        return caps[..2].iter().collect();
    }
    let words: Vec<&str> = name.split([' ', ',', '-', '_', '.']).filter(|w| !w.is_empty()).collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap();
        let b = words[words.len() - 1].chars().next().unwrap();
        return format!("{a}{b}").to_uppercase();
    }
    name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

pub fn project_color(name: &str) -> (u32, u32) {
    let mut h: i32 = 0;
    for c in name.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    PROJECT_COLORS[(h.unsigned_abs() % 9) as usize]
}

/// Horizontal centre of the Project widget's badge in the title bar.
pub const PROJECT_ICON_CX: f32 = 69.0;
/// `--project-fade-height`.
pub const PROJECT_FADE_H: f32 = 300.0;

/// The colour of a project: a per-root override (`project.color.<root>`, slot `1`–`9` or
/// `#rrggbb`, as OpenIDEA's tab colour picker stores it) or the slot derived from its name.
pub fn project_tint_color(root: &std::path::Path, name: &str) -> (u32, u32) {
    let v = crate::state::get(&format!("project.color.{}", root.display()));
    project_color_override(v.as_deref()).unwrap_or_else(|| project_color(name))
}
pub fn project_color_override(v: Option<&str>) -> Option<(u32, u32)> {
    let v = v?.trim().to_ascii_lowercase();
    if let Some(hex) = v.strip_prefix('#') {
        if hex.len() != 6 {
            return None;
        }
        let c = (u32::from_str_radix(hex, 16).ok()? << 8) | 0xff;
        return Some((c, c));
    }
    let n: usize = v.parse().ok()?;
    (1..=9).contains(&n).then(|| PROJECT_COLORS[n - 1])
}

pub struct Layout {
    pub left: Option<R>,
    pub right: Option<R>,
    pub editor: R,
    pub bottom: Option<R>,
}

impl App {
    pub fn stripes_visible(&self) -> bool {
        crate::state::options().appearance.show_tool_window_bars && !(self.zen || self.distraction_free)
    }

    pub fn status_visible(&self) -> bool {
        crate::state::options().appearance.show_status_bar && !self.distraction_free && !self.zen
    }

    pub fn project_row_height(&self)->f32 {
        if crate::state::options().appearance.compact_mode {20.0} else {ROW_H}
    }

    pub fn top_navigation(&self)->bool {
        !self.zen && !self.distraction_free && self.project.is_some() &&
            crate::state::options().appearance.navigation_bar==ide_core::settings::NavigationBarPosition::Top
    }

    pub fn layout(&self) -> Layout {
        let sw = if self.stripes_visible() { STRIPE_W } else { GAP };
        let x0 = sw;
        let x1 = self.width - sw;
        let y0 = TITLE_H + if self.top_navigation(){STATUS_H}else{0.};
        let mut y1 = self.height - if self.status_visible() { STATUS_H } else { GAP };
        let mut bottom = None;
        if self.bottom_tool.is_some() {
            let h = self.bottom_h.clamp(90.0, (y1 - y0 - 120.0).max(90.0));
            bottom = Some(R::new(x0, y1 - h, x1 - x0, h));
            y1 -= h + GAP;
        }
        let mut ex = x0;
        let mut ex1 = x1;
        let mut left = None;
        if self.left_tool.is_some() {
            let w = self.project_w.clamp(120.0, (x1 - x0 - 200.0).max(120.0));
            left = Some(R::new(x0, y0, w, y1 - y0));
            ex += w + GAP;
        }
        let mut right = None;
        if self.right_tool.is_some() {
            let w = self.right_w.clamp(160.0, (ex1 - ex - 200.0).max(160.0));
            right = Some(R::new(x1 - w, y0, w, y1 - y0));
            ex1 -= w + GAP;
        }
        Layout { left, right, editor: R::new(ex, y0, ex1 - ex, y1 - y0), bottom }
    }

    pub fn hit(&mut self, r: R, h: Hit) {
        self.hits.push((r, h));
    }

    pub fn is_hover(&self, h: Hit) -> bool {
        self.hover == Some(h)
    }

    pub fn button_bg(&self, r: R, h: Hit, radius: f32) {
        let t = &self.theme;
        if self.pressed == Some(h) && self.is_hover(h) {
            self.gfx.fill_round(r, radius, t.toolbar_pressed);
        } else if self.is_hover(h) {
            self.gfx.fill_round(r, radius, t.toolbar_hover);
        }
    }

    pub fn paint(&mut self) {
        if !self.gfx.begin() {
            return;
        }
        self.paint_frame();
        self.gfx.end();
    }

    /// Renders the whole window off-screen to a PNG (for visual comparison; never reads the screen).
    pub fn snapshot(&mut self, path: &std::path::Path) -> windows::core::Result<()> {
        let snap = self.gfx.begin_snapshot(self.width, self.height)?;
        self.paint_frame();
        self.gfx.end_snapshot(snap, path)
    }

    fn paint_frame(&mut self) {
        self.hits.clear();
        self.console_links.clear();
        self.web_links.clear();
        let t = self.theme;
        self.gfx.clear(t.frame);
        self.paint_project_tint();
        self.paint_titlebar();
        let lay = self.layout();
        self.paint_stripes();
        if let Some(r) = lay.left {
            self.paint_left_panel(r);
            self.hit(R::new(r.r(), r.y, GAP, r.h), Hit::SplitProject);
        }
        if let Some(r) = lay.right {
            self.gfx.fill_round(r, RADIUS, self.theme.island);
            let tool = self.right_tool.unwrap_or(Tool::Notifications);
            self.paint_tool(r, tool);
            self.hit(R::new(r.x - GAP, r.y, GAP, r.h), Hit::SplitRight);
        }
        self.gfx.set_text_aa(&crate::state::options().appearance.editor_antialiasing);
        self.paint_editor(lay.editor);
        self.gfx.set_text_aa(&crate::state::options().appearance.ide_antialiasing);
        if let Some(r) = lay.bottom {
            self.paint_bottom(r);
            self.hit(R::new(r.x, r.y - GAP, r.w, GAP), Hit::SplitBottom);
        }
        if self.top_navigation() {self.paint_navigation(TITLE_H,self.width-12.);}
        if self.status_visible() {
            self.paint_status();
        }
        self.paint_balloon();
        if self.dialog.is_none() {
            self.paint_mouse_hover();
        }
        if self.popup.is_some() {
            self.paint_popup();
        }
        if self.dialog.is_some() {
            self.paint_dialog();
        }
        super::actions::gaps::paint_overlay(self);
        self.paint_menus();
    }

    /// The project colour glow on the window frame (OpenIDEA `Workbench.module.css` `.framed`):
    /// `radial-gradient(600px 300px at <project icon centre> 0, color-mix(project colour
    /// <strength>%, transparent), transparent)` under the title bar, tool stripes and island gaps.
    /// Islands paint over it, so it shows only in the chrome — the warm cast of a project whose
    /// colour slot is amber. Settings › Appearance › "Use project colors in main toolbar".
    fn paint_project_tint(&mut self) {
        let o = crate::state::options();
        if !o.appearance.project_colors_in_toolbar || self.zen || self.distraction_free {
            return;
        }
        let Some(root) = self.project.clone() else { return };
        let (color, _) = project_tint_color(&root, &self.project_label());
        let strength = (o.appearance.project_color_strength.clamp(10, 70) as f32 / 100.0 * 255.0).round() as u32;
        // Centred on the Project widget's badge (main menu 5+30+4+10, badge +10..+30); the widget
        // is replaced by the menu titles while the merged menu is open, so the glow keeps the corner.
        let cx = if self.menu.as_ref().is_some_and(|m| m.title.is_some()) { 0.0 } else { PROJECT_ICON_CX + self.titlebar_inset() };
        self.gfx.radial(R::new(0.0, 0.0, self.width, PROJECT_FADE_H), cx, 0.0, 600.0, PROJECT_FADE_H, (color & 0xffffff00) | strength);
    }

    // ------------------------------------------------------------- titlebar

    pub(super) fn titlebar_inset(&self) -> f32 {
        #[cfg(target_os = "macos")]
        { windows::mac::traffic_lights_width(self.hwnd) }
        #[cfg(windows)]
        { 0.0 }
    }

    fn paint_titlebar(&mut self) {
        let t = self.theme;
        let dark = t.dark;
        let w = self.width;
        // The whole bar drags the window unless a widget sits on top.
        self.hit(R::new(0.0, 0.0, w, TITLE_H), Hit::Caption);
        let by = 6.0; // 2px top padding, 30px buttons centred in 40px.
        let mut x = self.titlebar_inset() + 5.0;
        if self.paint_titles() { return; }
        let menu = R::new(x, by, 30.0, 30.0);
        self.button_bg(menu, Hit::MainMenu, 8.0);
        self.gfx.icon(icons::MAIN_MENU, dark, x + 5.0, by + 5.0, 20.0);
        self.hit(menu, Hit::MainMenu);
        x += 30.0 + 4.0 + 10.0;

        // Project widget: badge, name, chevron.
        let name = self.project_label();
        let tw = self.gfx.measure(&name, Font::Ui13);
        let pw = 10.0 + 20.0 + 6.0 + tw + 6.0 + 12.0 + 6.0;
        let pr = R::new(x, by, pw, 30.0);
        self.button_bg(pr, Hit::ProjectWidget, 6.0);
        let (c1, _) = match &self.project { Some(root) => project_tint_color(root, &name), None => project_color(&name) };
        self.gfx.fill_round(R::new(x + 10.0, by + 5.0, 20.0, 20.0), 4.0, c1);
        self.gfx.text(&initials(&name), R::new(x + 10.0, by + 5.0, 20.0, 20.0), Font::Code, 0xffffffff, Align::Center);
        self.gfx.text(&name, R::new(x + 36.0, by, tw + 2.0, 30.0), Font::Ui13, t.fg_strong, Align::Left);
        self.gfx.icon(icons::CHEVRON_DOWN, dark, x + 36.0 + tw + 2.0, by + 7.0, 16.0);
        self.hit(pr, Hit::ProjectWidget);
        x += pw + 10.0;

        let toolbar = crate::state::options().appearance.show_main_toolbar;
        let tb = |k: &str| toolbar && crate::state::get(&format!("toolbar.{k}")).as_deref() != Some("0");
        if let Some(branch) = self.branch.clone().filter(|_| tb("vcs")) {
            let tw = self.gfx.measure(&branch, Font::Ui13);
            let bw = 10.0 + 16.0 + 6.0 + tw + 6.0 + 12.0 + 6.0;
            let br = R::new(x, by, bw, 30.0);
            self.button_bg(br, Hit::Branch, 6.0);
            self.gfx.icon(icons::BRANCH, dark, x + 10.0, by + 7.0, 16.0);
            self.gfx.text(&branch, R::new(x + 32.0, by, tw + 2.0, 30.0), Font::Ui13, t.fg_strong, Align::Left);
            self.gfx.icon(icons::CHEVRON_DOWN, dark, x + 32.0 + tw + 2.0, by + 7.0, 16.0);
            self.hit(br, Hit::Branch);
        }

        // Right side: window controls, settings, search, run widget.
        #[cfg(target_os = "macos")]
        let mut rx = w;
        #[cfg(windows)]
        let mut rx = w - 3.0 * CAPTION_W;
        #[cfg(windows)]
        let caps = [(Hit::Minimize, icons::WIN_MIN), (Hit::Maximize, if self.maximized { icons::WIN_RESTORE } else { icons::WIN_MAX }), (Hit::Close, icons::WIN_CLOSE)];
        #[cfg(windows)]
        for (i, (h, ic)) in caps.into_iter().enumerate() {
            let r = R::new(rx + i as f32 * CAPTION_W, 0.0, CAPTION_W, TITLE_H);
            let hot = self.is_hover(h);
            let mut on_red = false;
            if hot {
                if h == Hit::Close {
                    self.gfx.fill(r, if self.pressed == Some(h) { 0xb3271aff } else { t.close_hover });
                    on_red = true;
                } else {
                    self.gfx.fill(r, if self.pressed == Some(h) { t.toolbar_pressed } else { t.toolbar_hover });
                }
            }
            self.gfx.icon(ic, dark || on_red, r.x + 15.0, 12.0, 16.0);
            self.hit(r, h);
        }
        rx -= 8.0 + 30.0;
        let sr = R::new(rx, by, 30.0, 30.0);
        self.button_bg(sr, Hit::Settings, 6.0);
        self.gfx.icon(icons::SETTINGS, dark, rx + 5.0, by + 5.0, 20.0);
        self.hit(sr, Hit::Settings);
        if tb("search") {
            rx -= 10.0 + 30.0;
            let qr = R::new(rx, by, 30.0, 30.0);
            self.button_bg(qr, Hit::Search, 6.0);
            self.gfx.icon(icons::SEARCH, dark, rx + 5.0, by + 5.0, 20.0);
            self.hit(qr, Hit::Search);
        }
        if tb("agents") {
            // New Task with the selected agent, and ▾ to choose another.
            let label = "New Task";
            let lw = self.gfx.measure(label, Font::Ui13);
            let cw = 22.0;
            let mw = 8.0 + 16.0 + 6.0 + lw + 8.0;
            rx -= 10.0 + mw + cw;
            let main = R::new(rx, by, mw, 30.0);
            let chev = R::new(rx + mw, by, cw, 30.0);
            self.button_bg(main, Hit::NewTask, 6.0);
            self.button_bg(chev, Hit::NewTaskMenu, 6.0);
            self.gfx.icon(super::agents::provider_icon(&super::agents::selected_provider()), dark, rx + 8.0, by + 7.0, 16.0);
            self.gfx.text(label, R::new(rx + 30.0, by, lw + 2.0, 30.0), Font::Ui13, t.fg_strong, Align::Left);
            self.gfx.fill(R::new(chev.x, by + 8.0, 1.0, 14.0), t.border_popup);
            self.gfx.icon(icons::CHEVRON_DOWN, dark, chev.x + 3.0, by + 7.0, 16.0);
            self.hit(main, Hit::NewTask);
            self.hit(chev, Hit::NewTaskMenu);
        }
        if !tb("run") {
            return;
        }

        let widget=self.run_widget();
        let title=widget.as_ref().map(|w|w.0.clone()).unwrap_or_else(||self.run_title());
        let running=self.run_live(&title);
        // RunWidget.tsx: Run + Debug (or Rerun while running), Stop while running, then More Actions.
        rx -= 34.;
        let mr = R::new(rx, by, 30., 30.);
        self.button_bg(mr, Hit::RunWidgetMore, 6.);
        self.gfx.icon(icons::MORE_V, dark, rx+7., by+7., 16.);
        self.hit(mr, Hit::RunWidgetMore);
        if running {
            rx -= 36.;
            let st=R::new(rx,by,30.,30.);
            self.gfx.fill_round(st,6.,t.danger);
            self.gfx.stroke_round(R::new(rx+8.5,by+8.5,13.,13.),2.,0xffffffff,1.4);
            self.hit(st,Hit::Stop);
        } else {
            rx -= 36.;
            let dr = R::new(rx, by, 30., 30.);
            self.button_bg(dr, Hit::Debug, 6.);
            self.gfx.icon(icons::DEBUG, dark, rx+7.,by+7.,16.);
            self.hit(dr,Hit::Debug);
        }
        rx -= 36.;
        let rr=R::new(rx,by,30.,30.);
        if running {
            self.gfx.fill_round(rr,6.,t.success);
            let rerun=icons::Icon{light:br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#fff" stroke-width="1.3" stroke-linejoin="round"><path d="M13 1v4H9M13 5A5.6 5.6 0 1 0 7 13.5M9.5 8.5v7l6-3.5z"/></svg>"##,dark:None};
            self.gfx.icon(rerun,dark,rx+7.,by+7.,16.);
        } else {
            self.button_bg(rr,Hit::Run,6.);
            self.gfx.icon(icons::RUN,dark,rx+7.,by+7.,16.);
        }
        self.hit(rr,Hit::Run);
        let tw = self.gfx.measure(&title, Font::Ui13).min(220.0);
        let cw = 10.0 + 16.0 + 6.0 + tw + 6.0 + 12.0 + 6.0;
        rx -= 10.0 + cw;
        let cr = R::new(rx, by, cw, 30.0);
        self.button_bg(cr, Hit::RunConfig, 6.0);
        let ic = self.doc().and_then(|d| d.doc.path.as_ref()).map(|p| icons::for_file(&p.file_name().unwrap_or_default().to_string_lossy())).unwrap_or(icons::FT_TEXT);
        self.gfx.icon(widget.map(|w|w.1).unwrap_or(ic), dark, rx + 10.0, by + 7.0, 16.0);
        self.gfx.text(&title, R::new(rx + 32.0, by, tw + 2.0, 30.0), Font::Ui13, t.fg_strong, Align::Left);
        self.gfx.icon(icons::CHEVRON_DOWN, dark, rx + 32.0 + tw + 2.0, by + 7.0, 16.0);
        if running { self.gfx.fill_round(R::new(rx+21.,by+5.,7.,7.),3.5,t.success); }
        self.hit(cr, Hit::RunConfig);
    }

    // -------------------------------------------------------------- stripes

    pub fn on_stripe(&self, t: Tool) -> bool {
        if matches!(t, Tool::Commit | Tool::Git) && self.branch.is_none() {
            return false;
        }
        t.default_on_stripe() || self.stripe_extra.contains(&t) || self.left_tool == Some(t) || self.right_tool == Some(t) || self.bottom_tool == Some(t)
    }

    fn paint_stripes(&mut self) {
        if !self.stripes_visible() {
            return;
        }
        let dark = self.theme.dark;
        let mut y = TITLE_H + 6.0;
        let left: Vec<Tool> = Tool::ALL.into_iter().filter(|t| t.anchor() == Anchor::Left && self.on_stripe(*t)).collect();
        for (i, tool) in left.iter().enumerate() {
            // A separator after the Project/Commit group, as in the original.
            let prev = if i > 0 { Some(left[i - 1]) } else { None };
            if matches!(prev, Some(Tool::Project | Tool::Commit)) && !matches!(tool, Tool::Commit) {
                self.gfx.fill(R::new(8.0, y - 5.0, 24.0, 1.0), self.theme.border_popup);
                y += 1.0;
            }
            self.stripe_button(5.0, y, *tool, tool.icon(), dark);
            y += 40.0;
        }
        let more = R::new(5.0, y, 30.0, 30.0);
        if self.is_hover(Hit::More) {
            self.gfx.fill_round(more, 6.0, self.theme.toolbar_hover);
        }
        self.gfx.icon(icons::MORE_H, dark, 10.0, y + 5.0, 20.0);
        self.hit(more, Hit::More);

        let order = [Tool::Run, Tool::Terminal, Tool::Debug, Tool::Problems, Tool::Git];
        let mut bottom: Vec<Tool> = Tool::ALL.into_iter().filter(|t| t.anchor() == Anchor::Bottom && !order.contains(t) && self.on_stripe(*t)).collect();
        bottom.extend(order.into_iter().filter(|t| self.on_stripe(*t)));
        let mut y = self.height - if self.status_visible() { STATUS_H } else { GAP } - 6.0 - 30.0;
        if let Some(active) = self.bottom_tool {
            if let Some(i) = bottom.iter().position(|t| *t == active) {
                let slots = ((y - more.b() - 8.) / 40.).floor() as i32 + 1;
                if bottom.len() - i > slots.max(0) as usize {
                    bottom.remove(i);
                    bottom.push(active);
                }
            }
        }
        for tool in bottom.into_iter().rev() {
            if y < more.b() + 8. { break; }
            self.stripe_button(5.0, y, tool, tool.icon(), dark);
            y -= 40.0;
        }
        let rx = self.width - STRIPE_W + 5.0;
        let mut y = TITLE_H + 6.0;
        let right: Vec<Tool> = Tool::ALL.into_iter().filter(|t| t.anchor() == Anchor::Right && self.on_stripe(*t)).collect();
        for tool in right {
            if y + 30. > self.height - STATUS_H { break; }
            self.stripe_button(rx, y, tool, tool.icon(), dark);
            if tool == Tool::Notifications && self.unread_notices() > 0 {
                self.gfx.ellipse(rx + 24.0, y + 6.0, 4.0, self.theme.accent);
            }
            y += 40.0;
        }
    }

    /// Items of the ⋯ menu: tool windows that aren't on a stripe yet.
    pub fn more_tools_menu(&self) -> Vec<super::menu::MenuItem> {
        let mut tools: Vec<Tool> = Tool::ALL.into_iter().filter(|t| !self.hits.iter().any(|(_, h)| *h == Hit::Stripe(*t)) && (self.branch.is_some() || !matches!(t, Tool::Commit | Tool::Git))).collect();
        tools.sort_by_key(|t| t.title());
        tools.into_iter().map(|t| super::menu::MenuItem::new(t.title(), super::menu::Action::Tool(t)).icon(t.icon()).key(t.shortcut())).collect()
    }

    fn stripe_button(&mut self, x: f32, y: f32, tool: Tool, ic: icons::Icon, dark: bool) {
        let r = R::new(x, y, 30.0, 30.0);
        let selected = self.left_tool == Some(tool) || self.bottom_tool == Some(tool) || self.right_tool == Some(tool);
        if selected {
            self.gfx.fill_round(r, 6.0, self.theme.stripe_selected);
        } else if self.is_hover(Hit::Stripe(tool)) {
            self.gfx.fill_round(r, 6.0, self.theme.toolbar_hover);
        }
        self.gfx.icon(ic, dark, x + 5.0, y + 5.0, 20.0);
        self.hit(r, Hit::Stripe(tool));
    }

    // ----------------------------------------------------------- left panel

    pub fn panel_header(&mut self, r: R, tool: Tool, buttons: &[(Hit, icons::Icon)]) {
        let t = self.theme;
        let custom = App::has_panel(tool) && self.with_panel(tool, |p, app| p.header(app, tool, r)).unwrap_or(false);
        if !custom {
            let title = tool.title();
            let tw = self.gfx.measure(title, Font::Ui13Bold);
            // OpenIDEA shows the title chevron only for tool windows with a title menu; Run and Debug have none.
            if matches!(tool, Tool::Run | Tool::Debug) {
                self.gfx.text(title, R::new(r.x + 12.0, r.y + 8.5, tw + 2.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
                self.hit(R::new(r.x + 8.0, r.y + 8.5, tw + 8.0, 24.0), Hit::PanelHeader(tool));
            } else {
                let tr = R::new(r.x + 8.0, r.y + 8.5, tw + 8.0 + 16.0, 24.0);
                self.button_bg(tr, Hit::PanelHeader(tool), 4.0);
                self.gfx.text(title, R::new(tr.x + 4.0, tr.y, tw + 2.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
                self.gfx.icon(icons::CHEVRON_DOWN, t.dark, tr.x + 4.0 + tw + 2.0, tr.y + 6.0, 12.0);
                self.hit(tr, Hit::PanelHeader(tool));
            }
        }
        // Header actions fade in on hover, like the original.
        let inside = r.contains(self.mouse.0, self.mouse.1) && self.mouse.1 < r.y + HEADER_H;
        let mut bx = r.r() - 8.0 - 24.0;
        let mut all: Vec<(Hit, icons::Icon)> = buttons.to_vec();
        all.push((Hit::PanelHide(tool), icons::HIDE));
        for (h, ic) in all.into_iter().rev() {
            let br = R::new(bx, r.y + 8.5, 24.0, 24.0);
            if inside || self.is_hover(h) {
                self.button_bg(br, h, 6.0);
                self.gfx.icon(ic, t.dark, bx + 4.0, br.y + 4.0, 16.0);
            }
            self.hit(br, h);
            bx -= 24.0 + 4.0;
        }
    }

    fn paint_left_panel(&mut self, r: R) {
        let t = self.theme;
        self.gfx.fill_round(r, RADIUS, t.island);
        let tool = self.left_tool.unwrap_or(Tool::Project);
        if tool != Tool::Project {
            self.paint_tool(r, tool);
            return;
        }
        self.panel_header(r, Tool::Project, &[(Hit::ProjLocate, icons::LOCATE), (Hit::ProjExpand, icons::EXPAND_ALL), (Hit::ProjCollapse, icons::COLLAPSE_ALL)]);
        let body = R::new(r.x, r.y + HEADER_H, r.w, r.h - HEADER_H - 4.0);
        self.hit(body, Hit::TreeArea);
        if self.rows.is_empty() {
            let br = R::new(body.x + 24.0, body.y + 24.0, body.w - 48.0, 28.0);
            self.gfx.fill_round(br, 4.0, t.accent);
            self.gfx.text("Open Project…", br, Font::Ui13, 0xffffffff, Align::Center);
            self.hit(br, Hit::WelcomeOpen);
            return;
        }
        let row_height=self.project_row_height();
        let max_scroll = (self.rows.len() as f32 * row_height + 8.0 - body.h).max(0.0);
        self.tree_scroll = self.tree_scroll.clamp(0.0, max_scroll);
        self.gfx.clip(body);
        let first = (self.tree_scroll / row_height) as usize;
        let visible = (body.h / row_height) as usize + 2;
        for i in first..(first + visible).min(self.rows.len()) {
            let y = body.y + 4.0 + i as f32 * row_height - self.tree_scroll;
            let row_r = R::new(r.x + 6.0, y, r.w - 12.0, row_height);
            let row = &self.rows[i];
            if let Some(color)=self.tree_tint(&row.path){self.gfx.fill_round(row_r,4.,color);}
            if self.tree_range().contains(&i) {
                let c = if self.focus == Focus::Tree && self.active_window { t.tree_selected } else { t.tree_selected_inactive };
                self.gfx.fill_round(row_r, 4.0, c);
            } else if self.is_hover(Hit::TreeRow(i)) {
                self.gfx.fill_round(row_r, 4.0, t.tree_hover);
            }
            let x = r.x + 12.0 + row.depth as f32 * 18.0;
            if row.is_dir || row.nested {
                self.gfx.icon(if row.expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, y + (row_height-16.)/2., 16.0);
            }
            let ic = if row.depth == 0 { icons::MODULE } else if row.is_dir { icons::FOLDER } else { icons::for_file(&row.name) };
            self.gfx.icon(ic, t.dark, x + 16.0 + 2.0, y + (row_height-16.)/2., 16.0);
            let label_x = x + 16.0 + 2.0 + 16.0 + 4.0;
            let name = row.name.clone();
            let lw = self.gfx.measure(&name, if row.depth == 0 { Font::Ui13Bold } else { Font::Ui13 });
            self.gfx.text(&name, R::new(label_x, y, (r.r() - 8.0 - label_x).max(0.0), row_height), if row.depth == 0 { Font::Ui13Bold } else { Font::Ui13 }, self.git_colors.get(&row.path).copied().unwrap_or(t.fg_strong), Align::Left);
            if row.depth == 0 {
                let path = row.path.to_string_lossy().into_owned();
                let px = label_x + lw + 6.0;
                self.gfx.text(&path, R::new(px, y, (r.r() - 8.0 - px).max(0.0), row_height), Font::Ui13, t.fg_muted, Align::Left);
            }
            self.hits.push((row_r, Hit::TreeRow(i)));
        }
        self.gfx.unclip();
        self.vscroll(body, self.rows.len() as f32 * row_height + 8.0, self.tree_scroll, Some(Hit::TreeVScroll));
    }

    pub fn empty_state(&self, r: R, text: &str) {
        self.gfx.text(text, R::new(r.x + 12.0, r.y + r.h / 2.0 - 20.0, r.w - 24.0, 20.0), Font::Ui13, self.theme.fg_muted, Align::Center);
    }

    fn vscroll(&mut self, r: R, content: f32, scroll: f32, hit: Option<Hit>) {
        if content <= r.h {
            return;
        }
        let th = (r.h * r.h / content).max(24.0).min(r.h * 0.95);
        let ty = r.y + (r.h - th) * (scroll / (content - r.h)).clamp(0.0, 1.0);
        let track = R::new(r.r() - 12.0, r.y, 12.0, r.h);
        if hit == Some(Hit::ConsoleVScroll) {
            self.console_thumb = (ty, th, content - r.h);
        }
        if hit == Some(Hit::TreeVScroll) {
            self.tree_thumb = (ty, th, content - r.h);
        }
        let hot = hit.is_some_and(|h| self.is_hover(h)) || matches!((self.drag, hit),
            (super::app::Drag::VThumb { .. }, Some(Hit::EditorVScroll)) |
            (super::app::Drag::ConsoleThumb { .. }, Some(Hit::ConsoleVScroll)) |
            (super::app::Drag::TreeThumb { .. }, Some(Hit::TreeVScroll)));
        let w = if hot { 8.0 } else { 6.0 };
        self.gfx.fill_round(R::new(r.r() - w - 3.0, ty, w, th), w / 2.0, if hot { self.theme.scrollbar_thumb_hover } else { self.theme.scrollbar_thumb });
        if let Some(h) = hit {
            self.hit(track, h);
        }
    }

    // --------------------------------------------------------------- editor

    fn paint_editor(&mut self, r: R) {
        let t = self.theme;
        self.gfx.fill_round(r, RADIUS, t.island);
        self.other_rect=R::default();
        if self.docs.is_empty() {
            self.editor_rect = R::default();
            self.paint_welcome(r);
            return;
        }
        let mut panes=vec![];
        if let Some(tree)=&self.split && self.agent_page().is_none(){
            let mut groups=std::collections::BTreeMap::new();
            let active=&self.docs[self.active];
            if let Some(path)=&active.doc.path{self.selected_tabs.insert(active.secondary,path.clone());}
            let mut live=std::collections::HashSet::new();
            for (i,d) in self.docs.iter().enumerate(){
                let mut g=d.secondary;
                if self.selected_tabs.get(&g)==d.doc.path.as_ref()||!groups.contains_key(&g){groups.insert(g,i);}
                while g>0&&live.insert(g){g/=2;}
            }
            let mut stack=vec![(1u64,r)];
            while let Some((g,mut rect))=stack.pop(){
                if let Some(&down)=tree.get(&g){
                    let (l,h)=(live.contains(&(2*g)),live.contains(&(2*g+1)));
                    let mut right=rect;
                    if l&&h{
                        if down{rect.h=(rect.h-2.)/2.;right.y=rect.b()+2.;right.h=rect.h;}
                        else{rect.w=(rect.w-2.)/2.;right.x=rect.r()+2.;right.w=rect.w;}
                    }
                    if h{stack.push((2*g+1,right));}if l{stack.push((2*g,rect));}
                }else if let Some(&i)=groups.get(&g){panes.push((rect,g,i));}
            }
            if panes.len()<2{self.split=None;panes.clear();}
            if panes.iter().any(|(r,_,_)|r.w<145.||r.h<95.){panes.clear();}
        }
        let mut body=r;
        if panes.is_empty(){self.paint_tabs(R::new(r.x,r.y,r.w,TABS_H),None);}
        for (rect,g,i) in panes{
            self.gfx.clip(rect);
            self.paint_tabs(R::new(rect.x,rect.y,rect.w,TABS_H),Some(g));
            if i==self.active{body=rect;}else{
                let second=R::new(rect.x,rect.y+TABS_H+1.,rect.w,rect.h-TABS_H-1.-RADIUS/2.);
                self.other_rect=second;
                let start=self.hits.len();
                let old=std::mem::replace(&mut self.active,i);
                self.paint_text(second,true);
                self.active=old;
                self.hits.truncate(start);
                self.hit(second,Hit::OtherPane(i));
                self.gfx.stroke_round(second,0.,t.border_popup,1.);
            }
            self.gfx.unclip();
        }
        body.y+=TABS_H+1.;body.h-=TABS_H+1.+RADIUS/2.;
        if let Some(page) = self.agent_page() {
            // Agent pages take the keyboard while their tab is the active one.
            if self.focus == Focus::Editor {
                self.focus = Focus::Panel(Tool::Agents);
            }
            self.editor_rect = R::default();
            self.gfx.clip(body);
            if super::whatsnew::is_page(&page) {
                super::whatsnew::paint(self, &page, body);
            } else {
                super::agents::paint_page(self, &page, body);
            }
            self.gfx.unclip();
            return;
        }
        if let Some(h) = self.find.as_ref().map(|f| f.height()) {
            self.paint_find(R::new(body.x, body.y, body.w, h));
            body.y += h + 1.0;
            body.h -= h + 1.0;
        }
        self.editor_rect = body;
        self.paint_text(body,false);
    }

    fn paint_welcome(&mut self, r: R) {
        let t = self.theme;
        let cx = r.x + r.w / 2.0;
        if self.project.is_none() && r.w >= 520. && r.h >= 200. {
            let left = (cx-355.).max(r.x+12.);
            let top = (r.y+r.h*0.25-60.).max(r.y+10.);
            let x=left+162.;
            let width=(r.r()-x-12.).min(540.);
            self.gfx.text("Osiris",R::new(left+10.,top,130.,30.),Font::Ui13,t.fg_strong,Align::Left);
            for (i,label) in ["Projects","Customize","Plugins"].iter().enumerate(){
                let row=R::new(left,top+46.+i as f32*34.,144.,32.);
                let hit=Hit::StartPage(i);
                if i==0 || self.is_hover(hit){self.gfx.fill_round(row,5.,if i==0{t.tab_selected}else{t.toolbar_hover});}
                self.gfx.text(label,row.inset(10.,0.),Font::Ui13,t.fg_strong,Align::Left);
                if i!=0 {self.hit(row,hit);}
            }
            for (i,(label,hit)) in [("New Project",Hit::StartPage(0)),("Open",Hit::WelcomeOpen),("Open File",Hit::StartPage(3))].into_iter().enumerate(){
                let w=width/3.;
                self.ui_button(R::new(x+i as f32*w,top,w-6.,30.),label,i==0,true,hit);
            }
            self.gfx.text("Recent Projects",R::new(x,top+42.,width,24.),Font::Ui12,t.fg_muted,Align::Left);
            let recent=crate::state::get("recent").unwrap_or_default();
            for (i,p) in recent.split('|').filter(|p|!p.is_empty()).enumerate(){
                let row=R::new(x,top+72.+i as f32*49.,width,47.);
                if row.b()>r.b(){break}
                let hit=Hit::StartPage(i+4);
                if self.is_hover(hit){self.gfx.fill_round(row,5.,t.toolbar_hover);}
                self.gfx.icon(icons::FOLDER,t.dark,x+8.,row.y+15.,16.);
                let name=std::path::Path::new(p).file_name().and_then(|s|s.to_str()).unwrap_or(p);
                self.gfx.text(name,R::new(x+34.,row.y+3.,width-40.,20.),Font::Ui13,t.fg_strong,Align::Left);
                self.gfx.text(p,R::new(x+34.,row.y+23.,width-40.,20.),Font::Ui12,t.fg_muted,Align::Left);
                self.hit(row,hit);
            }
            return
        }
        let cy = r.y + r.h / 2.0 - 60.0;
        let rows: &[(&str, &str)] = if self.project.is_some() {
            &[("Search Everywhere", "Double Shift"), ("Go to File", "Ctrl+Shift+N"), ("Recent Files", "Ctrl+E"), ("Run", "Shift+F10"), ("Drop files here to open them", "")]
        } else {
            &[("Open Project", "Ctrl+Shift+O"), ("Open File", "Ctrl+O"), ("Drop a folder here to open it", "")]
        };
        for (i, (a, b)) in rows.iter().enumerate() {
            let y = cy + i as f32 * 28.0;
            if b.is_empty() {
                self.gfx.text(a, R::new(r.x, y, r.w, 24.0), Font::Ui13, t.fg_muted, Align::Center);
            } else {
                self.gfx.text(a, R::new(r.x, y, cx - r.x - 8.0, 24.0), Font::Ui13, t.fg_muted, Align::Right);
                self.gfx.text(&super::settings::shortcut_label(b), R::new(cx + 8.0, y, r.w / 2.0 - 8.0, 24.0), Font::Ui13, t.link, Align::Left);
            }
        }
    }

    fn paint_tabs(&mut self, strip: R,group:Option<u64>) {
        let t = self.theme;
        let mut x = strip.x + 4.0 - self.tab_scroll;
        self.gfx.clip(R::new(strip.x + 1.0, strip.y, strip.w - 2.0, strip.h));
        for i in 0..self.docs.len() {
            if group.is_some_and(|g|self.docs[i].secondary!=g){continue}
            let tabs = &crate::state::options().editor.tabs;
            let original = self.docs[i].tab_title(self);
            let mut title = original.clone();
            if let Some(path) = &self.docs[i].doc.path {
                if !tabs.show_extension && let Some(stem)=path.file_stem(){title=stem.to_string_lossy().into_owned();}
                if tabs.show_directory_for_non_unique && self.docs.iter().enumerate().any(|(j,d)|j!=i && d.doc.path.as_ref().is_some_and(|p| p.file_name()==path.file_name()))
                    && let Some(parent)=path.parent().and_then(|p|p.file_name()) {
                    title.push_str(&format!(" ({})",parent.to_string_lossy()));
                }
            }
            let dirty = self.docs[i].doc.dirty();
            if dirty && tabs.mark_modified {title.insert(0,'*');}
            let left_close = tabs.show_close_button && tabs.close_button_position=="left";
            let inset = if left_close {18.} else {0.};
            let icon_w = if tabs.show_file_icon {20.} else {0.};
            let tw = self.gfx.measure(&title, Font::Ui13);
            let w = 8.0 + icon_w + tw + 18.0 + 2.0;
            let tr = R::new(x, strip.y + 6.0, w, 28.0);
            let selected = i == self.active || group.is_some_and(|g|self.selected_tabs.get(&g)==self.docs[i].doc.path.as_ref());
            if selected {
                let focused = (self.focus == Focus::Editor || self.docs[i].page.is_some() && self.focus == Focus::Panel(Tool::Agents)) && self.active_window;
                let (bg, edge) = match (focused, t.dark) {
                    (true, false) => (t.tab_selected, 0xa7c5ffff),
                    (true, true) => (t.tab_selected, 0x2e4d89ff),
                    (false, false) => (t.tab_selected_inactive, 0xd1d3d9ff),
                    (false, true) => (t.tab_selected_inactive, 0x393b40ff),
                };
                self.gfx.fill_round(tr, 6.0, bg);
                self.gfx.stroke_round(tr, 6.0, edge, 1.0);
            } else if self.is_hover(Hit::Tab(i)) || self.is_hover(Hit::TabClose(i)) {
                self.gfx.fill_round(tr, 6.0, t.toolbar_hover);
            }
            if let Some(color)=self.docs[i].doc.path.as_deref().and_then(|p|self.tree_tint(p)){
                self.gfx.fill_round(tr,6.,color);
            }
            if self.docs[i].pinned {self.gfx.ellipse(tr.x+4.,tr.y+5.,2.5,t.accent);}
            let ic = match &self.docs[i].page {
                Some(p) if super::whatsnew::is_page(p) => icons::INFO,
                Some(p) => super::agents::tab_icon(p),
                None => self.docs[i].doc.path.as_ref().map(|_| icons::for_file(&original)).unwrap_or(icons::FT_TEXT),
            };
            if tabs.show_file_icon {self.gfx.icon(ic, t.dark, x + 8.0 + inset, tr.y + 7.0, 14.0);}
            self.gfx.text(&title, R::new(x + 8.0 + icon_w + inset, tr.y, tw + 2.0, 28.0), Font::Ui13, t.fg_strong, Align::Left);
            let close = R::new(if left_close {x+4.} else {tr.r()-20.}, tr.y + 6.0, 16.0, 16.0);
            let show_close = selected || self.is_hover(Hit::Tab(i)) || self.is_hover(Hit::TabClose(i));
            if tabs.show_close_button && show_close {
                if self.is_hover(Hit::TabClose(i)) {
                    self.gfx.fill_round(close, 4.0, t.toolbar_hover);
                }
                self.gfx.icon(icons::CLOSE, t.dark, close.x + 2.5, close.y + 2.5, 11.0);
            } else if dirty {
                self.gfx.ellipse(close.x + 8.0, close.y + 8.0, 3.0, t.fg_muted);
            }
            let left=tr.x.max(strip.x);let right=tr.r().min(strip.r());
            if right>left{self.hit(R::new(left,tr.y,right-left,tr.h),Hit::Tab(i));}
            if tabs.show_close_button && close.x>=strip.x && close.r()<=strip.r(){self.hit(close,Hit::TabClose(i));}
            x += w + 4.0;
        }
        self.gfx.unclip();
    }

    pub fn gutter_width(&self) -> f32 {
        let lines = self.doc().map(|d| d.doc.line_count()).unwrap_or(1);
        let digits = lines.to_string().len().max(2) as f32;
        let extra=if self.doc().is_some_and(|d|d.blame.as_ref().is_some_and(|(v,_)|*v==d.doc.version)){146.}else{0.};
        extra+(digits * self.gfx.char_w * 12.0 / 13.0 + 8.0).max(24.0) + 4.0 + 16.0
    }

    fn paint_text(&mut self, body: R, secondary:bool) {
        let t = self.theme;
        let line_h = self.gfx.line_h;
        let gutter = self.gutter_width();
        let text_x = body.x + gutter + 1.0 + 4.0;
        self.text_x = text_x;
        // Bookmarks: the tool window loads local project state into `ide.bookmarks` on first use.
        if !self.panels.contains_key(&Tool::Bookmarks) {
            self.with_panel(Tool::Bookmarks, |p, app| p.poll(app));
        }
        let e = &crate::state::options().editor;
        let vcs = if e.general.highlight_modified_lines { self.vcs_markers() } else { None };
        let Some(od) = self.docs.get(self.active) else { return };
        let d = &od.doc;
        let lines = d.row_count();
        let view_lines = body.h / line_h;
        let max_scroll = (lines as f32 - 1.0).max(0.0);
        let scroll = d.scroll_line.clamp(0.0, max_scroll);
        let first = scroll.floor() as usize;
        let y_off = (scroll - first as f32) * line_h;
        let (caret_line, caret_col) = d.line_col(d.caret);
        let (sel_a, sel_b) = d.selection();
        let focused = !secondary && self.focus == Focus::Editor && self.active_window;
        // Find-bar matches and usages of the identifier at the caret, for the visible lines only.
        let vis_a = d.rope.line_to_char(d.row_to_line(first).min(d.line_count().saturating_sub(1)));
        let last_line = d.row_to_line((first + view_lines.ceil() as usize + 1).min(lines.saturating_sub(1)));
        let vis_b = if last_line + 1 < d.rope.len_lines() { d.rope.line_to_char(last_line + 1) } else { d.rope.len_chars() };
        let find_marks = if secondary { Vec::new() } else { self.find_marks(vis_a, vis_b) };
        let usages = if !e.code_editing.highlight_usages || d.has_selection() || d.rope.len_bytes() > 4 * 1024 * 1024 {
            Vec::new()
        } else {
            crate::model::editor::search::word_at(&d.rope, d.caret)
                .map(|(a, b)| d.rope.slice(a..b).to_string())
                .filter(|w| !is_keyword(w))
                .map(|w| crate::model::editor::search::occurrences(&d.rope, &w, vis_a, vis_b))
                .filter(|v| v.len() > 1)
                .unwrap_or_default()
        };
        self.gfx.clip(body);
        let mut caret_xy = None;
        let bracket = if e.code_editing.highlight_braces { matching_bracket(d) } else { [None,None] };
        let diags = d.path.as_ref().and_then(|p| self.ide.diags.get(p));
        let bps = d.path.as_ref().and_then(|p| self.ide.breakpoints.get(p));
        let d_path = d.path.as_deref();
        let exec = self.ide.exec_line.as_ref().filter(|(p, _)| d.path.as_ref() == Some(p)).map(|(_, l)| *l);
        let marks = d.path.as_ref().and_then(|p| self.ide.bookmarks.get(p));
        let inline = self.inline_debug_values().filter(|(p, _, _)| d.path.as_ref() == Some(p));
        const BOOKMARK: icons::Icon = icons::Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/bookmarks/bookmark.svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/bookmarks/bookmark_dark.svg"))),
        };
        use super::actions::gaps;
        let wrap=d_path.is_some_and(gaps::soft_wrap);
        let docs=d_path.filter(|p|gaps::rendered_docs(p)).map(|_|gaps::doc_comment_lines(d));
        let mut rows=Vec::new();
        let count=view_lines.ceil() as usize+1;
        for row in first..lines.min(first+count){
            let line=d.row_to_line(row);
            if wrap{
                let cols=((body.x+body.w-text_x-14.)/self.gfx.char_w) as usize;
                rows.extend(gaps::wrap_segments(&d.line_text(line),cols).into_iter().map(|(b,e)|(line,b,e)));
            }else{rows.push((line,0,usize::MAX));}
            if rows.len()>=count{break}
        }
        for (i,&(line,offset,end)) in rows.iter().take(count).enumerate(){
            let y = body.y + i as f32 * line_h - y_off;
            let mut text = d.line_text(line);
            if docs.as_ref().is_some_and(|v|v.get(line)==Some(&true))&&line!=caret_line{text=gaps::render_doc_line(&text);}
            if wrap{text=text.chars().skip(offset).take(end-offset).collect();}

            let w16 = wide(&text);
            if line == caret_line && !d.has_selection() {
                self.gfx.fill(R::new(body.x, y, body.w, line_h), t.current_line);
            }
            if exec == Some(line) {
                self.gfx.fill(R::new(body.x, y, body.w, line_h), (t.accent & 0xffff_ff00) | 0x48);
            }
            if bps.is_some_and(|s| s.contains(&line)) {
                self.gfx.fill(R::new(body.x + gutter * 0.0 + 1.0, y, body.w - 1.0, line_h), (t.danger & 0xffff_ff00) | 0x30);
                let d = (line_h * 0.55).round();
                let dot = R::new(body.x + gutter - 4.0 - 16.0 + (16.0 - d) / 2.0, y + (line_h - d) / 2.0, d, d);
                self.gfx.fill_round(dot, d / 2.0, t.danger);
                if d_path.is_some_and(|p| crate::model::dap::condition(p, line).is_some()) {
                    self.gfx.text("?", dot, Font::Ui12, 0xffffffff, Align::Center);
                }
            }
            if marks.is_some_and(|s| s.contains(&line)) && !bps.is_some_and(|s| s.contains(&line)) {
                self.gfx.icon(BOOKMARK, t.dark, body.x + gutter - 4.0 - 16.0 + 1.0, y + (line_h - 14.0) / 2.0, 14.0);
            }
            // Line number, right-aligned in the number column.
            let num_w = gutter - 4.0 - 16.0;
            if e.folding.show_outline && d.fold_at(line).is_some(){self.gfx.text("…",R::new(body.x+num_w,y,16.,line_h),Font::Ui13,t.accent,Align::Left);}
            if let Some((v,rows))=&od.blame && *v==d.version && let Some(label)=rows.get(line){
                self.gfx.text(label,R::new(body.x+4.,y,138.,line_h),Font::Ui12,t.fg_muted,Align::Left);
            }
            if let Some(kind) = vcs.as_ref().and_then(|m| m.get(line)).copied().filter(|k| *k != 0) {
                use super::refactor::{ADDED, DELETED};
                let x = body.x + gutter - 4.0;
                match kind {
                    DELETED => self.gfx.fill(R::new(x - 2.0, y - 1.0, 7.0, 2.0), if t.dark { 0x868a91ff } else { 0x9fa2a8ff }),
                    ADDED => self.gfx.fill(R::new(x, y, 3.0, line_h), if t.dark { 0x549159ff } else { 0x5fb865ff }),
                    _ => self.gfx.fill(R::new(x, y, 3.0, line_h), if t.dark { 0x375fadff } else { 0x6c9bffff }),
                }
            }
            let num_color = if line == caret_line { t.line_number_current } else { t.line_number };
            if e.appearance.line_numbers {
                let number = match e.appearance.line_number_mode.as_str() {
                    "relative" => line.abs_diff(caret_line),
                    "hybrid" if line != caret_line => line.abs_diff(caret_line),
                    _ => line+1,
                };
                self.gfx.text(&number.to_string(), R::new(body.x, y, num_w - 4.0, line_h), Font::Code12, num_color, Align::Right);
            }
            let Some(layout) = self.gfx.layout(&w16, Font::Code, line_h) else { continue };
            // Syntax colours.
            let to16 = |col: u32| -> u32 { text.chars().take(col as usize).map(|c| c.len_utf16() as u32).sum() };
            if let Some(spans) = od.hl.lines.get(line) {
                for s in spans {
                    let a = to16(s.start.saturating_sub(offset as u32));
                    let b = to16(s.end.saturating_sub(offset as u32));
                    if b > a {
                        self.gfx.color_range(&layout, a, b - a, t.syntax(s.kind));
                    }
                }
            }
            let x0 = text_x - if wrap{0.}else{d.scroll_x};
            let ls = d.rope.line_to_char(line)+offset;
            let le = ls + text.chars().count();
            // Usages of the identifier at the caret, then search matches.
            for (marks, color) in [(&usages, (t.selection_inactive & 0xffff_ff00) | 0x90), (&find_marks, t.search_result)] {
                for &(a, b) in marks.iter().filter(|m| m.0 < le.max(ls + 1) && m.1 > ls) {
                    let ca = (a.max(ls) - ls) as u32;
                    let cb = (b.min(le) - ls) as u32;
                    let (xa, _) = hit_x(&layout, to16(ca));
                    let (xb, _) = hit_x(&layout, to16(cb));
                    self.gfx.fill_round(R::new(x0 + xa, y + 1.0, (xb - xa).max(2.0), line_h - 2.0), 3.0, color);
                }
            }
            for extra in &d.extra {
                let (a,b)=extra.range();
                if a>le || b<ls { continue }
                let x=|pos:usize| x0+hit_x(&layout,to16((pos.clamp(ls,le)-ls) as u32)).0;
                if a!=b { self.gfx.fill(R::new(x(a),y,(x(b)-x(a)).max(1.),line_h),if focused{t.selection}else{t.selection_inactive}); }
                if focused && self.caret_on && (ls..=le).contains(&extra.caret) {self.gfx.fill(R::new(x(extra.caret),y+2.,2.,line_h-4.),t.caret);}
            }
            // Selection.
            if sel_a != sel_b && sel_a <= le && sel_b >= ls {
                let ca = sel_a.max(ls) - ls;
                let cb = sel_b.min(le) - ls;
                let (xa, _) = hit_x(&layout, to16(ca as u32));
                let (mut xb, _) = hit_x(&layout, to16(cb as u32));
                if sel_b > le {
                    xb += self.gfx.char_w * 0.6;
                }
                let c = if focused { t.selection } else { t.selection_inactive };
                self.gfx.fill(R::new(x0 + xa, y, (xb - xa).max(0.0), line_h), c);
            }
            // Matched brackets.
            for (bl, bc) in bracket.iter().flatten() {
                if *bl == line {
                    let (xa, _) = hit_x(&layout, to16(*bc as u32));
                    let (xb, _) = hit_x(&layout, to16(*bc as u32 + 1));
                    self.gfx.fill(R::new(x0 + xa, y + 1.0, xb - xa, line_h - 2.0), t.matched_brace);
                }
            }
            // Diagnostics: underline the reported range.
            for dg in diags.into_iter().flatten() {
                if (dg.line as usize) > line || (dg.end_line as usize) < line {
                    continue;
                }
                let len16 = text.encode_utf16().count() as u32;
                let a = if dg.line as usize == line { dg.col.min(len16) } else { 0 };
                let mut b = if dg.end_line as usize == line { dg.end_col.min(len16) } else { len16 };
                if b <= a {
                    b = (a + 1).min(len16.max(a + 1));
                }
                let (xa, _) = hit_x(&layout, a);
                let (xb, _) = hit_x(&layout, b);
                let c = match dg.severity {
                    1 => t.danger,
                    2 => t.warning,
                    _ => t.fg_muted,
                };
                let w = (xb - xa).max(self.gfx.char_w);
                self.gfx.fill(R::new(x0 + xa, y + line_h - 2.0, w, 1.5), c);
            }
            self.gfx.clip(R::new(text_x - 2.0, body.y, body.r() - text_x + 2.0, body.h));
            if e.show_whitespace || e.appearance.indent_guides {
                let lead = text.len() - text.trim_start_matches([' ', '\t']).len();
                let end = text.trim_end_matches([' ', '\t']).len();
                let tab = e.tab_size.clamp(1,16) as usize;
                let mut col = 0;
                let mut pos = 0;
                for (i,ch) in text.char_indices() {
                    if !e.show_whitespace && i >= lead { break; }
                    if ch == ' ' || ch == '\t' {
                        let guide = e.appearance.indent_guides && i < lead && col > 0 && col % tab == 0;
                        let mark = e.show_whitespace && if i >= end { e.appearance.whitespace_trailing }
                            else if i < lead { e.appearance.whitespace_leading } else { e.appearance.whitespace_inner };
                        if guide || mark {
                            let x = x0 + hit_x(&layout,pos).0;
                            if x > body.r() { break; }
                            if guide { self.gfx.fill(R::new(x,y,1.,line_h),t.indent_guide); }
                            if mark && ch == ' ' { self.gfx.ellipse(x+self.gfx.char_w/2.,y+line_h/2.,1.,t.fg_muted); }
                            if mark && ch == '\t' { self.gfx.fill(R::new(x+1.,y+line_h/2.,self.gfx.char_w-2.,1.),t.fg_muted); }
                        }
                        col += if ch == '\t' { tab-col%tab } else {1};
                    }
                    pos += ch.len_utf16() as u32;
                }
            }
            self.gfx.draw_layout(&layout, x0, y, t.fg_editor);
            // Inline debug values on the lines leading to the execution point.
            if let Some((_, ex, vals)) = &inline
                && line <= *ex
                && line + 40 >= *ex
            {
                let s = super::hover::inline_values(&text, vals);
                if !s.is_empty() {
                    let end = hit_x(&layout, text.encode_utf16().count() as u32).0;
                    let x = x0 + end + self.gfx.char_w * 3.0;
                    self.gfx.text(&s, R::new(x, y, (body.r() - x).max(0.0), line_h), Font::Code, t.fg_muted, Align::Left);
                }
            }
            self.gfx.unclip();
            if line == caret_line && (offset..=end).contains(&caret_col) {
                let (cx, _) = hit_x(&layout, to16((caret_col-offset) as u32));
                caret_xy = Some((x0 + cx, y));
            }
        }
        gaps::set_wrap_rows(if wrap{rows}else{vec![]});
        if let Some((cx, cy)) = caret_xy
            && focused
            && self.caret_on
            && cx >= text_x - 1.0
        {
            let block = e.appearance.block_caret || super::vim::block_caret();
            self.gfx.fill(R::new(cx.round(), cy + 2.0, if block {self.gfx.char_w} else {2.}, line_h - 4.0), if block {(t.caret & 0xffffff00)|110} else {t.caret});
        }
        // Gutter border.
        self.gfx.fill(R::new(body.x + gutter, body.y, 1.0, body.h), t.indent_guide);
        self.gfx.unclip();
        if !secondary {self.refactor.caret_xy = caret_xy; self.paint_code_popups(body, caret_xy);}
        let content = (lines as f32 + view_lines - 1.0) * line_h;
        self.hit(body, Hit::EditorText);
        self.vscroll(body, content, scroll * line_h, Some(Hit::EditorVScroll));
    }

    // --------------------------------------------------------------- bottom

    fn paint_bottom(&mut self, r: R) {
        let t = self.theme;
        self.gfx.fill_round(r, RADIUS, t.island);
        let tool = self.bottom_tool.unwrap_or(Tool::Run);
        match tool {
            Tool::Run => {
                let running = self.runner.is_running();
                let title = self.runner.console.lock().title.clone();
                self.panel_header(r,Tool::Run,&[]);
                let live=self.sessions.len();
                let count=1+live+self.past_runs.len();
                let mut x=r.x+8.+self.gfx.measure("Run",Font::Ui13Bold)+30.;
                let mut space=(r.r()-x-40.).max(0.);
                let overflow=space < count as f32*92. && count>1;
                if overflow { space=(space-48.).max(0.); }
                let visible=((space/92.) as usize).max(usize::from(space>=50.)).min(count);
                let start=self.run_page.min(count-visible);
                if overflow && visible>0 {
                    for (offset,pos,ic) in [(0.,start.saturating_sub(visible),icons::CHEVRON_LEFT),
                                            (24.,(start+visible).min(count-visible),icons::CHEVRON_RIGHT)] {
                        let b=R::new(x+space+offset,r.y+8.5,24.,24.);
                        if pos!=start {
                            self.button_bg(b,Hit::RunPage(pos),4.);
                            self.hit(b,Hit::RunPage(pos));
                        }
                        self.gfx.icon(ic,t.dark,b.x+4.,b.y+4.,16.);
                    }
                }
                if !title.is_empty() || count>1 {
                    for i in start..start+visible {
                        let (label,active)=if i==0 {(title.clone(),running)}
                            else if i<=live {
                                let c=self.sessions[i-1].console.lock();
                                (c.title.clone(),c.running)
                            } else {(self.past_runs[i-live-1].0.clone(),false)};
                        let w=(self.gfx.measure(&label,Font::Ui13)+55.).min(space/visible as f32).min(240.)-4.;
                        // Islands tab pill (Tabs.module.css): the selected one is filled and outlined.
                        let _ = active;
                        let tab=R::new(x,r.y+(HEADER_H-28.)/2.,w,28.);
                        let h=Hit::RunTab(i);
                        if self.run_tab==i {
                            self.gfx.fill_round(tab,6.,t.tab_selected_inactive);
                            self.gfx.stroke_round(tab,6.,t.tab_border_inactive,1.);
                        } else { self.button_bg(tab,h,6.); }
                        self.gfx.icon(icons::RUN,t.dark,x+8.,tab.y+6.,16.);
                        self.gfx.text(&label,R::new(x+28.,tab.y,w-50.,28.),Font::Ui13,t.fg,Align::Left);
                        self.hit(tab,h);
                        let close=R::new(tab.r()-22.,tab.y+5.,18.,18.);
                        self.button_bg(close,Hit::CloseRun(i),4.);
                        self.gfx.icon(icons::CLOSE,t.dark,close.x+3.,close.y+3.,12.);
                        self.hit(close,Hit::CloseRun(i));
                        x+=w+4.;
                    }
                }
                self.gfx.fill(R::new(r.x,r.y+HEADER_H-1.,r.w,1.),t.border);
                let bar=if r.h>HEADER_H+48. && !title.is_empty(){32.}else{0.};
                if bar>0. {
                    // RunView.tsx toolbar: lifecycle | find, stack trace, scroll to end, clear | more.
                    let mut x=r.x+8.;
                    let live_tab=self.run_tab==0 || self.run_tab<=self.sessions.len();
                    let stoppable=running && self.run_tab==0;
                    let groups:[&[(Hit,crate::icons::Icon,bool,bool)];3]=[
                        &[(Hit::BottomRerun,icons::RERUN,true,false),(Hit::BottomStop,icons::STOP,stoppable,false),(Hit::RunDebug,icons::DEBUG,live_tab,false)],
                        &[(Hit::RunStep(false),icons::ARROW_UP,true,false),(Hit::RunStep(true),icons::ARROW_DOWN,true,false),
                          (Hit::RunFollow,icons::SCROLL_TO_END,true,self.console_follow),(Hit::ClearRun,icons::DELETE,true,false)],
                        &[(Hit::RunMore,icons::MORE_H,true,false)],
                    ];
                    let y=r.y+HEADER_H+4.;
                    'groups: for (gi,group) in groups.iter().enumerate() {
                        if gi>0 { x+=10.; }
                        for &(h,ic,enabled,pressed) in group.iter() {
                            if x+26.>r.r(){break 'groups}
                            let b=R::new(x,y,26.,26.);
                            if pressed {self.gfx.fill_round(b,6.,t.toolbar_pressed);}
                            if enabled { self.button_bg(b,h,6.); self.hit(b,h); }
                            self.gfx.icon(ic,t.dark,x+5.,y+5.,16.);
                            if !enabled { self.gfx.fill(R::new(x+4.,y+4.,18.,18.),(t.island&0xffffff00)|0x99); }
                            x+=30.;
                        }
                    }
                }
                let body=R::new(r.x,r.y+HEADER_H+bar,r.w,(r.h-HEADER_H-bar-4.).max(0.));
                if let Some((_,lines))=self.past_runs.get(self.run_tab.wrapping_sub(1+self.sessions.len())){
                    let lines=lines.clone();self.paint_console(body,&lines,None,None);
                }else{
                    let console = self.runner.console.clone();
                    let input = self.typing_into_run().then(|| self.run_input.clone());
                    let c=console.lock();
                    self.paint_console(body, &c.lines, input.as_deref(), Some((&c.colors, c.line_id(0))));
                }
            }
            Tool::Debug => {
                self.panel_header(r, Tool::Debug, &[(Hit::BottomStop, icons::STOP)]);
                self.gfx.fill(R::new(r.x, r.y + HEADER_H - 1.0, r.w, 1.0), t.border);
                let body = R::new(r.x, r.y + HEADER_H, r.w, r.h - HEADER_H - 4.0);
                for (i,label) in ["Debugger","Console"].iter().enumerate(){
                    let tr=R::new(r.x+92.+i as f32*86.,r.y+5.,84.,HEADER_H-7.);
                    if tr.r()>r.r()-94.{break}
                    let h=Hit::DebugConsole(i==1);
                    self.button_bg(tr,h,4.);
                    if self.debug_console==(i==1){self.gfx.fill(R::new(tr.x,tr.b()-2.,tr.w,2.),t.accent);}
                    self.gfx.text(label,tr,Font::Ui13,t.fg_strong,Align::Center);self.hit(tr,h);
                }
                for i in 0..self.ide.background.len(){
                    let tr=R::new(r.x+268.+i as f32*94.,r.y+5.,92.,HEADER_H-7.);
                    if tr.r()>r.r()-94.{break}
                    let h=Hit::DebugSession(i);self.button_bg(tr,h,4.);
                    let label=if self.ide.background[i].1.is_some(){"Paused"}else{"Running"};
                    self.gfx.text(&format!("{} {}",label,i+1),tr,Font::Ui13,t.fg_strong,Align::Center);self.hit(tr,h);
                }
                if self.debug_console && let Some(console)=self.ide.dap.as_ref().map(|d|d.console.clone()){
                    let c=console.lock();self.paint_console(body,&c.lines,None,Some((&c.colors,c.line_id(0))))
                }else{self.paint_debug(body);}
            }
            Tool::Problems => {
                self.panel_header(r, Tool::Problems, &[]);
                self.gfx.fill(R::new(r.x, r.y + HEADER_H - 1.0, r.w, 1.0), t.border);
                let body = R::new(r.x, r.y + HEADER_H, r.w, r.h - HEADER_H - 4.0);
                self.paint_problems(body);
            }
            other => self.paint_tool(r, other),
        }
    }

    pub fn paint_console(&mut self, body: R, lines: &[(Stream, String)], input: Option<&str>, colors: Option<(&std::collections::HashMap<usize, Vec<crate::model::run::Span>>, usize)>) {
        let t = self.theme;
        let lh = 20.0;
        let pending_input = input.filter(|text| !text.is_empty());
        let total = lines.len() + pending_input.is_some() as usize;
        let content = total as f32 * lh + 8.0;
        let max_scroll = (content - body.h).max(0.0);
        if self.console_follow {
            self.console_scroll = max_scroll;
        }
        self.console_scroll = self.console_scroll.clamp(0.0, max_scroll);
        self.gfx.clip(body);
        let mut web = Vec::new();
        let mut links = Vec::new();
        let first = (self.console_scroll / lh) as usize;
        let n = (body.h / lh) as usize + 2;
        let mut dx=0.;
        if self.bottom_tool==Some(Tool::Run) && self.run_horizontal>0. {
            let longest=lines.iter().skip(first).take(n).map(|(_,line)|self.gfx.measure(line,Font::Code)).fold(0.,f32::max);
            self.run_horizontal=self.run_horizontal.min((longest-body.w+32.).max(0.));
            dx=self.run_horizontal;
        }
        self.console_view = Some(super::console_sel::ConsoleView { body, scroll: self.console_scroll, dx, lh });
        let sel_id = self.console_sel.and_then(|_| self.console_id());
        for i in first..(first + n).min(total) {
            let y = body.y + 4.0 + i as f32 * lh - self.console_scroll;
            let r = R::new(body.x + 12.0-dx, y, body.w - 24.0+dx, lh);
            if i < lines.len() {
                let (s, text) = &lines[i];
                for (at,url) in super::web_links::urls(text) {
                    let x=r.x+self.gfx.measure(&text[..at],Font::Code);
                    web.push((R::new(x,y,self.gfx.measure(url,Font::Code),lh),url));
                }
                if let Some(id) = sel_id
                    && let Some((xa, xb)) = self.console_sel_span(id, i, text)
                {
                    self.gfx.fill(R::new(r.x + xa, y + 1.0, xb - xa, lh - 2.0), if self.focus == Focus::Console { t.selection } else { t.selection_inactive });
                }
                let c = match s {
                    Stream::Out => t.fg_editor,
                    Stream::Err => t.danger,
                    Stream::System => t.fg_muted,
                };
                match colors.and_then(|(m, first)| m.get(&(first + i))) {
                    Some(spans) => {
                        // Uncoloured gaps in the stream colour, each run in its ANSI colour.
                        let mut at = 0;
                        let draw = |gfx: &super::gfx::Gfx, a: usize, b: usize, col: u32| {
                            if b > a && text.is_char_boundary(a) && text.is_char_boundary(b) && b <= text.len() {
                                let x = gfx.measure(&text[..a], Font::Code);
                                gfx.text(&text[a..b], R::new(r.x + x, y, (r.w - x).max(0.0), lh), Font::Code, col, Align::Left);
                            }
                        };
                        for &(a, b, ac) in spans {
                            draw(&self.gfx, at, a, c);
                            draw(&self.gfx, a, b, super::terminal::ansi_color(ac, t.dark));
                            at = b;
                        }
                        draw(&self.gfx, at, text.len(), c);
                    }
                    None => self.gfx.text(text, r, Font::Code, c, Align::Left),
                }
                if let Some(l) = crate::model::nav::links::find(text, self.project.as_deref())
                    && self.console_links.len() < u16::MAX as usize
                {
                    let xa = self.gfx.measure(&text[..l.start], Font::Code);
                    let xb = self.gfx.measure(&text[..l.end], Font::Code);
                    let lr = R::new(r.x + xa, y, xb - xa, lh);
                    self.gfx.text(&text[l.start..l.end], R::new(lr.x, y, lr.w + 40.0, lh), Font::Code, t.link, Align::Left);
                    self.gfx.fill(R::new(lr.x, y + lh - 3.0, lr.w, 1.0), t.link);
                    links.push((lr, (l.path, l.line)));
                }
            } else if let Some(text) = pending_input {
                let input_rect = R::new(body.x + 12.0, y, body.w - 24.0, lh);
                self.gfx.text(text, input_rect, Font::Code, t.fg_strong, Align::Left);
                if self.focus == Focus::Console && self.caret_on {
                    let w = self.gfx.measure(text, Font::Code);
                    self.gfx.fill(R::new(input_rect.x + w, y + 2.0, 2.0, lh - 4.0), t.caret);
                }
            }
        }
        self.hit(body, if input.is_some() { Hit::ConsoleInput } else { Hit::Console });
        // Links register after the body so they win the hit test; indices stay valid until the next paint.
        for (rect,url) in web { self.web_link(body,rect,url,url); }
        self.gfx.unclip();
        for (lr, target) in links {
            let i = self.console_links.len() as u16;
            self.console_links.push(target);
            let (top, bot) = (lr.y.max(body.y), lr.b().min(body.b()));
            if bot > top {
                let left=lr.x.max(body.x);
                self.hit(R::new(left, top, (lr.r().min(body.r())-left).max(0.), bot - top), Hit::ConsoleLink(i));
            }
        }
        self.vscroll(body, content, self.console_scroll, Some(Hit::ConsoleVScroll));
    }

    // ---------------------------------------------------------------- status

    fn paint_navigation(&mut self,y:f32,right:f32){
        let t=self.theme;
        let h=STATUS_H-3.;
        let mut x = 10.0;
        // Breadcrumbs: project › folders › file.
        let mut crumbs: Vec<String> = Vec::new();
        if let Some(p) = &self.project {
            crumbs.push(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            let target = self.doc().and_then(|d| d.doc.path.clone()).or_else(|| self.rows.get(self.tree_sel).map(|r| r.path.clone()));
            if let Some(f) = target
                && let Ok(rel) = f.strip_prefix(p)
            {
                crumbs.extend(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()));
            }
        }
        for (i, c) in crumbs.iter().enumerate() {
            if x+self.gfx.measure(c,Font::Ui13)+24.>right {break}
            if i > 0 {
                self.gfx.icon(icons::CHEVRON_RIGHT, t.dark, x, y + (h - 16.0) / 2.0, 16.0);
                x += 16.0;
            }
            let w = self.gfx.measure(c, Font::Ui13);
            let r = R::new(x, y + 4.0, w + 8.0, h - 8.0);
            if self.is_hover(Hit::StatusCrumb(i)) {
                self.gfx.fill_round(r, 4.0, t.toolbar_hover);
            }
            self.gfx.text(c, R::new(x + 4.0, y, w + 2.0, h), Font::Ui13, t.fg_secondary, Align::Left);
            self.hit(r, Hit::StatusCrumb(i));
            x += w + 8.0;
        }
    }

    fn paint_status(&mut self) {
        let t = self.theme;
        let y = self.height - STATUS_H;
        let h = STATUS_H - 3.0;
        let right=if self.doc().is_some(){self.width-360.}else{self.width-12.};
        if let Some((msg,at))=&self.status && at.elapsed().as_secs()<4 {
            self.gfx.text(msg,R::new(12.,y,(right-12.).max(0.),h),Font::Ui13,t.fg_secondary,Align::Left);
        }else if crate::state::options().appearance.navigation_bar==ide_core::settings::NavigationBarPosition::StatusBar {
            self.paint_navigation(y,right);
        }
        // Right side.
        let Some(d) = self.doc() else { return };
        let (line, col) = d.doc.line_col(d.doc.caret);
        let sel = d.doc.has_selection().then(|| {
            let (a, b) = d.doc.selection();
            let lines = d.doc.rope.char_to_line(b) - d.doc.rope.char_to_line(a);
            if lines > 0 { format!(" ({} chars, {} line breaks)", b - a, lines) } else { format!(" ({} chars)", b - a) }
        });
        let indent = if d.doc.indent.starts_with('\t') { "Tab".to_string() } else { format!("{} spaces", d.doc.indent.len()) };
        let items = [
            (Hit::StatusPos, format!("{}:{}{}", line + 1, col + 1, sel.unwrap_or_default())),
            (Hit::StatusSep, if d.doc.crlf { "CRLF".into() } else if d.doc.cr { "CR".into() } else { "LF".into() }),
            (Hit::StatusEnc, "UTF-8".into()),
            (Hit::StatusIndent, indent),
        ];
        let lang = d.lang_name.clone();
        let mut rx = self.width - 10.0;
        let lw = self.gfx.measure(&lang, Font::Ui13);
        rx -= lw + 8.0;
        self.gfx.text(&lang, R::new(rx + 4.0, y, lw + 2.0, h), Font::Ui13, t.fg_muted, Align::Left);
        for (hit, s) in items.into_iter().rev() {
            let w = self.gfx.measure(&s, Font::Ui13);
            rx -= w + 8.0 + 4.0;
            let r = R::new(rx, y + 4.0, w + 8.0, h - 8.0);
            if self.is_hover(hit) {
                self.gfx.fill_round(r, 4.0, t.toolbar_hover);
            }
            self.gfx.text(&s, R::new(rx + 4.0, y, w + 2.0, h), Font::Ui13, t.fg_muted, Align::Left);
            self.hit(r, hit);
        }
        if let Some(v) = super::vim::status() {
            let w = self.gfx.measure(&v, Font::Ui13);
            rx -= w + 12.0;
            self.gfx.text(&v, R::new(rx + 4.0, y, w + 2.0, h), Font::Ui13, t.fg_secondary, Align::Left);
        }
    }

    // ----------------------------------------------------------------- popup

    fn paint_popup(&mut self) {
        let t = self.theme;
        let w = 670.0f32.min(self.width - 40.0);
        let x = (self.width - w) / 2.0;
        let y = TITLE_H + self.height * 0.1;
        let rows_max = 14usize;
        let Some(p) = &self.popup else { return };
        let n = p.results.len().min(rows_max);
        let q = p.query.clone();
        let custom=p.extra_title;
        let tab=p.tab;
        let h = 76.0 + 1.0 + (n.max(1) as f32) * ROW_H + 8.0;
        let r = R::new(x, y, w, h);
        // Soft popup shadow.
        for i in 1..=6 {
            let s = i as f32 * 2.0;
            self.gfx.fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 3.0, r.w + s, r.h + s), RADIUS + s / 2.0, 0x0000000a);
        }
        self.gfx.fill_round(r, RADIUS, t.popup);
        self.gfx.stroke_round(r, RADIUS, t.border_popup, 1.0);
        self.hit(r, Hit::Popup);
        let mut left=x+10.;
        for (i,label) in ["All","Classes","Files","Symbols","Actions"].iter().enumerate(){
            if custom.is_some() && i!=3{continue}
            let label=custom.unwrap_or(label);
            let tw=self.gfx.measure(label,Font::Ui13)+22.;
            let tr=R::new(left,y,tw,32.);
            self.gfx.text(label,tr,Font::Ui13,if i==tab{t.fg_strong}else{t.fg_muted},Align::Center);
            if i==tab{self.gfx.fill(R::new(left,y+30.,tw,2.),t.accent);}
            self.hit(tr,Hit::SearchTab(i));left+=tw;
        }
        let y=y+32.;
        self.gfx.icon(icons::SEARCH, t.dark, x + 12.0, y + 12.0, 20.0);
        let input = R::new(x + 40.0, y, w - 52.0, 44.0);
        if q.is_empty() {
            self.gfx.text(if custom.is_some(){"Search files · Enter to open"}else if matches!(tab,1|3){"Search declarations in open files"}else{"Search Everywhere"}, input, Font::Ui15, t.fg_faint, Align::Left);
        } else {
            self.gfx.text(&q, input, Font::Ui15, t.fg_strong, Align::Left);
        }
        if self.caret_on {
            let qw = self.gfx.measure(&q, Font::Ui15);
            self.gfx.fill(R::new(input.x + qw, y + 13.0, 1.0, 18.0), t.caret);
        }
        self.hit(input, Hit::PopupInput);
        self.gfx.fill(R::new(x, y + 44.0, w, 1.0), t.border_popup);
        let files = self.files.clone();
        let files = files.lock();
        let p = self.popup.as_ref().unwrap();
        let (selected, scroll) = (p.selected, p.scroll);
        let results: Vec<usize> = p.results.iter().skip(scroll).take(rows_max).copied().collect();
        if results.is_empty() {
            let msg = if p.symbols.is_some(){"Scanning project…"}else if p.discovery.is_some(){"Loading…"}else if custom.is_some(){"Nothing found"}else if !self.files_ready { "Indexing…" } else if q.is_empty() { "No recent files" } else { "Nothing found" };
            self.gfx.text(msg, R::new(x, y + 49.0, w, ROW_H), Font::Ui13, t.fg_muted, Align::Center);
        }
        for (i, fi) in results.into_iter().enumerate() {

            let ry = y + 45.0 + 4.0 + i as f32 * ROW_H;
            let rr = R::new(x + 6.0, ry, w - 12.0, ROW_H);
            if scroll + i == selected {
                self.gfx.fill_round(rr, 4.0, t.tree_selected);
            } else if self.hover == Some(Hit::PopupRow(scroll + i)) {
                self.gfx.fill_round(rr, 4.0, t.tree_hover);
            }
            if let Some((name,detail,_,_,_))=p.extras.get(usize::MAX-fi){
                self.gfx.text(name,R::new(rr.x+14.,ry,rr.w*0.55,ROW_H),Font::Ui13,t.fg_strong,Align::Left);
                self.gfx.text(detail,R::new(rr.x+rr.w*0.59,ry,rr.w*0.39,ROW_H),Font::Ui12,t.fg_muted,Align::Right);
                self.hits.push((rr,Hit::PopupRow(scroll+i)));continue;
            }
            let Some(path)=files.get(fi) else{continue};
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.gfx.icon(icons::for_file(&name), t.dark, x + 14.0, ry + 4.0, 16.0);
            let nw = self.gfx.measure(&name, Font::Ui13);
            self.gfx.text(&name, R::new(x + 36.0, ry, nw + 2.0, ROW_H), Font::Ui13, t.fg_strong, Align::Left);
            let rel = self.project.as_ref().and_then(|pr| path.parent().and_then(|pp| pp.strip_prefix(pr).ok())).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
            let px = x + 36.0 + nw + 8.0;
            self.gfx.text(&rel, R::new(px, ry, (x + w - 12.0 - px).max(0.0), ROW_H), Font::Ui13, t.fg_muted, Align::Left);
            self.hits.push((rr, Hit::PopupRow(scroll + i)));
        }
    }
}

fn hit_x(l: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout, pos16: u32) -> (f32, f32) {
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = l.HitTestTextPosition(pos16, false, &mut x, &mut y, &mut m);
    }
    (x, y)
}

/// The bracket at (or just before) the caret and its partner, as (line, col) pairs.
fn matching_bracket(d: &crate::model::editor::Document) -> [Option<(usize, usize)>; 2] {
    let n = d.rope.len_chars();
    if n == 0 || n > 2_000_000 {
        return [None, None];
    }
    let pick = |p: usize| -> Option<(usize, char)> { (p < n).then(|| (p, d.rope.char(p))).filter(|(_, c)| "()[]{}".contains(*c)) };
    let Some((p, c)) = pick(d.caret).or_else(|| d.caret.checked_sub(1).and_then(pick)) else { return [None, None] };
    let (open, close, fwd) = match c {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        '{' => ('{', '}', true),
        ')' => ('(', ')', false),
        ']' => ('[', ']', false),
        _ => ('{', '}', false),
    };
    let mut depth = 0i32;
    let limit = 20_000;
    let mut q = p;
    for _ in 0..limit {
        let ch = d.rope.char(q);
        if ch == open {
            depth += if fwd { 1 } else { -1 };
        } else if ch == close {
            depth += if fwd { -1 } else { 1 };
        }
        if depth == 0 {
            return [Some(d.line_col(p)), Some(d.line_col(q))];
        }
        if fwd {
            q += 1;
            if q >= n {
                break;
            }
        } else {
            if q == 0 {
                break;
            }
            q -= 1;
        }
    }
    [Some(d.line_col(p)), None]
}

// ------------------------------------------------------------ IDE panels

impl App {
    fn list_row(&mut self, r: R, i: usize, text: &str, color: u32, selected: bool, hit: Hit) {
        let t = self.theme;
        let lh = 22.0;
        let row = R::new(r.x, r.y + i as f32 * lh, r.w, lh);
        if row.y + lh > r.y + r.h {
            return;
        }
        if selected {
            self.gfx.fill(row, t.tree_selected_inactive);
        } else if self.hover == Some(hit) {
            self.gfx.fill(row, t.tree_hover);
        }
        self.gfx.text(text, R::new(row.x + 8.0, row.y + 3.0, row.w - 12.0, lh - 4.0), Font::Ui13, color, Align::Left);
        self.hit(row, hit);
    }

    fn paint_code_popups(&mut self, body: R, caret: Option<(f32, f32)>) {
        let t = self.theme;
        let Some((cx, cy)) = caret else { return };
        let lh = self.gfx.line_h;
        if let Some(c) = &self.ide.comp {
            let n = c.shown.len().min(12);
            let first = c.sel.saturating_sub(11);
            let rows: Vec<(String, String, bool)> = c.shown.iter().enumerate().skip(first).take(n).map(|(k, &i)| (c.items[i].label.clone(), c.items[i].detail.clone(), k == c.sel)).collect();
            let w = 420.0f32;
            let h = rows.len() as f32 * 22.0 + 6.0;
            let x = cx.min(body.r() - w).max(body.x);
            let y = if cy + lh + h > body.y + body.h { cy - h - 2.0 } else { cy + lh + 2.0 };
            let pr = R::new(x, y, w, h);
            self.gfx.fill_round(R::new(pr.x - 1.0, pr.y - 1.0, pr.w + 2.0, pr.h + 2.0), 6.0, t.border_popup);
            self.gfx.fill_round(pr, 6.0, t.popup);
            for (k, (label, detail, sel)) in rows.iter().enumerate() {
                let rr = R::new(x + 3.0, y + 3.0 + k as f32 * 22.0, w - 6.0, 22.0);
                if *sel {
                    self.gfx.fill_round(rr, 4.0, t.tree_selected);
                }
                self.gfx.text(label, R::new(rr.x + 8.0, rr.y + 3.0, rr.w * 0.6, 18.0), Font::Code12, t.fg_strong, Align::Left);
                self.gfx.text(detail, R::new(rr.x + rr.w * 0.6, rr.y + 3.0, rr.w * 0.4 - 8.0, 18.0), Font::Ui12, t.fg_muted, Align::Right);
            }
        } else if let Some(lines) = &self.ide.hover {
            let lines: Vec<(bool, String)> = lines.iter().take(14).cloned().collect();
            let w = 560.0f32;
            let h = lines.len() as f32 * 20.0 + 12.0;
            let x = cx.min(body.r() - w).max(body.x);
            let y = if cy - h - 4.0 > body.y { cy - h - 4.0 } else { cy + lh + 4.0 };
            let pr = R::new(x, y, w, h);
            self.gfx.fill_round(R::new(pr.x - 1.0, pr.y - 1.0, pr.w + 2.0, pr.h + 2.0), 6.0, t.border_popup);
            self.gfx.fill_round(pr, 6.0, t.tooltip);
            for (k, (code, s)) in lines.iter().enumerate() {
                let f = if *code { Font::Code12 } else { Font::Ui12 };
                self.gfx.text(s, R::new(x + 10.0, y + 6.0 + k as f32 * 20.0, w - 20.0, 18.0), f, t.fg, Align::Left);
            }
        }
        // Parameter Info above the caret: the signature with the current parameter highlighted.
        if let Some(sig) = self.ide.signature.clone() {
            let more = if sig.overloads.1 > 1 { format!("   {}/{}", sig.overloads.0, sig.overloads.1) } else { String::new() };
            let lw = self.gfx.measure(&sig.label, Font::Code12) + self.gfx.measure(&more, Font::Ui12);
            let dw = if sig.doc.is_empty() { 0.0 } else { self.gfx.measure(&sig.doc, Font::Ui12) };
            let w = (lw.max(dw) + 24.0).clamp(160.0, (body.w - 8.0).max(160.0));
            let h = if sig.doc.is_empty() { 28.0 } else { 48.0 };
            let x = cx.min(body.r() - w).max(body.x);
            let y = if cy - h - 4.0 > body.y { cy - h - 4.0 } else { cy + lh + 4.0 };
            let pr = R::new(x, y, w, h);
            self.gfx.fill_round(R::new(pr.x - 1.0, pr.y - 1.0, pr.w + 2.0, pr.h + 2.0), 6.0, t.border_popup);
            self.gfx.fill_round(pr, 6.0, t.tooltip);
            let (a, b) = sig.active.and_then(|i| sig.params.get(i).copied()).filter(|(a, b)| a <= b && *b <= sig.label.len() && sig.label.is_char_boundary(*a) && sig.label.is_char_boundary(*b)).unwrap_or((0, 0));
            let row = R::new(x + 12.0, y + 5.0, w - 24.0, 18.0);
            let mut px = row.x;
            for (s, c) in [(&sig.label[..a], t.fg), (&sig.label[a..b], t.link), (&sig.label[b..], t.fg)] {
                if s.is_empty() {
                    continue;
                }
                self.gfx.text(s, R::new(px, row.y, (row.r() - px).max(0.0), 18.0), Font::Code12, c, Align::Left);
                px += self.gfx.measure(s, Font::Code12);
            }
            if b > a {
                let xa = row.x + self.gfx.measure(&sig.label[..a], Font::Code12);
                self.gfx.fill(R::new(xa, row.y + 17.0, self.gfx.measure(&sig.label[a..b], Font::Code12), 1.0), t.link);
            }
            if !more.is_empty() {
                self.gfx.text(&more, R::new(px, row.y, (row.r() - px).max(0.0), 18.0), Font::Ui12, t.fg_muted, Align::Left);
            }
            if !sig.doc.is_empty() {
                self.gfx.text(&sig.doc, R::new(x + 12.0, y + 26.0, w - 24.0, 18.0), Font::Ui12, t.fg_muted, Align::Left);
            }
        }
    }

    fn paint_debug(&mut self, body: R) {
        // Toolbar rule below: steps, Run to Cursor and Resume need a pause, Pause a running session.
        let t = self.theme;
        let Some(d) = self.ide.dap.as_mut() else {
            self.empty_state(body, "Shift+F9 to debug · Ctrl+F8 toggles a breakpoint");
            return;
        };
        let state = format!("{:?}{}", d.state, if d.stop_reason.is_empty() { String::new() } else { format!(" ({})", d.stop_reason) });
        let thread=format!("Threads ({})  {}  ▾",d.threads.len(),d.threads.iter().find(|x|Some(x.0)==d.thread).map(|x|x.1.as_str()).unwrap_or("Select"));
        let frames: Vec<(String, bool)> = d.frames.iter().enumerate().map(|(i, f)| {
            let file = f.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            (format!("{}, {}:{}", f.name, file, f.line), i == d.frame)
        }).collect();
        let rows = d.rows();
        let fw = (body.w * 0.32).max(200.0);
        let mut x=body.x+6.;
        let st=d.state;let paused=st==crate::model::dap::State::Stopped;
        for (i,(label,_)) in DEBUG_BUTTONS.iter().enumerate(){
            let w=self.gfx.measure(label,Font::Ui12)+16.;
            if x+w>body.r(){break}
            let r=R::new(x,body.y+1.,w,22.);
            let h=Hit::DebugButton(i);
            // Steps need a paused thread; Pause needs a running one. Stop always applies.
            let on=match i{4=>st==crate::model::dap::State::Running,5=>st!=crate::model::dap::State::Ended,_=>paused};
            if on{self.button_bg(r,h,4.);}
            self.gfx.text(label,r,Font::Ui12,if on{t.fg_strong}else{t.fg_muted},Align::Center);
            if on{self.hit(r,h);}x+=w;
        }
        if x<body.r(){self.gfx.text(&state,R::new(x,body.y,body.r()-x,24.),Font::Ui12,t.fg_muted,Align::Right);}
        let fr = R::new(body.x, body.y + 24.0, fw, body.h - 24.0);
        let vr = R::new(body.x + fw + 1.0, body.y + 24.0, body.w - fw - 1.0, body.h - 24.0);
        self.gfx.fill(R::new(body.x + fw, body.y + 24.0, 1.0, body.h - 24.0), t.border);
        self.gfx.clip(fr);
        self.list_row(fr,0,&thread,t.fg_strong,false,Hit::DebugThread);
        for (i, (s, sel)) in frames.iter().enumerate() {
            self.list_row(fr, i+1, s, t.fg, *sel, Hit::DebugFrame(i));
        }
        self.gfx.unclip();
        self.ide.var_keys = rows.iter().map(|r| r.key.clone()).collect();
        self.gfx.clip(vr);
        for (i, r) in rows.iter().enumerate() {
            let arrow = if !r.has_children { "  " } else if r.expanded { "▾ " } else { "▸ " };
            let text = if r.scope { format!("{}{}{}", "  ".repeat(r.depth), arrow, r.name) } else if r.ty.is_empty() { format!("{}{}{} = {}", "  ".repeat(r.depth), arrow, r.name, r.value) } else { format!("{}{}{} = {{{}}} {}", "  ".repeat(r.depth), arrow, r.name, r.ty, r.value) };
            self.list_row(vr, i, &text, if r.scope { t.fg_strong } else { t.fg }, false, Hit::DebugVar(i));
        }
        self.gfx.unclip();
    }

    fn paint_problems(&mut self, body: R) {
        let t = self.theme;
        let proj = self.project.clone().unwrap_or_default();
        let mut list = Vec::new();
        let mut texts = Vec::new();
        let mut paths: Vec<&PathBuf> = self.ide.diags.keys().collect();
        paths.sort();
        for p in paths {
            for dg in &self.ide.diags[p] {
                let rel = p.strip_prefix(&proj).unwrap_or(p);
                let sev = match dg.severity { 1 => ("Error", t.danger), 2 => ("Warning", t.warning), _ => ("Info", t.fg_muted) };
                texts.push((format!("{}  {}:{}  {}", sev.0, rel.display(), dg.line + 1, dg.message.lines().next().unwrap_or_default()), sev.1));
                list.push((p.clone(), dg.line as usize, dg.col as usize));
            }
        }
        self.ide.problem_list = list;
        if texts.is_empty() {
            self.empty_state(body, "No problems found");
            return;
        }
        self.gfx.clip(body);
        for (i, (s, c)) in texts.iter().enumerate() {
            self.list_row(body, i, s, *c, false, Hit::Problem(i));
        }
        self.gfx.unclip();
    }


}

// ------------------------------------------------------- panels, dialogs

pub const FRAME_L: u8 = 1;
pub const FRAME_T: u8 = 2;
pub const FRAME_R: u8 = 4;
pub const FRAME_B: u8 = 8;
pub const FRAME_MOVE: u8 = 16;

/// Dialog rect after dragging its title (`FRAME_MOVE`) or edges by (dx, dy), kept inside the window.
pub fn frame_dragged(r0: R, edges: u8, dx: f32, dy: f32, width: f32, height: f32, min: (f32, f32)) -> R {
    let mut r = r0;
    if edges & FRAME_MOVE != 0 {
        r.x = (r0.x + dx).clamp(0., (width - r0.w).max(0.));
        r.y = (r0.y + dy).clamp(0., (height - r0.h).max(0.));
        return r;
    }
    let (mw, mh) = (min.0.min(r0.w), min.1.min(r0.h));
    if edges & FRAME_L != 0 {
        r.x = (r0.x + dx).min(r0.r() - mw).max(0.);
        r.w = r0.r() - r.x;
    }
    if edges & FRAME_R != 0 {
        r.w = (r0.w + dx).max(mw).min(width - r0.x);
    }
    if edges & FRAME_T != 0 {
        r.y = (r0.y + dy).min(r0.b() - mh).max(0.);
        r.h = r0.b() - r.y;
    }
    if edges & FRAME_B != 0 {
        r.h = (r0.h + dy).max(mh).min(height - r0.y);
    }
    r
}

impl App {
    /// Header and body of a tool window implemented as a [`super::panel::Panel`].
    pub fn paint_tool(&mut self, r: R, tool: Tool) {
        let t = self.theme;
        let actions = self.with_panel(tool, |p, app| p.actions(app)).unwrap_or_default();
        let btns: Vec<(Hit, icons::Icon)> = actions.iter().map(|(id, ic, _)| (Hit::PanelAction(tool, *id), *ic)).collect();
        self.panel_header(r, tool, &btns);
        let sub = self.with_panel(tool, |p, app| p.subtitle(app)).unwrap_or_default();
        if !sub.is_empty() {
            let tx = r.x + 8.0 + self.gfx.measure(tool.title(), Font::Ui13Bold) + 36.0;
            let right = r.r() - 8.0 - (btns.len() as f32 + 1.0) * 28.0;
            self.gfx.text(&sub, R::new(tx, r.y + 8.5, (right - tx).max(0.0), 24.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        let body = R::new(r.x, r.y + HEADER_H, r.w, r.h - HEADER_H - 4.0);
        if App::has_panel(tool) {
            self.with_panel(tool, |p, app| p.paint(app, tool, body));
        } else {
            self.empty_state(body, &format!("{} is not available yet", tool.title()));
        }
    }

    fn paint_dialog(&mut self) {
        let t = self.theme;
        let settings=self.dialog.as_ref().is_some_and(|d|d.settings_frame());
        if !settings && !self.dialog.as_ref().is_some_and(|d|d.chromeless()){ self.gfx.fill(R::new(0.0, 0.0, self.width, self.height), if t.dark { 0x00000070 } else { 0x00000040 }); }
        let Some(d) = self.dialog.as_ref() else { return };
        let (w, h) = d.size();
        let title = d.title();
        let w = w.min(self.width - 40.0);
        let h = h.min(self.height - 60.0);
        let r = R::new(((self.width - w) / 2.0).round(), ((self.height - h) / 2.0).max(TITLE_H / 2.0).round(), w, h);
        let floating = d.floating();
        // A dialog the user moved or resized keeps that geometry, kept inside the window.
        let framed = floating.is_none() && !d.chromeless();
        let r = match self.dialog_rect.filter(|_| framed) {
            Some(p) => {
                let (w, h) = (p.w.min(self.width), p.h.min(self.height));
                R::new(p.x.clamp(0., (self.width - w).max(0.)), p.y.clamp(0., (self.height - h).max(0.)), w, h)
            }
            None => r,
        };
        let r = floating.map_or(r, |p| R::new(
            if p.w == 0. { r.x } else { p.x.clamp(0., (self.width-w).max(0.)) },
            if p.h == 0. { r.y } else { p.y.clamp(0., (self.height-h).max(0.)) }, w,h));
        let bare=d.chromeless(); let source_form = d.source_form();
        let header = if source_form || floating.is_some() { 34. } else { 44. };
        for i in 1..=6 {
            let s = i as f32 * 2.0;
            self.gfx.fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 3.0, r.w + s, r.h + s), RADIUS + s / 2.0, 0x00000012);
        }
        self.gfx.fill_round(r, RADIUS, if settings || source_form || floating.is_some(){t.island}else{t.popup});
        self.gfx.stroke_round(r, RADIUS, t.border_popup, 1.0);
        self.hit(r, Hit::DialogArea); if bare {self.with_dialog(|d,app|d.paint(app,r));return;}
        if floating.is_some() {
            self.hit(R::new(r.x,r.y,r.w,header),Hit::Dialog(super::runconfigs::MOVE));
        }
        self.gfx.text(&title, R::new(r.x + 16.0, r.y, r.w - 60.0, header), Font::Ui13Bold, t.fg_strong, Align::Left);
        if framed {
            self.hit(R::new(r.x, r.y, r.w, header), Hit::DialogFrame(FRAME_MOVE));
        }
        let close = R::new(r.r() - 38.0, r.y + (header-24.)/2., 24.0, 24.0);
        self.button_bg(close, Hit::DialogClose, 6.0);
        self.gfx.icon(icons::CLOSE, t.dark, close.x + 4.0, close.y + 4.0, 16.0);
        self.hit(close, Hit::DialogClose);
        let body = R::new(r.x, r.y + header, r.w, r.h - header);
        self.with_dialog(|d, app| d.paint(app, body));
        if framed {
            // Resize grips on all four edges and corners, on top of the content.
            const G: f32 = 5.0;
            const C: f32 = 12.0;
            for (edges, g) in [
                (FRAME_L, R::new(r.x - G, r.y + C, 2. * G, r.h - 2. * C)),
                (FRAME_R, R::new(r.r() - G, r.y + C, 2. * G, r.h - 2. * C)),
                (FRAME_T, R::new(r.x + C, r.y - G, r.w - 2. * C, 2. * G)),
                (FRAME_B, R::new(r.x + C, r.b() - G, r.w - 2. * C, 2. * G)),
                (FRAME_L | FRAME_T, R::new(r.x - G, r.y - G, C + G, C + G)),
                (FRAME_R | FRAME_T, R::new(r.r() - C, r.y - G, C + G, C + G)),
                (FRAME_L | FRAME_B, R::new(r.x - G, r.b() - C, C + G, C + G)),
                (FRAME_R | FRAME_B, R::new(r.r() - C, r.b() - C, C + G, C + G)),
            ] {
                self.hit(g, Hit::DialogFrame(edges));
            }
        }
    }

    fn paint_balloon(&mut self) {
        if !crate::state::options().notifications.balloons { self.balloon=None; return; }
        let Some((i, at)) = self.balloon else { return };
        if at.elapsed().as_secs() >= 10 && !matches!(self.hover, Some(Hit::Balloon | Hit::BalloonAction(_) | Hit::BalloonClose)) {
            self.balloon = None;
            return;
        }
        let Some(n) = self.notices.get(i).cloned() else {
            self.balloon = None;
            return;
        };
        let t = self.theme;
        let lines: Vec<&str> = n.body.lines().take(4).collect();
        let w = 380.0f32.min(self.width - 80.0);
        let h = 34.0 + lines.len() as f32 * 18.0 + if n.actions.is_empty() { 10.0 } else { 30.0 };
        let r = R::new(self.width - STRIPE_W - GAP - w - 8.0, self.height - STATUS_H - h - 12.0, w, h);
        for k in 1..=4 {
            let s = k as f32 * 2.0;
            self.gfx.fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 2.0, r.w + s, r.h + s), 10.0 + s / 2.0, 0x00000012);
        }
        self.gfx.fill_round(r, 10.0, t.popup);
        self.gfx.stroke_round(r, 10.0, t.border_popup, 1.0);
        self.hit(r, Hit::Balloon);
        let color = match n.kind {
            2 => t.danger,
            1 => t.warning,
            _ => t.accent,
        };
        self.gfx.fill_round(R::new(r.x + 14.0, r.y + 14.0, 8.0, 8.0), 4.0, color);
        self.gfx.text(&n.title, R::new(r.x + 30.0, r.y + 6.0, r.w - 70.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        let close = R::new(r.r() - 30.0, r.y + 6.0, 22.0, 22.0);
        self.button_bg(close, Hit::BalloonClose, 4.0);
        self.gfx.icon(icons::CLOSE, t.dark, close.x + 3.0, close.y + 3.0, 16.0);
        self.hit(close, Hit::BalloonClose);
        for (k, l) in lines.iter().enumerate() {
            self.gfx.text(l, R::new(r.x + 30.0, r.y + 30.0 + k as f32 * 18.0, r.w - 44.0, 18.0), Font::Ui13, t.fg, Align::Left);
        }
        let mut ax = r.x + 30.0;
        let ay = r.y + 34.0 + lines.len() as f32 * 18.0;
        for (k, (label, _)) in n.actions.iter().enumerate() {
            let lw = self.gfx.measure(label, Font::Ui13);
            let ar = R::new(ax, ay, lw, 20.0);
            self.gfx.text(label, ar, Font::Ui13, t.link, Align::Left);
            if self.is_hover(Hit::BalloonAction(k as u16)) {
                self.gfx.fill(R::new(ar.x, ar.b() - 2.0, lw, 1.0), t.link);
            }
            self.hit(ar, Hit::BalloonAction(k as u16));
            ax += lw + 16.0;
        }
    }
}

/// Python/JS keywords are not highlighted as usages.
fn is_keyword(w: &str) -> bool {
    matches!(w, "self" | "def" | "class" | "return" | "if" | "else" | "elif" | "for" | "in" | "import" | "from" | "and" | "or" | "not" | "is" | "None" | "True" | "False" | "pass" | "with" | "as" | "try" | "except" | "finally" | "while" | "fn" | "let" | "pub" | "const" | "var" | "function" | "this" | "new" | "use" | "mut")
}
