//! Project tree: lazily listed directories, flattened into visible rows for
//! painting and keyboard navigation (IDEA's Project view).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub expanded: bool,
    /// `None` until the directory is first expanded.
    pub children: Option<Vec<Node>>,
    /// A class or function of a file (Show Members): its line and LSP symbol kind.
    pub member: Option<(u32, u8)>,
}

pub struct Row {
    pub nested:bool,
    pub depth: usize,
    /// Child-index path from the root.
    pub index: Vec<usize>,
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub expanded: bool,
    pub member: Option<(u32, u8)>,
}

/// Options of the Project view, kept in the state file (bits, with the sort key above them).
pub const SHOW_HIDDEN: u32 = 1;
pub const SHOW_EXCLUDED: u32 = 2;
pub const DIRS_FIRST: u32 = 4;
pub const ROOT_PATH: u32 = 8;
pub const CLICK_OPEN: u32 = 16;
pub const CLICK_EXPAND: u32 = 32;
pub const FOLLOW: u32 = 64;
pub const MEMBERS: u32 = 128;
/// Above the sort key's byte.
pub const COMPACT: u32 = 1 << 16;
const DEFAULTS: u32 = SHOW_HIDDEN | SHOW_EXCLUDED | DIRS_FIRST | ROOT_PATH;
static OPTIONS: std::sync::LazyLock<std::sync::atomic::AtomicU32> =
    std::sync::LazyLock::new(|| crate::state::get("tree.options").and_then(|v| v.parse().ok()).unwrap_or(DEFAULTS).into());

pub fn options() -> u32 {
    OPTIONS.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn set_options(v: u32) {
    OPTIONS.store(v, std::sync::atomic::Ordering::Relaxed);
    crate::state::set("tree.options", &v.to_string());
}
/// 0 name, 1 type, 2 modification time.
pub fn sort_of(options: u32) -> u32 {
    (options >> 8) & 0xff
}
pub fn set_sort(k: u32) {
    set_options((options() & !0xff00) | (k << 8));
}

const HIDDEN: &[&str] = &[".git", ".hg", ".svn", ".idea", ".osiris", "__pycache__", ".DS_Store"];

/// File nesting (IDEA's "File Nesting…"): a file whose name ends with `child` sits under the one
/// that has `parent` there instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Nesting {
    pub enabled: bool,
    /// (parent suffix, child suffix)
    pub rules: Vec<(String, String)>,
}
static NESTING: std::sync::LazyLock<parking_lot::Mutex<Nesting>> = std::sync::LazyLock::new(|| {
    let rules = crate::state::get("tree.nest.rules").and_then(|v| serde_json::from_str(&v).ok()).map(valid_rules).unwrap_or_else(|| {
        [(".go", "_test.go"), (".tsx", ".test.tsx"), (".css", ".css.map")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec()
    });
    Nesting { enabled: crate::state::get("tree.nest").as_deref() == Some("1"), rules }.into()
});
pub fn nesting() -> Nesting {
    NESTING.lock().clone()
}
/// Rules that can match: both suffixes given and different, each once.
pub fn valid_rules(rules: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for r in rules {
        if !r.0.is_empty() && !r.1.is_empty() && r.0 != r.1 && !out.contains(&r) { out.push(r) }
    }
    out
}
pub fn set_nesting(n: Nesting) {
    let n = Nesting { rules: valid_rules(n.rules), ..n };
    crate::state::set("tree.nest", if n.enabled { "1" } else { "0" });
    crate::state::set("tree.nest.rules", &serde_json::to_string(&n.rules).unwrap_or_default());
    *NESTING.lock() = n;
}
/// The parent of each nested file by index; nesting stays one level deep.
fn nest(kids: &[Node], rules: &[(String, String)]) -> HashMap<usize, usize> {
    let files: HashMap<&str, usize> = kids.iter().enumerate().filter(|(_, n)| !n.is_dir).map(|(i, n)| (n.name.as_str(), i)).collect();
    let mut parent_of = HashMap::new();
    let mut parents = std::collections::HashSet::new();
    for (parent, child) in rules {
        for (i, k) in kids.iter().enumerate().filter(|(_, k)| !k.is_dir) {
            if parent_of.contains_key(&i) || parents.contains(&i) { continue }
            let Some(stem) = k.name.strip_suffix(child.as_str()).filter(|s| !s.is_empty()) else { continue };
            let Some(&j) = files.get(format!("{stem}{parent}").as_str()) else { continue };
            if j == i || parent_of.contains_key(&j) { continue }
            parent_of.insert(i, j);
            parents.insert(j);
        }
    }
    parent_of
}
#[test]
fn nesting_rules() {
    let kids: Vec<Node> = ["x.go", "x_test.go", "y_test.go", "a.css", "a.css.map"].iter().map(|n| Node::new(n.into(), false)).collect();
    let rules = [(".go", "_test.go"), (".css", ".css.map")].map(|(a, b)| (a.to_string(), b.to_string()));
    let n = nest(&kids, &rules);
    assert_eq!((n.len(), n[&1], n[&4]), (2, 0, 3));
    assert_eq!(valid_rules(vec![("a".into(), "a".into()), ("a".into(), "".into()), ("a".into(), "b".into()), ("a".into(), "b".into())]).len(), 1);
}

/// Files whose classes and functions Show Members lists.
fn has_members(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|e| e.1).unwrap_or("");
    matches!(ext, "py" | "pyi" | "rs" | "go" | "js" | "jsx" | "ts" | "tsx" | "java" | "kt" | "cs" | "php" | "rb")
}
fn members(path: &Path, symbols: Vec<super::lsp::Symbol>) -> Vec<Node> {
    symbols
        .into_iter()
        .filter(|s| matches!(s.kind, 5..=12 | 22 | 23))
        .map(|s| Node { path: path.into(), name: s.name, is_dir: false, expanded: false, member: Some((s.line, s.kind)), children: Some(members(path, s.children)) })
        .collect()
}

