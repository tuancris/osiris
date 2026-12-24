//! Find / Replace in Files: a parallel walk of the project that honours
//! `.gitignore` / `.ignore` (the `ignore` crate), matching each file with one
//! compiled `regex` (literal queries are escaped). Results stream to the UI
//! file by file over a channel; dropping or restarting a [`Session`] cancels it.

use super::super::run::Notify;
use regex::{Regex, RegexBuilder};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// Stop after this many matches (IDEA's Find in Files limit).
pub const MAX_MATCHES: usize = 10_000;
/// Displayed line text is cut to about this many chars around the first match.
const MAX_LINE_CHARS: usize = 240;
/// Files larger than this are not searched (IDEA: 20 MB content-load limit).
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub pattern: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// IDEA's file mask: `*.py, *.rs, !*test*` (empty = all files).
    pub mask: String,
    /// Search only under this folder (Directory scope).
    pub dir: Option<PathBuf>,
    pub excluded: Vec<PathBuf>,
    /// Search only these files (Open Files / Recently Viewed scopes).
    pub files: Option<Vec<PathBuf>>,
    /// 0 all, 1 production only, 2 tests only.
    pub tests: u8,
    /// 0 anywhere, 1 in comments, 2 in string literals, 3 except comments, 4 except string
    /// literals, 5 except comments and string literals.
    pub context: u8,
}

impl Query {
    pub fn literal(p: &str) -> Self {
        Self { pattern: p.into(), ..Default::default() }
    }

    /// The compiled matcher, or the regex error to show under the field.
    pub fn compile(&self) -> Result<Regex, String> {
        let body = if self.regex { self.pattern.clone() } else { regex::escape(&self.pattern).replace('\n', "\\r?\\n") };
        let body = if self.whole_word { format!(r"\b(?:{body})\b") } else { body };
        RegexBuilder::new(&body).case_insensitive(!self.case_sensitive).multi_line(true).build().map_err(|e| match e {
            regex::Error::Syntax(s) => {
                s.lines().last().unwrap_or("Invalid regular expression").trim().trim_start_matches("error: ").to_owned()
            }
            e => e.to_string(),
        })
    }
}

/// One line with matches. Ranges are byte offsets into `text`.
#[derive(Clone, Debug, PartialEq)]
pub struct LineHit {
    /// 0-based line.
    pub line: usize,
    /// Char column of the first match in the real line (for navigation).
    pub col: usize,
    /// Character length of the first match before preview clipping.
    pub match_len: usize,
    pub text: String,
    pub ranges: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct FileHit {
    pub path: PathBuf,
    /// `/`-separated path relative to the project.
    pub rel: String,
    pub lines: Vec<LineHit>,
}

impl FileHit {
    pub fn count(&self) -> usize {
        self.lines.iter().map(|l| l.ranges.len()).sum()
    }
    pub fn name(&self) -> &str {
        self.rel.rsplit('/').next().unwrap_or(&self.rel)
    }
    /// The folder part of `rel` ("" at the root).
    pub fn dir(&self) -> &str {
        self.rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
    }
}

// ------------------------------------------------------------------ masks

fn wildcard(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi].eq_ignore_ascii_case(&s[si])) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// IDEA's file mask: comma-separated wildcards on the file name (or on the
/// relative path when the wildcard has a `/`); `!mask` excludes.
pub fn mask_matches(mask: &str, rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let mut any_include = false;
    let mut included = false;
    for m in mask.split([',', ';']).map(str::trim).filter(|m| !m.is_empty()) {
        let (neg, m) = match m.strip_prefix('!') {
            Some(r) => (true, r.trim()),
            None => (false, m),
        };
        let target = if m.contains('/') { rel } else { name };
        let hit = wildcard(m.as_bytes(), target.as_bytes());
        if neg {
            if hit {
                return false;
            }
        } else {
            any_include = true;
            included |= hit;
        }
    }
    !any_include || included
}

