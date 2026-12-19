//! Menu leaves that had no native implementation (see MENU-GAPS.md): remote development and
//! dev containers, JetBrains settings import, Settings Sync, structural search, the active
//! editor's view toggles, LSP quick views, code generation, Rearrange Code, Safe Delete and
//! artifact builds. The Edit menu also acts on the Project view and the Run console here
//! when they have the focus, as in IDEA.
use super::*;
use crate::win::{settings, sys, with_app};
use ide_workspace::settings::{SettingsScope, SettingsStore};
use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::mpsc, time::Instant};
pub(crate) mod code;
mod remote;

/// Work finished off the UI thread, applied on the next poll.
pub(crate) type Job = Box<dyn FnOnce(&mut App) + Send>;

#[derive(Default)]
struct State {
    /// Tabs with soft wraps and with rendered doc comments.
    wrap: HashSet<PathBuf>,
    docs: HashSet<PathBuf>,
    column: bool,
    /// Column selection drag: (line, visual cell) where it started.
    pivot: Option<(usize, usize)>,
    present: Option<(String, String, Instant)>,
    /// What the next definition answer is for: "quick", "type" or "source".
    lsp: Option<(&'static str, Instant)>,
    smart: Option<Instant>,
    /// Visual rows of the last soft-wrapped paint: (line, first char, end char).
    rows: Vec<(usize, usize, usize)>,
    jobs: Vec<mpsc::Receiver<Job>>,
    doc_lines: Option<(PathBuf, u64, Rc<Vec<bool>>)>,
}
thread_local!(static S: RefCell<State> = RefCell::new(State::default()));
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    S.with(|s| f(&mut s.borrow_mut()))
}

const IDS: &[&str] = &[
    "remote.connect",
    "remote.reopenInContainer",
    "remote.disconnect",
    "remote.stopBackend",
    "remote.reloadEnvironment",
    "file.importJetBrainsSettings",
    "file.importJetBrainsRecentProjects",
    "file.syncSettings",
    "find.structural",
    "find.replaceStructural",
    "editor.toggleColumnSelection",
    "navigate.toggleBookmarkWithMnemonic",
    "view.toggleCompactMode",
    "view.togglePresentationAssistant",
    "toolbar.customize",
    "view.navigationBarTop",
    "view.navigationBarStatusBar",
    "view.navigationBarHidden",
    "editor.toggleSoftWrap",
    "editor.toggleRenderedDocs",
    "editor.toggleLocalGutterIcons",
    "code.quickDefinition",
    "code.quickTypeDefinition",
    "localHistory.recentChanges",
    "navigate.sourceDefinition",
    "code.smartTypeCompletion",
    "code.generate",
    "code.rearrange",
    "refactor.safeDelete",
    "build.buildArtifacts",
    "editor.copyReference",
];
pub(super) fn supports(c: &str) -> bool {
    IDS.contains(&c)
}
/// Shortcuts of IDEA's Windows keymap, wired in [`shortcut`].
pub(super) fn key(c: &str) -> Option<&'static str> {
    Some(match c {
        "code.quickDefinition" => "Ctrl+Shift+I",
        "code.smartTypeCompletion" => "Ctrl+Shift+Space",
        "code.generate" => "Alt+Insert",
        "refactor.safeDelete" => "Alt+Delete",
        "navigate.toggleBookmarkWithMnemonic" => "Ctrl+F11",
        "editor.toggleColumnSelection" => "Alt+Shift+Insert",
        "localHistory.recentChanges" => "Alt+Shift+C",
        _ => return None,
    })
}
/// The menu command of a key press, for [`key`]'s shortcuts and numbered bookmarks.
pub fn shortcut(a: &mut App, vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<&'static str> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let editor = a.focus == Focus::Editor && a.doc().is_some();
    let k = VIRTUAL_KEY(vk);
    if editor && ctrl && !alt && (0x30..=0x39).contains(&vk) {
        let ch = char::from(vk as u8);
        if shift {
            toggle_mnemonic(a, ch);
        } else {
            jump_mnemonic(a, ch);
        }
        return Some("");
    }
    Some(match (ctrl, shift, alt, k) {
        (true, true, false, VK_I) if editor => "code.quickDefinition",
        (true, true, false, VK_SPACE) if editor => "code.smartTypeCompletion",
        (false, false, true, VK_INSERT) if editor => "code.generate",
        (false, false, true, VK_DELETE) if editor || a.focus == Focus::Tree => "refactor.safeDelete",
        (true, false, false, VK_F11) if editor => "navigate.toggleBookmarkWithMnemonic",
        (false, true, true, VK_INSERT) => "editor.toggleColumnSelection",
        (false, true, true, VK_C) if a.project.is_some() => "localHistory.recentChanges",
        _ => return None,
    })
}