impl Node {
    pub fn new(path: PathBuf, is_dir: bool) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self { path, name, is_dir, expanded: false, children: None, member: None }
    }

    pub fn load(&mut self) {
        if self.children.is_some() {
            return;
        }
        if !self.is_dir {
            if options() & MEMBERS != 0 && has_members(&self.name) && self.path.metadata().is_ok_and(|m| m.len() < 2 << 20) {
                let text = std::fs::read(&self.path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                self.children = Some(members(&self.path, super::outline::symbols(&self.path, &text)));
            }
            return;
        }
        let opts = options();
        let mut kids = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.path) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if HIDDEN.contains(&name.as_str()) || (opts & SHOW_HIDDEN == 0 && name.starts_with('.')) || super::hidden::is(&e.path()) {
                    continue;
                }
                let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                kids.push(Node::new(e.path(), is_dir));
            }
        }
        let dirs = |a: &Node, b: &Node| if opts & DIRS_FIRST != 0 { b.is_dir.cmp(&a.is_dir) } else { Ordering::Equal };
        match sort_of(opts) {
            1 => {
                let ext = |n: &Node| if n.is_dir { String::new() } else { n.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
                kids.sort_by(|a, b| dirs(a, b).then_with(|| ext(a).cmp(&ext(b))).then_with(|| natural_cmp(&a.name, &b.name)));
            }
            2 => {
                let mut timed: Vec<_> = kids.into_iter().map(|n| (std::fs::metadata(&n.path).and_then(|m| m.modified()).ok(), n)).collect();
                timed.sort_by(|(ta, a), (tb, b)| dirs(a, b).then_with(|| tb.cmp(ta)).then_with(|| natural_cmp(&a.name, &b.name)));
                kids = timed.into_iter().map(|(_, n)| n).collect();
            }
            _ => kids.sort_by(|a, b| dirs(a, b).then_with(|| natural_cmp(&a.name, &b.name))),
        }
        if opts & COMPACT != 0 {
            for k in kids.iter_mut().filter(|k| k.is_dir) { k.probe() }
        }
        self.children = Some(kids);
    }

    /// Compact Middle Packages: loads the chain of folders that hold a single folder only.
    fn probe(&mut self) {
        let Ok(rd) = std::fs::read_dir(&self.path) else { return };
        let mut seen = rd.flatten().filter(|e| !HIDDEN.contains(&e.file_name().to_string_lossy().as_ref()) && !super::hidden::is(&e.path()));
        if let (Some(e), None) = (seen.next(), seen.next())
            && e.file_type().is_ok_and(|t| t.is_dir())
            && (options() & SHOW_HIDDEN != 0 || !e.file_name().to_string_lossy().starts_with('.'))
        {
            let mut kid = Node::new(e.path(), true);
            kid.probe();
            self.children = Some(vec![kid]);
        }
    }

    /// The only folder in this folder, when the two show as one row.
    fn only_folder(&self) -> Option<&Node> {
        match self.children.as_deref() {
            Some([k]) if k.is_dir => Some(k),
            _ => None,
        }
    }

    /// The row has an arrow: a folder, or a file or class with members.
    fn opens(&self, members: bool) -> bool {
        match &self.children {
            _ if self.is_dir => true,
            Some(k) => !k.is_empty(),
            None => members && self.member.is_none() && has_members(&self.name),
        }
    }

    pub fn toggle(&mut self) {
        self.expanded = !self.expanded;
        if self.expanded {
            self.load();
        }
    }

    /// Re-lists every loaded directory, keeping expansion state.
    pub fn refresh(&mut self) {
        if !self.is_dir || self.children.is_none() {
            return;
        }
        let old = self.children.take().unwrap_or_default();
        self.load();
        self.restore(old);
    }

    /// Opens again what was open in the previous listing.
    fn restore(&mut self, old: Vec<Node>) {
        let mut old: HashMap<PathBuf, Node> = old.into_iter().filter(|o| o.expanded || o.children.is_some()).map(|o| (o.path.clone(), o)).collect();
        if old.is_empty() { return }
        for k in self.children.iter_mut().flatten() {
            let Some(o) = old.remove(&k.path) else { continue };
            if !o.expanded {
                // A middle folder of a compacted row isn't expanded itself.
                if k.children.is_some() && let Some(c) = o.children { k.restore(c) }
                continue;
            }
            k.expanded = true;
            k.children = None;
            k.load();
            if k.is_dir && let Some(c) = o.children { k.restore(c) }
        }
    }

    pub fn at_mut(&mut self, index: &[usize]) -> Option<&mut Node> {
        let mut n = self;
        for &i in index {
            n = n.children.as_mut()?.get_mut(i)?;
        }
        Some(n)
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        let (nesting, opts) = (nesting(), options());
        self.collect(0, &mut Vec::new(), &mut out, &nesting, opts);
        out
    }

    fn collect(&self, depth: usize, idx: &mut Vec<usize>, out: &mut Vec<Row>, rules: &Nesting, opts: u32) {
        let (mut at, mut name, pushed) = (self, self.name.clone(), idx.len());
        if opts & COMPACT != 0 && depth > 0 {
            while let Some(k) = at.only_folder() {
                name = format!("{name}/{}", k.name);
                idx.push(0);
                at = k;
            }
        }
        let nested = !at.is_dir && at.opens(opts & MEMBERS != 0);
        out.push(Row { nested, depth, index: idx.clone(), name, path: at.path.clone(), is_dir: at.is_dir, expanded: at.expanded, member: at.member });
        if at.expanded
            && let Some(kids) = &at.children
        {
            let nest = if rules.enabled && at.is_dir { nest(kids, &rules.rules) } else { HashMap::new() };
            for (i, k) in kids.iter().enumerate() {
                if nest.contains_key(&i) { continue }
                idx.push(i);
                let row = out.len();
                k.collect(depth + 1, idx, out, rules, opts);
                idx.pop();
                if nest.is_empty() { continue }
                for j in (0..kids.len()).filter(|j| nest.get(j) == Some(&i)) {
                    out[row].nested = true;
                    if !k.expanded { break }
                    idx.push(j);
                    kids[j].collect(depth + 2, idx, out, rules, opts);
                    idx.pop();
                }
            }
        }
        idx.truncate(pushed);
    }

    /// Expands the directories leading to `target` (Select Opened File).
    pub fn reveal(&mut self, target: &Path) -> bool {
        if self.path == target {
            return true;
        }
        if !self.is_dir || !target.starts_with(&self.path) {
            return false;
        }
        self.load();
        self.expanded = true;
        if let Some(kids) = self.children.as_mut() {
            let rules = nesting();
            if rules.enabled && target.parent() == Some(self.path.as_path()) {
                let found = kids.iter().position(|k| k.path == target).and_then(|i| nest(kids, &rules.rules).get(&i).copied());
                if let Some(j) = found { kids[j].expanded = true }
            }
            for k in kids.iter_mut() {
                if k.reveal(target) {
                    return true;
                }
            }
        }
        false
    }
}

