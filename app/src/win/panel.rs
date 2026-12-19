//! Tool window and dialog plumbing.
//!
//! A tool window that isn't one of the built-in ones (Project, Run, Debug,
//! Terminal, Problems, Git) implements [`Panel`] in its own file under
//! `win/panels/`. The workbench paints its island and header; the panel paints
//! the body and registers clickable areas as `Hit::Panel(tool, id)` with ids it
//! chooses. While one of its methods runs, the panel is taken out of
//! `App::panels`, so it gets full `&mut App` access.
//!
//! Dialogs work the same way through [`Dialog`] and `Hit::Dialog(id)`.

use super::app::{App, Focus, Hit};
use super::gfx::R;
use super::input::Mods;
use super::tools::Tool;
use crate::icons::Icon;
use std::any::Any;

/// `Panel::action` id the Bookmarks tool window treats as "toggle a bookmark at the caret" (F11).
pub const ACTION_TOGGLE_BOOKMARK: u32 = 0xB00C;

pub trait Panel: Any {
    /// Header buttons left of "Hide": (id, icon, tooltip). Clicking one calls `action`.
    fn actions(&self, _app: &App) -> Vec<(u32, Icon, &'static str)> {
        Vec::new()
    }
    /// Paints its own title area in the header (e.g. content tabs) instead of the tool's
    /// title; `header` is the whole header row. Return true when it did.
    fn header(&mut self, _app: &mut App, _tool: Tool, _header: R) -> bool {
        false
    }
    /// Text after the title in the header (e.g. the selected data source).
    fn subtitle(&self, _app: &App) -> String {
        String::new()
    }
    /// Paints the body (below the 41px header).
    fn paint(&mut self, app: &mut App, tool: Tool, body: R);
    /// Mouse down on one of this panel's hits.
    fn click(&mut self, _app: &mut App, _id: u32, _x: f32, _y: f32, _clicks: u32) {}
    /// Right click on one of this panel's hits (open a context menu here).
    fn context(&mut self, _app: &mut App, _id: u32, _x: f32, _y: f32) {}
    /// A header button or a menu item `Action::Panel(tool, id)`.
    fn action(&mut self, _app: &mut App, _id: u32) {}
    /// Mouse moved with the button down after a click on one of this panel's hits.
    fn drag(&mut self, _app: &mut App, _x: f32, _y: f32) {}
    /// Keys while the panel has focus. Return true when consumed.
    fn key(&mut self, _app: &mut App, _vk: u16, _m: &Mods) -> bool {
        false
    }
    fn char(&mut self, _app: &mut App, _ch: char) -> bool {
        false
    }
    /// Wheel over the body; `lines` is positive when scrolling down.
    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, _lines: f32) {}
    /// Background work finished (any `App::notify` wake-up).
    fn poll(&mut self, _app: &mut App) {}
    /// The tool window was shown.
    fn opened(&mut self, _app: &mut App) {}
    /// A key in the editor, before the editor handles it (e.g. Ctrl+Enter in a SQL console).
    fn editor_key(&mut self, _app: &mut App, _vk: u16, _m: &Mods) -> bool {
        false
    }
    /// I-beam cursor over this hit id.
    fn text_cursor(&self, _id: u32) -> bool {
        false
    }
    fn as_any(&mut self) -> &mut dyn Any;
}

