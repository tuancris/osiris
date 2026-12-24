//! Test results of a run: the tree the Run window shows beside the console (OpenIDEA's `testing/*`).
//!
//! A run whose command is a known test runner gets a [`TestRun`] in its `Console`. Every output line
//! passes through [`TestRun::feed`], on the thread that reads the process: pytest and unittest print
//! records through small reporters (`osiris_pytest.py`, `osiris_unittest.py`), Odoo's own runner is
//! read from its log.

mod launch;
mod odoo;

pub use launch::{prepare, python_target, select};

use super::run::{Launch, Stream, strip_ansi};
use std::collections::HashMap;
use std::path::PathBuf;

/// Starts a record of the Python reporters.
pub const MARK: &str = "@@osiris:test@@";
/// Stands in a failed test's output for the link that opens its two values in the diff viewer.
pub const DIFF_LINE: &str = "<Click to see difference>";
/// What one test printed is kept up to this many lines, with the newest ones last.
const HEAD: usize = 200;
const TAIL: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Pytest,
    Unittest,
    /// Odoo's runner, read from its log.
    Odoo,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Running,
    Passed,
    Failed,
    Skipped,
}

/// Where a test is declared or failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Loc {
    /// A file, as printed; or a dotted module when `module` is set.
    pub path: String,
    pub module: bool,
    /// 1-based; without one the test is looked up by its names.
    pub line: Option<usize>,
}

impl Loc {
    fn at(path: impl Into<String>, line: usize) -> Self {
        Loc { path: path.into(), module: false, line: Some(line) }
    }
}

#[derive(Default)]
pub struct Node {
    pub name: String,
    pub parent: usize,
    pub children: Vec<usize>,
    pub own: Option<Status>,
    pub ms: Option<f64>,
    pub loc: Option<Loc>,
    pub out: Vec<(Stream, String)>,
    cut: usize,
    /// Expected and actual value of a failed comparison.
    pub cmp: Option<(String, String)>,
}

/// A node's state together with its children's.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Agg {
    pub status: Option<Status>,
    pub ms: Option<f64>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Counts {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub total: usize,
}

/// The results; node 0 is the root ("Test Results").
pub struct Tree {
    pub nodes: Vec<Node>,
    index: HashMap<(usize, String), usize>,
    /// Bumped on every change.
    pub version: u64,
    /// How many tests the runner said it will run.
    pub expected: usize,
}

impl Tree {
    fn new() -> Self {
        let root = Node { name: "Test Results".into(), ..Default::default() };
        Tree { nodes: vec![root], index: HashMap::new(), version: 0, expected: 0 }
    }

    fn node<S: AsRef<str>>(&mut self, path: &[S]) -> usize {
        self.version += 1;
        let mut at = 0;
        for p in path {
            let key = (at, p.as_ref().to_owned());
            at = match self.index.get(&key) {
                Some(&n) => n,
                None => {
                    let n = self.nodes.len();
                    self.nodes.push(Node { name: key.1.clone(), parent: at, ..Default::default() });
                    self.nodes[at].children.push(n);
                    self.index.insert(key, n);
                    n
                }
            };
        }
        at
    }

    fn start<S: AsRef<str>>(&mut self, path: &[S]) -> usize {
        let n = self.node(path);
        self.nodes[n].own = Some(Status::Running);
        n
    }

    fn end<S: AsRef<str>>(&mut self, path: &[S], status: Status, ms: Option<f64>) -> usize {
        let n = self.node(path);
        let node = &mut self.nodes[n];
        // A failure stays (a failed subtest, `FAIL file` before its passing tests).
        if node.own != Some(Status::Failed) {
            node.own = Some(status);
        }
        node.ms = ms.or(node.ms);
        n
    }

    fn push(&mut self, n: usize, s: Stream, line: &str) {
        self.version += 1;
        let node = &mut self.nodes[n];
        node.out.push((s, line.to_owned()));
        if node.out.len() > HEAD + 2 * TAIL {
            let gone = HEAD + usize::from(node.cut > 0)..node.out.len() - TAIL;
            node.cut += gone.len();
            let note = format!("… {} lines not shown …", node.cut);
            node.out.splice(HEAD..gone.end, [(Stream::System, note)]);
        }
    }

    fn text(&mut self, n: usize, s: Stream, text: &str) {
        let text = if text.contains('\x1b') { strip_ansi(text).0 } else { text.to_owned() };
        for l in text.trim_end_matches(['\r', '\n']).split('\n') {
            self.push(n, s, l.trim_end_matches('\r'));
        }
    }

