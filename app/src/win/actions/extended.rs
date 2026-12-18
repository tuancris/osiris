use super::*;
use crate::win::{sys, with_app};
fn fixed(c: &str) -> Option<&'static [&'static str]> {
    Some(match c {
        "vcs.unshallow" => &["fetch", "--unshallow"],
        "vcs.lfsPull" => &["lfs", "pull"],
        "vcs.initSubmodules" => &["submodule", "update", "--init", "--recursive"],
        "vcs.syncSubmodules" => &["submodule", "sync", "--recursive"],
        "vcs.worktrees" => &["worktree", "list"],
        "vcs.merge.abort" => &["merge", "--abort"],
        "vcs.rebase.abort" => &["rebase", "--abort"],
        "vcs.rebase.continue" => &["-c", "core.editor=true", "rebase", "--continue"],
        "vcs.rebase.skip" => &["rebase", "--skip"],
        "vcs.cherryPick.abort" => &["cherry-pick", "--abort"],
        "vcs.cherryPick.continue" => &["-c", "core.editor=true", "cherry-pick", "--continue"],
        "vcs.revert.abort" => &["revert", "--abort"],
        "vcs.revert.continue" => &["-c", "core.editor=true", "revert", "--continue"],
        _ => return None,
    })
}
fn prompt(c: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match c {
        "vcs.merge" => ("Merge", "Branch or revision to merge:", ""),
        "vcs.rebase" => ("Rebase", "Rebase current branch onto:", ""),
        "vcs.newTag" => ("New Tag", "Tag name at HEAD:", ""),
        "vcs.resetHead" => ("Reset HEAD (soft)", "Revision (keep index and working tree):", "HEAD~1"),
        "vcs.compareWithBranch" => ("Compare with Branch or Revision", "Compare working tree against:", "HEAD"),
        "vcs.newWorktree" => ("New Worktree", "New directory (basename becomes the new branch):", ""),
        "vcs.unstash" => ("Unstash Changes", "Stash number to apply (keep stash):", "0"),
        "vcs.clone" | "vcs.cloneProject" => ("Clone", "HTTPS, SSH or local repository path:", ""),
        "remote.add" => ("Add Remote", "Remote name:", "origin"),
        "remote.remove" => ("Remove Remote", "Remote name:", ""),
        _ => return None,
    })
}
fn valid(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control)
}
fn confirm(a: &mut App, args: &[&str]) {
    let Some(root) = a.vcs_root.clone() else {
        a.flash("Select a Git repository first");
        return;
    };
    let title = format!("git {} in {}?", args.join(" "), root.display());
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    a.open_dialog(Box::new(ConfirmDialog::new("Confirm Git Operation", &title, "Run", move |a| {
        if a.vcs_root.as_ref() != Some(&root) {
            a.flash("Repository changed");
            return;
        }
        a.git_stream(&args.iter().map(String::as_str).collect::<Vec<_>>())
    })))
}
pub(super) fn supports(c: &str) -> bool {
    fixed(c).is_some()
        || prompt(c).is_some()
        || matches!(
            c,
            "svn.updateOptions"
                | "svn.browseRepository"
                | "svn.merge"
                | "svn.export"
                | "svn.switchUrl"
                | "svn.relocate"
                | "svn.lock"
                | "svn.unlock"
                | "svn.cleanup"
                | "svn.compareWithBranch"
                | "svn.properties"
                | "github.createPullRequest"
                | "github.checkoutPullRequest"
                | "github.createGist"
                | "github.openInBrowser"
                | "github.shareProject"
                | "vcs.manageRemotes"
                | "vcs.showHistoryForSelection"
                | "vcs.applyPatch"
                | "vcs.createPatch"
                | "vcs.operations"
                | "vcs.stash"
                | "vcs.showStashes"
                | "vcs.rollback"
                | "navigate.gotoSymbol"
                | "navigate.gotoClass"
                | "navigate.nextBookmark"
                | "navigate.prevBookmark"
                | "navigate.nextError"
                | "navigate.prevError"
                | "navigate.implementation"
                | "navigate.typeDeclaration"
                | "navigate.showFilePath"
                | "editor.copyReference"
                | "editor.reopenClosedTab"
                | "editor.changeSplitOrientation"
                | "editor.nextSplitter"
                | "editor.prevSplitter"
                | "editor.moveToOppositeGroup"
                | "toolwindow.resizeUp"
                | "toolwindow.resizeDown"
                | "toolwindow.resizeLeft"
                | "toolwindow.resizeRight"
                | "toolwindow.hideActive"
                | "toolwindow.hideSide"
                | "code.foldSelection"
                | "code.expandAllToLevel1"
                | "code.expandAllToLevel2"
                | "code.expandAllToLevel3"
                | "code.expandAllToLevel4"
                | "code.expandAllToLevel5"
                | "code.expandToLevel1"
                | "code.expandToLevel2"
                | "code.expandToLevel3"
                | "code.expandToLevel4"
                | "code.expandToLevel5"
                | "refactor.thisMenu"
                | "refactor.extractVariable"
                | "refactor.extractConstant"
                | "refactor.extractField"
                | "refactor.extractParameter"
                | "refactor.extractMethod"
                | "refactor.extractInterface"
                | "refactor.extractTypeAlias"
                | "refactor.changeSignature"
                | "refactor.inline"
                | "refactor.pullMembersUp"
                | "refactor.pushMembersDown"
                | "code.optimizeImports"
                | "code.cleanup"
                | "code.implementMethods"
                | "code.overrideMethods"
        )
}
pub(super) fn execute(hwnd: HWND, c: &'static str) {
    if c == "vcs.applyPatch" || c == "vcs.createPatch" {
        let create = c == "vcs.createPatch";
        let Some(p) =
            (if create { sys::save_path(hwnd, "Create Patch", "changes.patch") } else { sys::pick(hwnd, false) })
        else {
            return;
        };
        with_app(|a| {
            if create {
                if p.exists() {
                    a.flash("Choose a new patch file");
                    return;
                }
                a.git_stream(&["diff", "--binary", "--no-ext-diff", &format!("--output={}", p.display()), "HEAD", "--"])
            } else {
                confirm(a, &["apply", "--", &p.to_string_lossy()])
            }
        });
        return;
    }
    with_app(|a| {
        if c.starts_with("svn.") || c.starts_with("github.") {
            external(a, c);
            return;
        }
        if let Some(args) = fixed(c) {
            if c == "vcs.worktrees" {
                a.git_stream(args)
            } else {
                confirm(a, args)
            }
            return;
        }
        if let Some((title, label, default)) = prompt(c) {
            a.open_dialog(Box::new(InputDialog::new(title, label, default, move |a, s| {
                let s = s.trim();
                if !valid(s) {
                    a.flash("Invalid or empty argument");
                    return;
                }
                match c {
                    "vcs.merge" => confirm(a, &["merge", "--no-edit", s]),
                    "vcs.rebase" => confirm(a, &["rebase", s]),
                    "vcs.resetHead" => confirm(a, &["reset", "--soft", s]),
                    "vcs.newTag" => confirm(a, &["tag", s]),
                    "vcs.newWorktree" => confirm(a, &["worktree", "add", "--", s]),
                    "vcs.compareWithBranch" => a.git_stream(&["--no-pager", "diff", s, "--"]),
                    "vcs.unstash" => {
                        if let Ok(n) = s.parse::<usize>() {
                            confirm(a, &["stash", "apply", &format!("stash@{{{n}}}")])
                        } else {
                            a.flash("Enter a stash number")
                        }
                    }
                    "remote.remove" => confirm(a, &["remote", "remove", s]),
                    _ => {
                        let first = s.to_owned();
                        let clone = c.starts_with("vcs.clone");
                        a.open_dialog(Box::new(InputDialog::new(
                            title,
                            if clone { "Absolute destination directory:" } else { "Remote URL:" },
                            "",
                            move |a, v| {
                                let v = v.trim();
                                if !valid(v) {
                                    a.flash("Invalid address or path");
                                    return;
                                }
                                if clone {
                                    if !Path::new(v).is_absolute() {
                                        a.flash("Use an absolute destination path");
                                        return;
                                    }
                                    let git = crate::state::get("git.path").unwrap_or_else(|| "git".into());
                                    a.terminal.start(
                                        "Git Clone".into(),
                                        git.into(),
                                        vec!["clone".into(), "--".into(), first, v.into()],
                                        &std::env::temp_dir(),
                                        a.notify(),
                                    );
                                    a.panel::<crate::win::terminal::Terminal, _>(Tool::Terminal, |p, _| p.git_output());
                                    a.bottom_tool = Some(Tool::Terminal);
                                } else {
                                    confirm(a, &["remote", "add", &first, v])
                                }
                            },
                        )))
                    }
                }
            })));
            return;
        }
        match c {
            "vcs.manageRemotes" => a.open_menu(
                vec![
                    m("List Remotes", Action::Git(vec!["remote".into(), "-v".into()])),
                    m("Add Remote…", Action::Cmd("remote.add")),
                    m("Remove Remote…", Action::Cmd("remote.remove")),
                ],
                a.mouse.0,
                a.mouse.1,
            ),
            "vcs.stash" | "vcs.showStashes" | "vcs.rollback" => {
                a.show_tool(Tool::Commit);
                a.with_panel(Tool::Commit, |p, a| {
                    p.action(
                        a,
                        match c {
                            "vcs.stash" => 9001,
                            "vcs.showStashes" => 9002,
                            _ => 9003,
                        },
                    )
                });
            }
            "vcs.showHistoryForSelection" => {
                let Some(d) = a.doc().map(|d| &d.doc) else { return };
                let Some(p) = d.path.as_ref().and_then(|p| p.strip_prefix(a.vcs_root.as_ref()?).ok()) else {
                    a.flash("Select a tracked file");
                    return;
                };
                let (l, r) = d.selection();
                let range = format!(
                    "{},{}:{}",
                    d.line_col(l).0 + 1,
                    d.line_col(r.saturating_sub(1).max(l)).0 + 1,
                    p.to_string_lossy().replace('\\', "/")
                );
                a.git_stream(&["--no-pager", "log", "-L", &range])
            }
            "refactor.thisMenu" | "vcs.operations" => {
                let g = a.main_menu().remove(if c == "vcs.operations" { 8 } else { 5 });
                let items = g.children.into_iter().filter(|i| i.action != Action::Cmd(c)).collect();
                a.open_menu(items, a.mouse.0, a.mouse.1)
            }
            "navigate.gotoSymbol" | "navigate.gotoClass" => {
                a.open_popup();
                if let Some(p) = a.popup.as_mut() {
                    p.tab = if c.ends_with("Class") { 1 } else { 3 }
                }
                a.filter_popup()
            }
            "navigate.implementation" | "navigate.typeDeclaration" => a.navigate_lsp(c == "navigate.implementation"),
            "navigate.nextBookmark" | "navigate.prevBookmark" | "navigate.nextError" | "navigate.prevError" => {
                navigate(a, c)
            }
            "navigate.showFilePath" => {
                if let Some(p) = a.doc().and_then(|d| d.doc.path.as_ref()) {
                    super::reveal(p)
                }
            }
            "editor.copyReference" => {
                if let Some(d) = a.doc()
                    && let Some(p) = &d.doc.path
                {
                    sys::clipboard_set(a.hwnd, &format!("{}:{}", p.display(), d.doc.line_col(d.doc.caret).0 + 1))
                }
            }
            "editor.reopenClosedTab" => {
                if let Some(p) = a.closed_history.front().map(|(p, _)| p.clone()) {
                    a.open_file(&p)
                }
            }
            "editor.changeSplitOrientation"
            | "editor.nextSplitter"
            | "editor.prevSplitter"
            | "editor.moveToOppositeGroup" => split(a, c),
            _ if c.starts_with("toolwindow.") => resize(a, c),
            _ if c.contains("ToLevel") || c == "code.foldSelection" => fold(a, c),
            _ => a.filtered_actions(c),
        }
    });
}

