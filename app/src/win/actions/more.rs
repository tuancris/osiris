use super::*;
use crate::model::editor::{Document, EditKind};
use crate::win::{sys, with_app};
pub(super) fn supports(c: &str) -> bool {
    matches!(
        c,
        "analyze.inspectFile"
            | "view.showBytecode"
            | "navigate.methodHierarchy"
            | "navigate.recentLocations"
            | "navigate.gotoTest"
            | "navigate.lastEditLocation"
            | "navigate.nextEditLocation"
            | "navigate.relatedSymbol"
            | "editor.contextInfo"
            | "code.cyclicExpandWord"
            | "code.cyclicExpandWordBackward"
            | "code.moveStatementUp"
            | "code.moveStatementDown"
            | "code.moveElementLeft"
            | "code.moveElementRight"
            | "code.autoIndentLines"
            | "build.compileFile"
            | "build.rebuildProject"
            | "analyze.stackTrace"
            | "http.newRequest"
            | "toolwindow.maximize"
            | "toolwindow.jumpToLast"
            | "editor.maximizeInSplit"
            | "navigate.typeHierarchy"
            | "navigate.superMethod"
            | "vcs.applyPatchFromClipboard"
            | "vcs.shelve"
            | "vcs.showShelf"
    )
}
#[derive(Default)]
pub(crate) struct History {
    pub last_tool: Option<Tool>,
    pub patch: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    pub max: Option<([Option<Tool>; 3], [f32; 3])>,
    pub split: Option<std::collections::BTreeMap<u64, bool>>,
    edits: Vec<(PathBuf, usize)>,
    cursor: usize,
    cycle: Option<(PathBuf, u64, usize, String, usize)>,
}
impl App {
    pub fn mark_edit(&mut self) {
        let Some(d) = self.doc().map(|d| &d.doc) else { return };
        let Some(p) = d.path.clone() else { return };
        let line = d.line_col(d.caret).0;
        let h = &mut self.menu_history;
        h.edits.truncate(h.cursor);
        if h.edits.last() != Some(&(p.clone(), line)) {
            h.edits.push((p, line))
        }
        if h.edits.len() > 80 {
            h.edits.remove(0);
        }
        h.cursor = h.edits.len()
    }
}
fn cycle(a: &mut App, back: bool) {
    let Some(d) = a.doc().map(|d| &d.doc) else { return };
    let Some(p) = d.path.clone() else { return };
    let is_word = |c: char| c == '_' || c.is_alphanumeric();
    let mut start = d.caret;
    while start > 0 && is_word(d.rope.char(start - 1)) {
        start -= 1
    }
    if start == d.caret {
        return;
    }
    let mut prefix = d.rope.slice(start..d.caret).to_string();
    let mut i = 0;
    if let Some((file, v, s, seed, prev)) = &a.menu_history.cycle
        && p == *file
        && *v == d.version
        && *s == start
    {
        prefix = seed.clone();
        i = *prev + 1
    }
    let from = start.saturating_sub(64000);
    let to = (d.caret + 64000).min(d.rope.len_chars());
    let text = format!("{} {}", d.rope.slice(from..start), d.rope.slice(d.caret..to));
    let mut seen = std::collections::HashSet::new();
    let mut words = text
        .split(|c| !is_word(c))
        .filter(|w| w.starts_with(&prefix) && w.len() > prefix.len() && seen.insert(*w))
        .collect::<Vec<_>>();
    if words.is_empty() {
        a.flash("No matching words");
        return;
    }
    if back {
        words.reverse()
    }
    let d = &mut a.doc_mut().unwrap().doc;
    d.anchor = start;
    d.insert(words[i % words.len()], EditKind::Other);
    a.menu_history.cycle = Some((p, d.version, start, prefix, i));
    a.rehighlight();
    a.ensure_caret_visible()
}
/// Ctrl+Shift+Up / Down.
pub(crate) fn move_statement(d: &mut Document, down: bool) {
    transform(d, if down { "code.moveStatementDown" } else { "code.moveStatementUp" })
}
fn transform(d: &mut Document, c: &str) {
    let (s, e) = d.selection();
    let first = d.line_col(s).0;
    let last = d.line_col(e.saturating_sub(1).max(s)).0;
    let text = d.line_text(first);
    let pad = |s: &str| s.chars().take_while(|ch| ch.is_whitespace()).collect::<String>();
    if c == "code.autoIndentLines" {
        let mut prev = first.checked_sub(1).map(|i| d.line_text(i)).unwrap_or_default();
        let mut edits = Vec::new();
        for l in first..=last {
            let cur = d.line_text(l);
            if cur.trim().is_empty() {
                continue;
            }
            let mut indent = pad(&prev);
            if prev.trim_end().ends_with([':', '{', '[', '(']) {
                indent.push_str(&d.indent)
            }
            if cur.trim_start().starts_with(['}', ']', ')']) && indent.ends_with(&d.indent) {
                indent.truncate(indent.len() - d.indent.len())
            }
            prev = format!("{indent}{}", cur.trim_start());
            edits.push((d.pos(l, 0), d.pos(l, d.line_len(l)), prev.clone()))
        }
        d.replace_ranges(&edits);
        return;
    }
    if c.starts_with("code.moveStatement") {
        d.refresh_regions();
        if d.path.is_none() && text.trim_end().ends_with(':') {
            d.regions = crate::model::editor::fold::compute_regions(&d.rope, true);
        }
        let bottom = d.region_at(first).map_or(last, |r| r.end.max(last));
        let down = c.ends_with("Down");
        if down && bottom + 1 >= d.line_count() || !down && first == 0 {
            return;
        }
        let (lo, mid, hi) = if down {
            (first, bottom + 1, d.region_at(bottom + 1).map_or(bottom + 1, |r| r.end))
        } else {
            (d.regions.iter().filter(|r| r.end == first - 1).map(|r| r.start).min().unwrap_or(first - 1), first, bottom)
        };
        let out = (mid..=hi).chain(lo..mid).map(|l| d.line_text(l)).collect::<Vec<_>>().join("\n");
        d.replace_ranges(&[(d.pos(lo, 0), d.pos(hi, d.line_len(hi)), out)]);
        let pos = d.pos(if down { lo + hi - mid + 1 } else { lo }, 0);
        d.caret = pos;
        d.anchor = pos;
        return;
    }
    let mut depth = 0;
    let mut quote = None;
    let mut escaped = false;
    let mut cuts = vec![];
    let col = d.line_col(s).1;
    let mut level = 0;
    for (i, ch) in text.chars().enumerate() {
        if i == col {
            level = depth
        }
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escaped = true
            } else if ch == q {
                quote = None
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => {
                depth += 1;
                cuts.push((depth, i, '('))
            }
            ')' | ']' | '}' => {
                cuts.push((depth, i, ')'));
                depth -= 1
            }
            ',' => cuts.push((depth, i, ',')),
            _ => {}
        }
    }
    if quote.is_some() || depth != 0 {
        return;
    }
    let mut bounds = vec![(0, '(')];
    bounds.extend(cuts.into_iter().filter(|(dep, _, _)| *dep == level).map(|(_, i, k)| (i + 1, k)));
    bounds.push((text.chars().count() + 1, ')'));
    let i = bounds.partition_point(|&(v, _)| v <= col);
    let j = if c.ends_with("Right") { i } else { i.saturating_sub(1) };
    if j == 0 || j + 1 >= bounds.len() || bounds[j].1 != ',' {
        return;
    }
    let segment = |lo: usize, hi: usize| {
        let base = d.pos(first, 0);
        let t = d.rope.slice(base + lo..base + hi).to_string();
        let a = base + lo + pad(&t).chars().count();
        (a, a + t.trim().chars().count(), t.trim().to_owned())
    };
    let (a, b, x) = segment(bounds[j - 1].0, bounds[j].0 - 1);
    let (f, g, y) = segment(bounds[j].0, bounds[j + 1].0 - 1);
    if !x.is_empty() && !y.is_empty() {
        d.replace_ranges(&[(a, b, y), (f, g, x)])
    }
}
pub(super) fn execute(c: &'static str) {
    with_app(|a| match c {
        "analyze.inspectFile" => {
            a.lsp_sync();
            let Some(path) = a.doc().and_then(|d| d.doc.path.clone()) else { return };
            let entries = a
                .ide
                .diags
                .get(&path)
                .into_iter()
                .flatten()
                .map(|d| {
                    m(
                        &format!("{}: {}", d.line + 1, d.message.lines().next().unwrap_or("")),
                        Action::Location(path.clone(), d.line as usize),
                    )
                })
                .collect::<Vec<_>>();
            if entries.is_empty() {
                a.flash("No diagnostics available for this file")
            } else {
                a.open_menu(entries, a.mouse.0, a.mouse.1)
            }
        }
        "navigate.lastEditLocation" | "navigate.nextEditLocation" => {
            let h = &mut a.menu_history;
            if c.contains("last") {
                h.cursor = h.cursor.saturating_sub(1)
            } else if h.cursor + 1 < h.edits.len() {
                h.cursor += 1
            }
            if let Some((p, l)) = h.edits.get(h.cursor).cloned() {
                a.goto(&p, l, 0)
            } else {
                a.flash("No edit location")
            }
        }
        "navigate.recentLocations" => {
            let items = a.nav.recent();
            if items.is_empty() { a.flash("No recent locations") } else { a.open_menu(items, a.mouse.0, a.mouse.1) }
        }
        "navigate.gotoTest" | "navigate.relatedSymbol" => {
            let Some(path) = a.doc().and_then(|d| d.doc.path.as_ref()) else { return };
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let name = stem.trim_start_matches("test_").trim_end_matches("_test").trim_end_matches("Test");
            let names = [name.to_owned(), format!("test_{name}"), format!("{name}_test"), format!("{name}Test")];
            let items = a
                .files
                .lock()
                .iter()
                .filter(|p| {
                    *p != path
                        && p.file_stem().and_then(|v| v.to_str()).is_some_and(|t| {
                            if c.ends_with("Test") { names.iter().any(|n| n == t) && t != stem } else { t == stem }
                        })
                })
                .take(80)
                .map(|p| MenuItem::new(p.display().to_string(), Action::Location(p.clone(), 0)))
                .collect::<Vec<_>>();
            if items.is_empty() {
                a.flash("No related file in the project index")
            } else {
                a.open_menu(items, a.mouse.0, a.mouse.1)
            }
        }
        "editor.contextInfo" => {
            if let Some(d) = a.doc_mut() {
                d.doc.refresh_regions();
                let line = d.doc.line_col(d.doc.caret).0;
                let info = d
                    .doc
                    .regions
                    .iter()
                    .filter(|r| r.start <= line && line <= r.end)
                    .map(|r| d.doc.line_text(r.start).trim().to_owned())
                    .collect::<Vec<_>>()
                    .join(" > ");
                a.flash(if info.is_empty() { "Top level".to_owned() } else { info })
            }
        }
        "code.cyclicExpandWord" | "code.cyclicExpandWordBackward" => cycle(a, c.ends_with("Backward")),
        _ if c.starts_with("code.") => {
            if let Some(d) = a.doc_mut() {
                transform(&mut d.doc, c);
                a.rehighlight();
                a.ensure_caret_visible()
            }
        }
        "toolwindow.jumpToLast" => {
            if let Some(t) = a.menu_history.last_tool {
                a.show_tool(t)
            } else {
                a.flash("No previous tool window")
            }
        }

        "toolwindow.maximize" => toggle_maximize(a),
        "editor.maximizeInSplit" => {
            if a.menu_history.split.is_some() {
                a.split = a.menu_history.split.take()
            } else {
                a.menu_history.split = a.split.take()
            }
        }

        "http.newRequest" => {
            a.open_dialog(Box::new(InputDialog::new("New HTTP Request", "File name:", "request.http", |a, s| {
                let Some(root) = a.project.clone() else { return };
                if !project_menu::valid_name(&s) || !s.ends_with(".http") {
                    a.flash("Enter a .http file name");
                    return;
                }
                let path = root.join(s);
                use std::io::Write;
                match std::fs::File::create_new(&path).and_then(|mut f| {
                    f.write_all(b"### Request\nGET http://localhost:8069/\nAccept: application/json\n")
                }) {
                    Ok(()) => {
                        a.open_file(&path);
                        a.refresh_tree_keep()
                    }
                    Err(e) => a.flash(e.to_string()),
                }
            })))
        }
        "analyze.stackTrace" => {
            let text = sys::clipboard_get(a.hwnd).unwrap_or_default();
            let items = text
                .lines()
                .filter_map(|line| {
                    let (p, n) = line.trim().strip_prefix("File \"")?.split_once("\", line ")?;
                    let n = n.split(',').next()?.parse::<usize>().ok()?;
                    Some(m(line.trim(), Action::Location(p.into(), n.saturating_sub(1))))
                })
                .collect::<Vec<_>>();
            if items.is_empty() {
                a.flash("Copy a Python traceback to the clipboard first")
            } else {
                a.open_menu(items, a.mouse.0, a.mouse.1)
            }
        }
        _ => backend(a, c),
    });
}
fn backend(a: &mut App, c: &str) {
    let Some(root) = a.project.clone() else { return };
    if c.starts_with("vcs.") {
        let Some(repo) = a.vcs_root.clone() else {
            a.flash("Choose a repository");
            return;
        };
        match c {
            "vcs.applyPatchFromClipboard" => {
                let Some(patch) = sys::clipboard_get(a.hwnd) else { return };
                if !patch.contains("--- ") || !patch.contains("+++ ") {
                    a.flash("Copy a unified diff first");
                    return;
                }
                let preview = patch.lines().filter(|s| s.starts_with("+++ ")).take(4).collect::<Vec<_>>().join("\n");
                a.open_dialog(Box::new(ConfirmDialog::new(
                    "Apply Patch",
                    &format!("Apply clipboard patch to {}?\n{}", repo.display(), preview),
                    "Apply",
                    move |a| {
                        if a.vcs_root.as_ref() != Some(&repo) || a.docs.iter().any(|d| d.doc.dirty()) {
                            a.flash("Check repository and save changes first");
                            return;
                        }
                        let (tx, rx) = std::sync::mpsc::channel();
                        a.menu_history.patch = Some(rx);
                        let wake = a.notify();
                        std::thread::spawn(move || {
                            let result = crate::win::vcs::git::git_with(&repo, &["apply", "-"], &[], Some(&patch));
                            let _ = tx.send(result);
                            wake()
                        });
                    },
                )))
            }
            "vcs.shelve" => a.open_dialog(Box::new(InputDialog::new(
                "Shelve Changes",
                "Stash tracked changes as a shelf entry:",
                "changes",
                move |a, v| {
                    if a.vcs_root.as_ref() == Some(&repo) {
                        a.git_stream(&["stash", "push", "-m", &format!("Osiris Shelf: {v}")])
                    }
                },
            ))),
            _ => a.git_stream(&["stash", "list", "--grep=Osiris Shelf:"]),
        }
        return;
    }
    if c.starts_with("navigate.") {
        a.hierarchy(c);
        return;
    }
    let file = a.doc().and_then(|d| d.doc.path.clone());
    let ext = file.as_ref().and_then(|p| p.extension()).and_then(|v| v.to_str()).unwrap_or_default();
    let mut args = Vec::new();
    let program = if c == "view.showBytecode" {
        let Some(f) = file.as_ref().filter(|_| ext == "java" || ext == "class") else {
            a.flash("Select a Java file");
            return;
        };
        let target = f.with_extension("class");
        let mut found = if target.is_file() { Some(target.clone()) } else { None };
        for src in ["src/main/java", "src/test/java"] {
            if let Ok(rel) = target.strip_prefix(root.join(src)) {
                let test = src.contains("test");
                for out in if test {
                    ["target/test-classes", "build/classes/java/test"]
                } else {
                    ["target/classes", "build/classes/java/main"]
                } {
                    let p = root.join(out).join(rel);
                    if p.is_file() {
                        found = Some(p);
                        break;
                    }
                }
            }
        }
        let Some(p) = found else {
            a.flash("Compile this Java class first");
            return;
        };
        args.extend(["-c".into(), "-p".into(), p.to_string_lossy().into_owned()]);
        PathBuf::from("javap")
    } else {
        a.save_all();
        if a.docs.iter().any(|d| d.doc.dirty()) {
            return;
        }
        if c == "build.rebuildProject" {
            if root.join("Cargo.toml").is_file() {
                args.push("build".into());
                args.push("--workspace".into());
                PathBuf::from("cargo")
            } else if root.join("pom.xml").is_file() {
                args.extend(["clean".into(), "compile".into()]);
                PathBuf::from("mvn")
            } else if root.join("build.gradle").is_file() || root.join("build.gradle.kts").is_file() {
                args.extend(["clean".into(), "build".into()]);
                PathBuf::from("gradle")
            } else {
                args.extend([
                    "-m".into(),
                    "compileall".into(),
                    "-f".into(),
                    "-q".into(),
                    "-x".into(),
                    r"[/\\](\.venv|venv|\.git|node_modules|target|\.osiris)[/\\]".into(),
                    ".".into(),
                ]);
                crate::model::run::python_for(&root)
            }
        } else {
            let Some(f) = file.as_ref() else { return };
            let cmd = match ext {
                "py" | "pyw" => {
                    args.extend(["-m".into(), "py_compile".into()]);
                    crate::model::run::python_for(&root)
                }
                "java" => "javac".into(),
                "c" | "cc" | "cpp" => {
                    args.push("-c".into());
                    if ext == "c" { "clang".into() } else { "clang++".into() }
                }
                _ => {
                    a.flash("Recompile supports Python, Java and C/C++");
                    return;
                }
            };
            args.push(f.to_string_lossy().into_owned());
            cmd
        }
    };
    a.archive_run();
    a.runner.start(c.into(), program, args, &root, a.notify());
    a.bottom_tool = Some(Tool::Run);
}
#[test]
fn moves_elements() {
    let mut d = Document::from_text(None, "f(a, nested(x,y), z)");
    d.caret = 2;
    d.anchor = 2;
    transform(&mut d, "code.moveElementRight");
    assert_eq!(d.rope.to_string(), "f(nested(x,y), a, z)");
    let mut d = Document::from_text(None, "if ok:\n    run()\ndone()");
    transform(&mut d, "code.moveStatementDown");
    assert_eq!(d.rope.to_string(), "done()\nif ok:\n    run()");
    let mut py = Document::from_text(Some("sample.py".into()), "if ok:\n    run()\ndone()");
    transform(&mut py, "code.moveStatementDown");
    assert_eq!(py.rope.to_string(), d.rope.to_string());
}

/// Maximize Tool Window (Ctrl+Shift+'): the last active one alone, and back.
pub(crate) fn toggle_maximize(a: &mut App) {
        if let Some(([l, r, b], [x, y, z])) = a.menu_history.max.take() {
            a.left_tool = l;
            a.right_tool = r;
            a.bottom_tool = b;
            a.project_w = x;
            a.right_w = y;
            a.bottom_h = z
        } else if let Some(t) = a.menu_history.last_tool.or(a.bottom_tool).or(a.left_tool) {
            a.menu_history.max =
                Some(([a.left_tool, a.right_tool, a.bottom_tool], [a.project_w, a.right_w, a.bottom_h]));
            a.left_tool = None;
            a.right_tool = None;
            a.bottom_tool = None;
            a.show_tool(t);
            if a.bottom_tool == Some(t) {
                a.bottom_h = (a.height - 140.).max(120.)
            } else if a.left_tool == Some(t) {
                a.project_w = a.width - 150.
            } else {
                a.right_w = a.width - 150.
            }
        }
}