pub trait Dialog: Any {
    /// Consume the outside click if a nested popup was dismissed.
    fn dismiss_child(&mut self) -> bool { false }
    fn chromeless(&self)->bool{false}
    fn settings_frame(&self)->bool{false}
    fn source_form(&self) -> bool { false }
    fn floating(&self) -> Option<R> { None }
    fn title(&self) -> String;
    /// Preferred size in DIPs (clamped to the window).
    fn size(&self) -> (f32, f32);
    /// Smallest size the user may shrink the dialog to.
    fn min_size(&self) -> (f32, f32) {
        let (w, h) = self.size();
        (w.min(360.0), h.min(150.0))
    }
    fn paint(&mut self, app: &mut App, body: R);
    fn click(&mut self, _app: &mut App, _id: u32, _x: f32, _y: f32, _clicks: u32) {}
    fn action(&mut self, _app: &mut App, _id: u32) {}
    fn drag(&mut self, _app: &mut App, _x: f32, _y: f32) {}
    fn key(&mut self, _app: &mut App, _vk: u16, _m: &Mods) -> bool {
        false
    }
    fn char(&mut self, _app: &mut App, _ch: char) -> bool {
        false
    }
    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, _lines: f32) {}
    fn poll(&mut self, _app: &mut App) {}
    fn text_cursor(&self, _id: u32) -> bool {
        false
    }
    /// Return true to close the dialog.
    fn done(&self) -> bool;
    fn as_any(&mut self) -> &mut dyn Any;
}

impl App {
    /// Runs `f` with the tool's panel taken out of the map (created on first use).
    pub fn with_panel<T>(&mut self, tool: Tool, f: impl FnOnce(&mut dyn Panel, &mut App) -> T) -> Option<T> {
        let mut p = match self.panels.remove(&tool) {
            Some(p) => p,
            None => super::panels::create(tool)?,
        };
        let r = f(p.as_mut(), self);
        self.panels.entry(tool).or_insert(p);
        Some(r)
    }

    /// Typed access to a panel (created on first use).
    pub fn panel<P: Panel, T>(&mut self, tool: Tool, f: impl FnOnce(&mut P, &mut App) -> T) -> Option<T> {
        self.with_panel(tool, |p, app| p.as_any().downcast_mut::<P>().map(|p| f(p, app))).flatten()
    }

    pub fn has_panel(tool: Tool) -> bool {
        super::panels::implemented(tool)
    }

    pub fn open_dialog(&mut self, d: Box<dyn Dialog>) {
        self.menu = None;
        self.popup = None;
        self.ide.comp = None;
        self.dialog = Some(d);
        self.dialog_rect = None;
        if self.focus != Focus::Dialog { self.focus_before_dialog = Some(self.focus); }
        self.focus = Focus::Dialog;
    }

    pub fn with_dialog<T>(&mut self, f: impl FnOnce(&mut dyn Dialog, &mut App) -> T) -> Option<T> {
        let mut d = self.dialog.take()?;
        let r = f(d.as_mut(), self);
        if d.done() {
            self.close_dialog_focus();
        } else if self.dialog.is_none() {
            self.dialog = Some(d);
        }
        Some(r)
    }

    pub fn close_dialog(&mut self) {
        self.dialog = None;
        self.close_dialog_focus();
    }

    fn close_dialog_focus(&mut self) {
        if self.dialog.is_none() {
            self.poll_project_job();
            if self.dialog.is_some(){return}
            // A dialog can open a new document. Keep the focus selected by its action.
            let previous = self.focus_before_dialog.take();
            if self.focus == Focus::Dialog {
                self.focus = previous.filter(|f| *f != Focus::Dialog).unwrap_or(Focus::Editor);
            }
        }
    }

    /// Wakes panels and the dialog after background work.
    pub fn poll_panels(&mut self) {
        super::actions::gaps::poll(self);
        self.poll_deploy();
        if let Some(rx)=self.menu_history.patch.as_ref()&&let Ok(result)=rx.try_recv(){
            self.menu_history.patch=None;
            match result{Ok(_)=>{self.reload_tree_files();self.refresh_tree_keep();self.flash("Patch applied")},Err(e)=>self.flash(e)}
        }
        let tools: Vec<Tool> = self.panels.keys().copied().collect();
        for t in tools {
            self.with_panel(t, |p, app| p.poll(app));
        }
        self.with_dialog(|d, app| d.poll(app));
    }

    pub fn panel_hit(&self, tool: Tool, id: u32) -> Hit {
        Hit::Panel(tool, id)
    }
}