// ------------------------------------------------------------------ targets

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    Editor,
    Tree,
    Console,
    None,
}
/// What the Edit menu acts on: the focused Project view or Run console, else the editor,
/// else the Project view when it is shown.
pub(crate) fn target(a: &App) -> Target {
    match a.focus {
        Focus::Tree if !a.rows.is_empty() => Target::Tree,
        Focus::Console if matches!(a.bottom_tool, Some(Tool::Run | Tool::Debug)) => Target::Console,
        _ if a.doc().is_some() => Target::Editor,
        _ if !a.rows.is_empty() && a.left_tool == Some(Tool::Project) => Target::Tree,
        _ => Target::None,
    }
}
pub(super) fn safe_tree(a:&mut App){code::check_delete(a,true)}
fn tree_paths(a: &App) -> Vec<PathBuf> {
    a.rows.get(a.tree_range()).unwrap_or_default().iter().map(|r| r.path.clone()).collect()
}
/// The folder a paste goes to: the selected folder, or the selected file's.
fn tree_dest(a: &App) -> Option<PathBuf> {
    let r = a.rows.get(a.tree_sel)?;
    Some(if r.is_dir { r.path.clone() } else { r.path.parent()?.to_path_buf() })
}

/// Enabled state of the leaves this module decides; `None` keeps the default rule.
pub(super) fn enabled(a: &App, c: &str) -> Option<bool> {
    let t = target(a);
    let doc = a.doc().is_some();
    let path = a.doc().is_some_and(|d| d.doc.path.is_some());
    let project = a.project.is_some();
    let root_only = a.project.as_ref().is_some_and(|p| tree_paths(a).iter().all(|x| x == p));
    Some(match c {
        "edit.undo" | "edit.redo" => doc,
        "edit.cut" => t == Target::Editor || (t == Target::Tree && !root_only),
        "edit.copy" | "edit.selectAll" => t != Target::None,
        "edit.paste" | "code.pasteAsPlainText" => matches!(t, Target::Editor | Target::Tree),
        "code.pasteFromHistory" => t == Target::Editor || !a.clip_history.is_empty(),
        "editor.copyPath" | "editor.copyReference" => (t == Target::Editor && path) || t == Target::Tree,
        "editor.toggleColumnSelection" | "editor.toggleLocalGutterIcons" => true,
        "editor.toggleSoftWrap" | "editor.toggleRenderedDocs" => path,
        "navigate.back" => a.nav.can(true),
        "navigate.forward" => a.nav.can(false),
        "refactor.safeDelete" => if t == Target::Tree { project && !root_only } else { t == Target::Editor && path },
        "find.structural" | "find.replaceStructural" => path,
        "build.buildArtifacts" | "localHistory.recentChanges" => project,
        "remote.reopenInContainer" | "remote.disconnect" | "remote.stopBackend" => project,
        _ if c.starts_with("code.") && supports(c) => path,
        _ if supports(c) => true,
        _ => return None,
    })
}
/// Check marks of the toggles.
pub(super) fn checked(a: &App, c: &str) -> Option<bool> {
    use ide_core::settings::NavigationBarPosition as Nav;
    let o = crate::state::options();
    let p = a.doc().and_then(|d| d.doc.path.clone());
    Some(match c {
        "editor.toggleColumnSelection" => with(|s| s.column),
        "view.toggleCompactMode" => o.appearance.compact_mode,
        "view.togglePresentationAssistant" => o.appearance.presentation_assistant.enabled,
        "view.navigationBarTop" => o.appearance.navigation_bar == Nav::Top,
        "view.navigationBarStatusBar" => o.appearance.navigation_bar == Nav::StatusBar,
        "view.navigationBarHidden" => o.appearance.navigation_bar == Nav::Hidden,
        "editor.toggleSoftWrap" => p.is_some_and(|p| soft_wrap(&p)),
        "editor.toggleRenderedDocs" => p.is_some_and(|p| rendered_docs(&p)),
        "editor.toggleLocalGutterIcons" => o.editor.show_gutter_icons,
        _ => return None,
    })
}