fn navigate(a: &mut App, c: &str) {
    let Some(d) = a.doc().map(|d| &d.doc) else { return };
    let Some(path) = d.path.as_ref() else { return };
    let mut loc = Vec::new();
    if c.ends_with("Error") {
        for (p, v) in &a.ide.diags {
            for e in v {
                if e.severity == 1 {
                    loc.push((p, e.line as usize, e.col as usize))
                }
            }
        }
    } else {
        for (p, v) in &a.ide.bookmarks {
            for &l in v {
                loc.push((p, l, 0))
            }
        }
    }
    loc.sort_unstable();
    let (l, k) = d.line_col(d.caret);
    let here = (path, l, if c.ends_with("Error") { k } else { 0 });
    let next = if c.contains("next") {
        loc.iter().find(|&&v| v > here).or(loc.first())
    } else {
        loc.iter().rev().find(|&&v| v < here).or(loc.last())
    };
    if let Some(&(p, l, k)) = next { a.goto(&p.clone(), l, k) } else { a.flash("No matching locations") }
}
fn split(a: &mut App, c: &str) {
    let Some(groups) = a.split.as_mut() else {
        a.flash("Split the editor first");
        return;
    };
    let Some(g) = a.docs.get(a.active).map(|d| d.secondary) else { return };
    if c == "editor.changeSplitOrientation" {
        if let Some(v) = groups.get_mut(&(g / 2)) {
            *v = !*v
        }
        return;
    }
    let mut ids: Vec<_> = a.docs.iter().map(|d| d.secondary).collect();
    ids.sort_by_key(|id| id.checked_shl(id.leading_zeros()).unwrap_or(0));
    ids.dedup();
    let Some(i) = ids.iter().position(|&id| id == g) else { return };
    let dst = ids[(i + if c == "editor.prevSplitter" { ids.len() - 1 } else { 1 }) % ids.len()];
    if c == "editor.moveToOppositeGroup" {
        if a.docs.iter().filter(|d| d.secondary == g).count() < 2 {
            a.flash("Keep one tab in this group");
            return;
        }
        a.docs[a.active].secondary = dst
    } else if let Some(i) = a.docs.iter().position(|d| d.secondary == dst) {
        a.active = i
    }
    a.focus = Focus::Editor;
    a.refresh_title()
}
fn resize(a: &mut App, c: &str) {
    let t = match a.focus {
        Focus::Panel(t) => Some(t),
        Focus::Tree => a.left_tool,
        Focus::Console => a.bottom_tool,
        _ => a.bottom_tool.or(a.left_tool).or(a.right_tool),
    };
    let Some(t) = t else { return };
    let hide = c.contains("hide");
    let step = if c.ends_with("Left") || c.ends_with("Down") { -32. } else { 32. };
    if a.bottom_tool == Some(t) {
        if hide {
            a.bottom_tool = None
        } else {
            a.bottom_h = (a.bottom_h + step).clamp(100., (a.height - 150.).max(100.))
        }
    } else if a.left_tool == Some(t) {
        if hide {
            a.left_tool = None
        } else {
            a.project_w = (a.project_w + step).clamp(120., (a.width * 0.6).max(120.))
        }
    } else if a.right_tool == Some(t) {
        if hide { a.right_tool = None } else { a.right_w = (a.right_w - step).clamp(120., (a.width * 0.6).max(120.)) }
    }
    if hide {
        a.focus = Focus::Editor
    }
}
fn fold(a: &mut App, c: &str) {
    let Some(d) = a.doc_mut().map(|d| &mut d.doc) else { return };
    if c == "code.foldSelection" {
        let (s, e) = d.selection();
        let start = d.line_col(s).0;
        let end = d.line_col(e.saturating_sub(1)).0;
        if end > start {
            d.fold(crate::model::editor::FoldRegion { start, end, open_col: None })
        } else {
            a.flash("Select multiple lines")
        }
        return;
    }
    d.refresh_regions();
    let level = (c.as_bytes()[c.len() - 1] - b'0') as usize;
    let (lo, hi) = if c.contains("All") {
        (0, d.line_count())
    } else if let Some(r) = d.region_around(d.line_col(d.caret).0) {
        (r.start, r.end)
    } else {
        return;
    };
    d.folds.retain(|f| f.start < lo || f.start > hi);
    let mut ends = vec![];
    for r in d.regions.clone() {
        if r.start < lo || r.end > hi {
            continue;
        }
        while ends.last().is_some_and(|&end| end < r.start) {
            ends.pop();
        }
        if ends.len() == level {
            d.fold(r);
        }
        ends.push(r.end);
    }
    a.ensure_caret_visible()
}
pub(super) fn selection(d: &mut crate::model::editor::Document, c: &str) {
    use crate::model::editor::EditKind;
    let (s, e) = d.selection();
    let line = d.line_col(s).0;
    let lo = d.pos(line, 0);
    let hi = d.pos(line, d.line_len(line));
    match c {
        "code.extendSelection" => {
            if s == e {
                d.select_word_at(s);
                return;
            }
            if s >= lo && e <= hi && (s, e) != (lo, hi) {
                d.anchor = lo;
                d.caret = hi;
                return;
            }
            d.refresh_regions();
            if let Some((a, b)) = d
                .regions
                .iter()
                .map(|r| (d.pos(r.start, 0), d.pos(r.end, d.line_len(r.end))))
                .filter(|&(a, b)| a <= s && b >= e && (a, b) != (s, e))
                .min_by_key(|(a, b)| b - a)
            {
                d.anchor = a;
                d.caret = b
            } else {
                d.select_all()
            }
        }
        "code.shrinkSelection" => {
            if e > hi {
                d.anchor = lo;
                d.caret = hi
            } else {
                let start = (s..e).find(|&i| d.rope.char(i).is_alphanumeric()).unwrap_or(s);
                d.select_word_at(start);
                if d.selection() == (s, e) || d.selection().0 < s || d.selection().1 > e {
                    d.caret = s;
                    d.anchor = s
                }
            }
        }
        "code.unwrap" => {
            let v = d.selected_text();
            for (l, r) in [("(", ")"), ("[", "]"), ("{", "}"), ("\"", "\""), ("'", "'"), ("/*", "*/"), ("<!--", "-->")]
            {
                if let Some(t) = v.strip_prefix(l).and_then(|s| s.strip_suffix(r)) {
                    d.insert(t, EditKind::Other);
                    break;
                }
            }
        }
        _ => {
            let ext = d.path.as_deref().and_then(|p| p.extension()).and_then(|v| v.to_str()).unwrap_or("");
            let (l, r) = match ext {
                "py" | "sh" | "rb" | "toml" | "yaml" | "yml" => {
                    d.toggle_comment("#");
                    return;
                }
                "xml" | "html" | "vue" | "svg" => ("<!--", "-->"),
                _ => ("/*", "*/"),
            };
            if s == e {
                d.anchor = lo;
                d.caret = hi
            }
            let v = d.selected_text();
            let result = v
                .strip_prefix(l)
                .and_then(|t| t.strip_suffix(r))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{l}{v}{r}"));
            let a = d.selection().0;
            d.insert(&result, EditKind::Other);
            d.anchor = a;
        }
    }
}
#[test]
fn selection_unicode() {
    let mut d = crate::model::editor::Document::from_text(Some("view.xml".into()), "x = (h\u{1ec7})");
    d.anchor = 4;
    d.caret = 8;
    selection(&mut d, "code.unwrap");
    assert_eq!(d.rope.to_string(), "x = h\u{1ec7}");
    selection(&mut d, "code.commentBlock");
    assert_eq!(d.rope.to_string(), "<!--x = h\u{1ec7}-->");
    selection(&mut d, "code.commentBlock");
    assert_eq!(d.rope.to_string(), "x = h\u{1ec7}");
    assert!(!valid("--upload-pack=bad"));
    assert!(!valid("branch\nname"));
}
pub(super) fn layout(a: &mut App, c: &str) {
    use crate::state;
    let save = |a: &mut App, name: String| {
        if name.trim().is_empty() {
            return;
        }
        let data = (
            [a.left_tool, a.right_tool, a.bottom_tool].map(|t| t.map(Tool::key)),
            [a.project_w, a.right_w, a.bottom_h],
        );
        state::set(&format!("layout.saved.{name}"), &serde_json::to_string(&data).unwrap());
        state::set("layout.current", &name);
        a.flash(format!("Saved layout {name}"))
    };
    let name = state::get("layout.current").unwrap_or("Default".into());
    match c {
        "layout.save" => a.open_dialog(Box::new(InputDialog::new("Save Layout", "Layout name:", &name, save))),
        "layout.saveCurrent" => save(a, name),
        _ => a.open_dialog(Box::new(InputDialog::new("Restore Layout", "Layout name:", &name, |a, name| {
            type Layout = ([Option<String>; 3], [f32; 3]);
            let Some((keys, dims)) =
                state::get(&format!("layout.saved.{name}")).and_then(|s| serde_json::from_str::<Layout>(&s).ok())
            else {
                a.flash("Unknown layout");
                return;
            };
            [a.left_tool, a.right_tool, a.bottom_tool] = keys.map(|k| k.as_deref().and_then(Tool::from_key));
            [a.project_w, a.right_w, a.bottom_h] = dims;
            state::set("layout.current", &name);
            a.focus = Focus::Editor
        }))),
    }
}
pub(super) fn extra(a: &mut App, c: &str) {
    let Some(d) = a.doc().map(|o| &o.doc) else { return };
    let line = d.line_col(d.caret).0;
    let mut items = Vec::new();
    match c {
        "debug.quickEvaluate" => {
            a.evaluate_dialog(false);
            return;
        }
        "code.expressionTypeInfo" => {
            a.quick_doc();
            return;
        }
        "code.showErrorDescription" => {
            let msg = d
                .path
                .as_ref()
                .and_then(|p| a.ide.diags.get(p))
                .and_then(|v| v.iter().find(|e| e.line as usize <= line && e.end_line as usize >= line))
                .map(|e| e.message.clone())
                .unwrap_or("No diagnostics on this line".into());
            a.flash(msg);
            return;
        }
        "code.pasteFromHistory" => {
            items = a
                .clip_history
                .iter()
                .map(|s| {
                    MenuItem::new(s.chars().take(70).collect::<String>().replace('\n', " "), Action::Insert(s.clone()))
                })
                .collect()
        }
        "code.surroundWith" => {
            for (name, l, r) in [
                ("Parentheses", "(", ")"),
                ("Brackets", "[", "]"),
                ("Braces", "{", "}"),
                ("Double quotes", "\"", "\""),
                ("Single quotes", "'", "'"),
            ] {
                items.push(m(name, Action::Insert(format!("{l}{}{r}", d.selected_text()))))
            }
        }
        "code.saveAsLiveTemplate" | "code.insertLiveTemplate" | "code.surroundWithLiveTemplate" => {
            let mut lib = crate::state::get("editor.live")
                .and_then(|s| serde_json::from_str::<std::collections::BTreeMap<String, String>>(&s).ok())
                .unwrap_or_default();
            let selected = d.selected_text();
            if c == "code.saveAsLiveTemplate" {
                if selected.is_empty() {
                    a.flash("Select template text first");
                    return;
                }
                a.open_dialog(Box::new(InputDialog::new(
                    "Save as Live Template",
                    "Abbreviation ($SELECTION$ marks the selection in the template):",
                    "",
                    move |a, name| {
                        if name.trim().is_empty() || lib.contains_key(&name) {
                            a.flash("Choose a new abbreviation");
                            return;
                        }
                        lib.insert(name, selected);
                        crate::state::set("editor.live", &serde_json::to_string(&lib).unwrap());
                    },
                )));
                return;
            }
            for (name, value) in lib {
                if c == "code.insertLiveTemplate" || value.contains("$SELECTION$") {
                    items.push(m(&name, Action::Insert(value.replace("$SELECTION$", &selected))))
                }
            }
        }
        "code.collapseDocComments" | "code.expandDocComments" => {
            let d = &mut a.doc_mut().unwrap().doc;
            d.refresh_regions();
            for r in d.regions.clone() {
                let s = d.line_text(r.start);
                let text = s.trim_start();
                if ["/**", "///", "\"\"\"", "'''"].iter().any(|p| text.starts_with(p)) {
                    if c == "code.collapseDocComments" { d.fold(r) } else { d.folds.retain(|f| f.start != r.start) }
                }
            }
            return;
        }
        _ => {
            let Some(path) = d.path.clone() else { return };
            let region = c == "navigate.customRegion";
            let mut lines = vec![];
            for i in 0..d.line_count() {
                let text = d.line_text(i);
                let s = text.trim_start();
                if region && ["#region", "# region", "//region", "// region"].iter().any(|p| s.starts_with(p)) {
                    items.push(m(s, Action::Location(path.clone(), i)))
                } else if !region
                    && [
                        "def ",
                        "async def ",
                        "fn ",
                        "pub fn ",
                        "pub async fn ",
                        "async fn ",
                        "function ",
                        "func ",
                        "class ",
                        "export function ",
                    ]
                    .iter()
                    .any(|p| s.starts_with(p))
                {
                    lines.push(i)
                }
            }
            if !region && !lines.is_empty() {
                let i = if c == "navigate.previousMethod" {
                    lines.iter().rev().find(|&&n| n < line).unwrap_or(lines.last().unwrap())
                } else {
                    lines.iter().find(|&&n| n > line).unwrap_or(&lines[0])
                };
                a.goto(&path, *i, 0);
                return;
            }
        }
    }
    if items.is_empty() { a.flash("No matching entries") } else { a.open_menu(items, a.mouse.0, a.mouse.1) }
}
fn external(a: &mut App, c: &'static str) {
    let github = c.starts_with("github.");
    let Some(root) = (if github { a.vcs_root.clone() } else { a.project.clone() }) else {
        a.flash("Open a repository first");
        return;
    };
    let file = a.doc().and_then(|d| d.doc.path.clone()).filter(|p| p.starts_with(&root));
    let exe = if github { "gh" } else { "svn" };
    let run = move |a: &mut App, input: String| {
        let value = input.trim();
        if !input.is_empty() && !valid(value) {
            a.flash("Invalid argument");
            return;
        }
        let path = file.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        if matches!(c, "svn.lock" | "svn.unlock" | "github.createGist") && path.is_empty() {
            a.flash("Open a file in this repository");
            return;
        }
        let mut args = match c {
            "svn.updateOptions" => vec!["update", "--revision", value],
            "svn.browseRepository" => vec!["list", "--verbose", value],
            "svn.export" => vec!["export", ".", value],
            "svn.merge" => vec!["merge", value, "."],
            "svn.switchUrl" => vec!["switch", value, "."],
            "svn.relocate" => vec!["relocate", value, "."],
            "svn.lock" => vec!["lock", &path],
            "svn.unlock" => vec!["unlock", &path],
            "svn.cleanup" => vec!["cleanup"],
            "svn.compareWithBranch" => vec!["diff", "--old", value, "--new", "."],
            "svn.properties" => vec!["proplist", "--verbose", if path.is_empty() { "." } else { &path }],
            "github.createPullRequest" => vec!["pr", "create", "--web"],
            "github.checkoutPullRequest" if value.parse::<u64>().is_ok() => vec!["pr", "checkout", value],
            "github.createGist" => vec!["gist", "create", &path],
            "github.openInBrowser" => vec!["browse"],
            "github.shareProject" => {
                vec!["repo", "create", value, "--private", "--source=.", "--remote=origin", "--push"]
            }
            _ => {
                a.flash("Invalid request");
                return;
            }
        };
        if !github {
            args.push("--non-interactive")
        }
        let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let message = format!("{} {}\nWorking directory: {}", exe, args.join(" "), root.display());
        let execute = move |a: &mut App| {
            if a.terminal.is_running() {
                a.flash("Another terminal operation is active");
                return;
            }
            a.terminal.start(exe.into(), exe.into(), args, &root, a.notify());
            a.panel::<crate::win::terminal::Terminal, _>(Tool::Terminal, |p, _| p.git_output());
            a.bottom_tool = Some(Tool::Terminal)
        };
        if matches!(c, "svn.properties" | "svn.compareWithBranch" | "svn.browseRepository" | "github.openInBrowser") {
            execute(a)
        } else {
            a.open_dialog(Box::new(ConfirmDialog::new("Confirm Repository Operation", &message, "Continue", execute)))
        }
    };
    let label = match c {
        "svn.updateOptions" => "Revision (HEAD for latest):",
        "svn.browseRepository" | "svn.merge" | "svn.switchUrl" | "svn.relocate" | "svn.compareWithBranch" => {
            "Repository URL:"
        }
        "svn.export" => "New destination folder:",
        "github.checkoutPullRequest" => "Pull request number:",
        "github.shareProject" => "New private repository name (uploads committed history):",
        _ => {
            run(a, String::new());
            return;
        }
    };
    a.open_dialog(Box::new(InputDialog::new(
        if github { "GitHub" } else { "Subversion" },
        label,
        if c == "svn.updateOptions" { "HEAD" } else { "" },
        move |a, v| {
            if !v.trim().is_empty() {
                run(a, v)
            }
        },
    )))
}