/// A test file or a file under a test folder (IDEA's "Project Test Files").
pub fn is_test_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.split('/').rev().skip(1).any(|d| matches!(d, "test" | "tests" | "__tests__" | "spec" | "testing"))
        || name.starts_with("test_")
        || name.contains("_test.")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.contains("tests.")
}

// ------------------------------------------------------------------ matching

/// Matches of `re` in `text`, grouped by line (at most `budget` matches).
pub fn search_text(text: &str, re: &Regex, budget: usize) -> Vec<LineHit> {
    search_filtered(text, re, budget, &|_, _| true)
}

/// Whether the token at (line, char column) of a file belongs to a search context.
pub struct Context {
    lines: Vec<Vec<crate::model::highlight::Span>>,
    kind: u8,
}

impl Context {
    pub fn new(path: &Path, text: &str, kind: u8) -> Self {
        let langs = crate::model::highlight::languages();
        let lang = langs.detect(path, text.lines().next());
        Self { lines: crate::model::highlight::Highlights::compute(&lang, &ropey::Rope::from_str(text), 0).lines, kind }
    }
    pub fn covers(&self, line: usize, col: usize) -> bool {
        use ide_language::SyntaxHighlightKind as K;
        let at = self.lines.get(line).and_then(|l| l.iter().rev().find(|s| s.start as usize <= col && col < s.end as usize)).map(|s| s.kind);
        let comment = matches!(at, Some(K::Comment | K::DocComment));
        let string = matches!(at, Some(K::String | K::StringSpecial | K::Escape | K::Regexp));
        match self.kind {
            1 => comment,
            2 => string,
            3 => !comment,
            4 => !string,
            5 => !comment && !string,
            _ => true,
        }
    }
}

fn search_filtered(text: &str, re: &Regex, budget: usize, keep: &dyn Fn(usize, usize) -> bool) -> Vec<LineHit> {
    let mut out: Vec<LineHit> = Vec::new();
    let mut line = 0usize;
    let mut line_start = 0usize;
    let mut line_end = 0;
    let mut scanned = 0usize;
    let mut n = 0;
    for m in re.find_iter(text) {
        if m.start() == m.end() {
            continue;
        }
        // Advance the line counter to the match.
        let skipped = &text.as_bytes()[scanned..m.start()];
        for i in memchr::memchr_iter(b'\n', skipped) {
            line += 1;
            line_start = scanned + i + 1;
        }
        scanned = m.start();
        if out.last().is_none_or(|l| l.line != line) {
            line_end =
                memchr::memchr(b'\n', &text.as_bytes()[line_start..]).map(|i| line_start + i).unwrap_or(text.len());
        }
        let a = m.start() - line_start;
        if !keep(line, text[line_start..m.start()].chars().count()) {
            continue;
        }
        let b = m.end().min(line_end) - line_start;
        match out.last_mut() {
            Some(l) if l.line == line => l.ranges.push((a, b.max(a))),
            _ => {
                let raw = text[line_start..line_end].trim_end_matches('\r');
                out.push(LineHit {
                    line,
                    col: raw[..a.min(raw.len())].chars().count(),
                    match_len: m.as_str().chars().count(),
                    text: raw.to_owned(),
                    ranges: vec![(a, b.max(a))],
                });
            }
        }
        n += 1;
        if n >= budget {
            break;
        }
    }
    for l in &mut out {
        clip_line(l);
    }
    out
}

/// Cuts a long line to a window around its first match, keeping ranges valid.
fn clip_line(l: &mut LineHit) {
    let len = l.text.len();
    for r in &mut l.ranges {
        r.0 = r.0.min(len);
        r.1 = r.1.min(len);
    }
    if l.text.chars().count() <= MAX_LINE_CHARS {
        return;
    }
    let first = l.ranges.first().map(|r| r.0).unwrap_or(0);
    let mut start = first.saturating_sub(60);
    while !l.text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + MAX_LINE_CHARS * 2).min(len);
    while !l.text.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = if start > 0 { "…" } else { "" };
    let shift = prefix.len() as isize - start as isize;
    l.text = format!("{prefix}{}{}", &l.text[start..end], if end < len { "…" } else { "" });
    l.ranges.retain(|r| r.0 >= start && r.1 <= end);
    for r in &mut l.ranges {
        r.0 = (r.0 as isize + shift) as usize;
        r.1 = (r.1 as isize + shift) as usize;
    }
}