// ------------------------------------------------------------------ state for paint/input

pub fn soft_wrap(p: &Path) -> bool {
    with(|s| s.wrap.contains(p))
}
pub fn rendered_docs(p: &Path) -> bool {
    with(|s| s.docs.contains(p))
}
pub fn column_mode() -> bool {
    with(|s| s.column)
}
pub fn set_pivot(p: Option<(usize, usize)>) {
    with(|s| s.pivot = p)
}
pub fn pivot() -> Option<(usize, usize)> {
    with(|s| s.pivot)
}
pub fn set_wrap_rows(rows: Vec<(usize, usize, usize)>) {
    with(|s| s.rows = rows)
}
pub fn wrap_row(i: usize) -> Option<(usize, usize, usize)> {
    with(|s| s.rows.get(i).copied())
}
/// Soft-wrap segments of a line: char ranges of at most `cols` cells, broken after a space
/// when there is one in the row.
pub fn wrap_segments(text: &str, cols: usize) -> Vec<(usize, usize)> {
    let cols = cols.max(8);
    let chars: Vec<char> = text.chars().collect();
    let mut out = vec![];
    let mut a = 0;
    while chars.len() - a > cols {
        let mut b = a + cols;
        if let Some(sp) = (a + cols / 2..b).rev().find(|&i| chars[i] == ' ' || chars[i] == '\t') {
            b = sp + 1;
        }
        out.push((a, b));
        a = b;
    }
    out.push((a, chars.len()));
    out
}
/// Whether each line of `d` belongs to a documentation comment (`///`, `//!`, `/** */`, or a
/// docstring right after a `def` or `class` line). Cached per document version.
pub fn doc_comment_lines(d: &crate::model::editor::Document) -> Rc<Vec<bool>> {
    let key = d.path.clone().unwrap_or_default();
    if let Some(v) = with(|s| s.doc_lines.as_ref().filter(|(p, v, _)| *p == key && *v == d.version).map(|x| x.2.clone())) {
        return v;
    }
    let n = d.line_count();
    let mut out = vec![false; n];
    let mut block = false;
    let mut doc_string: Option<&str> = None;
    let mut prev = String::new();
    for (i, line) in out.iter_mut().enumerate() {
        let text = d.line_text(i);
        let s = text.trim_start();
        if let Some(q) = doc_string {
            *line = true;
            if s.contains(q) {
                doc_string = None;
            }
        } else if block {
            *line = true;
            if s.contains("*/") {
                block = false;
            }
        } else if s.starts_with("///") || s.starts_with("//!") {
            *line = true;
        } else if s.starts_with("/**") {
            *line = true;
            block = !s[3..].contains("*/");
        } else if (s.starts_with("\"\"\"") || s.starts_with("'''")) && prev.trim_end().ends_with(':') {
            *line = true;
            let q = if s.starts_with("\"\"\"") { "\"\"\"" } else { "'''" };
            if !s[3..].contains(q) {
                doc_string = Some(q);
            }
        }
        if !s.is_empty() {
            prev = text;
        }
    }
    let v = Rc::new(out);
    with(|s| s.doc_lines = Some((key, d.version, v.clone())));
    v
}
/// A doc comment line without its comment markers, for the rendered view.
pub fn render_doc_line(text: &str) -> String {
    let mut s = text.trim();
    for p in ["/**", "*/", "///", "//!", "\"\"\"", "'''", "*"] {
        if let Some(r) = s.strip_prefix(p) {
            s = r;
            break;
        }
    }
    let s = s.trim_end_matches("*/").trim_end_matches("\"\"\"").trim_end_matches("'''").trim();
    // Inline code and emphasis markers read better without their backticks and stars.
    s.replace('`', "").replace("**", "")
}

// ------------------------------------------------------------------ background jobs

pub(crate) fn spawn(a: &App, work: impl FnOnce() -> Job + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let notify = a.notify();
    with(|s| s.jobs.push(rx));
    std::thread::spawn(move || {
        let _ = tx.send(work());
        notify();
    });
}
/// Applies finished background work (called from `poll_panels`).
pub fn poll(a: &mut App) {
    let jobs = with(|s| std::mem::take(&mut s.jobs));
    let mut keep = vec![];
    for rx in jobs {
        match rx.try_recv() {
            Ok(job) => job(a),
            Err(mpsc::TryRecvError::Empty) => keep.push(rx),
            Err(_) => {}
        }
    }
    with(|s| s.jobs.extend(keep));
    if with(|s| s.present.as_ref().is_some_and(|p| p.2.elapsed().as_secs() > 30)) {
        with(|s| s.present = None);
    }
}

