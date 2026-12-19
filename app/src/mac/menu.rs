//! The macOS menu bar (JetBrains macOS keymap) and the native popup menus the title bar and
//! stripe widgets open.

use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::Sel, sel};
use objc2_app_kit::*;
use objc2_foundation::NSString;

use super::{Controller, tools::Tool};
use crate::theme::Theme;

pub(super) struct Entry {
    title: String,
    action: Option<Sel>,
    tag: isize,
    enabled: bool,
    checked: bool,
    key: String,
    mods: NSEventModifierFlags,
    separator: bool,
    tooltip: Option<String>,
}

impl Entry {
    pub fn new(title: &str, action: Sel) -> Self {
        Self {
            title: title.into(),
            action: Some(action),
            tag: 0,
            enabled: true,
            checked: false,
            key: String::new(),
            mods: NSEventModifierFlags::empty(),
            separator: false,
            tooltip: None,
        }
    }
    pub fn header(title: &str) -> Self {
        Self { action: None, enabled: false, ..Self::new(title, sel!(unavailable:)) }
    }
    pub fn separator() -> Self {
        Self { separator: true, ..Self::header("") }
    }
    pub fn tag(mut self, tag: isize) -> Self {
        self.tag = tag;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    pub fn key(mut self, key: &str, mods: NSEventModifierFlags) -> Self {
        self.key = key.into();
        self.mods = mods;
        self
    }
    pub fn subtitle(mut self, text: &str) -> Self {
        self.tooltip = Some(text.into());
        self
    }
}

pub(super) fn build(target: &Controller, entries: Vec<Entry>) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for entry in entries {
        if entry.separator {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        }
        let item = make_item(mtm, &entry.title, entry.action, &entry.key, entry.mods);
        if entry.action.is_some() {
            unsafe { item.setTarget(Some(target)) };
        }
        item.setTag(entry.tag);
        item.setEnabled(entry.enabled && entry.action.is_some());
        if entry.checked {
            item.setState(NSControlStateValueOn);
        }
        if let Some(tooltip) = &entry.tooltip {
            item.setToolTip(Some(&NSString::from_str(tooltip)));
        }
        menu.addItem(&item);
    }
    menu
}

pub(super) fn settings_entries(theme: Theme) -> Vec<Entry> {
    let mut entries = vec![Entry::header("Theme")];
    for (i, (id, name)) in Theme::BUILTIN.iter().enumerate() {
        let current = Theme::by_id(id).syn == theme.syn && Theme::by_id(id).frame == theme.frame;
        entries.push(Entry::new(name, sel!(chooseTheme:)).tag(i as isize).checked(current));
    }
    entries.push(Entry::separator());
    entries.push(Entry::new("Increase Font Size", sel!(zoomIn:)).key("=", NSEventModifierFlags::Command));
    entries.push(Entry::new("Decrease Font Size", sel!(zoomOut:)).key("-", NSEventModifierFlags::Command));
    entries.push(Entry::new("Reset Font Size", sel!(zoomReset:)).key("0", NSEventModifierFlags::Command | NSEventModifierFlags::Option));
    entries
}

const TOOLS: [Tool; 11] = [
    Tool::Project,
    Tool::Commit,
    Tool::Structure,
    Tool::Notifications,
    Tool::Database,
    Tool::Agents,
    Tool::Run,
    Tool::Terminal,
    Tool::Debug,
    Tool::Problems,
    Tool::Git,
];

pub(super) fn tool_tag(tool: Tool) -> isize {
    TOOLS.iter().position(|t| *t == tool).unwrap_or(0) as isize
}

pub(super) fn tool_from_tag(tag: isize) -> Option<Tool> {
    TOOLS.get(usize::try_from(tag).ok()?).copied()
}

fn make_item(mtm: MainThreadMarker, title: &str, action: Option<Sel>, key: &str, mods: NSEventModifierFlags) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    };
    item.setKeyEquivalentModifierMask(mods);
    item
}

