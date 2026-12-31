//! OpenIDEA action ids of navigation, search and everyday editing, and the keys of the default
//! Windows keymap that run them. `main_bar` asks here first, so menus, Search Everywhere and
//! shortcuts always do the same thing.

use super::super::app::{App, Focus, Tool};
use super::super::input::Mods;
use super::files::FindInFiles;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Where a command makes sense.
#[derive(Clone, Copy, PartialEq)]
enum Needs {
    Nothing,
    Project,
    Editor,
}

/// (action id, shortcut shown in menus, requirement)
const COMMANDS: &[(&str, &str, Needs)] = &[
    ("navigate.recentFiles", "Ctrl+E", Needs::Nothing),
    ("navigate.recentLocations", "Ctrl+Shift+E", Needs::Nothing),
    ("navigate.switcher", "Ctrl+Tab", Needs::Nothing),
    ("navigate.switcherBack", "Ctrl+Shift+Tab", Needs::Nothing),
    ("navigate.fileStructure", "Ctrl+F12", Needs::Nothing),
    ("find.inPath", "Ctrl+Shift+F", Needs::Project),
    ("find.replaceInPath", "Ctrl+Shift+R", Needs::Project),
];

fn find(id: &str) -> Option<&'static (&'static str, &'static str, Needs)> {
    COMMANDS.iter().find(|c| c.0 == id)
}

/// `Some(enabled, shortcut)` when the id is handled here.
pub fn supports(a: &App, id: &str) -> Option<(bool, &'static str)> {
    let c = find(id)?;
    let on = match c.2 {
        Needs::Nothing => true,
        Needs::Project => a.project.is_some(),
        Needs::Editor => a.doc().is_some_and(|d| d.page.is_none()),
    };
    Some((on, c.1))
}

/// Runs a command; false when the id is not one of ours.
pub fn execute(hwnd: HWND, id: &str) -> bool {
    if id == "find.pickDirectory" {
        if let Some(dir) = super::super::sys::pick(hwnd, true) {
            super::super::with_app(|a| {
                a.with_dialog(|d, a| {
                    if let Some(f) = d.as_any().downcast_mut::<FindInFiles>() {
                        f.pick(a, &dir)
                    }
                })
            });
        }
        return true;
    }
    if find(id).is_none() {
        return false;
    }
    super::super::with_app(|a| {
        if supports(a, id).is_some_and(|s| s.0) {
            a.nav_command(id)
        }
    });
    true
}

/// The command of a key press in the workbench (no popup or dialog open).
pub fn key(a: &App, vk: u16, m: &Mods) -> Option<&'static str> {
    if matches!(a.focus, Focus::Panel(Tool::Terminal) | Focus::Dialog | Focus::Popup) {
        return None;
    }
    let id = match (m.ctrl, m.shift, m.alt, VIRTUAL_KEY(vk)) {
        (true, true, false, VK_F) if a.focus != Focus::Tree => "find.inPath",
        (true, true, false, VK_R) if a.focus != Focus::Tree => "find.replaceInPath",
        (true, false, false, VK_F12) if a.focus != Focus::Panel(Tool::DatabaseOutput) => "navigate.fileStructure",
        _ => return None,
    };
    supports(a, id).filter(|s| s.0).map(|_| id)
}

impl App {
    pub(crate) fn nav_command(&mut self, id: &str) {
        match id {
            "navigate.recentFiles" => self.open_recent_files(false),
            "navigate.recentLocations" => self.open_recent_places(false),
            "navigate.switcher" => self.open_switcher(false),
            "navigate.switcherBack" => self.open_switcher(true),
            "navigate.fileStructure" => self.open_file_structure(),
            "find.inPath" => self.open_find_in_files(false),
            "find.replaceInPath" => self.open_find_in_files(true),
            _ => {}
        }
    }

    /// Opens a file in the split to the right (Shift+Enter in the popups).
    pub(crate) fn open_side(&mut self, path: &std::path::Path) {
        let from = self.doc().and_then(|d| d.doc.path.clone());
        self.open_file(path);
        if from.is_none() || from.as_deref() == Some(path) || self.doc().and_then(|d| d.doc.path.as_deref()) != Some(path) {
            return;
        }
        let group = self.docs[self.active].secondary;
        if self.split.is_none() {
            self.split_editor(false);
            if let Some(i) = self.docs.iter().position(|d| d.doc.path.as_deref() == Some(path)) {
                self.active = i;
            }
        } else if let Some(other) = self.docs.iter().map(|d| d.secondary).find(|g| *g != group) {
            self.docs[self.active].secondary = other;
        }
        self.refresh_title();
    }
}
