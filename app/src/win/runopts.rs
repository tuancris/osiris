//! What the Run/Debug, Console, Compiler and Debugger options decide: when a run's window opens,
//! what is asked before a process is stopped, the console's size, and the debugger's helpers in
//! the editor.

use super::actions::gaps::set_global;
use super::app::{App, Focus, Hit, Tool};
use super::dialogs::ConfirmDialog;
use super::gfx::R;
use super::menu::Action;
use crate::icons::Icon;
use crate::model::dap::State;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

macro_rules! icon {
    ($p:literal) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/run/", $p, ".svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/run/", $p, "_dark.svg"))),
        }
    };
}
const TO_CURSOR: Icon = icon!("runToCursor");
const RESUME: Icon = icon!("resume");
/// The hit of the Run to Cursor button, among the `Hit::View` ones.
pub const TO_CURSOR_HIT: u32 = 0x60000;

/// "Do not ask again" of a question that an option turns off.
fn ask(a: &mut App, key: &'static str, title: &str, text: &str, ok: &str, go: impl FnOnce(&mut App) + 'static) {
    let never = Rc::new(Cell::new(false));
    let seen = never.clone();
    let d = ConfirmDialog::new(title, text, ok, move |a| {
        if seen.get() {
            set_global(a, key, false.into(), |s| if key == "run.confirmRerun" { s.run.confirm_rerun = false } else { s.run.confirm_terminate = false });
        }
        go(a);
    });
    a.open_dialog(Box::new(d.checkbox("Do not ask again", move |on| never.set(on))));
}

/// Before a running configuration is started again.
pub fn confirm_rerun(a: &mut App, name: &str, go: impl FnOnce(&mut App) + 'static) {
    if !crate::state::options().run.confirm_rerun {
        return go(a);
    }
    let text = format!("'{name}' is not allowed to run in parallel.\nWould you like to stop the running one?");
    ask(a, "run.confirmRerun", &format!("Process '{name}' Is Running"), &text, "Stop and Rerun", go);
}

/// Before tabs whose processes still run are closed.
pub fn confirm_terminate(a: &mut App, name: &str, live: usize, go: impl FnOnce(&mut App) + 'static) {
    if !crate::state::options().run.confirm_terminate {
        return go(a);
    }
    let (title, text) = if live == 1 {
        (format!("Process '{name}' Is Running"), format!("Do you want to terminate the process '{name}'?"))
    } else {
        ("Processes Are Running".into(), format!("Do you want to terminate {live} processes?"))
    };
    ask(a, "run.confirmTerminate", &title, &text, "Terminate", go);
}

impl App {
    /// A process started: its window opens, unless the option leaves that to the user.
    pub fn show_run(&mut self, t: Tool) {
        if crate::state::options().run.show_on_start {
            self.bottom_tool = Some(t);
        }
    }

    /// The options a new run starts with.
    pub fn new_run(&mut self) {
        if crate::state::options().run.pin_tabs {
            self.con.pinned.insert(Arc::as_ptr(&self.runner.console) as *const u8 as usize);
        }
        self.limit_consoles();
    }

    /// The cycle buffer of every open console.
    pub fn limit_consoles(&self) {
        let o = &crate::state::options().console;
        let max = if o.override_buffer { o.buffer_kb as usize * 1024 } else { 0 };
        for r in std::iter::once(&self.runner).chain(&self.sessions) {
            r.console.lock().max_chars = max;
        }
    }

    // --------------------------------------------------------- Run to Cursor

    fn paused(&self) -> bool {
        self.ide.dap.as_ref().is_some_and(|d| d.state == State::Stopped)
    }

    /// The line whose Run to Cursor button shows, and the button: left of the line's text, while
    /// the pointer is near its start.
    fn to_cursor(&self) -> Option<(usize, R)> {
        if !crate::state::options().debugger.run_to_cursor_inlay || !self.paused() || self.drag != super::app::Drag::None {
            return None;
        }
        let (x, y) = self.mouse;
        if !matches!(self.hit_at(x, y), Some(Hit::EditorText | Hit::View(TO_CURSOR_HIT))) || !self.editor_rect.contains(x, y) {
            return None;
        }
        let d = &self.doc()?.doc;
        d.path.as_ref()?;
        let lh = self.gfx.line_h;
        let row = (y - self.editor_rect.y) / lh + d.scroll_line;
        let line = d.rope.char_to_line(self.pos_at(self.text_x, y)?);
        let text = d.line_text(line);
        if text.trim().is_empty() || d.line_to_row(line) != row as usize {
            return None;
        }
        let tab = crate::state::options().editor.tab_size.clamp(1, 16) as usize;
        let lead = text.chars().take_while(|c| c.is_whitespace()).count();
        let left = self.text_x - d.scroll_x + crate::model::editor::carets::cells_for_col(&text, lead, tab) as f32 * self.gfx.char_w;
        let top = self.editor_rect.y + (row.floor() - d.scroll_line) * lh;
        let r = R::new((left - 22.0).max(self.text_x - 24.0), top + (lh - 20.0) / 2.0, 20.0, 20.0);
        (x <= (self.text_x - d.scroll_x + self.gfx.char_w * 4.0).max(r.r()) && x >= r.x - 24.0).then_some((line, r))
    }

