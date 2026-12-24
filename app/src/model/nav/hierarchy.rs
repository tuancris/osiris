//! Hierarchies read from the project's text, for what a language server does not answer:
//! Python classes (base classes and Odoo's `_inherit`) and callers and callees by name.
//! Everything here reads files: call it on a worker thread.

use super::super::lsp::Symbol;
use super::super::outline;
use super::search::{Query, each_file, read_text};
use regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

/// One row of a hierarchy; columns are chars.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub detail: String,
    /// LSP SymbolKind.
    pub kind: u8,
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    /// Call sites in a caller.
    pub calls: usize,
    /// Where it is called: opened instead of the declaration.
    pub site: Option<(usize, usize)>,
    /// Method hierarchy: whether the class defines the method.
    pub defines: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Class {
    pub name: String,
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub end: usize,
    /// Last component of each base (`models.Model` → `Model`).
    pub bases: Vec<String>,
    /// Odoo: `_name`, or the model it extends in place.
    pub model: String,
    pub inherits: Vec<String>,
    pub methods: Vec<(String, usize)>,
}
impl Class {
    fn entry(&self, method: Option<&str>) -> Entry {
        let at = method.map(|m| self.methods.iter().find(|x| x.0 == m).map(|x| x.1));
        Entry {
            name: self.name.clone(),
            detail: self.model.clone(),
            kind: 5,
            path: self.path.clone(),
            line: self.line,
            col: self.col,
            site: at.flatten().map(|l| (l, 0)),
            defines: at.map(|x| x.is_some()),
            ..Default::default()
        }
    }
    fn extends_in_place(&self) -> bool {
        self.inherits.contains(&self.model)
    }
}

fn strings(s: &str) -> Vec<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#"["']([\w.\-]+)["']"#).expect("string pattern")).captures_iter(s).map(|c| c[1].to_owned()).collect()
}

/// The classes of a Python file.
pub fn python_classes(path: &Path, text: &str) -> Vec<Class> {
    static R: OnceLock<[Regex; 3]> = OnceLock::new();
    let [class, def, attr] = R.get_or_init(|| {
        [r"^(\s*)class\s+(\w+)\s*(\(|:)", r"^(\s*)(?:async\s+)?def\s+(\w+)", r"^(\s*)(_name|_inherit)\s*=\s*(.*)$"].map(|p| Regex::new(p).expect("class pattern"))
    });
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Class> = Vec::new();
    // (index in `out`, indentation of the class, of its body)
    let mut open: Vec<(usize, usize, Option<usize>)> = Vec::new();
    // Text up to the bracket closing the first one on line `n`.
    let block = |n: usize, from: usize, close: char| {
        let mut s = String::new();
        for l in lines[n..].iter().take(30) {
            let l = if s.is_empty() { &l[from..] } else { l };
            let l = l.split('#').next().unwrap_or("");
            if let Some(i) = l.find(close) {
                s.push_str(&l[..i]);
                break;
            }
            s.push_str(l);
            s.push(' ');
        }
        s
    };
    for (n, l) in lines.iter().enumerate() {
        let t = l.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let indent = l.len() - t.len();
        while open.last().is_some_and(|o| indent <= o.1 && !t.starts_with([')', ']', '}'])) {
            open.pop();
        }
        for o in &mut open {
            out[o.0].end = n;
            o.2.get_or_insert(indent);
        }
        if let Some(c) = class.captures(l) {
            let bases = if &c[3] == "(" {
                block(n, c.get(3).map_or(0, |m| m.end()), ')').split(',').map(str::trim).filter(|b| !b.is_empty() && !b.contains('=')).map(|b| b.split('[').next().unwrap_or(b).rsplit('.').next().unwrap_or(b).trim().to_owned()).collect()
            } else {
                Vec::new()
            };
            let at = c.get(2).map_or(0, |m| m.start());
            open.push((out.len(), indent, None));
            out.push(Class { name: c[2].to_owned(), path: path.into(), line: n, col: l[..at].chars().count(), end: n, bases, ..Default::default() });
            continue;
        }
        let Some(&(i, _, body)) = open.last() else { continue };
        if body != Some(indent) {
            continue;
        }
        if let Some(d) = def.captures(l) {
            out[i].methods.push((d[2].to_owned(), n));
        } else if let Some(v) = attr.captures(l) {
            let value = v.get(3).map_or("", |m| m.as_str());
            let names = if value.starts_with(['[', '(']) { strings(&block(n, v.get(3).map_or(0, |m| m.start()) + 1, if value.starts_with('[') { ']' } else { ')' })) } else { strings(value) };
            if &v[2] == "_name" {
                out[i].model = names.first().cloned().unwrap_or_default();
            } else {
                out[i].inherits = names;
            }
        }
    }
    for c in &mut out {
        // `_inherit = 'a.model'` alone extends that model.
        if c.model.is_empty() && let [one] = &c.inherits[..] {
            c.model.clone_from(one);
        }
    }
    out
}

