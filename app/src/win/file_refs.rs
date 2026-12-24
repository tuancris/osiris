//! References to files that are moved, renamed or deleted: Python imports, and names or paths in
//! strings, comments and data files (an Odoo manifest's `'views/a.xml'`).

use crate::model::highlight::languages;
use crate::model::lsp::{FileEdits, TextEdit};
use ide_core::FileEdit;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Moves = Vec<(PathBuf, PathBuf)>;

fn is_python(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "py" || e == "pyi")
}

/// Where Python imports start for `p`: the nearest marked source root, else the project.
fn base<'a>(root: &'a Path, sources: &'a [PathBuf], p: &Path) -> &'a Path {
    sources.iter().filter(|s| p.starts_with(s)).max_by_key(|s| s.components().count()).map_or(root, |s| s.as_path())
}

/// The dotted name of a module or package (`a.b` for `a/b.py` and `a/b/__init__.py`).
fn module(base: &Path, p: &Path, dir: bool) -> Option<String> {
    let rel = p.strip_prefix(base).ok()?;
    let rel = if dir { rel.to_path_buf() } else { rel.with_extension("") };
    let mut parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    if !dir && parts.last().is_some_and(|l| l == "__init__") { parts.pop(); }
    let valid = |s: &String| s.chars().next().is_some_and(|c| !c.is_ascii_digit()) && s.chars().all(|c| c == '_' || c.is_alphanumeric());
    (!parts.is_empty() && parts.iter().all(valid)).then(|| parts.join("."))
}

fn package(base: &Path, p: &Path) -> String {
    let m = module(base, p, false).unwrap_or_default();
    if p.file_stem().is_some_and(|s| s == "__init__") { m } else { m.rsplit_once('.').map(|m| m.0.to_owned()).unwrap_or_default() }
}

fn moved(p: &Path, moves: &Moves) -> PathBuf {
    moves.iter().find_map(|(a, b)| p.strip_prefix(a).ok().map(|r| if r.as_os_str().is_empty() { b.clone() } else { b.join(r) })).unwrap_or_else(|| p.into())
}

fn files(root: &Path) -> impl Iterator<Item = PathBuf> {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules" | ".venv" | "venv" | "__pycache__")))
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
}

fn python(root: &Path, sources: &[PathBuf], moves: &Moves, out: &mut BTreeMap<PathBuf, Vec<TextEdit>>) {
    let renames: Vec<(String, String)> = moves
        .iter()
        .filter(|(a, _)| a.is_dir() || is_python(a) && a.file_stem().is_some_and(|s| s != "__init__"))
        .filter_map(|(a, b)| Some((module(base(root, sources, a), a, a.is_dir())?, module(base(root, sources, b), b, a.is_dir())?)))
        .filter(|(a, b)| a != b)
        .collect();
    if renames.is_empty() { return }
    let names: Vec<&str> = renames.iter().map(|r| r.0.rsplit('.').next().unwrap_or(&r.0)).collect();
    for p in files(root).filter(|p| is_python(p)) {
        let to = moved(&p, moves);
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        if to == p && !names.iter().any(|n| text.contains(n)) { continue }
        let edits = languages().syntax.python_import_edits(&text, &package(base(root, sources, &p), &p), &package(base(root, sources, &to), &to), &renames);
        if !edits.is_empty() { out.entry(p).or_default().extend(edits.into_iter().map(convert)) }
    }
}

fn convert(e: ide_core::TextEdit) -> TextEdit {
    TextEdit { start: (e.range.start.line, e.range.start.col), end: (e.range.end.line, e.range.end.col), text: e.new_text }
}

