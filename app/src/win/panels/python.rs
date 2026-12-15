//! Python processes are launched on demand, separately from Run and Terminal.
use super::super::{
    app::{App, Focus, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    panel::Panel,
    tools::Tool,
    ui::{Grid, TextField},
};
use crate::{
    icons,
    model::run::{Notify, Runner, Stream, python_for},
};
use std::{any::Any, path::Path};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const DRIVER: &str = include_str!("python/console.py");
const PACKAGES: &str = "import importlib.metadata as m,json;print(json.dumps(sorted([(d.metadata['Name'] or '?',d.version) for d in m.distributions()],key=lambda x:x[0].lower())))";
pub fn create(t: Tool) -> Option<Box<dyn Panel>> {
    if !matches!(t, Tool::PythonConsole | Tool::PythonPackages | Tool::UnitTests) {
        return None;
    }
    Some(Box::new(Python {
        tool: t,
        run: Runner::new(),
        field: TextField::default(),
        grid: Grid::default(),
        rows: vec![],
        scroll: 0.,
        busy: false,
        rev: 0,
        history: vec![],
        cursor: 0,
    }))
}
struct Python {
    tool: Tool,
    run: Runner,
    field: TextField,
    grid: Grid,
    rows: Vec<Vec<String>>,
    scroll: f32,
    busy: bool,
    rev: u64,
    history: Vec<String>,
    cursor: usize,
}
impl Drop for Python {
    fn drop(&mut self) {
        self.run.stop();
    }
}
fn start(run: &Runner, t: Tool, python: &Path, root: &Path, notify: Notify) {
    let args = match t {
        Tool::PythonConsole => vec!["-u", "-c", DRIVER],
        Tool::PythonPackages => vec!["-c", PACKAGES],
        _ => vec!["-m", "pytest", "-v", "--color=no", "--tb=short"],
    };
    run.start_opts(
        "Python".into(),
        python.into(),
        args.into_iter().map(String::from).collect(),
        root,
        &[],
        t == Tool::PythonConsole,
        notify,
    );
    if t != Tool::UnitTests {
        let mut c = run.console.lock();
        if let Some((Stream::System, s)) = c.lines.first_mut() {
            *s = python.display().to_string()
        }
    }
}
fn collect(run: &Runner, t: Tool, rows: &mut Vec<Vec<String>>, busy: &mut bool, rev: &mut u64) {
    let mut c = run.console.lock();
    if *rev == c.revision {
        return;
    }
    let n = c.revision.saturating_sub(*rev) as usize;
    *rev = c.revision;
    let len = c.lines.len();
    for (stream, line) in &mut c.lines[len.saturating_sub(n)..] {
        if *stream != Stream::Out {
            continue;
        }
        if t == Tool::PythonPackages {
            if let Ok(table) = serde_json::from_str::<Vec<Vec<String>>>(line) {
                *rows = table.into_iter().filter(|r| r.len() == 2).collect();
                line.clear();
            }
        } else if let Some((prefix, json)) = line.rsplit_once('\u{1e}')
            && let Ok(data) = serde_json::from_str::<serde_json::Value>(json)
        {
            let mut text = prefix.to_owned();
            if let Some(ver) = data["ready"]["version"].as_str() {
                text.push_str(&format!("Python {ver}"));
            } else if let Some(vars) = data["done"]["variables"].as_array() {
                *rows = vars
                    .iter()
                    .take(1000)
                    .map(|v| ["name", "type", "value"].map(|k| v[k].as_str().unwrap_or("").to_owned()).to_vec())
                    .collect();
                *busy = false;
            } else {
                continue;
            }
            *line = text;
        }
    }
}
impl Python {
    fn launch(&mut self, a: &App) {
        let Some(root) = &a.project else { return };
        self.rows.clear();
        self.grid = Grid::default();
        self.scroll = 0.;
        self.busy = false;
        self.rev = self.run.console.lock().revision;
        start(&self.run, self.tool, &python_for(root), root, a.notify());
    }
    fn send(&mut self, a: &mut App) {
        if !self.run.is_running() {
            self.launch(a)
        }
        let text = self.field.text.clone();
        if text.trim().is_empty() && !self.busy {
            return;
        }
        let request = if self.busy { text.clone() } else { serde_json::json!({"code":text}).to_string() };
        if request.len() > 65536 || self.busy && request.len() > 2048 {
            a.flash("Input too long");
            return;
        }
        if self.run.write_line(&request) {
            if !self.busy {
                self.run.echo(Stream::System, format!(">>> {text}"));
                self.history.push(text);
                if self.history.len() > 100 {
                    self.history.remove(0);
                }
                self.cursor = self.history.len();
            }
            self.busy = true;
            self.field.set("");
            self.scroll = 0.;
        } else {
            a.flash("Python input unavailable")
        }
    }
}
fn test_result(line: &str) -> Option<Vec<String>> {
    let line = line.split(" [").next()?.trim_end();
    let (node, status) = line.rsplit_once(' ')?;
    if !matches!(status, "PASSED" | "FAILED" | "SKIPPED" | "XFAIL" | "XPASS" | "ERROR") {
        return None;
    }
    let (file, name) = node.split_once("::")?;
    Some(vec![status.into(), name.into(), file.into()])
}
#[test]
fn test_status() {
    assert_eq!(
        test_result("tests/test_a.py::Group::test_a[1] PASSED   [ 50%]").unwrap(),
        ["PASSED", "Group::test_a[1]", "tests/test_a.py"]
    );
    assert!(test_result("1 passed").is_none());
}
impl Panel for Python {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        let mut v = vec![(
            1,
            icons::RERUN,
            match self.tool {
                Tool::PythonPackages => "Reload List of Packages",
                Tool::UnitTests => "Run pytest",
                _ => "Restart Console",
            },
        )];
        if self.tool == Tool::UnitTests && !self.rows.is_empty() {
            v.push((4, icons::EXTERNAL_TOOLS, "Copy test report as TSV"))
        }
        if self.run.is_running() {
            v.push((2, icons::STOP, "Stop"))
        }
        if self.tool != Tool::PythonPackages {
            v.push((3, icons::DELETE, "Clear"))
        }
        v
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            1 => self.launch(a),
            2 => self.run.stop(),
            4 if self.tool == Tool::UnitTests => {
                let mut report = String::from("Result\tTest\tFile\r\n");
                for row in &self.rows {
                    report.push_str(&row.join("\t"));
                    report.push_str("\r\n");
                }
                super::super::sys::clipboard_set(a.hwnd, &report);
                a.flash("Copied test report");
            }
            3 => {
                self.run.console.lock().lines.clear();
                self.rows.clear();
                self.grid.reset();
                self.scroll = 0.;
            }
            _ => {}
        }
    }
    fn opened(&mut self, a: &mut App) {
        if self.tool != Tool::UnitTests && !self.run.is_running() {
            self.launch(a)
        }
    }
    fn poll(&mut self, _: &mut App) {
        if self.tool == Tool::UnitTests {
            let c = self.run.console.lock();
            let n = c.revision.saturating_sub(self.rev) as usize;
            self.rev = c.revision;
            for (_, line) in &c.lines[c.lines.len().saturating_sub(n)..] {
                if self.rows.len() < 5000
                    && let Some(row) = test_result(line)
                {
                    self.rows.push(row)
                }
            }
        } else {
            collect(&self.run, self.tool, &mut self.rows, &mut self.busy, &mut self.rev)
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, mut b: R) {
        if a.project.is_none() {
            a.ui_empty(b, "Open a project", &[]);
            return;
        }
        let hit = |id| Hit::Panel(t, id);
        let focused = matches!(a.focus,Focus::Panel(tool) if tool==t);
        let console = t == Tool::PythonConsole;
        let packages = t == Tool::PythonPackages;
        if packages || console {
            let y = if console { b.b() - 34. } else { b.y + 4. };
            self.field.placeholder = if packages {
                "Search installed packages"
            } else if self.busy && self.run.is_running() {
                "Input for the running code"
            } else {
                ">>>"
            }
            .into();
            a.ui_field(&mut self.field, R::new(b.x + 6., y, b.w - 12., 28.), focused, hit(10));
            b.h = (b.h - 38.).max(0.);
            if packages {
                b.y += 38.;
            }
        }
        if packages && !self.rows.is_empty() {
            let q = self.field.text.to_lowercase();
            let filtered: Vec<_> =
                self.rows.iter().filter(|r| q.is_empty() || r[0].to_lowercase().contains(&q)).collect();
            a.ui_grid(
                b,
                &mut self.grid,
                &["Package".into(), "Version".into()],
                filtered.len(),
                &|i, j| Some(filtered[i][j].clone()),
                hit(11),
            );
            return;
        }
        if t == Tool::UnitTests && !self.rows.is_empty() && b.w > 490. {
            let w = (b.w * 0.46).min(640.);
            a.ui_grid(
                R::new(b.x, b.y, w, b.h),
                &mut self.grid,
                &["Result".into(), "Test".into(), "File".into()],
                self.rows.len(),
                &|i, j| self.rows.get(i)?.get(j).cloned(),
                hit(11),
            );
            b.x += w;
            b.w -= w;
        }
        if console && b.w > 560. {
            let w = (b.w * 0.34).min(520.);
            let side = R::new(b.r() - w, b.y, w, b.h);
            b.w -= w;
            if self.rows.is_empty() {
                a.ui_empty(side, "No variables", &[])
            } else {
                a.ui_grid(
                    side,
                    &mut self.grid,
                    &["Name".into(), "Type".into(), "Value".into()],
                    self.rows.len(),
                    &|i, j| Some(self.rows[i][j].clone()),
                    hit(11),
                );
            }
        }
        let c = self.run.console.lock();
        if t == Tool::UnitTests && c.lines.is_empty() {
            a.ui_empty(b, "Unit Tests", &[("Run pytest", hit(1))]);
            return;
        }
        let max = (c.lines.len() as f32 * 20. - b.h + 6.).max(0.);
        self.scroll = self.scroll.clamp(0., max);
        let off = max - self.scroll;
        a.gfx.clip(b);
        for (i, (s, line)) in c.lines.iter().enumerate().skip((off / 20.) as usize) {
            let y = b.y + 3. + 20. * i as f32 - off;
            if y >= b.b() {
                break;
            }
            let color = match s {
                Stream::Out => a.theme.fg_editor,
                Stream::Err => a.theme.danger,
                Stream::System => a.theme.fg_muted,
            };
            a.gfx.text(line, R::new(b.x + 8., y, b.w - 12., 20.), Font::Code, color, Align::Left);
        }
        a.gfx.unclip();
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        if id == 1 {
            self.launch(a)
        } else if id == 11 && self.tool == Tool::UnitTests {
            if let Some((i, j)) = self.grid.cell_at(a, self.rows.len(), x, y) {
                self.grid.sel_row = Some(i);
                self.grid.sel_col = Some(j);
                if n >= 2
                    && let Some(root) = &a.project
                {
                    // pytest prints paths relative to its rootdir (where pytest.ini or
                    // pyproject.toml lives), which may differ from the project folder.
                    let rel = &self.rows[i][2];
                    let rootdir = self.run.console.lock().lines.iter().find_map(|(_, l)| {
                        l.strip_prefix("rootdir: ").map(|v| std::path::PathBuf::from(v.split(',').next().unwrap_or(v).trim()))
                    });
                    let path = rootdir.map(|d| d.join(rel)).filter(|p| p.is_file()).unwrap_or_else(|| root.join(rel));
                    if path.is_file() {
                        a.open_file(&path)
                    } else {
                        a.flash(format!("Cannot find {rel}"));
                    }
                }
            }
        } else if id == 10 {
            let r = a.hit_rect(Hit::Panel(self.tool, id));
            self.field.click(a, r, x, y, false, n)
        }
    }
    fn wheel(&mut self, _: &mut App, x: f32, _: f32, l: f32) {
        if self.tool == Tool::PythonPackages
            || self.tool == Tool::UnitTests && x < self.grid.body.r()
            || self.tool == Tool::PythonConsole && !self.rows.is_empty() && x >= self.grid.body.x
        {
            self.grid.wheel(l, super::super::input::mods().shift)
        } else {
            self.scroll = (self.scroll - l * 20.).max(0.)
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == 10
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        if self.tool == Tool::UnitTests {
            return false;
        }
        if self.tool == Tool::PythonConsole {
            match VIRTUAL_KEY(vk) {
                VK_RETURN => {
                    self.send(a);
                    return true;
                }
                VK_UP | VK_DOWN => {
                    self.cursor = if VIRTUAL_KEY(vk) == VK_UP {
                        self.cursor.saturating_sub(1)
                    } else {
                        (self.cursor + 1).min(self.history.len())
                    };
                    self.field.set(self.history.get(self.cursor).cloned().unwrap_or_default());
                    return true;
                }
                _ => {}
            }
        }
        self.field.key(vk, m, a.hwnd)
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        self.tool != Tool::UnitTests && self.field.char(c)
    }
}

#[test]
#[ignore = "requires OSIRIS_TEST_PYTHON with pytest"]
fn python_console_packages_and_pytest() {
    let python = std::path::PathBuf::from(std::env::var_os("OSIRIS_TEST_PYTHON").unwrap());
    let root = std::env::temp_dir().join(format!("osiris-py-panel-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("test_sample.py"), "def test_osiris():\n    assert 2 + 2 == 4\n").unwrap();
    for t in [Tool::PythonConsole, Tool::PythonPackages, Tool::UnitTests] {
        let run = Runner::new();
        let mut rows = vec![];
        let mut rev = 0;
        let mut busy = true;
        start(&run, t, &python, &root, std::sync::Arc::new(|| {}));
        if t == Tool::PythonConsole {
            for code in ["value=40", "value+=2; value", "raise ValueError('recover')", "value+1"] {
                busy = true;
                assert!(run.write_line(&serde_json::json!({"code":code}).to_string()));
                for _ in 0..1000 {
                    collect(&run, t, &mut rows, &mut busy, &mut rev);
                    if !busy {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                if busy {
                    run.stop();
                    panic!("console timeout")
                }
            }
            run.stop();
        }
        for _ in 0..1000 {
            if !run.is_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!run.is_running());
        if t == Tool::PythonPackages {
            collect(&run, t, &mut rows, &mut busy, &mut rev);
        }
        let c = run.console.lock();
        match t {
            Tool::PythonConsole => {
                assert!(rows.iter().any(|r| r[0] == "value" && r[2] == "42"));
                assert!(c.lines.iter().any(|(_, s)| s == "43" || s == "Out[4]: 43"));
            }
            Tool::PythonPackages => assert!(rows.iter().any(|r| r[0] == "pytest")),
            _ => assert!(
                c.lines.iter().any(|(_, s)| s.contains("1 passed")),
                "{:?}",
                c.lines.iter().map(|l| &l.1).collect::<Vec<_>>()
            ),
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}