/// The Python classes of a project.
#[derive(Default)]
pub struct Index {
    pub classes: Vec<Class>,
}

impl Index {
    pub fn load(root: &Path, excluded: Vec<PathBuf>, overlay: &HashMap<PathBuf, String>, cancel: &AtomicBool) -> Self {
        let q = Query { mask: "*.py".into(), excluded, ..Default::default() };
        let all = parking_lot::Mutex::new(Vec::new());
        each_file(root, &q, cancel, &|p, _| {
            let Some(text) = overlay.get(p).cloned().or_else(|| read_text(p)) else { return };
            if text.contains("class ") {
                let v = python_classes(p, &text);
                all.lock().extend(v);
            }
        });
        let mut classes = all.into_inner();
        classes.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        Self { classes }
    }

    /// The class named `word`, or the innermost one around the line.
    pub fn at(&self, path: &Path, line: usize, word: &str) -> Option<&Class> {
        let named = || self.classes.iter().filter(|c| c.name == word);
        named().find(|c| c.path == path).or_else(|| named().next()).or_else(|| self.around(path, line))
    }
    pub fn around(&self, path: &Path, line: usize) -> Option<&Class> {
        self.classes.iter().filter(|c| c.path == path && (c.line..=c.end).contains(&line)).max_by_key(|c| c.line)
    }
    fn find(&self, e: &Entry) -> Option<&Class> {
        self.classes.iter().find(|c| c.path == e.path && c.line == e.line)
    }

    fn is_base(&self, sup: &Class, sub: &Class) -> bool {
        if sup.path == sub.path && sup.line == sub.line {
            return false;
        }
        if sub.bases.contains(&sup.name) {
            // Two classes of that name: the one of the same file is meant.
            return sup.path == sub.path || !self.classes.iter().any(|c| c.name == sup.name && c.path == sub.path);
        }
        !sup.model.is_empty() && sub.inherits.contains(&sup.model) && !sup.extends_in_place()
    }

    /// The direct subtypes or supertypes of a class; `method` marks the ones defining it.
    pub fn level(&self, of: &Entry, supers: bool, method: Option<&str>) -> Vec<Entry> {
        let Some(c) = self.find(of) else { return Vec::new() };
        let mut out: Vec<Entry> = self.classes.iter().filter(|x| if supers { self.is_base(x, c) } else { self.is_base(c, x) }).map(|x| x.entry(method)).collect();
        if supers {
            // Bases outside the project have no source to open.
            for b in c.bases.iter().filter(|b| !self.classes.iter().any(|x| x.name == **b)) {
                out.push(Entry { name: b.clone(), kind: 5, ..Default::default() });
            }
        }
        out
    }
    pub fn root(&self, c: &Class, method: Option<&str>) -> Entry {
        c.entry(method)
    }
}

fn callable(kind: u8) -> bool {
    matches!(kind, 6 | 9 | 12)
}
/// The innermost function around a line, with its class.
fn enclosing<'a>(items: &'a [Symbol], line: usize, class: Option<&'a str>) -> Option<(&'a Symbol, Option<&'a str>)> {
    let s = items.iter().rev().find(|s| (s.line as usize..=s.end_line as usize).contains(&line))?;
    let inner = enclosing(&s.children, line, if callable(s.kind) { class } else { Some(&s.name) });
    inner.or_else(|| callable(s.kind).then_some((s, class)))
}
fn char_col(text: &str, line: usize, utf16: u32) -> usize {
    let mut left = utf16 as usize;
    text.lines().nth(line).unwrap_or("").chars().take_while(|c| {
        let w = c.len_utf16();
        let take = left >= w;
        left = left.saturating_sub(w);
        take
    }).count()
}
fn entry(path: &Path, text: &str, s: &Symbol, class: Option<&str>) -> Entry {
    let line = s.line as usize;
    Entry { name: s.name.clone(), detail: class.unwrap_or("").into(), kind: s.kind, path: path.into(), line, col: char_col(text, line, s.col), ..Default::default() }
}
const DEFS: &str = r"(?:def|fn|func|fun|function|sub|void|proc)\s+";

