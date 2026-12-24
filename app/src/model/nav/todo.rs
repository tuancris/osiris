//! TODO tool window scanning: the words of Settings › Editor › TODO, in comments.

use super::super::run::Notify;
use super::search::{Query, each_file, read_text, rel_path};
use regex::{Regex, RegexBuilder};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const MAX_ITEMS: usize = 10_000;

/// A word that marks a TODO comment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub word: String,
    /// Index into the colours of the settings page.
    pub color: u8,
    pub on: bool,
}
/// A named choice of patterns for the tool window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub name: String,
    pub words: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub patterns: Vec<Pattern>,
    pub filters: Vec<Filter>,
    pub case: bool,
    pub comments: bool,
}
impl Default for Settings {
    fn default() -> Self {
        let p = |w: &str, color| Pattern { word: w.into(), color, on: true };
        Self { patterns: vec![p("TODO", 0), p("FIXME", 1), p("HACK", 2), p("XXX", 2)], filters: Vec::new(), case: true, comments: true }
    }
}
const KEY: &str = "todo.settings";
impl Settings {
    pub fn load() -> Self {
        crate::state::get(KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string(self) {
            crate::state::set(KEY, &s);
        }
    }
    /// `None` without a pattern to look for.
    pub fn matcher(&self) -> Option<Matcher> {
        let words: Vec<(usize, String)> = self.patterns.iter().enumerate().filter(|(_, p)| p.on && !p.word.trim().is_empty()).map(|(i, p)| (i, p.word.trim().to_owned())).collect();
        let edge = |c: Option<char>| if c.is_some_and(|c| c.is_alphanumeric() || c == '_') { r"\b" } else { "" };
        let list: Vec<String> = words.iter().map(|(_, w)| format!("{}{}{}", edge(w.chars().next()), regex::escape(w), edge(w.chars().last()))).collect();
        if list.is_empty() {
            return None;
        }
        let re = RegexBuilder::new(&list.join("|")).case_insensitive(!self.case).build().ok()?;
        Some(Matcher { re, words, comments: self.comments })
    }
}
#[derive(Clone)]
pub struct Matcher {
    re: Regex,
    words: Vec<(usize, String)>,
    comments: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TodoItem {
    pub line: usize,
    /// Char column of the keyword.
    pub col: usize,
    /// The comment from the keyword to the end of the line.
    pub text: String,
    /// Index into [`Settings::patterns`].
    pub keyword: usize,
}

#[derive(Clone, Debug)]
pub struct TodoFile {
    pub path: PathBuf,
    pub rel: String,
    pub items: Vec<TodoItem>,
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
pub fn scan_text(text: &str, with: &Matcher) -> Vec<TodoItem> {
    let re = &with.re;
    let mut out = Vec::new();
    if !re.is_match(text) {
        return out;
    }
    for (n, raw) in text.lines().enumerate() {
        let Some(m) = re.find(raw) else { continue };
        if with.comments && comment_start(raw).is_none_or(|c| c > m.start()) {
            continue;
        }
        let found = m.as_str();
        let kw = with.words.iter().find(|w| w.1 == found).or_else(|| with.words.iter().find(|w| w.1.to_lowercase() == found.to_lowercase())).map_or(0, |w| w.0);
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
    pub fn start(root: &Path, excluded: Vec<PathBuf>, with: Matcher, notify: Notify) -> Self {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        let root = root.to_path_buf();
        let _ = std::thread::Builder::new().name("todo-scan".into()).spawn(move || {
            let count = std::sync::atomic::AtomicUsize::new(0);
            let tx2 = parking_lot::Mutex::new(tx.clone());
            each_file(&root, &Query { excluded, ..Default::default() }, &c, &|path: &Path, rel: &str| {
                if count.load(Ordering::Relaxed) >= MAX_ITEMS
                    || std::fs::metadata(path).map(|m| m.len() > 2_500 * 1024).unwrap_or(true)
                {
                    return;
                }
                let Some(text) = read_text(path) else { return };
                let items = scan_text(&text, &with);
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

    /// Keeps what was found so far.
    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.done = true;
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
    pub fn update_file(&mut self, root: &Path, path: &Path, text: &str, with: &Matcher) {
        let items = scan_text(text, with);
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
        let loose = Settings { case: false, ..Default::default() }.matcher().unwrap();
        let items = scan_text(text, &loose);
        let got: Vec<(usize, &str, usize)> = items.iter().map(|i| (i.line, i.text.as_str(), i.keyword)).collect();
        assert_eq!(
            got,
            vec![(0, "TODO: fix this", 0), (1, "fixme later", 1), (3, "TODO block", 0), (5, "FIXME: star", 1)]
        );
        assert_eq!(items[0].col, 9);
    }

    #[test]
    fn settings_choose_the_words() {
        let mut s = Settings::default();
        let text = "# todo lower\n# HACK: one\nx = 'NOTE here'\n# @fix this\n";
        let lines = |s: &Settings| scan_text(text, &s.matcher().unwrap()).iter().map(|i| (i.line, i.keyword)).collect::<Vec<_>>();
        assert_eq!(lines(&s), [(1, 2)]);
        s.patterns.push(Pattern { word: "NOTE".into(), color: 3, on: true });
        s.patterns.push(Pattern { word: "@fix".into(), color: 3, on: true });
        s.comments = false;
        s.case = false;
        assert_eq!(lines(&s), [(0, 0), (1, 2), (2, 4), (3, 5)]);
        s.patterns.iter_mut().for_each(|p| p.on = false);
        assert!(s.matcher().is_none());
        assert_eq!(serde_json::from_str::<Settings>("{}").unwrap(), Settings::default());
    }
}
