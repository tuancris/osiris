//! What the dialogs that change the database share: something read from the server, statements
//! that run while the dialog stays open, and the preview of their SQL.

use super::engine::{self, engine};
use super::explorer::{self, Job};
use crate::model::highlight::{Highlights, languages};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use ide_core::IdeResult;
use ide_db::DbManager;
use parking_lot::Mutex;
use std::future::Future;
use std::path::Path;
use std::sync::Arc;

type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

/// A value read in the background. A newer `start` makes the answer to an older one unheard.
pub struct Fetch<T> {
    slot: Option<Slot<T>>,
    pub value: Option<Result<T, String>>,
}
impl<T> Default for Fetch<T> {
    fn default() -> Self {
        Self { slot: None, value: None }
    }
}
impl<T: Send + 'static> Fetch<T> {
    pub fn start<F: Future<Output = IdeResult<T>> + Send + 'static>(&mut self, a: &App, f: impl FnOnce(Arc<DbManager>) -> F) {
        let e = engine(a.notify());
        let slot: Slot<T> = Arc::default();
        let (to, job) = (slot.clone(), f(e.db(a.project.as_deref())));
        (self.slot, self.value) = (Some(slot), None);
        e.spawn(async move {
            let r = job.await.map_err(engine::msg);
            *to.lock() = Some(r);
            e.wake();
        });
    }
    /// Takes the answer; whether it has just come.
    pub fn poll(&mut self) -> bool {
        let Some(v) = self.slot.as_ref().and_then(|s| s.lock().take()) else { return false };
        (self.slot, self.value) = (None, Some(v));
        true
    }
    pub fn loading(&self) -> bool {
        self.slot.is_some()
    }
    pub fn ok(&self) -> Option<&T> {
        self.value.as_ref()?.as_ref().ok()
    }
    pub fn error(&self) -> Option<&str> {
        self.value.as_ref()?.as_ref().err().map(String::as_str)
    }
}

/// Runs the statements of a dialog. The tree reads the changed target again; an error is the
/// dialog's to show, or a notification when it was closed meanwhile.
#[derive(Default)]
pub struct Runner {
    slot: Option<Slot<()>>,
    error: String,
}
impl Runner {
    pub fn start(&mut self, a: &App, target: &str, title: &str, f: impl FnOnce(Arc<DbManager>) -> Job) {
        if self.busy() {
            return;
        }
        let e = engine(a.notify());
        let slot: Slot<()> = Arc::default();
        let (to, job) = (Arc::downgrade(&slot), f(e.db(a.project.as_deref())));
        let (target, title) = (target.to_owned(), title.to_owned());
        self.slot = Some(slot);
        self.error.clear();
        e.spawn(async move {
            let r = job.await.map_err(engine::msg);
            match to.upgrade() {
                Some(s) => {
                    // The tree reads again after a failure too: engines without transactions
                    // may have run some of the statements.
                    *s.lock() = Some(r);
                    explorer::ran(e, target, title, Ok(()));
                }
                None => explorer::ran(e, target, title, r),
            }
        });
    }
    /// Runs `statements` on data source or database `target`.
    pub fn execute(&mut self, a: &App, target: &str, title: &str, statements: Vec<String>) {
        let t = target.to_owned();
        self.start(a, target, title, move |db| Box::pin(async move { db.execute_all(&t, &statements).await }));
    }
    pub fn busy(&self) -> bool {
        self.slot.is_some()
    }
    /// Whether the statements have just run without an error.
    pub fn poll(&mut self) -> bool {
        let Some(r) = self.slot.as_ref().and_then(|s| s.lock().take()) else { return false };
        self.slot = None;
        match r {
            Ok(()) => return true,
            Err(e) => self.error = e,
        }
        false
    }
    /// The statements changed: the error was about the former ones.
    pub fn clear(&mut self) {
        self.error.clear()
    }
    pub fn error(&self) -> &str {
        &self.error
    }
    /// Paints the error at the bottom of `r`; the height it took.
    pub fn paint(&self, a: &App, r: R) -> f32 {
        if self.error.is_empty() {
            return 0.0;
        }
        let rows = crate::win::ui::wrap_rows(&self.error, r.w, &|s| a.gfx.measure(s, Font::Ui13));
        let n = rows.len().min(5);
        let h = n as f32 * 20.0;
        for (i, (from, to)) in rows.iter().take(n).enumerate() {
            a.gfx.text(&self.error[*from..*to], R::new(r.x, r.b() - h + i as f32 * 20.0, r.w, 20.0), Font::Ui13, a.theme.danger, Align::Left);
        }
        h + 8.0
    }
}

