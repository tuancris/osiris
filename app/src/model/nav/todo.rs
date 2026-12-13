//! TODO tool window scanning: IDEA's default patterns `\btodo\b.*` and
//! `\bfixme\b.*` (case-insensitive), kept only inside comments.

use super::super::run::Notify;
use super::search::{read_text, rel_path, walk};
use regex::{Regex, RegexBuilder};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};

pub const KEYWORDS: [&str; 2] = ["TODO", "FIXME"];
const MAX_ITEMS: usize = 10_000;

#[derive(Clone, Debug, PartialEq)]
pub struct TodoItem {
    pub line: usize,
    /// Char column of the keyword.
    pub col: usize,
    /// The comment from the keyword to the end of the line.
    pub text: String,
    /// Index into [`KEYWORDS`].
    pub keyword: usize,
}

#[derive(Clone, Debug)]
pub struct TodoFile {
    pub path: PathBuf,
    pub rel: String,
    pub items: Vec<TodoItem>,
}

fn pattern() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| RegexBuilder::new(r"\b(todo|fixme)\b").case_insensitive(true).build().expect("todo pattern"))
}

/// Where a comment starts on a line (a cheap, language-agnostic check).
fn comment_start(line: &str) -> Option<usize> {
    let t = line.trim_start();
    let indent = line.len() - t.len();
    if t.starts_with('*')
        || t.starts_with("--")
        || t.starts_with(';')
        || t.starts_with('%')
        || t.starts_with("\"\"\"")
        || t.starts_with("'''")
        || t.starts_with("rem ")
        || t.starts_with("REM ")
    {
        return Some(indent);
    }
    let mut best: Option<usize> = None;
    for tok in ["//", "/*", "#", "<!--", "{-", "(*"] {
        if let Some(i) = line.find(tok) {
            // `#` inside a word (C# / colour literals) is not a comment.
            if tok == "#" && i > 0 && line.as_bytes()[i - 1].is_ascii_alphanumeric() {
                continue;
            }
            best = Some(best.map_or(i, |b| b.min(i)));
        }
    }
    best
}

/// TODO items of a file's text.
pub fn scan_text(text: &str) -> Vec<TodoItem> {
    let re = pattern();
    let mut out = Vec::new();
    if !re.is_match(text) {
        return out;
    }
    for (n, raw) in text.lines().enumerate() {
        let Some(m) = re.find(raw) else { continue };
        let Some(c) = comment_start(raw) else { continue };
        if c > m.start() {
            continue;
        }
        let kw = if m.as_str().eq_ignore_ascii_case("todo") { 0 } else { 1 };
        let mut t = raw[m.start()..].trim_end();
        for close in ["*/", "-->", "-}", "*)"] {
            t = t.strip_suffix(close).unwrap_or(t).trim_end();
        }
        out.push(TodoItem { line: n, col: raw[..m.start()].chars().count(), text: t.to_owned(), keyword: kw });
    }
    out
}

pub enum Msg {
    File(TodoFile),
    Done,
}

/// A project scan on a background thread.
pub struct Scan {
    pub files: Vec<TodoFile>,
    pub done: bool,
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
}

impl Scan {
    pub fn start(root: &Path, notify: Notify) -> Self {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        let root = root.to_path_buf();
        let _ = std::thread::Builder::new().name("todo-scan".into()).spawn(move || {
            let count = std::sync::atomic::AtomicUsize::new(0);
            let tx2 = parking_lot::Mutex::new(tx.clone());
            walk(&root, &root, &c, &|path: &Path, rel: &str| {
                if count.load(Ordering::Relaxed) >= MAX_ITEMS
                    || std::fs::metadata(path).map(|m| m.len() > 2_500 * 1024).unwrap_or(true)
                {
                    return;
                }
                let Some(text) = read_text(path) else { return };
                let items = scan_text(&text);
                if !items.is_empty() {
                    count.fetch_add(items.len(), Ordering::Relaxed);
                    let _ =
                        tx2.lock().send(Msg::File(TodoFile { path: path.to_path_buf(), rel: rel.to_owned(), items }));
                }
            });
            let _ = tx.send(Msg::Done);
            notify();
        });
        Self { files: Vec::new(), done: false, rx, cancel }
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(m) = self.rx.try_recv() {
            changed = true;
            match m {
                Msg::File(f) => {
                    let i = self.files.partition_point(|x| x.rel < f.rel);
                    self.files.insert(i, f);
                }
                Msg::Done => self.done = true,
            }
        }
        changed
    }

    /// Re-scans one file (after a save) without walking the project.
    pub fn update_file(&mut self, root: &Path, path: &Path, text: &str) {
        let items = scan_text(text);
        let rel = rel_path(root, path);
        self.files.retain(|f| f.path != path);
        if !items.is_empty() {
            let i = self.files.partition_point(|x| x.rel < rel);
            self.files.insert(i, TodoFile { path: path.to_path_buf(), rel, items });
        }
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_todos_in_comments_only() {
        let text = "x = 1  # TODO: fix this\n// fixme later\ntodo_list = []\n/* TODO block */\nprint('TODO')\n  * FIXME: star\n";
        let items = scan_text(text);
        let got: Vec<(usize, &str, usize)> = items.iter().map(|i| (i.line, i.text.as_str(), i.keyword)).collect();
        assert_eq!(
            got,
            vec![(0, "TODO: fix this", 0), (1, "fixme later", 1), (3, "TODO block", 0), (5, "FIXME: star", 1)]
        );
        assert_eq!(items[0].col, 9);
    }
}