// ------------------------------------------------------------------ settings helpers

fn set_global(a: &mut App, key: &str, value: serde_json::Value, apply: impl FnOnce(&mut ide_core::settings::Settings)) {
    let store = SettingsStore::load(&settings::form::config_dir(), a.project.as_deref());
    match store.set(SettingsScope::Global, key, value) {
        Ok(s) => crate::state::install_options(s),
        Err(e) => {
            // Still applies for this session when the settings file can't be written.
            let mut o = (*crate::state::options()).clone();
            apply(&mut o);
            crate::state::install_options(o);
            a.flash(e.to_string());
        }
    }
}

// ------------------------------------------------------------------ Edit menu on other widgets

/// Cut, Copy, Paste and Select All on the Project view or console. `true` when handled.
pub fn edit(a: &mut App, op: &str) -> bool {
    match target(a) {
        Target::Editor => false,
        Target::Tree => {
            let sel = tree_paths(a);
            match op {
                "copy" | "cut" if !sel.is_empty() => {
                    a.project_command(if op == "cut" { "project.cut" } else { "project.copy" }, sel[0].clone())
                }
                "paste" => {
                    let Some(dest) = tree_dest(a) else { return true };
                    if a.tree_clipboard.is_some() {
                        a.project_command("project.paste", dest);
                    } else if let Some(text) = sys::clipboard_get(a.hwnd).filter(|t| !t.is_empty()) {
                        // IDEA pastes clipboard text into the Project view as a new file.
                        a.open_dialog(Box::new(InputDialog::new(
                            "Paste as New File",
                            "File name:",
                            "pasted.txt",
                            move |a, name| {
                                let name = name.trim();
                                if !project_menu::valid_name(name) {
                                    a.flash("Invalid name");
                                    return;
                                }
                                let f = dest.join(name);
                                match std::fs::File::create_new(&f).and_then(|mut file| {
                                    use std::io::Write;
                                    file.write_all(text.as_bytes())
                                }) {
                                    Ok(()) => {
                                        a.refresh_tree_keep();
                                        a.open_file(&f)
                                    }
                                    Err(e) => a.flash(e.to_string()),
                                }
                            },
                        )));
                    } else {
                        a.flash("Nothing to paste");
                    }
                }
                "selectAll" if !a.rows.is_empty() => {
                    a.tree_anchor = Some(0);
                    a.tree_sel = a.rows.len() - 1;
                }
                "copyPath" => {
                    let text = sel.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
                    sys::clipboard_set(a.hwnd, &text);
                    a.flash("Path copied");
                }
                "copyReference" => {
                    let root = a.project.clone().unwrap_or_default();
                    let text = sel
                        .iter()
                        .map(|p| p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    sys::clipboard_set(a.hwnd, &text);
                    a.flash("Reference copied");
                }
                _ => {}
            }
            true
        }
        Target::Console => {
            match op {
                "copy" => {
                    if let Some(t) = a.console_selection_text() {
                        sys::clipboard_set(a.hwnd, &t)
                    } else {
                        a.output_command("output.copy")
                    }
                }
                "selectAll" => a.output_command("output.selectall"),
                _ => {}
            }
            true
        }
        Target::None => true,
    }
}

// ------------------------------------------------------------------ dispatch

pub(super) fn execute(hwnd: HWND, c: &'static str) {
    match c {
        "file.importJetBrainsSettings" | "file.importJetBrainsRecentProjects" => {
            with_app(|a| remote::jetbrains(a, c == "file.importJetBrainsSettings", None));
        }
        "remote.connect" => {
            with_app(|a| remote::connect(a, None));
        }
        _ if c.starts_with("remote.") || c == "file.syncSettings" => {
            with_app(|a| remote::execute(a, c));
        }
        _ => {
            let _ = hwnd;
            with_app(|a| run(a, c));
        }
    }
}
/// Path commands of the menus built here (`Action::PathCmd`).
pub(super) fn path_supports(c: &str) -> bool {
    c.starts_with("gaps.")
}
pub(super) fn path_command(c: &'static str, p: PathBuf) {
    with_app(|a| match c {
        "gaps.jbSettings" | "gaps.jbRecent" => remote::jetbrains(a, c == "gaps.jbSettings", Some(p)),
        "gaps.remoteHost" => remote::connect(a, Some(p.to_string_lossy().into_owned())),
        "gaps.syncMode" => remote::sync_settings(a, p.to_str().and_then(|s| s.parse().ok())),
        "gaps.artifact" => code::run_artifact(a, &p),
        "gaps.recent" => {
            a.open_file(&p);
            if a.doc().and_then(|d| d.doc.path.as_ref()) == Some(&p) {
                a.show_history();
            }
        }
        _ => code::path_command(a, c, p),
    });
}

fn run(a: &mut App, c: &'static str) {
    use ide_core::settings::NavigationBarPosition as Nav;
    let path = a.doc().and_then(|d| d.doc.path.clone());
    match c {
        "editor.toggleColumnSelection" => {
            let on = with(|s| {
                s.column = !s.column;
                s.column
            });
            a.flash(if on { "Column selection mode on: drag or Shift+arrows select a block" } else { "Column selection mode off" });
        }
        "editor.toggleSoftWrap" | "editor.toggleRenderedDocs" => {
            let Some(p) = path else { return };
            with(|s| {
                let set = if c == "editor.toggleSoftWrap" { &mut s.wrap } else { &mut s.docs };
                if !set.remove(&p) {
                    set.insert(p);
                }
            });
            if let Some(d) = a.doc_mut() {
                d.doc.scroll_x = 0.0;
            }
            a.ensure_caret_visible();
        }
        "editor.toggleLocalGutterIcons" => {
            let on = !crate::state::options().editor.show_gutter_icons;
            set_global(a, "editor.showGutterIcons", serde_json::json!(on), |o| o.editor.show_gutter_icons = on);
        }
        "view.toggleCompactMode" => {
            let on = !crate::state::options().appearance.compact_mode;
            set_global(a, "appearance.compactMode", serde_json::json!(on), |o| o.appearance.compact_mode = on);
            a.scroll_tree_to_sel();
        }
        "view.togglePresentationAssistant" => {
            let on = !crate::state::options().appearance.presentation_assistant.enabled;
            set_global(a, "appearance.presentationAssistant.enabled", serde_json::json!(on), |o| {
                o.appearance.presentation_assistant.enabled = on
            });
            with(|s| s.present = on.then(|| ("Presentation Assistant".into(), String::new(), Instant::now())));
        }
        "view.navigationBarTop" | "view.navigationBarStatusBar" | "view.navigationBarHidden" => {
            let (v, s) = match c {
                "view.navigationBarTop" => (Nav::Top, "top"),
                "view.navigationBarHidden" => (Nav::Hidden, "hidden"),
                _ => (Nav::StatusBar, "statusBar"),
            };
            set_global(a, "appearance.navigationBar", serde_json::json!(s), |o| o.appearance.navigation_bar = v);
        }
        "toolbar.customize" => {
            let tb = |k: &str| crate::state::get(&format!("toolbar.{k}")).as_deref() != Some("0");
            let shown = crate::state::options().appearance.show_main_toolbar;
            let items = vec![
                m("Show Main Toolbar Widgets", Action::Cmd("view.toggleToolbar")).checked(shown),
                MenuItem::sep(),
                m("Run Widget", Action::Toolbar("run".into())).checked(tb("run")).enabled(shown),
                m("Search Everywhere", Action::Toolbar("search".into())).checked(tb("search")).enabled(shown),
                m("VCS Widget", Action::Toolbar("vcs".into())).checked(tb("vcs")).enabled(shown),
                m("New Agent Task", Action::Toolbar("agents".into())).checked(tb("agents")).enabled(shown),
            ];
            let x = (a.width - 300.0).max(10.0);
            a.open_menu(items, x, 40.0);
        }
        "navigate.toggleBookmarkWithMnemonic" => mnemonic_dialog(a),
        "localHistory.recentChanges" => recent_changes(a),
        "editor.copyReference" => {
            if !edit(a, "copyReference")
                && let Some(d) = a.doc()
                && let Some(p) = &d.doc.path
            {
                sys::clipboard_set(a.hwnd, &format!("{}:{}", p.display(), d.doc.line_col(d.doc.caret).0 + 1));
                a.flash("Reference copied");
            }
        }
        "code.quickDefinition" | "code.quickTypeDefinition" | "navigate.sourceDefinition" => {
            let purpose = match c {
                "code.quickDefinition" => "quick",
                "code.quickTypeDefinition" => "type",
                _ => "source",
            };
            with(|s| s.lsp = Some((purpose, Instant::now())));
            if purpose == "type" { a.navigate_lsp(false) } else { a.goto_definition() }
            if !a.doc().and_then(|d| d.doc.path.as_deref()).and_then(crate::model::lsp::language_id).is_some_and(|l| a.ide.lsp.contains_key(l)) {
                with(|s| s.lsp = None);
                code::definition_fallback(a, purpose);
            }
        }
        "code.smartTypeCompletion" => {
            with(|s| s.smart = Some(Instant::now()));
            a.request_completion(None);
            if !a.doc().and_then(|d| d.doc.path.as_deref()).and_then(crate::model::lsp::language_id).is_some_and(|l| a.ide.lsp.contains_key(l)) {
                with(|s| s.smart = None);
                code::word_completion(a);
            }
        }
        "refactor.safeDelete" if target(a)==Target::Tree => safe_tree(a),
        _ => code::run(a, c),
    }
}

// ------------------------------------------------------------------ LSP answers

/// A definition answer requested by Quick Definition, Quick Type Definition or Source
/// Definition. `true` when it was consumed here.
pub fn on_definition(a: &mut App, items: &[crate::model::lsp::Loc]) -> bool {
    let Some(purpose) = with(|s| s.lsp.take().filter(|(_, t)| t.elapsed().as_secs() < 20).map(|(p, _)| p)) else {
        return false;
    };
    let Some(l) = items.first() else {
        a.flash(if purpose == "type" { "No type definition found" } else { "No definition found" });
        return true;
    };
    match purpose {
        "source" => code::source_definition(a, &l.path, l.line as usize, l.col as usize),
        _ => code::quick_view(a, &l.path, l.line as usize),
    }
    true
}
/// Smart Type completion keeps the items whose type fits the expected one.
pub fn filter_completion(a: &App, items: Vec<crate::model::lsp::Completion>) -> Vec<crate::model::lsp::Completion> {
    if with(|s| s.smart.take().is_none_or(|t| t.elapsed().as_secs() > 10)) {
        return items;
    }
    let Some(d) = a.doc() else { return items };
    let line = d.doc.line_text(d.doc.line_col(d.doc.caret).0);
    let before: String = line.chars().take(d.doc.line_col(d.doc.caret).1).collect();
    code::smart_filter(&before, items)
}

// ------------------------------------------------------------------ bookmarks with mnemonics

fn mnemonic_key(root: &Path) -> String {
    format!("bookmarks.mnemonic.{}", root.to_string_lossy().replace('%', "%25").replace('=', "%3D"))
}
pub fn mnemonics(a: &App) -> std::collections::BTreeMap<char, (PathBuf, usize)> {
    let Some(root) = &a.project else { return Default::default() };
    crate::state::get(&mnemonic_key(root)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
/// The mnemonic shown in the gutter for a line.
pub fn mnemonic_at(a: &App, p: &Path, line: usize) -> Option<char> {
    mnemonics(a).into_iter().find(|(_, (q, l))| q == p && *l == line).map(|(c, _)| c)
}
fn save_mnemonics(a: &mut App, map: &std::collections::BTreeMap<char, (PathBuf, usize)>) {
    if let Some(root) = &a.project
        && let Ok(s) = serde_json::to_string(map)
    {
        crate::state::set(&mnemonic_key(root), &s)
    }
}
fn mnemonic_dialog(a: &mut App) {
    let Some(d) = a.doc() else { return };
    let Some(p) = d.doc.path.clone() else { return };
    let line = d.doc.line_col(d.doc.caret).0;
    let current = mnemonic_at(a, &p, line).map(String::from).unwrap_or_default();
    a.open_dialog(Box::new(InputDialog::new(
        "Bookmark Mnemonic",
        "Digit or letter (empty removes; Ctrl+digit jumps to a numbered one):",
        &current,
        move |a, v| {
            let v = v.trim().to_uppercase();
            let mut map = mnemonics(a);
            map.retain(|_, (q, l)| !(*q == p && *l == line));
            match v.chars().next() {
                None => a.flash("Mnemonic removed"),
                Some(ch) if v.chars().count() == 1 && ch.is_ascii_alphanumeric() => {
                    map.insert(ch, (p.clone(), line));
                    a.ide.bookmarks.entry(p.clone()).or_default().insert(line);
                    persist_bookmarks(a);
                    a.flash(format!("Bookmark {ch} set"));
                }
                _ => {
                    a.flash("Use one digit or letter");
                    return;
                }
            }
            save_mnemonics(a, &map);
        },
    )));
}
fn persist_bookmarks(a: &mut App) {
    // The Bookmarks tool window owns the list; its toggle twice saves the current state.
    if let Some(root) = &a.project
        && let Ok(s) = serde_json::to_string(&a.ide.bookmarks)
    {
        crate::state::set(&format!("bookmarks.{}", root.to_string_lossy().replace('%', "%25").replace('=', "%3D")), &s)
    }
}
fn toggle_mnemonic(a: &mut App, ch: char) {
    let Some(d) = a.doc() else { return };
    let Some(p) = d.doc.path.clone() else { return };
    let line = d.doc.line_col(d.doc.caret).0;
    let mut map = mnemonics(a);
    if map.get(&ch) == Some(&(p.clone(), line)) {
        map.remove(&ch);
        a.flash(format!("Bookmark {ch} removed"));
    } else {
        map.insert(ch, (p.clone(), line));
        a.ide.bookmarks.entry(p).or_default().insert(line);
        persist_bookmarks(a);
        a.flash(format!("Bookmark {ch} set"));
    }
    save_mnemonics(a, &map);
}
fn jump_mnemonic(a: &mut App, ch: char) {
    if let Some((p, line)) = mnemonics(a).get(&ch).cloned() {
        a.goto(&p, line, 0);
    } else {
        a.flash(format!("No bookmark {ch}"));
    }
}

// ------------------------------------------------------------------ Recent Changes

/// Files with Local History, newest first, from the revisions saved on disk and this session.
pub(crate) fn recent_files(a: &App) -> Vec<(PathBuf, std::time::SystemTime)> {
    let mut by_dir = std::collections::HashMap::new();
    for p in a.files.lock().iter() {
        if let Some(d) = super::super::app::history_dir(p) {
            by_dir.insert(d, p.clone());
        }
    }
    let mut out: Vec<(PathBuf, std::time::SystemTime)> = vec![];
    if let Some(base) = by_dir.keys().next().and_then(|d| d.parent()).map(Path::to_path_buf) {
        for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
            let Some(p) = by_dir.get(&e.path()) else { continue };
            let newest = super::super::app::history_files(&e.path())
                .first()
                .and_then(|f| f.metadata().ok()?.modified().ok());
            if let Some(t) = newest {
                out.push((p.clone(), t));
            }
        }
    }
    let now = std::time::SystemTime::now();
    for d in &a.docs {
        if let Some(p) = &d.doc.path
            && (!d.snapshots.is_empty() || d.doc.dirty())
            && !out.iter().any(|(q, _)| q == p)
        {
            out.push((p.clone(), now));
        }
    }
    out.sort_by(|x, y| y.1.cmp(&x.1));
    out.truncate(30);
    out
}
fn recent_changes(a: &mut App) {
    let files = recent_files(a);
    if files.is_empty() {
        a.flash("No local changes recorded yet");
        return;
    }
    let root = a.project.clone().unwrap_or_default();
    let now = std::time::SystemTime::now();
    let items = files
        .into_iter()
        .map(|(p, t)| {
            let mins = now.duration_since(t).map(|d| d.as_secs() / 60).unwrap_or(0);
            let when = match mins {
                0 => "just now".to_string(),
                1..=59 => format!("{mins} min ago"),
                60..=1439 => format!("{} h ago", mins / 60),
                _ => format!("{} days ago", mins / 1440),
            };
            let rel = p.strip_prefix(&root).unwrap_or(&p).display().to_string();
            m(&rel, Action::PathCmd("gaps.recent", p)).key(&when)
        })
        .collect();
    a.open_menu(items, (a.width / 2.0 - 220.0).max(10.0), 80.0);
}

// ------------------------------------------------------------------ navigation bar and overlays

/// Path segments of the navigation bar: (label, path).
pub fn crumbs(a: &App) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    if let Some(p) = &a.project {
        out.push((p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), p.clone()));
        let target = a.doc().and_then(|d| d.doc.path.clone()).or_else(|| a.rows.get(a.tree_sel).map(|r| r.path.clone()));
        if let Some(f) = target
            && let Ok(rel) = f.strip_prefix(p)
        {
            let mut cur = p.clone();
            for c in rel.components() {
                cur.push(c);
                out.push((c.as_os_str().to_string_lossy().into_owned(), cur.clone()));
            }
        }
    }
    out
}
/// Clicking a navigation bar segment selects it in the Project view.
pub fn crumb_click(a: &mut App, i: usize) {
    let Some((_, p)) = crumbs(a).into_iter().nth(i) else { return };
    if let Some(t) = a.tree.as_mut() {
        t.reveal(&p);
    }
    a.refresh_rows();
    if let Some(i) = a.rows.iter().position(|r| r.path == p) {
        a.select_tree_row(i, false);
        a.show_tool(Tool::Project);
        a.scroll_tree_to_sel();
        a.focus = Focus::Tree;
    }
}
/// Presentation Assistant: names the action just run, with its shortcut.
pub fn present(a: &App, act: &Action) {
    let o = crate::state::options();
    if !o.appearance.presentation_assistant.enabled
        || matches!(act, Action::None | Action::Insert(_) | Action::Dialog(_) | Action::CopyText(_))
    {
        return;
    }
    fn find(items: &[MenuItem], act: &Action) -> Option<(String, String)> {
        for i in items {
            if !i.children.is_empty() {
                if let Some(r) = find(&i.children, act) {
                    return Some(r);
                }
            } else if !i.separator && i.action == *act {
                return Some((i.label.clone(), i.shortcut.clone()));
            }
        }
        None
    }
    let hit = find(&a.main_menu(), act).or_else(|| match act {
        Action::Tool(t) => Some((t.title().to_string(), t.shortcut().to_string())),
        Action::Cmd(c) => Some((c.to_string(), String::new())),
        _ => None,
    });
    if let Some((label, key)) = hit {
        with(|s| s.present = Some((label, key, Instant::now())));
    }
}
pub fn paint_overlay(a: &mut App) {
    let o = crate::state::options();
    let pa = &o.appearance.presentation_assistant;
    let Some((label, key, at)) = with(|s| s.present.clone()) else { return };
    if !pa.enabled || at.elapsed().as_secs() >= pa.duration_seconds.max(1) as u64 {
        return;
    }
    use crate::win::gfx::{Align, Font, R};
    let t = a.theme;
    let text = if key.is_empty() { label } else { format!("{label}    {key}") };
    let font = if pa.size == "small" { Font::Ui12 } else { Font::Ui13 };
    let w = a.gfx.measure(&text, font) + 32.0;
    let h = if pa.size == "large" { 44.0 } else { 34.0 };
    let x = match pa.position.as_str() {
        p if p.ends_with("left") => 20.0,
        p if p.ends_with("right") => a.width - w - 20.0,
        _ => (a.width - w) / 2.0,
    };
    let y = if pa.position.starts_with("top") { 52.0 } else { a.height - h - 44.0 };
    let r = R::new(x, y, w, h);
    a.gfx.fill_round(R::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 8.0, t.border_popup);
    a.gfx.fill_round(r, 8.0, t.tooltip);
    a.gfx.text(&text, r, font, t.fg_strong, Align::Center);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrap_segments_break_at_spaces() {
        assert_eq!(wrap_segments("short", 20), vec![(0, 5)]);
        let segs = wrap_segments("alpha beta gamma delta epsilon", 12);
        assert!(segs.len() > 1);
        assert_eq!(segs.last().unwrap().1, 30);
        let text: Vec<char> = "alpha beta gamma delta epsilon".chars().collect();
        for (a, b) in &segs {
            assert!(b - a <= 12);
            assert!(*a == 0 || text[a - 1] == ' ');
        }
    }
    #[test]
    fn doc_lines_and_rendering() {
        let d = crate::model::editor::Document::from_text(
            None,
            "/// Adds `x`.\nfn a() {}\ndef f():\n    \"\"\"Doc\n    more\"\"\"\n    x = 1\n/**\n * B\n */\nint y;\n",
        );
        let v = doc_comment_lines(&d);
        assert_eq!(&v[..10], &[true, false, false, true, true, false, true, true, true, false]);
        assert_eq!(render_doc_line("/// Adds `x`."), "Adds x.");
        assert_eq!(render_doc_line(" * B"), "B");
    }
}