/// Names and paths in text: the file's name, its project path, and its path below the folder
/// that holds both places (`views/a.xml` → `data/a.xml` inside one Odoo module).
fn text(root: &Path, moves: &Moves, out: &mut BTreeMap<PathBuf, Vec<TextEdit>>) {
    let all: Vec<_> = moves.iter().map(|(a, b)| ide_core::FileMove { from: a.clone().into(), to: b.clone().into() }).collect();
    let mut pairs = ide_workspace::text_refs::move_replacements(root, &Default::default(), &all);
    for (a, b) in moves {
        let slashes = |p: &Path| p.to_string_lossy().replace('\\', "/");
        for up in a.ancestors().skip(2).take_while(|d| d.starts_with(root)) {
            let (Ok(x), Ok(y)) = (a.strip_prefix(up), b.strip_prefix(up)) else { continue };
            let (x, y) = (slashes(x), slashes(y));
            if x != y && !pairs.iter().any(|p| p.0 == x) { pairs.push((x, y)) }
        }
    }
    pairs.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    let found = ide_workspace::text_refs::find_text_occurrences(root, &["node_modules".into(), ".venv".into(), "venv".into()], &pairs, &|| false);
    for f in found.files {
        let FileEdit::Edit { path, edits, .. } = f else { continue };
        let list = out.entry(path.to_path_buf()).or_default();
        for e in edits.into_iter().map(convert) {
            if !list.iter().any(|o| e.start < o.end && o.start < e.end) { list.push(e) }
        }
    }
}

/// The edits that keep references right after `moves`, by file (paths before the move).
pub fn collect(root: &Path, sources: &[PathBuf], moves: &Moves, imports: bool, occurrences: bool) -> Vec<FileEdits> {
    let mut out = BTreeMap::new();
    if imports { python(root, sources, moves, &mut out) }
    if occurrences { text(root, moves, &mut out) }
    out.into_iter().filter(|(_, e)| !e.is_empty()).map(|(path, edits)| FileEdits { path, edits }).collect()
}

/// Where other files use `paths`: (file, line, the line's text).
pub fn usages(root: &Path, sources: &[PathBuf], paths: &[PathBuf]) -> Vec<(PathBuf, usize, String)> {
    let moves: Moves = paths.iter().map(|p| {
        let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        (p.clone(), p.with_file_name(format!("osiris_deleted_{}{ext}", p.file_stem().unwrap_or_default().to_string_lossy())))
    }).collect();
    let mut out = vec![];
    for f in collect(root, sources, &moves, true, true) {
        if paths.iter().any(|p| f.path.starts_with(p)) { continue }
        let Ok(text) = std::fs::read_to_string(&f.path) else { continue };
        let mut lines: Vec<usize> = f.edits.iter().map(|e| e.start.0 as usize).collect();
        lines.sort();
        lines.dedup();
        out.extend(lines.into_iter().map(|l| (f.path.clone(), l, text.lines().nth(l).unwrap_or("").trim().to_owned())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odoo_module_references_follow_a_move() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        for p in ["hr/models", "hr/views", "hr/data"] { std::fs::create_dir_all(r.join(p)).unwrap() }
        let put = |p: &str, s: &str| std::fs::write(r.join(p), s).unwrap();
        put("hr/__init__.py", "from . import models\n");
        put("hr/models/__init__.py", "from . import employee\nfrom . import other\n");
        put("hr/models/employee.py", "from .other import x\n");
        put("hr/models/other.py", "x = 1\n");
        put("hr/__manifest__.py", "{'data': ['views/a.xml', 'views/b.xml']}\n");
        put("hr/views/a.xml", "<odoo/>");
        let at = |p: &str| r.join(p);
        let e = collect(r, &[], &vec![(at("hr/models/employee.py"), at("hr/models/worker.py"))], true, true);
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!((e[0].edits[0].text.as_str(), e[0].edits[0].start.0), ("worker as employee", 0), "the module keeps its name in this file");
        let e = collect(r, &[], &vec![(at("hr/views/a.xml"), at("hr/data/a.xml"))], true, true);
        assert_eq!((e.len(), e[0].edits[0].text.as_str()), (1, "data/a.xml"));
        let u = usages(r, &[], &[at("hr/models/employee.py")]);
        assert_eq!(u.len(), 1);
        assert_eq!((u[0].1, u[0].2.as_str()), (0, "from . import employee"));
        assert_eq!(usages(r, &[], &[at("hr/views/a.xml")]).len(), 1);
        assert!(usages(r, &[], &[at("hr/__manifest__.py")]).is_empty());
    }
}
