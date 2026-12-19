use super::*;
use crate::model::{editor::EditKind, lsp::Completion};
pub fn definition_fallback(a: &mut App, _: &str) {
    a.open_popup()
}
pub fn path_command(a: &mut App, _: &'static str, p: PathBuf) {
    a.open_file(&p)
}
pub fn quick_view(a: &mut App, p: &Path, line: usize) {
    let text = a
        .docs
        .iter()
        .find(|d| d.doc.path.as_deref() == Some(p))
        .map(|d| d.doc.rope.to_string())
        .or_else(|| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let excerpt = text.lines().skip(line).take(15).collect::<Vec<_>>().join("\n");
    sys::info(a.hwnd, &format!("{}:{}", p.display(), line + 1), &excerpt)
}
pub fn source_definition(a: &mut App, p: &Path, line: usize, col: usize) {
    a.goto(p, line, col)
}
pub fn smart_filter(before: &str, mut items: Vec<Completion>) -> Vec<Completion> {
    let hint = before.split_once('=').and_then(|(s, _)| s.rsplit_once(':')).map(|(_, s)| s.trim()).unwrap_or("");
    if !hint.is_empty() {
        items.sort_by_key(|x| !x.detail.contains(hint))
    }
    items
}
pub fn word_completion(a: &mut App) {
    let Some(d) = a.doc() else { return };
    let d = &d.doc;
    let prefix = d
        .rope
        .slice(..d.caret)
        .chars()
        .reversed()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    let text = d.rope.to_string();
    if let Some(w) = text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .find(|w| w.len() > prefix.len() && w.starts_with(&prefix) && !prefix.is_empty())
    {
        a.doc_mut().unwrap().doc.insert(&w[prefix.len()..], EditKind::Other)
    } else {
        a.flash("No matching identifier")
    }
}
pub fn run_artifact(a: &mut App, _: &Path) {
    a.show_tool(Tool::Build);
    a.with_panel(Tool::Build, |p, a| p.action(a, 4));
}
pub fn run(a: &mut App, c: &'static str) {
    match c {
        "build.buildArtifacts" => run_artifact(a, Path::new(".")),
        "find.structural" | "find.replaceStructural" => a.open_dialog(Box::new(InputDialog::new(
            "Structural Search",
            "Current file pattern (e.g. print($X))",
            "",
            move |a, q| {
                if c == "find.structural" {
                    search(a, q, None)
                } else {
                    a.open_dialog(Box::new(InputDialog::new(
                        "Replace Structurally",
                        "Replacement template",
                        "",
                        move |a, r| search(a, q.clone(), Some(r)),
                    )))
                }
            },
        ))),
        "code.generate" => {
            a.open_dialog(Box::new(InputDialog::new("Generate Python method", "Method name", "", |a, n| {
                if regex::Regex::new("^[A-Za-z_][A-Za-z_0-9]*$").unwrap().is_match(&n)
                    && let Some(d) = a.doc_mut()
                {
                    let l = d.doc.line_col(d.doc.caret).0;
                    let indent = d.doc.line_text(l).chars().take_while(|c| c.is_whitespace()).collect::<String>();
                    d.doc.insert(&format!("def {n}(self):\n{indent}    pass"), EditKind::Other)
                } else {
                    a.flash("Invalid method name")
                }
            })))
        }
        "code.rearrange" => {
            if let Some(d) = a.doc_mut() {
                let s = d.doc.selected_text();
                if s.is_empty() {
                    a.flash("Select the declarations to sort first");
                    return;
                }
                match rearrange(&s) {
                    Some(out) => d.doc.insert(&out, EditKind::Other),
                    None => a.flash("Select complete declarations of the same indentation"),
                }
            }
        }
        "refactor.safeDelete" => check_delete(a, false),
        _ => a.flash("Select a source file"),
    }
}
fn search(a: &mut App, pattern: String, replacement: Option<String>) {
    use ide_analysis::*;
    let Some(d) = a.doc() else { return };
    let Some(p) = d.doc.path.clone() else {
        a.flash("Save the file first");
        return;
    };
    let rope = d.doc.rope.clone();
    spawn(a, move || {
        let l = crate::model::highlight::languages();
        let lang = l.detect(&p, None);
        let q = StructuralQuery { pattern, language: lang.clone(), replacement, max_matches: 5000 };
        let files = [SourceFile { path: p.clone(), rel_path: p.display().to_string() }];
        let hits = std::sync::Mutex::new(Vec::new());
        let r = search_structurally(
            &l.syntax,
            &files,
            &|_| Some((lang.clone(), rope.to_string())),
            &q,
            &ide_core::CancellationToken::new(),
            &|f| hits.lock().unwrap().extend(f.matches),
        );
        let hits = hits.into_inner().unwrap();
        Box::new(move |a| {
            if let Err(e) = r {
                a.flash(e.to_string());
                return;
            }
            let Some(first) = hits.first() else {
                a.flash("No structural matches");
                return;
            };
            let Some(d) = a.doc_mut().filter(|d| d.doc.path.as_ref() == Some(&p) && d.doc.rope == rope) else {
                a.flash("Editor changed. Search again");
                return;
            };
            let pos = |line: u32, col: u32| {
                let base = rope.line_to_char(line as usize);
                rope.utf16_cu_to_char(rope.char_to_utf16_cu(base) + col as usize)
            };
            let edits = hits
                .iter()
                .map(|m| {
                    let r = &m.range;
                    (
                        pos(r.start.line, r.start.col),
                        pos(r.end.line, r.end.col),
                        m.replacement.clone().unwrap_or_default(),
                    )
                })
                .collect::<Vec<_>>();
            if q.replacement.is_none() {
                d.doc.anchor = edits[0].0;
                d.doc.caret = edits[0].1;
                a.flash(format!("{} matches, first at line {}", hits.len(), first.range.start.line + 1));
                return;
            }
            if edits.windows(2).any(|v| v[0].1 > v[1].0) {
                a.flash("Overlapping matches");
                return;
            }
            a.open_dialog(Box::new(ConfirmDialog::new(
                "Replace Structurally",
                &format!("Replace {} matches? {} -> {}", hits.len(), first.text, edits[0].2),
                "Replace",
                move |a| {
                    if let Some(d) = a.doc_mut()
                        && d.doc.path.as_ref() == Some(&p)
                        && d.doc.rope == rope
                    {
                        d.doc.replace_ranges(&edits)
                    }
                },
            )))
        })
    })
}

fn rearrange(s: &str) -> Option<String> {
    let re = regex::Regex::new(
        r"^(?:(?:pub|async|static|export)\s+)*(?:def|class|fn|struct|function|interface|enum)\s+(\w+)",
    )
    .ok()?;
    let mut blocks: Vec<(String, Vec<&str>)> = vec![];
    let mut pending = vec![];
    let indent = s.lines().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min()?;
    for l in s.lines() {
        let t = l.trim_start();
        if t.is_empty() || l.len() - t.len() > indent || t == "}" || t == "};" {
            if !pending.is_empty() || blocks.is_empty() { pending.push(l) } else { blocks.last_mut()?.1.push(l) }
        } else if t.starts_with(['#', '@']) || t.starts_with("//") {
            pending.push(l)
        } else {
            let key = re.captures(t)?[1].to_owned();
            pending.push(l);
            blocks.push((key, std::mem::take(&mut pending)));
        }
    }
    if !pending.is_empty() || blocks.len() < 2 {
        return None;
    }
    blocks.sort_by(|a, b| a.0.cmp(&b.0));
    let sep = if s.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = blocks.into_iter().flat_map(|x| x.1).collect::<Vec<_>>().join(sep);
    if s.ends_with('\n') {
        out.push_str(sep)
    }
    Some(out)
}

fn references(
    root: &Path,
    excluded: &[PathBuf],
    open: &[(PathBuf, String)],
    re: &regex::Regex,
) -> Result<Option<PathBuf>, String> {
    let skip = |p: &Path| excluded.iter().any(|x| p.starts_with(x));
    for (p, text) in open {
        if !skip(p) && re.is_match(text) {
            return Ok(Some(p.clone()));
        }
    }
    for e in ignore::WalkBuilder::new(root).follow_links(false).build() {
        let e = e.map_err(|e| e.to_string())?;
        let p = e.path();
        if !e.file_type().is_some_and(|t| t.is_file()) || skip(p) || open.iter().any(|(x, _)| x == p) {
            continue;
        }
        if !matches!(
            p.extension().and_then(|s| s.to_str()),
            Some(
                "py" | "xml"
                    | "js"
                    | "ts"
                    | "tsx"
                    | "jsx"
                    | "java"
                    | "rs"
                    | "go"
                    | "cpp"
                    | "h"
                    | "c"
                    | "cs"
                    | "rb"
                    | "php"
                    | "kt"
                    | "json"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "html"
                    | "sql"
                    | "vue"
                    | "css"
                    | "swift"
                    | "sh"
            )
        ) {
            continue;
        }
        let err = |e: std::io::Error| format!("{}: {e}", p.display());
        if p.metadata().map_err(err)?.len() > 16 * 1024 * 1024 {
            return Err(format!("Too large to check: {}", p.display()));
        }
        if re.is_match(&std::fs::read_to_string(p).map_err(err)?) {
            return Ok(Some(p.to_owned()));
        }
    }
    Ok(None)
}

pub(super) fn check_delete(a: &mut App, tree: bool) {
    let Some(root) = a.project.clone() else {
        a.flash("Open a project to check references");
        return;
    };
    let mut editor = None;
    let (paths, names) = if tree {
        let paths = tree_paths(a);
        if paths.is_empty() || paths.iter().any(|p| p == &root || !p.starts_with(&root)) {
            a.flash("Select files inside the project");
            return;
        }
        let names = paths.iter().filter_map(|p| p.file_stem()?.to_str().map(regex::escape)).collect::<Vec<_>>();
        (paths, names)
    } else {
        let Some(d) = a.doc().map(|d| &d.doc) else { return };
        let Some(p) = d.path.clone() else { return };
        let s = d.selected_text();
        let pattern = regex::Regex::new(
            r"^\s*(?:(?:pub|async|static|export|def|class|fn|struct|function|let|const|var|mut)\s+)*([_\p{L}]\w*)",
        )
        .unwrap();
        let Some(cap) = pattern.captures(&s) else {
            a.flash("Select the declaration to check");
            return;
        };
        let name = regex::escape(&cap[1]);
        editor = Some((p, d.selection(), d.rope.clone()));
        (vec![], vec![name])
    };
    if names.is_empty() {
        return;
    }
    let Ok(re) = regex::Regex::new(&format!(r"\b(?:{})\b", names.join("|"))) else {
        a.flash("Selection too large");
        return;
    };
    let open = a
        .docs
        .iter()
        .filter_map(|d| {
            let p = d.doc.path.clone()?;
            let mut rope = d.doc.rope.clone();
            if let Some((x, (i, j), _)) = &editor
                && x == &p
            {
                rope.remove(*i..*j)
            }
            Some((p, rope.to_string()))
        })
        .collect::<Vec<_>>();
    a.flash("Checking project references...");
    spawn(a, move || {
        let result = references(&root, &paths, &open, &re);
        Box::new(move |a| {
            if a.project.as_ref() != Some(&root) {
                return;
            }
            match result {
                Err(e) => a.flash(format!("Check failed: {e}")),
                Ok(Some(p)) => {
                    sys::info(a.hwnd, "Possible reference found", &format!("Review {} before deleting.", p.display()))
                }
                Ok(None) => {
                    if let Some((p, (i, j), old)) = editor {
                        a.open_dialog(Box::new(ConfirmDialog::new(
                            "Safe Delete",
                            "No name matches in scanned source files. Delete selection?",
                            "Delete",
                            move |a| {
                                if let Some(d) = a.doc_mut()
                                    && d.doc.path.as_ref() == Some(&p)
                                    && d.doc.rope == old
                                    && d.doc.selection() == (i, j)
                                {
                                    d.doc.replace_ranges(&[(i, j, String::new())])
                                } else {
                                    a.flash("Selection changed. Check again")
                                }
                            },
                        )))
                    } else if tree_paths(a) == paths {
                        a.confirm_tree_delete()
                    } else {
                        a.flash("Selection changed. Check again")
                    }
                }
            }
        })
    });
}

#[test]
fn menu_declarations_and_references() {
    let s = "@staticmethod\ndef z():\n    return 2\ndef a():\n    return 1\n";
    assert_eq!(rearrange(s).unwrap(), "def a():\n    return 1\n@staticmethod\ndef z():\n    return 2\n");
    assert!(rearrange("if x:\n    y()").is_none());
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("caller.py");
    std::fs::write(&p, "from addon import f").unwrap();
    let re = regex::Regex::new(r"\baddon\b").unwrap();
    assert_eq!(references(tmp.path(), &[], &[], &re).unwrap(), Some(p.clone()));
    assert_eq!(references(tmp.path(), &[], &[(p, "addon2".into())], &re).unwrap(), None);
}
