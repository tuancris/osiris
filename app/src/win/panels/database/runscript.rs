//! Run SQL Script…: runs the statements of one or more files on a data source, database or schema,
//! one connection for each file, without opening them in the editor.

use super::dumprun::{self, Event, Line, Look, Request, Work, line};
use super::engine::{self, Engine, Inbox};
use super::output::Msg;
use super::sqltext::{duration, rows_label};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::panel::Dialog;
use crate::win::sys;
use crate::win::ui::TextField;
use ide_core::error::ErrorKind;
use ide_core::CancellationToken;
use ide_db::{ConsoleId, DbDriver, DbManager, split};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Script {
    pub files: Vec<PathBuf>,
    pub driver: DbDriver,
    pub schema: Option<String>,
    pub stop_on_error: bool,
}

#[derive(Default)]
pub struct Outcome {
    pub ran: usize,
    pub failed: usize,
    pub stopped: bool,
    /// Names in the tree may be others now.
    pub changed: bool,
    /// Why a file could not run at all.
    pub error: Option<String>,
    pub first_error: String,
    /// The first failing statement: its file and line, from 0.
    pub failed_at: Option<(PathBuf, usize)>,
}

/// The file as text: UTF-8, or UTF-16 with a byte order mark (as SQL Server's tools write it).
fn decode(bytes: Vec<u8>) -> Result<String, String> {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16(&bytes[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>()).map_err(|e| e.to_string());
    match bytes.as_slice() {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, ..] => String::from_utf8(bytes[3..].to_vec()).map_err(|_| "it is not UTF-8 text".into()),
        _ => String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".into()),
    }
}

/// The statements with the line each starts on, from 0.
fn parse(path: &Path, driver: DbDriver) -> Result<Vec<(usize, String)>, String> {
    let text = std::fs::read(path).map_err(|e| e.to_string()).and_then(decode).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if driver == DbDriver::Postgres
        && let Some(n) = text.lines().position(|l| l.starts_with("COPY ") && l.trim_end().to_lowercase().ends_with("from stdin;"))
    {
        return Err(format!("{}:{}: the rows after COPY … FROM stdin are read by psql only. Use Restore with 'pg_restore'/'psql'… for this file.", path.display(), n + 1));
    }
    let mut at = 0u32;
    let breaks: Vec<u32> = text
        .chars()
        .filter_map(|c| {
            at += c.len_utf16() as u32;
            (c == '\n').then_some(at)
        })
        .collect();
    Ok(split::split(&text, driver).into_iter().map(|s| (breaks.partition_point(|b| *b <= s.from), s.text)).collect())
}