const LINE: f32 = 18.0;
/// Start, end and colour of a piece of a line.
type Spans = Vec<(usize, usize, usize)>;

/// Read-only SQL in the editor's colours; long lines wrap.
#[derive(Default)]
pub struct Preview {
    sql: String,
    /// Each line with its spans in bytes.
    lines: Vec<(String, Spans)>,
    /// The lines as they wrap at `width`, in UTF-16 units.
    rows: Vec<(Vec<u16>, Spans)>,
    width: f32,
    scroll: f32,
}
impl Preview {
    pub fn sql(&self) -> &str {
        &self.sql
    }
    pub fn set(&mut self, sql: String) {
        if sql == self.sql && !self.lines.is_empty() {
            return;
        }
        let lang = languages().detect(Path::new("x.sql"), None);
        let marks = Highlights::compute(&lang, &ropey::Rope::from_str(&sql), 0).lines;
        self.lines = sql
            .split('\n')
            .enumerate()
            .map(|(i, l)| {
                let at: Vec<usize> = l.char_indices().map(|c| c.0).chain([l.len()]).collect();
                let byte = |c: u32| at[(c as usize).min(at.len() - 1)];
                (l.to_owned(), marks.get(i).map(|m| m.iter().map(|s| (byte(s.start), byte(s.end), s.kind as usize)).collect()).unwrap_or_default())
            })
            .collect();
        (self.sql, self.width) = (sql, 0.0);
    }
    fn wrap(&mut self, a: &App, width: f32) {
        if self.width == width {
            return;
        }
        self.width = width;
        self.rows.clear();
        for (line, spans) in &self.lines {
            for (from, to) in crate::win::ui::wrap_rows(line, width, &|s| a.gfx.measure(s, Font::Code12)) {
                let unit = |b: usize| line[from..b.clamp(from, to)].encode_utf16().count();
                let part = spans.iter().filter(|s| s.0 < to && s.1 > from).map(|s| (unit(s.0), unit(s.1), s.2)).collect();
                self.rows.push((line[from..to].encode_utf16().collect(), part));
            }
        }
    }
    pub fn wheel(&mut self, lines: f32) {
        self.scroll += lines * LINE;
    }
    pub fn paint(&mut self, a: &mut App, r: R, hit: Hit) {
        let t = a.theme;
        a.gfx.fill_round(r, 4.0, t.input_bg);
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        a.push_hit(r, hit);
        let inner = r.inset(8.0, 6.0);
        // Room for the scroll bar.
        self.wrap(a, inner.w - 6.0);
        let total = self.rows.len() as f32 * LINE;
        self.scroll = self.scroll.clamp(0.0, (total - inner.h).max(0.0));
        a.gfx.clip(inner);
        let first = (self.scroll / LINE) as usize;
        for (i, (text, spans)) in self.rows.iter().enumerate().skip(first).take((inner.h / LINE) as usize + 2) {
            let Some(l) = a.gfx.layout(text, Font::Code12, LINE) else { continue };
            for &(from, to, kind) in spans {
                a.gfx.color_range(&l, from as u32, (to - from) as u32, t.syn[kind]);
            }
            a.gfx.draw_layout(&l, inner.x, inner.y + i as f32 * LINE - self.scroll, t.fg_editor);
        }
        a.gfx.unclip();
        a.ui_vscroll(R::new(r.x, inner.y, r.w, inner.h), total, self.scroll, None);
    }
}
