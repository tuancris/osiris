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
    pub nested:bool,
    pub depth: usize,
    /// Child-index path from the root.
    pub index: Vec<usize>,
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub expanded: bool,
}

/// Options of the Project view, kept in the state file (bits, with the sort key above them).
pub const SHOW_HIDDEN: u32 = 1;
pub const SHOW_EXCLUDED: u32 = 2;
pub const DIRS_FIRST: u32 = 4;
pub const ROOT_PATH: u32 = 8;
pub const CLICK_OPEN: u32 = 16;
pub const CLICK_EXPAND: u32 = 32;
pub const FOLLOW: u32 = 64;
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
    options >> 8
}
pub fn set_sort(k: u32) {
    set_options((options() & 0xff) | (k << 8));
}

const HIDDEN: &[&str] = &[".git", ".hg", ".svn", ".idea", ".osiris", "__pycache__", ".DS_Store"];

fn nest_parent(name:&str)->Option<String>{
    [("_test.go",".go"),(".test.tsx",".tsx"),(".css.map",".css")].iter()
        .find_map(|(suffix,parent)|name.strip_suffix(suffix).map(|base|format!("{base}{parent}")))
}
#[test]fn nesting_rules(){
    assert_eq!(nest_parent("x_test.go").unwrap(),"x.go");
    assert_eq!(nest_parent("x.test.tsx").unwrap(),"x.tsx");
    assert_eq!(nest_parent("x.css.map").unwrap(),"x.css");
    assert!(nest_parent("x.css").is_none());
}
impl Node {
    pub fn new(path: PathBuf, is_dir: bool) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self { path, name, is_dir, expanded: false, children: None }
    }

    pub fn load(&mut self) {
        if self.children.is_some() || !self.is_dir {
            return;
        }
        let opts = options();
        let mut kids = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.path) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if HIDDEN.contains(&name.as_str()) || (opts & SHOW_HIDDEN == 0 && name.starts_with('.')) {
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
                    if k.is_dir{k.children = None;}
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
        out.push(Row { nested:false,depth, index: idx.clone(), name: self.name.clone(), path: self.path.clone(), is_dir: self.is_dir, expanded: self.expanded });
        if self.expanded
            && let Some(kids) = &self.children
        {
            if crate::state::get("tree.nest").as_deref()==Some("1"){
                use std::collections::HashMap;
                let files:HashMap<_,_>=kids.iter().enumerate().filter(|(_,n)|!n.is_dir).map(|(i,n)|(n.name.as_str(),i)).collect();
                let mut children=HashMap::new();
                for (name,&i) in &files{
                    if let Some(parent)=nest_parent(name) && let Some(&j)=files.get(parent.as_str()){
                        children.insert(j,i);
                    }
                }
                let hidden:std::collections::HashSet<_>=children.values().copied().collect();
                for (i,k) in kids.iter().enumerate(){
                    if hidden.contains(&i){continue}
                    let mut current=i;
                    let mut level=depth+1;
                    loop{
                        idx.push(current);
                        kids[current].collect(level,idx,out);
                        idx.pop();
                        let Some(&next)=children.get(&current) else{break};
                        out.last_mut().unwrap().nested=true;
                        if !kids[current].expanded{break}
                        current=next;level+=1;
                    }
                }
                return;
            }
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
            if crate::state::get("tree.nest").as_deref()==Some("1") && target.parent()==Some(self.path.as_path()){
                let mut name=target.file_name().unwrap_or_default().to_string_lossy().into_owned();
                while let Some(parent)=nest_parent(&name){
                    let Some(n)=kids.iter_mut().find(|n|!n.is_dir&&n.name==parent) else{break};
                    n.expanded=true;name=parent;
                }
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
}