/// Formats that never hold searchable text; skipping them saves reading them whole.
fn is_binary_name(rel: &str) -> bool {
    const EXT: &[&str] = &[
        "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "tiff", "pdf", "zip", "gz", "7z", "tar", "rar", "whl", "jar", "class", "pyc", "pyd", "so", "dll", "exe", "lib", "obj", "o", "a", "pdb",
        "woff", "woff2", "ttf", "otf", "eot", "mp3", "mp4", "wav", "ogg", "avi", "mov", "xls", "xlsx", "docx", "pptx", "odt", "ods", "db", "sqlite", "rlib", "rmeta", "wasm",
    ];
    rel.rsplit_once('.').is_some_and(|(_, e)| EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Text of a file as the search sees it: `None` for binary or unreadable files.
pub fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if memchr::memchr(0, &bytes[..bytes.len().min(8192)]).is_some() {
        return None;
    }
    let mut bytes = bytes;
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        bytes.drain(..3);
    }
    Some(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// How "Preserve case" adapts a replacement to the text it replaces (IDEA's rule).
pub fn like_case(found: &str, with: &str) -> String {
    let letters: Vec<char> = found.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() || with.is_empty() {
        return with.to_owned();
    }
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return with.to_uppercase();
    }
    if letters.iter().all(|c| c.is_lowercase()) {
        return with.to_lowercase();
    }
    let mut rest = with.chars();
    let first = rest.next().unwrap();
    let head: String = if letters[0].is_uppercase() { first.to_uppercase().collect() } else { first.to_lowercase().collect() };
    head + rest.as_str()
}

/// Everything a replacement needs besides the matcher.
#[derive(Clone, Debug, Default)]
pub struct Replacement {
    pub with: String,
    pub regex: bool,
    pub preserve_case: bool,
    pub context: u8,
}

/// The edits (byte ranges of `text`) replacing the matches of `re`, or only those on `lines`.
pub fn replace_edits(path: &Path, text: &str, re: &Regex, r: &Replacement, lines: Option<&std::collections::BTreeSet<usize>>) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    if !re.is_match(text) {
        return out;
    }
    let context = (r.context != 0).then(|| Context::new(path, text, r.context));
    let crlf = text.contains("\r\n");
    let (mut at, mut scanned, mut start) = (0usize, 0usize, 0usize);
    for c in re.captures_iter(text) {
        let m = c.get(0).unwrap();
        if m.start() == m.end() {
            continue;
        }
        for i in memchr::memchr_iter(b'\n', &text.as_bytes()[scanned..m.start()]) {
            at += 1;
            start = scanned + i + 1;
        }
        scanned = m.start();
        if lines.is_some_and(|l| !l.contains(&at)) || context.as_ref().is_some_and(|x| !x.covers(at, text[start..m.start()].chars().count())) {
            continue;
        }
        let mut with = String::new();
        if r.regex {
            c.expand(&r.with, &mut with);
        } else {
            with.push_str(&r.with);
        }
        if r.preserve_case {
            with = like_case(m.as_str(), &with);
        }
        if crlf && with.contains('\n') {
            with = with.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        out.push((m.start(), m.end(), with));
    }
    out
}

pub fn apply_edits(text: &str, edits: &[(usize, usize, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (a, b, with) in edits {
        out.push_str(&text[at..*a]);
        out.push_str(with);
        at = *b;
    }
    out + &text[at..]
}

/// Replaces every match of `re` in `text`; `$1`/`${name}` expand for regex queries.
pub fn replace_text(text: &str, re: &Regex, replacement: &str, is_regex: bool) -> (String, usize) {
    let n = re.find_iter(text).filter(|m| m.start() != m.end()).count();
    if n == 0 {
        return (text.to_owned(), 0);
    }
    let out = if is_regex {
        re.replace_all(text, replacement).into_owned()
    } else {
        re.replace_all(text, regex::NoExpand(replacement)).into_owned()
    };
    (out, n)
}

// ------------------------------------------------------------------ walking

/// Calls `f(path, rel)` for every file under `root` the search covers.
pub fn walk(root: &Path, under: &Path, cancel: &AtomicBool, f: &(dyn Fn(&Path, &str) + Sync)) {
    let walker = ignore::WalkBuilder::new(under)
        .hidden(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .ignore(true)
        .parents(true)
        .require_git(false)
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some(
                    ".git"
                        | ".hg"
                        | ".svn"
                        | ".osiris"
                        | ".idea"
                        | "node_modules"
                        | "__pycache__"
                        | ".venv"
                        | ".mypy_cache"
                        | ".pytest_cache"
                )
            )
        })
        .threads(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(12))
        .build_parallel();
    walker.run(|| {
        Box::new(|entry| {
            if cancel.load(Ordering::Relaxed) {
                return ignore::WalkState::Quit;
            }
            let Ok(e) = entry else { return ignore::WalkState::Continue };
            if !e.file_type().is_some_and(|t| t.is_file()) {
                return ignore::WalkState::Continue;
            }
            if e.metadata().map(|m| m.len() > MAX_FILE_BYTES).unwrap_or(true) {
                return ignore::WalkState::Continue;
            }
            let path = e.path();
            let rel = rel_path(root, path);
            f(path, &rel);
            ignore::WalkState::Continue
        })
    });
}

pub fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

// ------------------------------------------------------------------ session

pub enum Msg {
    File(FileHit),
    Done { limit: bool },
}

/// A running or finished search; results accumulate in `files` on [`Session::poll`].
pub struct Session {
    pub query: Query,
    pub files: Vec<FileHit>,
    pub matches: usize,
    pub done: bool,
    pub limit_hit: bool,
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
}

impl Session {
    /// Starts searching `root` on a background thread. `overlay` holds unsaved editor text.
    pub fn start(root: &Path, query: Query, overlay: HashMap<PathBuf, String>, notify: Notify) -> Result<Self, String> {
        let re = query.compile()?;
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let s = Self {
            query: query.clone(),
            files: Vec::new(),
            matches: 0,
            done: false,
            limit_hit: false,
            rx,
            cancel: cancel.clone(),
        };
        let root = root.to_path_buf();
        std::thread::Builder::new()
            .name("find-in-files".into())
            .spawn(move || run(&root, &query, &re, &overlay, &cancel, &tx, &notify))
            .map_err(|e| e.to_string())?;
        Ok(s)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Takes new results; true when anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(m) = self.rx.try_recv() {
            changed = true;
            match m {
                Msg::File(f) => {
                    self.matches += f.count();
                    let i = self.files.partition_point(|x| x.rel < f.rel);
                    self.files.insert(i, f);
                }
                Msg::Done { limit } => {
                    self.done = true;
                    self.limit_hit = limit;
                }
            }
        }
        changed
    }

    /// "12 matches in 3 files" (IDEA's count; `+` when the limit was hit).
    pub fn summary(&self) -> String {
        summary(self.matches, self.files.len(), self.limit_hit)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn summary(matches: usize, files: usize, limit: bool) -> String {
    let p = if limit { "+" } else { "" };
    format!(
        "{matches}{p} {} in {files}{p} {}",
        if matches == 1 { "match" } else { "matches" },
        if files == 1 { "file" } else { "files" }
    )
}

/// Whether the mask, test scope and exclusions let `path` through.
fn wanted(q: &Query, path: &Path, rel: &str) -> bool {
    !(q.excluded.iter().any(|d| path.starts_with(d))
        || !q.mask.trim().is_empty() && !mask_matches(&q.mask, rel)
        || q.tests == 1 && is_test_path(rel)
        || q.tests == 2 && !is_test_path(rel))
}

/// Calls `f(path, rel)` for every file `q` searches.
pub fn each_file(root: &Path, q: &Query, cancel: &AtomicBool, f: &(dyn Fn(&Path, &str) + Sync)) {
    let one = |path: &Path, rel: &str| {
        if !cancel.load(Ordering::Relaxed) && wanted(q, path, rel) {
            f(path, rel)
        }
    };
    match &q.files {
        Some(files) => {
            for p in files {
                if p.is_dir() { walk(root, p, cancel, &one) } else { one(p, &rel_path(root, p)) }
            }
        }
        None => walk(root, q.dir.as_deref().unwrap_or(root), cancel, &one),
    }
}

fn run(
    root: &Path,
    q: &Query,
    re: &Regex,
    overlay: &HashMap<PathBuf, String>,
    cancel: &AtomicBool,
    tx: &Sender<Msg>,
    notify: &Notify,
) {
    let total = AtomicUsize::new(0);
    let last_notify = parking_lot::Mutex::new(std::time::Instant::now());
    let one = |path: &Path, rel: &str| {
        let used = total.load(Ordering::Relaxed);
        if used >= MAX_MATCHES {
            cancel.store(true, Ordering::Relaxed);
            return;
        }
        if is_binary_name(rel) {
            return;
        }
        let text = match overlay.get(path) {
            Some(t) => t.clone(),
            None => match read_text(path) {
                Some(t) => t,
                None => return,
            },
        };
        if !re.is_match(&text) {
            return;
        }
        let context = (q.context != 0).then(|| Context::new(path, &text, q.context));
        let mut lines = search_filtered(&text, re, MAX_MATCHES - used, &|l, c| context.as_ref().is_none_or(|x| x.covers(l, c)));
        if lines.is_empty() {
            return;
        }
        let n: usize = lines.iter().map(|l| l.ranges.len()).sum();
        let prior = total.fetch_add(n, Ordering::Relaxed);
        if prior >= MAX_MATCHES {
            return;
        }
        let mut remaining = MAX_MATCHES - prior;
        lines.retain_mut(|l| {
            l.ranges.truncate(remaining);
            remaining -= l.ranges.len();
            !l.ranges.is_empty()
        });
        let _ = tx.send(Msg::File(FileHit { path: path.to_path_buf(), rel: rel.to_owned(), lines }));
        // Wake the UI at most every 50 ms while results stream in.
        let mut last = last_notify.lock();
        if last.elapsed().as_millis() >= 50 {
            *last = std::time::Instant::now();
            notify();
        }
    };
    each_file(root, q, cancel, &one);
    let limit = total.load(Ordering::Relaxed) >= MAX_MATCHES;
    let _ = tx.send(Msg::Done { limit });
    notify();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        assert!(mask_matches("", "a/b.py"));
        assert!(mask_matches("*.py", "a/b.py"));
        assert!(!mask_matches("*.rs", "a/b.py"));
        assert!(mask_matches("*.rs, *.py", "a/b.py"));
        assert!(!mask_matches("!*.py", "a/b.py"));
        assert!(mask_matches("!*.py", "a/b.rs"));
        assert!(mask_matches("a/*", "a/b.rs"));
        assert!(mask_matches("*.PY", "x.py"));
    }

    #[test]
    fn query_options() {
        let mut q = Query::literal("foo.bar");
        let re = q.compile().unwrap();
        assert!(re.is_match("x FOO.BAR y"));
        assert!(!re.is_match("fooxbar"));
        q.case_sensitive = true;
        assert!(!q.compile().unwrap().is_match("FOO.BAR"));
        let mut w = Query::literal("foo");
        w.whole_word = true;
        assert!(!w.compile().unwrap().is_match("foobar"));
        assert!(w.compile().unwrap().is_match("a foo b"));
        let mut r = Query::literal("fo+(");
        r.regex = true;
        assert!(r.compile().is_err());
    }

    #[test]
    fn lines_and_ranges() {
        let re = Query::literal("ab").compile().unwrap();
        let hits = search_text("xx\r\nab ab\nno\nzab\n", &re, 100);
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].line, hits[0].col, hits[0].text.as_str()), (1, 0, "ab ab"));
        assert_eq!(hits[0].ranges, vec![(0, 2), (3, 5)]);
        assert_eq!((hits[1].line, hits[1].col, hits[1].ranges[0]), (3, 1, (1, 3)));
        assert_eq!(search_text("ab ab ab", &re, 2)[0].ranges.len(), 2);
    }

    #[test]
    fn navigation_uses_character_lengths_across_lines() {
        let re = Query::literal("\u{1f980}\nabc").compile().unwrap();
        let hits = search_text("x\u{1f980}\nabc", &re, 1);
        assert_eq!((hits[0].col, hits[0].match_len), (1, 5));
    }

    #[test]
    fn long_lines_are_clipped() {
        let text = format!("{}needle{}", "x".repeat(1000), "y".repeat(1000));
        let re = Query::literal("needle").compile().unwrap();
        let h = &search_text(&text, &re, 10)[0];
        let (a, b) = h.ranges[0];
        assert_eq!(&h.text[a..b], "needle");
        assert!(h.text.len() < 700);
        assert_eq!(h.col, 1000);
    }

    #[test]
    fn replaces() {
        let mut q = Query::literal("(a)");
        assert_eq!(replace_text("x(a)y(A)", &q.compile().unwrap(), "$1", false), ("x$1y$1".to_owned(), 2));
        q.regex = true;
        q.pattern = "(a)(b)".into();
        assert_eq!(replace_text("abab", &q.compile().unwrap(), "$2$1", true).0, "baba");
    }

    #[test]
    fn edits_keep_case_context_and_line_ends() {
        let mut q = Query::literal("name");
        let re = q.compile().unwrap();
        let p = Path::new("a.py");
        let text = "name = 1  # name\r\nNAME = 'Name'\r\n";
        let mut r = Replacement { with: "title".into(), preserve_case: true, ..Default::default() };
        let all = replace_edits(p, text, &re, &r, None);
        assert_eq!(apply_edits(text, &all), "title = 1  # title\r\nTITLE = 'Title'\r\n");
        assert_eq!(apply_edits(text, &replace_edits(p, text, &re, &r, Some(&[1].into()))), "name = 1  # name\r\nTITLE = 'Title'\r\n");
        r.context = 1;
        assert_eq!(apply_edits(text, &replace_edits(p, text, &re, &r, None)), "name = 1  # title\r\nNAME = 'Name'\r\n");
        r = Replacement { with: "a\nb".into(), ..Default::default() };
        q.pattern = "name\nNAME".into();
        let hit = Query::literal("# name\nNAME").compile().unwrap();
        assert_eq!(apply_edits(text, &replace_edits(p, text, &hit, &r, None)), "name = 1  a\r\nb = 'Name'\r\n");
    }

    #[test]
    fn walks_and_respects_gitignore() {
        let dir = std::env::temp_dir().join(format!("osiris-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("build")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(".gitignore"), "build/\n").unwrap();
        std::fs::write(dir.join("src/a.py"), "needle = 1\n").unwrap();
        std::fs::write(dir.join("build/b.py"), "needle = 2\n").unwrap();
        let notify: Notify = Arc::new(|| {});
        let mut s = Session::start(&dir, Query::literal("needle"), HashMap::new(), notify).unwrap();
        for _ in 0..200 {
            s.poll();
            if s.done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.done);
        assert_eq!(s.files.len(), 1);
        assert_eq!(s.files[0].rel, "src/a.py");
        assert_eq!(s.summary(), "1 match in 1 file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