    /// The names from the top suite to `n`.
    pub fn path(&self, mut n: usize) -> Vec<&str> {
        let mut out = Vec::new();
        while n != 0 {
            out.push(self.nodes[n].name.as_str());
            n = self.nodes[n].parent;
        }
        out.reverse();
        out
    }

    /// Every node's state, children before parents (a child is always created after its parent).
    pub fn aggregate(&self) -> Vec<Agg> {
        let mut v = vec![Agg::default(); self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate().rev() {
            if n.children.is_empty() {
                v[i] = Agg { status: n.own, ms: n.ms };
                continue;
            }
            let has = |s| n.children.iter().any(|&c| v[c].status == Some(s));
            let status = if n.own == Some(Status::Failed) || has(Status::Failed) {
                Some(Status::Failed)
            } else if has(Status::Running) {
                Some(Status::Running)
            } else if has(Status::Passed) {
                Some(Status::Passed)
            } else if has(Status::Skipped) {
                Some(Status::Skipped)
            } else {
                n.own
            };
            let ms = n.ms.or_else(|| n.children.iter().filter_map(|&c| v[c].ms).reduce(|a, b| a + b));
            v[i] = Agg { status, ms };
        }
        v
    }

    /// Tests, and suites that failed on their own (a broken import or `setUpClass`).
    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for n in &self.nodes[1..] {
            if !n.children.is_empty() {
                let below = |&k: &usize| self.nodes[k].own == Some(Status::Failed) || !self.nodes[k].children.is_empty();
                if n.own == Some(Status::Failed) && !n.children.iter().any(below) {
                    c.failed += 1;
                    c.total += 1;
                }
                continue;
            }
            match n.own {
                Some(Status::Passed) => c.passed += 1,
                Some(Status::Failed) => c.failed += 1,
                Some(Status::Skipped) => c.skipped += 1,
                Some(Status::Running) => {}
                None => continue,
            }
            c.total += 1;
        }
        c.total = c.total.max(self.expected);
        c
    }

    /// Failed tests in tree order: leaves, and suites that failed without a failed test.
    pub fn failed(&self, from: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![from];
        let agg = self.aggregate();
        while let Some(n) = stack.pop() {
            if agg[n].status != Some(Status::Failed) {
                continue;
            }
            let before = stack.len();
            stack.extend(self.nodes[n].children.iter().rev().filter(|&&c| agg[c].status == Some(Status::Failed)));
            if stack.len() == before && n != 0 {
                out.push(n);
            }
        }
        out
    }

    /// The output of `n` and of everything below it, in tree order, and which lines are difference links.
    pub fn output(&self, n: usize) -> (Vec<(Stream, String)>, Vec<(usize, usize)>) {
        let (mut lines, mut diffs) = (Vec::new(), Vec::new());
        let mut stack = vec![n];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            lines.extend(node.out.iter().cloned());
            if node.own == Some(Status::Failed) && node.cmp.is_some() {
                diffs.push((lines.len(), n));
                lines.push((Stream::System, DIFF_LINE.into()));
            }
            stack.extend(node.children.iter().rev());
        }
        (lines, diffs)
    }

    /// The place to open for `n`: its own, else the first one below it.
    pub fn locate(&self, n: usize) -> Option<(usize, &Loc)> {
        let mut stack = vec![n];
        while let Some(n) = stack.pop() {
            if let Some(l) = &self.nodes[n].loc {
                return Some((n, l));
            }
            stack.extend(self.nodes[n].children.iter().rev());
        }
        None
    }
}

/// What the tree view shows of a run; it goes with the run from tab to tab.
#[derive(Default)]
pub struct View {
    /// 0 is the root: the whole console.
    pub sel: usize,
    /// Expansion the user chose; other suites open when they are top level, running or failed.
    pub open: HashMap<usize, bool>,
    pub scroll: f32,
    /// Scroll the selection into view at the next paint.
    pub reveal: bool,
    /// The user scrolled or selected: the view stops following the running test.
    pub touched: bool,
    /// Bumped when `open` changes.
    pub version: u64,
}

pub struct TestRun {
    pub kind: Kind,
    pub tree: Tree,
    pub view: View,
    pub finished: bool,
    /// The command surely runs tests: the tree shows before the first result.
    explicit: bool,
    /// The command as configured, without what the reporters need: for reruns.
    pub base: Launch,
    /// The folder relative test files count from.
    pub root: PathBuf,
    /// unittest discovery's top level directory.
    pub top: Option<String>,
    odoo: odoo::Odoo,
    records: bool,
    /// Text of lines a record cut in two, per stream.
    partial: [String; 2],
}