/// Where to look: the project's files with the extension of `path`.
pub struct Files<'a> {
    pub root: &'a Path,
    pub path: &'a Path,
    pub excluded: Vec<PathBuf>,
    pub overlay: &'a HashMap<PathBuf, String>,
    pub cancel: &'a AtomicBool,
}
impl Files<'_> {
    fn each(&self, f: &(dyn Fn(&Path, &str) + Sync)) {
        let ext = self.path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let q = Query { mask: format!("*.{ext}"), excluded: self.excluded.clone(), ..Default::default() };
        each_file(self.root, &q, self.cancel, &|p, _| {
            if let Some(t) = self.text(p) {
                f(p, &t);
            }
        });
    }
    fn text(&self, p: &Path) -> Option<String> {
        self.overlay.get(p).cloned().or_else(|| read_text(p))
    }

    /// Functions calling `name`, found by name.
    pub fn callers(&self, name: &str) -> Vec<Entry> {
        let word = regex::escape(name);
        let (Ok(call), Ok(def)) = (Regex::new(&format!(r"\b{word}\s*\(")), Regex::new(&format!(r"\b{DEFS}{word}\b"))) else { return Vec::new() };
        let out = parking_lot::Mutex::new(Vec::new());
        self.each(&|p, text| {
            if !call.is_match(text) {
                return;
            }
            let symbols = outline::symbols(p, text);
            let mut found: Vec<Entry> = Vec::new();
            for (n, l) in text.lines().enumerate() {
                let Some(m) = call.find(l) else { continue };
                let t = l.trim_start();
                if def.is_match(l) || t.starts_with('#') || t.starts_with("//") {
                    continue;
                }
                let site = (n, l[..m.start()].chars().count());
                let mut e = match enclosing(&symbols, n, None) {
                    // The declaration itself, in a language without a keyword for it.
                    Some((s, _)) if s.name == name && s.line as usize == n => continue,
                    Some((s, class)) => entry(p, text, s, class),
                    None => Entry { name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(), kind: 1, path: p.into(), line: 0, ..Default::default() },
                };
                match found.iter_mut().find(|f| f.line == e.line && f.kind == e.kind) {
                    Some(f) => f.calls += 1,
                    None => {
                        e.calls = 1;
                        e.site = Some(site);
                        found.push(e);
                    }
                }
            }
            out.lock().extend(found);
        });
        let mut v = out.into_inner();
        v.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        v
    }

    /// The functions called in the body of `name`, declared in the project.
    pub fn callees(&self, name: &str, at: (&Path, usize)) -> Vec<Entry> {
        fn all<'a>(v: &'a [Symbol], out: &mut Vec<&'a Symbol>) {
            for s in v {
                if callable(s.kind) {
                    out.push(s);
                }
                all(&s.children, out);
            }
        }
        let body = |p: &Path, line: Option<usize>| {
            let text = self.text(p)?;
            let symbols = outline::symbols(p, &text);
            let mut v = Vec::new();
            all(&symbols, &mut v);
            v.retain(|s| s.name == name);
            let s = v.iter().find(|s| Some(s.line as usize) == line).or(v.first())?;
            Some(text.lines().skip(s.line as usize + 1).take((s.end_line.saturating_sub(s.line)) as usize).collect::<Vec<_>>().join("\n"))
        };
        let text = body(at.0, Some(at.1)).or_else(|| {
            let def = Regex::new(&format!(r"\b{DEFS}{}\b", regex::escape(name))).ok()?;
            let found = parking_lot::Mutex::new(None::<PathBuf>);
            self.each(&|p, t| {
                if def.is_match(t) {
                    let mut f = found.lock();
                    if f.as_deref().is_none_or(|q| p < q) {
                        *f = Some(p.into());
                    }
                }
            });
            body(&found.into_inner()?, None)
        });
        let Some(text) = text else { return Vec::new() };
        static CALL: OnceLock<Regex> = OnceLock::new();
        let names: BTreeSet<String> = CALL.get_or_init(|| Regex::new(r"\b([A-Za-z_]\w*)\s*\(").expect("call pattern")).captures_iter(&text).map(|c| c[1].to_owned()).collect();
        if names.is_empty() {
            return Vec::new();
        }
        let list = names.iter().map(|n| regex::escape(n)).collect::<Vec<_>>().join("|");
        let Ok(def) = Regex::new(&format!(r"\b{DEFS}(?:{list})\b")) else { return Vec::new() };
        let out = parking_lot::Mutex::new(Vec::new());
        self.each(&|p, t| {
            if !def.is_match(t) {
                return;
            }
            fn walk(v: &[Symbol], class: Option<&str>, f: &mut dyn FnMut(&Symbol, Option<&str>)) {
                for s in v {
                    if callable(s.kind) {
                        f(s, class);
                    }
                    walk(&s.children, if callable(s.kind) { class } else { Some(&s.name) }, f);
                }
            }
            walk(&outline::symbols(p, t), None, &mut |s, class| {
                if names.contains(&s.name) {
                    out.lock().push(entry(p, t, s, class));
                }
            });
        });
        let mut v = out.into_inner();
        // A name declared in the same file is the one meant.
        let here: HashSet<String> = v.iter().filter(|e: &&Entry| e.path == at.0).map(|e| e.name.clone()).collect();
        v.retain(|e| e.path == at.0 || !here.contains(&e.name));
        v.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        v
    }
}