fn one_line(sql: &str) -> String {
    let mut words = String::new();
    let code = sql.lines().skip_while(|l| l.trim().is_empty() || l.trim_start().starts_with("--"));
    for w in code.flat_map(str::split_whitespace) {
        if words.chars().count() > 160 {
            words.push('…');
            break;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(w);
    }
    if words.chars().count() > 200 { words.chars().take(200).chain(['…']).collect() } else { words }
}

fn changes_schema(sql: &str) -> bool {
    // A comment before the statement, or a block, may hide what it does.
    let first = sql.trim_start().split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default().to_lowercase();
    !matches!(first.as_str(), "select" | "insert" | "update" | "delete" | "set" | "show" | "explain" | "begin" | "commit" | "rollback" | "with" | "values" | "use" | "analyze" | "vacuum")
}

/// Collects lines and sends them ten times a second, however many statements run in that time.
struct Report {
    engine: &'static Engine,
    id: u32,
    lines: Vec<Line>,
    sent: Instant,
    done: usize,
    all: usize,
}

impl Report {
    fn add(&mut self, l: Line) {
        self.lines.push(l);
    }
    fn flush(&mut self, now: bool) {
        if !now && self.sent.elapsed() < Duration::from_millis(100) {
            return;
        }
        self.sent = Instant::now();
        if !self.lines.is_empty() {
            self.engine.post(Inbox::Output, Msg::Tool(Event::Lines(self.id, std::mem::take(&mut self.lines))));
        }
        self.engine.post(Inbox::Output, Msg::Tool(Event::Progress(self.id, self.done, self.all)));
    }
}

pub async fn run(engine: &'static Engine, db: &DbManager, id: u32, target: &str, script: Script, cancel: &CancellationToken) -> Outcome {
    static RUNS: AtomicU64 = AtomicU64::new(0);
    let mut out = Outcome::default();
    let mut files = Vec::new();
    for path in &script.files {
        let (p, driver) = (path.clone(), script.driver);
        match tokio::task::spawn_blocking(move || parse(&p, driver)).await.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(v) => files.push((path, v)),
            // Nothing runs when a file cannot be read.
            Err(e) => return Outcome { error: Some(e), ..out },
        }
    }
    let mut report = Report { engine, id, lines: vec![], sent: Instant::now(), done: 0, all: files.iter().map(|f| f.1.len()).sum() };
    report.flush(true);
    if report.all == 0 {
        out.error = Some("The script has no statements.".into());
        return out;
    }
    'files: for (path, statements) in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        report.add(line(format!("{}: {} statements", path.display(), statements.len()), Look::Muted));
        let session = format!("\0script {}", RUNS.fetch_add(1, Ordering::Relaxed));
        let console = ConsoleId::script("osiris", &session);
        let mut stop = false;
        for (at, sql) in statements {
            report.flush(false);
            let mut job = Box::pin(db.execute_in_console(target, &sql, 0, 1000, cancel, script.schema.as_deref(), Some(console)));
            // A slow statement does not hold back what the ones before it said.
            let r = tokio::select! {
                r = &mut job => r,
                _ = tokio::time::sleep(Duration::from_millis(150)) => {
                    report.flush(true);
                    job.await
                }
            };
            report.done += 1;
            let place = format!("{name}:{}", at + 1);
            match r {
                Ok(r) => {
                    out.ran += 1;
                    out.changed |= changes_schema(&sql);
                    let took = duration(r.elapsed_ms);
                    let what = match r.affected {
                        _ if !r.columns.is_empty() => format!("{}{} retrieved in {took}", if r.has_more { "more than " } else { "" }, rows_label(r.rows.len())),
                        Some(n) => format!("{} affected in {took}", rows_label(n as usize)),
                        None => format!("completed in {took}"),
                    };
                    report.add(line(format!("{place}> {}  — {what}", one_line(&sql)), Look::Plain));
                }
                Err(e) if e.kind == ErrorKind::Cancelled || cancel.is_cancelled() => {
                    report.add(line(format!("{place}> {}  — stopped", one_line(&sql)), Look::Muted));
                    (out.stopped, stop) = (true, true);
                }
                Err(e) => {
                    let e = engine::msg(e);
                    out.failed += 1;
                    if out.failed_at.is_none() {
                        out.failed_at = Some((path.clone(), at));
                        out.first_error = format!("{place}: {e}");
                    }
                    report.add(line(format!("{place}> failed: {e}"), Look::Error));
                    for l in sql.lines().take(12) {
                        report.add(line(format!("    {}", l.chars().take(400).collect::<String>()), Look::Error));
                    }
                    stop = script.stop_on_error;
                }
            }
            if stop || cancel.is_cancelled() {
                out.stopped |= cancel.is_cancelled();
                break;
            }
        }
        // What the script set, locked or began ends with it.
        let _ = db.release_target_console(console, Some(target)).await;
        if stop || out.stopped {
            break 'files;
        }
    }
    report.flush(true);
    out
}

const FILES: u32 = 1;
const ADD: u32 = 2;
const STOP: u32 = 3;
const RUN: u32 = 4;
const CANCEL: u32 = 5;

pub struct ScriptDialog {
    target: String,
    label: String,
    driver: DbDriver,
    schema: Option<String>,
    files: TextField,
    files_r: R,
    stop_on_error: bool,
    error: String,
    done: bool,
}

/// Asks for the file, then shows what will run where.
pub fn open(a: &mut App, target: String, label: String, driver: DbDriver, schema: Option<String>) {
    let mut d = ScriptDialog { target, label, driver, schema, files: TextField::default().multiline(), files_r: R::default(), stop_on_error: true, error: String::new(), done: false };
    if !cfg!(test) {
        match sys::pick_titled(a.hwnd, false, "Run SQL Script") {
            Some(p) => d.files.set(p.to_string_lossy()),
            None => return,
        }
    }
    a.open_dialog(Box::new(d));
}

impl ScriptDialog {
    /// The dialog of a run, to change and run it again.
    pub fn again(r: &Request, s: Script) -> Self {
        let files: Vec<String> = s.files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
        Self {
            target: r.target.clone(),
            label: r.label.clone(),
            driver: s.driver,
            schema: s.schema,
            files: TextField::new(files.join("\n")).multiline(),
            files_r: R::default(),
            stop_on_error: s.stop_on_error,
            error: String::new(),
            done: false,
        }
    }
    fn paths(&self) -> Vec<PathBuf> {
        self.files.text.lines().map(|l| l.trim().trim_matches('"')).filter(|l| !l.is_empty()).map(PathBuf::from).collect()
    }
    fn run(&mut self, a: &mut App) {
        let files = self.paths();
        if let Some(bad) = files.iter().find(|f| !f.is_file()) {
            self.error = format!("{} does not exist", bad.display());
            return;
        }
        if files.is_empty() {
            return;
        }
        let from = match files.as_slice() {
            [one] => one.to_string_lossy().into_owned(),
            v => format!("{} files", v.len()),
        };
        let program = if files.len() == 1 { super::dump::short(&from) } else { from.clone() };
        let to = match &self.schema {
            Some(s) => format!("{}, schema {s}", self.label),
            None => self.label.clone(),
        };
        let work = Work::Script(Script { files, driver: self.driver, schema: self.schema.clone(), stop_on_error: self.stop_on_error });
        dumprun::start(a, Request { target: self.target.clone(), label: self.label.clone(), program, from, to, work });
        self.done = true;
    }
}