/// Case-insensitive natural order: `file2` before `file10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    bi.next();
                }
                let o = na.trim_start_matches('0').len().cmp(&nb.trim_start_matches('0').len()).then_with(|| na.trim_start_matches('0').cmp(nb.trim_start_matches('0')));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.to_lowercase().cmp(y.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["file10", "File2", "file1", "a"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["a", "file1", "File2", "file10"]);
    }

    #[test]
    fn compact_middle_folders_and_keep_open_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        std::fs::create_dir_all(r.join("src/com/acme")).unwrap();
        std::fs::create_dir_all(r.join("src/com/acme/api")).unwrap();
        std::fs::write(r.join("src/com/acme/a.py"), "class A:\n    def go(self): pass\n").unwrap();
        let before = options();
        OPTIONS.store(before | COMPACT | MEMBERS, std::sync::atomic::Ordering::Relaxed);
        let mut t = Node::new(r.into(), true);
        t.toggle();
        let rows = t.rows();
        let chain = rows.iter().find(|r| r.name == "src/com/acme").expect("one row");
        t.at_mut(&chain.index.clone()).unwrap().toggle();
        let open = |t: &Node| t.rows().iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(open(&t)[1..], ["src/com/acme", "api", "a.py"]);
        t.refresh();
        assert_eq!(open(&t)[1..], ["src/com/acme", "api", "a.py"], "still open after a refresh");
        let file = t.rows().into_iter().find(|r| r.name == "a.py").unwrap();
        assert!(file.nested);
        t.at_mut(&file.index).unwrap().toggle();
        let class = t.rows().into_iter().find(|r| r.name == "A").unwrap();
        assert_eq!((class.member.unwrap(), class.nested, class.depth), ((0, 5), true, 3));
        t.at_mut(&class.index).unwrap().toggle();
        assert_eq!(t.rows().last().unwrap().member.unwrap().0, 1);
        OPTIONS.store(before, std::sync::atomic::Ordering::Relaxed);
    }
}