/// Marks which classes of a method hierarchy define `method`.
pub fn mark_methods(items: &mut [Entry], method: &str, overlay: &HashMap<PathBuf, String>) {
    fn class(v: &[Symbol], line: usize) -> Option<&Symbol> {
        v.iter().find_map(|s| if s.line as usize == line { Some(s) } else { class(&s.children, line) })
    }
    for e in items {
        let Some(text) = overlay.get(&e.path).cloned().or_else(|| read_text(&e.path)) else { continue };
        let symbols = outline::symbols(&e.path, &text);
        let Some(c) = class(&symbols, e.line) else { continue };
        let m = c.children.iter().find(|s| callable(s.kind) && s.name == method);
        e.defines = Some(m.is_some());
        e.site = m.map(|s| (s.line as usize, char_col(&text, s.line as usize, s.col)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "from odoo import models\n\nclass Employee(models.Model):\n    _name = 'hr.employee'\n    _inherit = [\n        'mail.thread',\n        'image.mixin',\n    ]\n\n    def write(self, vals):\n        self._sync(vals)\n        return super().write(vals)\n\n    def _sync(self, vals):\n        helper(vals)\n\ndef helper(v):\n    pass\n";
    const EXT: &str = "class EmployeeExt(models.Model):\n    _inherit = 'hr.employee'\n\n    def action(self):\n        self._sync({})\n        self._sync({})\n\nclass Manager(Employee):\n    pass\n";

    fn project(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("osiris-hier-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("base.py"), BASE).unwrap();
        std::fs::write(root.join("ext.py"), EXT).unwrap();
        root
    }

    #[test]
    fn python_classes_with_odoo_models() {
        let v = python_classes(Path::new("a.py"), BASE);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].name.as_str(), v[0].model.as_str(), v[0].line, v[0].col), ("Employee", "hr.employee", 2, 6));
        assert_eq!(v[0].inherits, ["mail.thread", "image.mixin"]);
        assert_eq!(v[0].bases, ["Model"]);
        assert_eq!(v[0].methods, [("write".to_owned(), 9), ("_sync".to_owned(), 13)]);
        assert_eq!(v[0].end, 14);
        let v = python_classes(Path::new("a.py"), "class A(\n    B, # c\n    c.D[int], metaclass=M,\n):\n    class In: pass\n    def f(self): pass\n");
        assert_eq!(v[0].bases, ["B", "D"]);
        assert_eq!(v[0].methods, [("f".to_owned(), 5)]);
    }

    #[test]
    fn types_and_methods() {
        let root = project("types");
        let i = Index::load(&root, vec![], &HashMap::new(), &AtomicBool::new(false));
        let c = i.at(&root.join("base.py"), 10, "write").unwrap();
        let e = i.root(c, Some("write"));
        assert_eq!((e.name.as_str(), e.defines, e.site), ("Employee", Some(true), Some((9, 0))));
        let subs = i.level(&e, false, Some("action"));
        assert_eq!(subs.iter().map(|s| (s.name.as_str(), s.defines)).collect::<Vec<_>>(), [("EmployeeExt", Some(true)), ("Manager", Some(false))]);
        let up = i.level(&subs[0], true, None);
        assert_eq!(up.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Employee", "Model"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn calls_by_name() {
        let root = project("calls");
        let at = root.join("base.py");
        let (none, stop) = (HashMap::new(), AtomicBool::new(false));
        let f = Files { root: &root, path: &at, excluded: vec![], overlay: &none, cancel: &stop };
        let v = f.callers("_sync");
        let got: Vec<_> = v.iter().map(|e| (e.name.as_str(), e.detail.as_str(), e.calls, e.site)).collect();
        assert_eq!(got, [("write", "Employee", 1, Some((10, 13))), ("action", "EmployeeExt", 2, Some((4, 13)))]);
        let v = f.callees("write", (&at, 9));
        assert_eq!(v.iter().map(|e| (e.name.as_str(), e.line)).collect::<Vec<_>>(), [("write", 9), ("_sync", 13)]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
