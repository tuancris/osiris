use super::{
    app::{App, Focus, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    panel::Panel,
    tools::Tool,
};
use crate::{icons, model::run::Notify};
use ide_terminal::{TerminalInfo, TerminalManager, TerminalOptions};
use parking_lot::Mutex;
use std::{any::Any, collections::VecDeque, path::PathBuf, sync::Arc};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[derive(Default)]
struct Screen {
    lines: VecDeque<Vec<char>>,
    x: usize,
    y: usize,
    cols: usize,
    rows: usize,
    closed: bool,
}
impl Screen {
    fn base(&self) -> usize {
        self.lines.len().saturating_sub(self.rows)
    }
    fn ensure(&mut self) {
        while self.lines.len() <= self.y {
            self.lines.push_back(vec![])
        }
        while self.lines.len() > 3000 {
            self.lines.pop_front();
            self.y = self.y.saturating_sub(1)
        }
    }
}
impl vte::Perform for Screen {
    fn print(&mut self, c: char) {
        if self.x >= self.cols {
            self.x = 0;
            self.y += 1
        }
        self.ensure();
        let line = &mut self.lines[self.y];
        if line.len() <= self.x {
            line.resize(self.x + 1, ' ')
        }
        line[self.x] = c;
        self.x += 1
    }
    fn execute(&mut self, b: u8) {
        match b {
            13 => self.x = 0,
            10 => {
                self.y += 1;
                self.ensure()
            }
            8 => self.x = self.x.saturating_sub(1),
            9 => self.x = ((self.x / 8 + 1) * 8).min(self.cols),
            _ => {}
        }
    }
    fn csi_dispatch(&mut self, params: &vte::Params, inter: &[u8], ignore: bool, c: char) {
        if ignore || !inter.is_empty() {
            return;
        }
        let mut it = params.iter().map(|p| p.first().copied().unwrap_or(0) as usize);
        let k = it.next().unwrap_or(0);
        let n = k.max(1);
        let base = self.base();
        self.ensure();
        match c {
            'H' | 'f' => {
                self.y = base + n.min(self.rows) - 1;
                self.x = it.next().unwrap_or(1).clamp(1, self.cols) - 1
            }
            'A' => self.y = self.y.saturating_sub(n).max(base),
            'B' => self.y = (self.y + n).min(base + self.rows - 1),
            'C' => self.x = (self.x + n).min(self.cols - 1),
            'D' => self.x = self.x.saturating_sub(n),
            'G' => self.x = n.min(self.cols) - 1,
            'K' => match k {
                0 => self.lines[self.y].truncate(self.x),
                2 => self.lines[self.y].clear(),
                _ => {}
            },
            'J' if k == 2 || k == 3 => {
                self.lines.clear();
                self.x = 0;
                self.y = 0
            }
            'J' if k == 0 => {
                self.lines.truncate(self.y + 1);
                self.lines[self.y].truncate(self.x)
            }
            'X' => {
                for ch in self.lines[self.y].iter_mut().skip(self.x).take(n) {
                    *ch = ' '
                }
            }
            _ => {}
        }
    }
}
struct Session {
    info: TerminalInfo,
    screen: Arc<Mutex<Screen>>,
    scroll: usize,
}
fn spawn(manager: &TerminalManager, cwd: PathBuf, shell: Option<String>, notify: Notify) -> Result<Session, String> {
    let screen = Arc::new(Mutex::new(Screen { cols: 100, rows: 20, ..Default::default() }));
    let dst = screen.clone();
    let end = screen.clone();
    let done = notify.clone();
    let parser = std::cell::RefCell::new(vte::Parser::new());
    let options = TerminalOptions {
        cwd: cwd.into(),
        shell,
        args: vec![],
        env: Default::default(),
        cols: 100,
        rows: 20,
        shell_integration: false,
    };
    let info = manager
        .spawn(
            options,
            ("native".into(), "win".into()),
            Arc::new(|_| {}),
            Box::new(move |s| {
                parser.borrow_mut().advance(&mut *dst.lock(), s.as_bytes());
                notify()
            }),
            Some(Arc::new(move |_| {
                end.lock().closed = true;
                done()
            })),
        )
        .map_err(|e| e.to_string())?;
    Ok(Session { info, screen, scroll: 0 })
}
#[derive(Default)]
pub struct Terminal {
    manager: TerminalManager,
    tabs: Vec<Session>,
    active: usize,
    pub git: bool,
    watch: bool,
}
impl Terminal {
    fn new_tab(&mut self, a: &mut App) {
        let dir = a.ide.term_cwd.take().or_else(|| a.project.clone()).unwrap_or_else(|| a.terminal_cwd());
        match spawn(&self.manager, dir, crate::state::get("terminal.shell").filter(|s| !s.is_empty()), a.notify()) {
            Ok(tab) => {
                self.active = self.tabs.len();
                self.tabs.push(tab);
                self.git = false;
                a.focus = Focus::Panel(Tool::Terminal)
            }
            Err(e) => a.flash(e),
        }
    }
    fn send(&mut self, s: &str) -> bool {
        if !self.git
            && let Some(tab) = self.tabs.get_mut(self.active)
        {
            tab.scroll = 0;
            return self.manager.write(tab.info.id, s).is_ok();
        }
        false
    }
    pub fn git_output(&mut self) {
        self.git = true;
        self.watch = true
    }
}
impl Panel for Terminal {
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(1, icons::ADD, "New Session"), (2, icons::CLOSE, "Close Session")]
    }
    fn action(&mut self, a: &mut App, id: u32) {
        if id == 1 {
            self.new_tab(a)
        } else if self.git {
            a.terminal.stop();
            self.git = false
        } else if self.active < self.tabs.len() {
            let tab = self.tabs.remove(self.active);
            let _ = self.manager.kill(tab.info.id);
            self.active = self.active.min(self.tabs.len().saturating_sub(1))
        }
    }
    fn opened(&mut self, a: &mut App) {
        if a.ide.term_cwd.is_some() || self.tabs.is_empty() { self.new_tab(a) } else { self.git = false }
    }
    fn poll(&mut self, a: &mut App) {
        if self.watch && !a.terminal.is_running() {
            self.watch = false;
            for tool in [Tool::Commit, Tool::Git] {
                a.with_panel(tool, |p, a| p.opened(a));
            }
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        let mut names: Vec<_> = self.tabs.iter().map(|s| s.info.title.clone()).collect();
        let git = !a.terminal.console.lock().title.is_empty() || self.git;
        if git {
            names.push("Git".into())
        }
        a.gfx.clip(b);
        a.ui_tabs(b.x + 6., b.y, &names, if self.git { self.tabs.len() } else { self.active }, |i| {
            Hit::Panel(t, 100 + i as u32)
        });
        let r = R::new(b.x + 8., b.y + 32., b.w - 16., (b.h - 34.).max(1.));
        if self.git {
            let con = a.terminal.console.clone();
            a.paint_console(r, &con.lock().lines, None)
        } else if let Some(tab) = self.tabs.get_mut(self.active) {
            let lh = a.gfx.line_h.max(12.);
            let cw = a.gfx.char_w.max(4.);
            let rows = (r.h / lh).max(1.) as usize;
            let cols = (r.w / cw).max(2.) as usize;
            let mut s = tab.screen.lock();
            if (s.cols, s.rows) != (cols, rows) {
                s.cols = cols;
                s.rows = rows;
                drop(s);
                let _ = self.manager.resize(tab.info.id, cols as u16, rows as u16);
                s = tab.screen.lock()
            }
            tab.scroll = tab.scroll.min(s.base());
            let start = s.base() - tab.scroll;
            for (i, line) in s.lines.iter().skip(start).take(rows).enumerate() {
                a.gfx.text(
                    &line.iter().collect::<String>(),
                    R::new(r.x, r.y + i as f32 * lh, r.w, lh),
                    Font::Code,
                    a.theme.fg_strong,
                    Align::Left,
                )
            }
            if s.closed {
                a.gfx.text(
                    "Process finished",
                    R::new(r.x, r.b() - lh, r.w, lh),
                    Font::Ui13,
                    a.theme.fg_muted,
                    Align::Right,
                )
            } else if a.caret_on && a.focus == Focus::Panel(t) && s.y >= start && s.y < start + rows {
                a.gfx.fill(R::new(r.x + s.x as f32 * cw, r.y + (s.y - start) as f32 * lh, 2., lh), a.theme.caret)
            }
            a.push_hit(r, Hit::Panel(t, 3))
        } else {
            a.ui_empty(r, "No active sessions", &[])
        }
        a.gfx.unclip()
    }
    fn click(&mut self, _: &mut App, id: u32, _: f32, _: f32, _: u32) {
        if id >= 100 {
            let i = (id - 100) as usize;
            self.git = i == self.tabs.len();
            if i < self.tabs.len() {
                self.active = i
            }
        }
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        if let Some(s) = self.tabs.get_mut(self.active) {
            s.scroll = (s.scroll as f32 - l).max(0.) as usize
        }
    }
    fn key(&mut self, a: &mut App, v: u16, m: &Mods) -> bool {
        if self.git {
            return false;
        }
        let data = match VIRTUAL_KEY(v) {
            VK_C if m.ctrl => "\x03",
            VK_D if m.ctrl => "\x04",
            VK_L if m.ctrl => "\x0c",
            VK_V if m.ctrl => {
                return super::sys::clipboard_get(a.hwnd)
                    .is_some_and(|s| self.send(&s.replace("\r\n", "\r").replace('\n', "\r")));
            }
            VK_RETURN => "\r",
            VK_BACK => "\x7f",
            VK_TAB => "\t",
            VK_UP => "\x1b[A",
            VK_DOWN => "\x1b[B",
            VK_RIGHT => "\x1b[C",
            VK_LEFT => "\x1b[D",
            VK_HOME => "\x1b[H",
            VK_END => "\x1b[F",
            VK_DELETE => "\x1b[3~",
            _ => return false,
        };
        self.send(data)
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        self.send(&c.to_string())
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
#[test]
fn shell_persists() {
    let m = TerminalManager::new();
    let t = spawn(&m, std::env::temp_dir(), Some("cmd.exe".into()), Arc::new(|| {})).unwrap();
    m.write(t.info.id, "set OSIRIS_QA=works\r").unwrap();
    m.write(t.info.id, "echo result-%OSIRIS_QA%\r").unwrap();
    let mut output = String::new();
    for _ in 0..150 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        output = t.screen.lock().lines.iter().map(|s| s.iter().collect::<String>()).collect::<Vec<_>>().join("\n");
        if output.contains("result-works") {
            break;
        }
    }
    let _ = m.kill(t.info.id);
    assert!(output.contains("result-works"), "{output}")
}
