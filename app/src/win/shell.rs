//! Settings › Appearance › Tool Windows and Accessibility: names and badges on the stripes, the
//! widescreen layout, sizes per tool window, and changes to the theme's colours.

use super::app::{App, Focus};
use super::gfx::{Align, Font, R};
use super::paint::{GAP, Layout};
use super::tools::{Anchor, Tool};
use crate::theme::Theme;
use ide_language::SyntaxHighlightKind as K;

/// Width of a stripe.
pub fn stripe_w() -> f32 {
    if names() { 72.0 } else { super::paint::STRIPE_W }
}

fn names() -> bool {
    crate::state::options().appearance.show_tool_window_names
}

/// Height of a stripe button.
pub fn button_h() -> f32 {
    if names() { 44.0 } else { 30.0 }
}

/// Distance between stripe buttons.
pub fn step() -> f32 {
    button_h() + 10.0
}

/// Whether the gutter shows icons of this kind (Settings › Editor › General › Gutter Icons).
pub fn gutter_icon(kind: &str) -> bool {
    let opt = crate::state::options();
    opt.editor.show_gutter_icons && !opt.editor.gutter_icons_disabled.iter().any(|k| k.trim() == kind)
}

/// Indentation per level of a tree.
pub fn tree_step() -> f32 {
    if crate::state::options().appearance.small_tree_indents { 12.0 } else { 18.0 }
}

/// The theme with the accessibility options applied.
pub fn look(mut t: Theme) -> Theme {
    let opt = crate::state::options();
    let a = &opt.appearance;
    if a.contrast_scrollbars {
        (t.scrollbar_thumb, t.scrollbar_thumb_hover) = if t.dark { (0xffffff80, 0xffffffb3) } else { (0x00000080, 0x000000b3) };
    }
    if a.red_green_vision {
        let dark = t.dark;
        let pick = |d: u32, l: u32| if dark { d } else { l };
        t.success = pick(0x6aa6f0ff, 0x1f66ccff);
        t.vcs_modified = pick(0xd6a24aff, 0x8c5a00ff);
        t.danger = pick(0xe57132ff, 0xd95716ff);
        for (k, d, l) in [
            (K::Keyword, 0x597cc2ff, 0x00428cff),
            (K::Tag, 0x597cc2ff, 0x00428cff),
            (K::String, 0x94907fff, 0x6a84dbff),
            (K::PrefixedString, 0x94907fff, 0x6a84dbff),
            (K::Docstring, 0x94907fff, 0x6a84dbff),
            (K::Escape, 0x597cc2ff, 0x00428cff),
            (K::Number, 0x66a6ffff, 0x3777e6ff),
            (K::Constant, 0x828ebaff, 0x004b9fff),
            (K::Atom, 0x828ebaff, 0x004b9fff),
            (K::Property, 0x828ebaff, 0x004b9fff),
            (K::Function, 0xd9af6cff, 0x121314ff),
            (K::Attribute, 0x66a6ffff, 0x3381ffff),
            (K::Heading, 0x597cc2ff, 0x00428cff),
            (K::Invalid, 0xbd693cff, 0xd95716ff),
        ] {
            t.syn[k as usize] = pick(d, l);
        }
    }
    t
}

/// Colours of (added, modified) lines in the gutter.
pub fn gutter(dark: bool) -> (u32, u32) {
    match (crate::state::options().appearance.red_green_vision, dark) {
        (true, true) => (0x3f7fd0ff, 0xa37a2cff),
        (true, false) => (0x7aaaf2ff, 0xe0b45aff),
        (false, true) => (0x549159ff, 0x375fadff),
        (false, false) => (0x5fb865ff, 0x6c9bffff),
    }
}

/// Colours of the names of (added, modified) files.
pub fn files(dark: bool, normal: (u32, u32)) -> (u32, u32) {
    if !crate::state::options().appearance.red_green_vision { normal } else if dark { (0x5ea4f2ff, 0xd6a24aff) } else { (0x0a5bd1ff, 0x8c5a00ff) }
}

/// What a tool window is painted on.
pub fn tool_bg(t: &Theme) -> u32 {
    if crate::state::options().appearance.different_tool_window_background { t.elev } else { t.island }
}

/// Side tool windows over the full height, the bottom ones between them.
pub(super) fn widescreen(l: &mut Layout) {
    let Some(b) = l.bottom.as_mut().filter(|_| crate::state::options().appearance.widescreen_tool_windows) else { return };
    let end = b.b();
    if let Some(r) = l.left.as_mut() {
        r.h = end - r.y;
        b.w -= r.r() + GAP - b.x;
        b.x = r.r() + GAP;
    }
    if let Some(r) = l.right.as_mut() {
        r.h = end - r.y;
        b.w = r.x - GAP - b.x;
    }
}

impl App {
    /// The count on a stripe button.
    fn tool_badge(&self, t: Tool) -> usize {
        match t {
            Tool::Commit => self.git_colors.len(),
            Tool::Problems => self.ide.diags.values().flatten().filter(|d| d.severity == 1).count(),
            Tool::Run => std::iter::once(&self.runner).chain(&self.sessions).filter(|s| s.is_running()).count(),
            _ => 0,
        }
    }

    pub(super) fn paint_stripe_extras(&mut self, r: R, tool: Tool) {
        let t = self.theme;
        if names() {
            self.gfx.text(tool.title(), R::new(r.x - 3.0, r.y + 25.0, r.w + 6.0, 16.0), Font::Ui11, t.fg_secondary, Align::Center);
        }
        if !crate::state::options().appearance.show_tool_window_badges { return; }
        let n = self.tool_badge(tool);
        if n == 0 { return; }
        let s = if n > 99 { "99+".to_owned() } else { n.to_string() };
        let w = (self.gfx.measure(&s, Font::Ui11) + 7.0).max(14.0);
        let b = R::new((r.x + r.w / 2.0 + 14.0 - w / 2.0).min(r.r() - w + 4.0), r.y, w, 14.0);
        self.gfx.fill_round(b, 7.0, t.accent);
        self.gfx.text(&s, b, Font::Ui11, 0xffffffff, Align::Center);
    }

    /// A shortcut on an open tool window that has no focus goes there first; the next press hides it.
    pub(super) fn tool_shortcut(&mut self, t: Tool) {
        if *self.slot(t.anchor()) == Some(t) && !crate::state::options().appearance.toggle_tool_windows_on_shortcut {
            let was = self.focus;
            let now = match t {
                Tool::Project => Focus::Tree,
                Tool::Run | Tool::Debug => Focus::Console,
                _ if App::has_panel(t) => Focus::Panel(t),
                _ => was,
            };
            if now != was {
                self.focus = now;
                return;
            }
        }
        self.toggle_tool(t);
    }

    /// Keeps the size of the tool window that goes, and takes up the size of the one that comes.
    pub(super) fn tool_sizes(&mut self, anchor: Anchor, comes: Option<Tool>) {
        if !crate::state::options().appearance.remember_tool_window_sizes { return; }
        let goes = *self.slot(anchor);
        if goes == comes { return; }
        let size = match anchor {
            Anchor::Left => &mut self.project_w,
            Anchor::Right => &mut self.right_w,
            Anchor::Bottom => &mut self.bottom_h,
        };
        let key = |t: Tool| format!("tool.size.{}", t.key());
        if let Some(t) = goes { crate::state::set(&key(t), &size.round().to_string()); }
        if let Some(v) = comes.and_then(|t| crate::state::get(&key(t))).and_then(|v| v.parse::<f32>().ok()) { *size = v.clamp(90.0, 4000.0); }
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