fn submenu(main: &NSMenu, title: &str, mtm: MainThreadMarker) -> Retained<NSMenu> {
    let item = NSMenuItem::new(mtm);
    let title = NSString::from_str(title);
    item.setTitle(&title);
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
    item.setSubmenu(Some(&menu));
    main.addItem(&item);
    menu
}

/// Adds an item. `target` None sends the action along the responder chain (text editing,
/// window commands); otherwise the controller handles it.
fn item(menu: &NSMenu, title: &str, action: Sel, key: &str, mods: NSEventModifierFlags, target: Option<&Controller>) -> Retained<NSMenuItem> {
    let item = make_item(menu.mtm(), title, Some(action), key, mods);
    if let Some(target) = target {
        unsafe { item.setTarget(Some(target)) };
    }
    menu.addItem(&item);
    item
}

/// A function-key equivalent (F2, F12).
fn function_key(n: u32) -> String {
    char::from_u32(0xF703 + n).map(String::from).unwrap_or_default()
}

pub(super) fn install(app: &NSApplication, target: &Controller) {
    let mtm = target.mtm();
    let main = NSMenu::new(mtm);
    let none = NSEventModifierFlags::empty();
    let cmd = NSEventModifierFlags::Command;
    let shift = cmd | NSEventModifierFlags::Shift;
    let option = cmd | NSEventModifierFlags::Option;
    let ctrl = NSEventModifierFlags::Control;
    let t = Some(target);

    let osiris = submenu(&main, "Osiris", mtm);
    item(&osiris, "About Osiris", sel!(orderFrontStandardAboutPanel:), "", cmd, None);
    osiris.addItem(&NSMenuItem::separatorItem(mtm));
    let theme = submenu(&osiris, "Theme", mtm);
    for (i, (_, name)) in Theme::BUILTIN.iter().enumerate() {
        item(&theme, name, sel!(chooseTheme:), "", none, t).setTag(i as isize);
    }
    osiris.addItem(&NSMenuItem::separatorItem(mtm));
    let services = submenu(&osiris, "Services", mtm);
    app.setServicesMenu(Some(&services));
    osiris.addItem(&NSMenuItem::separatorItem(mtm));
    item(&osiris, "Hide Osiris", sel!(hide:), "h", cmd, None);
    item(&osiris, "Hide Others", sel!(hideOtherApplications:), "h", option, None);
    item(&osiris, "Show All", sel!(unhideAllApplications:), "", none, None);
    osiris.addItem(&NSMenuItem::separatorItem(mtm));
    item(&osiris, "Quit Osiris", sel!(terminate:), "q", cmd, None);

    let file = submenu(&main, "File", mtm);
    item(&file, "New File…", sel!(newFile:), "n", cmd, t);
    item(&file, "New Project…", sel!(newProject:), "", none, t);
    item(&file, "Open…", sel!(openAny:), "o", cmd, t);
    item(&file, "Open Folder as Project…", sel!(openProject:), "", none, t);
    file.addItem(&NSMenuItem::separatorItem(mtm));
    item(&file, "Save", sel!(saveFile:), "s", cmd, t);
    item(&file, "Save All", sel!(saveAll:), "s", option, t);
    item(&file, "Reload All from Disk", sel!(refreshProject:), "y", option, t);
    file.addItem(&NSMenuItem::separatorItem(mtm));
    item(&file, "Close Tab", sel!(closeTab:), "w", cmd, t);
    item(&file, "Close Other Tabs", sel!(closeOtherTabs:), "", none, t);
    item(&file, "Close Project", sel!(closeProject:), "", none, t);
    file.addItem(&NSMenuItem::separatorItem(mtm));
    item(&file, "Reveal in Finder", sel!(revealFile:), "", none, t);
    item(&file, "Copy Path", sel!(copyPath:), "c", shift, t);

    let edit = submenu(&main, "Edit", mtm);
    item(&edit, "Undo", sel!(undo:), "z", cmd, None);
    item(&edit, "Redo", sel!(redo:), "z", shift, None);
    edit.addItem(&NSMenuItem::separatorItem(mtm));
    item(&edit, "Cut", sel!(cut:), "x", cmd, None);
    item(&edit, "Copy", sel!(copy:), "c", cmd, None);
    item(&edit, "Paste", sel!(paste:), "v", cmd, None);
    item(&edit, "Select All", sel!(selectAll:), "a", cmd, None);
    edit.addItem(&NSMenuItem::separatorItem(mtm));
    item(&edit, "Find…", sel!(findText:), "f", cmd, t);
    item(&edit, "Replace…", sel!(replaceText:), "r", cmd, t);
    item(&edit, "Find Next", sel!(findNext:), "g", cmd, t);
    item(&edit, "Find Previous", sel!(findPrevious:), "g", shift, t);
    edit.addItem(&NSMenuItem::separatorItem(mtm));
    item(&edit, "Comment with Line Comment", sel!(toggleLineComment:), "/", cmd, t);

    let view = submenu(&main, "View", mtm);
    let windows = submenu(&view, "Tool Windows", mtm);
    for (tool, key, mods) in [
        (Tool::Project, "1", cmd),
        (Tool::Run, "4", cmd),
        (Tool::Debug, "5", cmd),
        (Tool::Problems, "6", cmd),
        (Tool::Structure, "7", cmd),
        (Tool::Git, "9", cmd),
        (Tool::Commit, "0", cmd),
        (Tool::Terminal, &*function_key(12), NSEventModifierFlags::Option),
        (Tool::Notifications, "", none),
        (Tool::Database, "", none),
        (Tool::Agents, "", none),
    ] {
        item(&windows, tool.title(), sel!(toggleTool:), key, mods, t).setTag(tool_tag(tool));
    }
    view.addItem(&NSMenuItem::separatorItem(mtm));
    item(&view, "Increase Font Size", sel!(zoomIn:), "=", cmd, t);
    item(&view, "Decrease Font Size", sel!(zoomOut:), "-", cmd, t);
    item(&view, "Reset Font Size", sel!(zoomReset:), "0", option, t);
    view.addItem(&NSMenuItem::separatorItem(mtm));
    item(&view, "Enter Full Screen", sel!(toggleFullScreen:), "f", cmd | ctrl, None);

    let navigate = submenu(&main, "Navigate", mtm);
    item(&navigate, "Search Everywhere", sel!(quickOpen:), "", none, t);
    item(&navigate, "Go to File…", sel!(quickOpen:), "o", shift, t);
    item(&navigate, "Recent Files…", sel!(recentFiles:), "e", cmd, t);
    item(&navigate, "Go to Line:Column…", sel!(goToLine:), "l", cmd, t);
    navigate.addItem(&NSMenuItem::separatorItem(mtm));
    item(&navigate, "Select Next Tab", sel!(nextTab:), "]", shift, t);
    item(&navigate, "Select Previous Tab", sel!(previousTab:), "[", shift, t);

    let run = submenu(&main, "Run", mtm);
    item(&run, "Run", sel!(runFile:), "r", ctrl, t);
    item(&run, "Debug", sel!(debugFile:), "d", ctrl, t);
    item(&run, "Rerun", sel!(rerun:), "r", cmd | ctrl, t);
    item(&run, "Stop", sel!(stopRun:), &function_key(2), cmd, t);

    let window = submenu(&main, "Window", mtm);
    item(&window, "Minimize", sel!(performMiniaturize:), "m", cmd, None);
    item(&window, "Zoom", sel!(performZoom:), "", none, None);
    window.addItem(&NSMenuItem::separatorItem(mtm));
    item(&window, "Bring All to Front", sel!(arrangeInFront:), "", none, None);
    app.setWindowsMenu(Some(&window));

    let help = submenu(&main, "Help", mtm);
    app.setHelpMenu(Some(&help));
    app.setMainMenu(Some(&main));
}
