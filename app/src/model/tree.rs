//! Project tree: lazily listed directories, flattened into visible rows for
//! painting and keyboard navigation (IDEA's Project view).

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub expanded: bool,
    /// `None` until the directory is first expanded.
    pub children: Option<Vec<Node>>,
}

pub struct Row {
    pub depth: usize,
    /// Child-index path from the root.
    pub index: Vec<usize>,
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub expanded: bool,
}

const HIDDEN: &[&str] = &[".git", ".hg", ".svn", ".idea", ".osiris", "__pycache__", ".DS_Store"];

impl Node {
    pub fn new(path: PathBuf, is_dir: bool) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self { path, name, is_dir, expanded: false, children: None }
    }

    pub fn load(&mut self) {
        if self.children.is_some() || !self.is_dir {
            return;
        }
        let mut kids = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.path) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if HIDDEN.contains(&name.as_str()) {
                    continue;
                }
                let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                kids.push(Node::new(e.path(), is_dir));
            }
        }
        kids.sort_by(|a, b| match (a.is_dir, b.is_dir) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => natural_cmp(&a.name, &b.name),
        });
        self.children = Some(kids);
    }

    pub fn toggle(&mut self) {
        if self.is_dir {
            self.expanded = !self.expanded;
            if self.expanded {
                self.load();
            }
        }
    }

    /// Re-lists every loaded directory, keeping expansion state.
    pub fn refresh(&mut self) {
        if !self.is_dir || self.children.is_none() {
            return;
        }
        let old = self.children.take().unwrap_or_default();
        self.load();
        if let Some(kids) = self.children.as_mut() {
            for k in kids.iter_mut() {
                if let Some(o) = old.iter().find(|o| o.path == k.path)
                    && o.expanded
                {
                    k.expanded = true;
                    k.children = None;
                    k.load();
                    k.refresh_from(o);
                }
            }
        }
    }

    fn refresh_from(&mut self, old: &Node) {
        if let (Some(kids), Some(okids)) = (self.children.as_mut(), old.children.as_ref()) {
            for k in kids.iter_mut() {
                if let Some(o) = okids.iter().find(|o| o.path == k.path)
                    && o.expanded
                {
                    k.expanded = true;
                    k.load();
                    k.refresh_from(o);
                }
            }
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
        let mut idx = Vec::new();
        self.collect(0, &mut idx, &mut out);
        out
    }

    fn collect(&self, depth: usize, idx: &mut Vec<usize>, out: &mut Vec<Row>) {
        out.push(Row { depth, index: idx.clone(), name: self.name.clone(), path: self.path.clone(), is_dir: self.is_dir, expanded: self.expanded });
        if self.expanded
            && let Some(kids) = &self.children
        {
            for (i, k) in kids.iter().enumerate() {
                idx.push(i);
                k.collect(depth + 1, idx, out);
                idx.pop();
            }
        }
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
}