impl TestRun {
    pub fn new(kind: Kind, base: Launch, explicit: bool) -> Self {
        TestRun {
            kind,
            tree: Tree::new(),
            view: View::default(),
            finished: false,
            explicit,
            root: base.2.clone(),
            base,
            top: None,
            odoo: Default::default(),
            records: false,
            partial: Default::default(),
        }
    }

    /// Whether the run has a tree to show.
    pub fn shown(&self) -> bool {
        self.tree.nodes.len() > 1 || self.explicit && (self.records || !self.finished)
    }

    /// One output line as printed. Returns what the console shows of it.
    pub fn feed(&mut self, s: Stream, line: String) -> Option<String> {
        if s == Stream::System {
            return Some(line);
        }
        let k = usize::from(s == Stream::Err);
        if let Some(at) = line.find(MARK) {
            self.partial[k].push_str(&line[..at]);
            self.record(&line[at + MARK.len()..]);
            return None;
        }
        let line = if self.partial[k].is_empty() { line } else { std::mem::take(&mut self.partial[k]) + &line };
        if self.kind == Kind::Odoo {
            self.odoo.feed(&mut self.tree, s, &if line.contains('\x1b') { strip_ansi(&line).0 } else { line.clone() });
        }
        Some(line)
    }

    /// The process ended; returns console text that still waited for the end of its line.
    pub fn finish(&mut self, code: Option<i32>) -> Vec<(Stream, String)> {
        self.odoo.end();
        for n in &mut self.tree.nodes {
            if n.own == Some(Status::Running) {
                // Stopped in the middle of the test: it has no result.
                n.own = (code == Some(0) && n.children.is_empty()).then_some(Status::Passed);
            }
        }
        self.tree.version += 1;
        self.finished = true;
        [Stream::Out, Stream::Err].into_iter().zip(&mut self.partial).map(|(s, p)| (s, std::mem::take(p))).filter(|p| !p.1.trim().is_empty()).collect()
    }

    fn record(&mut self, json: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
        if !std::mem::replace(&mut self.records, true) && self.tree.nodes.len() > 1 {
            self.tree = Tree { version: self.tree.version + 1, ..Tree::new() };
        }
        let str = |k: &str| v[k].as_str();
        let path: Vec<&str> = v["p"].as_array().into_iter().flatten().filter_map(|p| p.as_str()).collect();
        let t = &mut self.tree;
        let loc = |t: &mut Tree, n: usize| {
            if let Some(f) = str("f") {
                t.nodes[n].loc = Some(Loc { path: f.into(), module: false, line: v["l"].as_u64().map(|l| l as usize) });
            }
        };
        match str("e") {
            Some("root") => {
                if let Some(d) = str("d") {
                    self.root = d.into();
                }
                self.top = str("top").map(str::to_owned);
            }
            Some("count") => {
                t.expected = v["n"].as_u64().unwrap_or(0) as usize;
                t.version += 1;
            }
            Some("start") if !path.is_empty() => {
                let n = t.start(&path);
                loc(t, n);
            }
            Some("end") if !path.is_empty() => {
                let status = match str("s") {
                    Some("failed") => Status::Failed,
                    Some("skipped") => Status::Skipped,
                    _ => Status::Passed,
                };
                let n = t.end(&path, status, v["ms"].as_f64());
                loc(t, n);
                for part in v["out"].as_array().into_iter().flatten() {
                    let s = if part[0].as_str() == Some("e") { Stream::Err } else { Stream::Out };
                    t.text(n, s, part[1].as_str().unwrap_or_default());
                }
                if let Some(e) = str("err") {
                    t.text(n, if status == Status::Failed { Stream::Err } else { Stream::System }, e);
                }
                if let (Some(x), Some(a)) = (str("x"), str("a")) {
                    t.nodes[n].cmp = Some((x.into(), a.into()));
                }
            }
            _ => {}
        }
    }
}

/// `850 ms`, `1.25 s`, `2 m 5 s`.
pub fn duration(ms: f64) -> String {
    if ms < 999.5 {
        return format!("{} ms", ms.round());
    }
    if ms < 60_000.0 {
        let s = if ms < 10_000.0 { format!("{:.2}", ms / 1000.0) } else { format!("{:.1}", ms / 1000.0) };
        return format!("{} s", s.trim_end_matches('0').trim_end_matches('.'));
    }
    let s = (ms / 1000.0).round() as u64;
    format!("{} m {} s", s / 60, s % 60)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