    /// The pointer moved: whether the button has to appear, move or go.
    pub fn to_cursor_moved(&mut self) -> bool {
        let now = self.to_cursor().map(|x| x.0);
        std::mem::replace(&mut self.dbg.inlay, now) != now
    }

    pub fn paint_to_cursor(&mut self) {
        let Some((line, r)) = self.to_cursor() else { return };
        let t = self.theme;
        let hit = Hit::View(TO_CURSOR_HIT);
        self.gfx.fill_round(r, 4.0, if self.is_hover(hit) { t.toolbar_pressed } else { t.toolbar_hover });
        self.gfx.icon(if self.at_execution(line) { RESUME } else { TO_CURSOR }, t.dark, r.x + 3.0, r.y + 3.0, 14.0);
        self.push_hit(r, hit);
    }

    fn at_execution(&self, line: usize) -> bool {
        self.ide.exec_line.as_ref().is_some_and(|(p, l)| *l == line && self.doc().and_then(|d| d.doc.path.as_ref()) == Some(p))
    }

    pub fn click_to_cursor(&mut self) {
        let Some((line, _)) = self.to_cursor() else { return };
        let Some(path) = self.doc().and_then(|d| d.doc.path.clone()) else { return };
        if self.at_execution(line) {
            self.debug_cmd(|d| d.resume());
        } else {
            self.debug_cmd(|d| d.run_to_line(&path, line));
        }
    }

    // --------------------------------------------------------- value tooltip

    /// The selected expression under char `pos`, whose value shows while the program is paused.
    pub fn selected_value(&self, pos: usize) -> Option<(PathBuf, (usize, usize), usize, String)> {
        if !crate::state::options().debugger.value_tooltip_on_selection || !self.paused() {
            return None;
        }
        let d = &self.doc()?.doc;
        let (a, b) = d.selection();
        if a == b || !(a..=b).contains(&pos) || b - a > 400 {
            return None;
        }
        let text = d.selected_text();
        let expr = text.trim();
        (!expr.is_empty() && !expr.contains('\n')).then(|| Some((d.path.clone()?, (a, b), a, expr.to_owned())))?
    }

    /// Whether resting on `range` asks the debugger, not the language server.
    pub fn shows_value(&self, range: (usize, usize)) -> bool {
        crate::state::options().debugger.value_tooltip || self.selected_value(range.0).is_some_and(|s| s.1 == range)
    }

    /// How long the pointer rests before the card shows.
    pub fn hover_delay(&self, documentation: u32) -> u32 {
        let o = crate::state::options();
        if self.paused() && o.debugger.value_tooltip { o.debugger.value_tooltip_delay.max(1) } else { documentation }
    }
}

/// Whether a file's language has a debugger, or templates of it stop there.
pub fn takes_breakpoints(path: &Path) -> bool {
    if crate::state::options().debugger.breakpoints_any_file {
        return true;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let template = matches!(ext.as_str(), "jinja" | "jinja2" | "j2")
        || matches!(ext.as_str(), "html" | "htm" | "xml" | "txt") && path.components().any(|c| c.as_os_str() == "templates");
    let known = matches!(
        ext.as_str(),
        "py" | "pyw" | "rs" | "go" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "m" | "mm" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "vue" | "svelte" | "java" | "kt" | "kts" | "scala" | "groovy" | "cs" | "fs" | "vb" | "php" | "phtml" | "rb"
    );
    known || template || path.file_name().is_some_and(|n| n == "odoo-bin")
}

// ---------------------------------------------------------------- builds

/// Build Project: the Build window opens and takes the keyboard as the options say.
pub fn build_project(a: &mut App) {
    a.with_panel(Tool::Build, |p, a| {
        p.opened(a);
        p.action(a, 1);
    });
    if crate::state::options().build.open_tool_window == "always" {
        let focus = a.focus;
        a.show_tool(Tool::Build);
        if crate::state::options().build.focus_tool_window != "always" {
            a.focus = focus;
        }
    }
}

/// The Build window's command ended. Runs while its panel is taken out.
pub fn built(a: &mut App, ok: bool) {
    let o = crate::state::options();
    if !ok {
        if o.build.open_tool_window != "never" {
            *a.slot(Tool::Build.anchor()) = Some(Tool::Build);
            if o.build.focus_tool_window != "never" {
                a.focus = Focus::Panel(Tool::Build);
            }
        } else {
            a.notice("Build failed", "The Build tool window has the messages.", 2, vec![("Show".into(), Action::Tool(Tool::Build))]);
        }
        return;
    }
    let java = a.ide.dap.as_ref().is_some_and(|d| d.is_active() && d.is_java());
    if !java {
        return;
    }
    use ide_core::settings::HotSwapPolicy as H;
    match o.debugger.hot_swap_after_compile {
        H::Always => {
            if let Some(Err(e)) = a.ide.dap.as_mut().map(|d| d.redefine_classes()) {
                a.flash(e);
            }
        }
        H::Ask => a.notice("Classes changed", "Reload the changed classes into the running debug session?", 1, vec![("Reload".into(), Action::Cmd("debug.reloadChangedClasses"))]),
        H::Never => {}
    }
}

#[cfg(test)]
#[path = "runopts_tests.rs"]
mod tests;