impl Dialog for ScriptDialog {
    fn title(&self) -> String {
        "Run SQL Script".into()
    }
    fn size(&self) -> (f32, f32) {
        (620.0, 340.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let (x, w) = (b.x + 16.0, b.w - 32.0);
        let schema = self.schema.as_ref().map(|s| format!(", schema {s}")).unwrap_or_default();
        a.gfx.text(&format!("Run on: {}{schema}", self.label), R::new(x, b.y, w, 24.0), Font::Ui13, t.fg_strong, Align::Left);
        a.gfx.text("SQL files, one in each line:", R::new(x, b.y + 30.0, w, 24.0), Font::Ui13, t.fg_strong, Align::Left);
        let bw = a.button_w("Add File…");
        self.files_r = R::new(x, b.y + 58.0, w, (b.h - 58.0 - 118.0).max(48.0));
        a.ui_field(&mut self.files, self.files_r, true, Hit::Dialog(FILES));
        let y = self.files_r.b() + 8.0;
        a.ui_button(R::new(x + w - bw, y, bw, 28.0), "Add File…", false, true, Hit::Dialog(ADD));
        a.ui_checkbox(x, y + 2.0, "Stop on the first error", self.stop_on_error, Hit::Dialog(STOP));
        a.gfx.text(&self.error, R::new(x, y + 32.0, w, 20.0), Font::Ui12, t.danger, Align::Left);
        let mut right = b.r() - 16.0;
        let ready = !self.files.text.trim().is_empty();
        for (text, id, primary) in [("Cancel", CANCEL, false), ("Run", RUN, true)] {
            let w = a.button_w(text);
            right -= w;
            a.ui_button(R::new(right, b.b() - 40.0, w, 28.0), text, primary, !primary || ready, Hit::Dialog(id));
            right -= 10.0;
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            FILES => self.files.click(a, self.files_r, x, y, crate::win::input::mods().shift, clicks),
            ADD => {
                if let Some(p) = sys::pick_titled(a.hwnd, false, "Run SQL Script") {
                    let text = self.files.text.trim_end().to_owned();
                    self.files.set(format!("{text}{}{}", if text.is_empty() { "" } else { "\n" }, p.display()));
                    self.error.clear();
                }
            }
            STOP => self.stop_on_error = !self.stop_on_error,
            RUN => self.run(a),
            CANCEL => self.done = true,
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        if a.pressed == Some(Hit::Dialog(FILES)) {
            self.files.click(a, self.files_r, x, y, true, 1);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        // Ctrl+Enter runs; Enter starts another line.
        if vk == 0x0d && m.ctrl {
            self.run(a);
            return true;
        }
        self.error.clear();
        self.files.key(vk, m, a.hwnd)
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        self.error.clear();
        self.files.char(ch)
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.files.wheel(lines, self.files_r.h);
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FILES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_read_as_text_with_the_lines_of_their_statements() {
        let dir = std::env::temp_dir().join(format!("osiris-script-{}", crate::model::runconfig::fresh_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.sql");
        std::fs::write(&p, "-- Đơn hàng 𝄞\r\nSELECT 1;\r\n\r\nSELECT\r\n 'ế;';").unwrap();
        assert_eq!(parse(&p, DbDriver::Postgres).unwrap().iter().map(|s| s.0).collect::<Vec<_>>().last(), Some(&3));
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("SELECT 'ế'".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        std::fs::write(&p, wide).unwrap();
        assert_eq!(parse(&p, DbDriver::SqlServer).unwrap(), [(0, "SELECT 'ế'".to_owned())]);
        std::fs::write(&p, b"SELECT '\xe9'").unwrap();
        assert!(parse(&p, DbDriver::Sqlite).unwrap_err().contains("not UTF-8"));
        std::fs::write(&p, "SET x = 1;\nCOPY public.t (a) FROM stdin;\n1\n\\.\n").unwrap();
        assert!(parse(&p, DbDriver::Postgres).unwrap_err().contains(":2: "));
        assert_eq!(one_line("-- first\nSELECT\n  1"), "SELECT 1");
        assert!(changes_schema("CREATE TABLE t (a int)") && !changes_schema(" select 1"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
