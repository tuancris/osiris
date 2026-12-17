//! Commit, rollback and stash on real temporary repositories.

use super::git::{self, CommitEntry, CommitOptions};
use super::tree::{self, Check, Kind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn repo(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("osiris-vcs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    for args in [&["init", "-q", "-b", "main"][..], &["config", "user.name", "Test"], &["config", "user.email", "test@example.invalid"], &["config", "commit.gpgsign", "false"], &["config", "core.autocrlf", "false"]] {
        git::git(&p, args).unwrap();
    }
    p
}

fn write(p: &Path, f: &str, s: &str) {
    let path = p.join(f);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, s).unwrap();
}

fn commit_checked(p: &Path, msg: &str, amend: bool, checks: &HashMap<String, Check>) -> String {
    let changes = git::status(0, p, &[]).unwrap();
    let inc = tree::included(&changes, checks);
    let entries: Vec<CommitEntry> = inc.iter().map(|(i, k)| CommitEntry { path: &changes[*i].path, check: *k }).collect();
    git::commit(p, msg, amend, &entries, &CommitOptions::default()).unwrap()
}

#[test]
fn commits_only_checked_files_and_keeps_staged_ones_out() {
    let p = repo("commit");
    write(&p, "base.txt", "base\n");
    git::git(&p, &["add", "."]).unwrap();
    git::git(&p, &["commit", "-q", "-m", "init"]).unwrap();

    let viet = "thư mục/đổi tên [1].py";
    let spaced = "my notes/file with spaces.txt";
    write(&p, viet, "một\n");
    write(&p, spaced, "hello\n");
    write(&p, "staged", "keep");
    git::git(&p, &["add", "staged"]).unwrap();
    write(&p, "base.txt", "changed\n");

    let changes = git::status(0, &p, &[]).unwrap();
    let find = |path: &str| changes.iter().find(|c| c.path == path).unwrap_or_else(|| panic!("{path} not in {changes:?}"));
    assert_eq!(find(viet).kind(), Some(Kind::Untracked));
    assert_eq!(find("staged").kind(), Some(Kind::Added));
    // Defaults as in IDEA: tracked changes in, unversioned out. Take the two new files and
    // leave out the pre-staged file and the modification.
    let mut checks = HashMap::new();
    checks.insert(find(viet).id(), Check::All);
    checks.insert(find(spaced).id(), Check::All);
    checks.insert(find("staged").id(), Check::None);
    checks.insert(find("base.txt").id(), Check::None);
    commit_checked(&p, "Thêm tệp", false, &checks);

    let committed = git::git(&p, &["show", "--name-only", "--format=%s", "HEAD"]).unwrap();
    let lines: Vec<&str> = committed.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(lines, vec!["Thêm tệp", spaced, viet]);
    // The pre-staged file is still staged, the modification still unstaged.
    assert_eq!(git::git(&p, &["diff", "--cached", "--name-only"]).unwrap().trim(), "staged");
    assert_eq!(git::git(&p, &["diff", "--name-only"]).unwrap().trim(), "base.txt");
    let after = git::status(0, &p, &[]).unwrap();
    assert!(!after.iter().any(|c| c.path == viet || c.path == spaced));

    // Amend: the modification joins the last commit, with a new message.
    let mut checks = HashMap::new();
    checks.insert(format!("0:staged"), Check::None);
    commit_checked(&p, "Thêm tệp và sửa", true, &checks);
    assert_eq!(git::git(&p, &["rev-list", "--count", "HEAD"]).unwrap().trim(), "2");
    let files = git::git(&p, &["show", "--name-only", "--format=%s", "HEAD"]).unwrap();
    assert!(files.starts_with("Thêm tệp và sửa\n"));
    assert!(files.contains("base.txt"));
    assert_eq!(git::last_message(&p).unwrap(), "Thêm tệp và sửa");
    assert_eq!(git::git(&p, &["diff", "--cached", "--name-only"]).unwrap().trim(), "staged");
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn partially_staged_file_commits_its_staged_part() {
    let p = repo("partial");
    write(&p, "a.txt", "one\n");
    git::git(&p, &["add", "."]).unwrap();
    git::git(&p, &["commit", "-q", "-m", "init"]).unwrap();
    write(&p, "a.txt", "two\n");
    git::git(&p, &["add", "a.txt"]).unwrap();
    write(&p, "a.txt", "three\n");
    let changes = git::status(0, &p, &[]).unwrap();
    assert_eq!(tree::check_of(&changes[0], &HashMap::new()), Check::Staged);
    commit_checked(&p, "partial", false, &HashMap::new());
    assert_eq!(git::show(&p, "HEAD", "a.txt"), "two\n");
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "three\n");
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn rollback_and_stash() {
    let p = repo("rollback");
    write(&p, "a.txt", "one\n");
    write(&p, "gone.txt", "x\n");
    git::git(&p, &["add", "."]).unwrap();
    git::git(&p, &["commit", "-q", "-m", "init"]).unwrap();
    write(&p, "a.txt", "two\n");
    std::fs::remove_file(p.join("gone.txt")).unwrap();
    write(&p, "new file.txt", "n\n");
    git::git(&p, &["add", "new file.txt"]).unwrap();
    let changes = git::status(0, &p, &[]).unwrap();
    let refs: Vec<&tree::Change> = changes.iter().collect();
    git::rollback(&p, &refs, false).unwrap();
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "one\n");
    assert!(p.join("gone.txt").exists());
    // The added file is kept, unversioned.
    let after = git::status(0, &p, &[]).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].kind(), Some(Kind::Untracked));

    write(&p, "a.txt", "stashed\n");
    git::stash_push(&p, "Đang làm", false, true, &[]).unwrap();
    let list = git::stashes(0, &p).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(git::stash_label(&list[0].message), (Some("main".to_string()), "Đang làm".to_string()));
    assert!(list[0].has_untracked);
    let files = git::stash_files(&p, &list[0]).unwrap();
    assert_eq!(files, vec![('M', "a.txt".to_string()), ('?', "new file.txt".to_string())]);
    assert!(git::status(0, &p, &[]).unwrap().is_empty());
    git::stash_apply(&p, 0, true).unwrap();
    assert!(git::stashes(0, &p).unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "stashed\n");
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn stash_only_selected_literal_paths() {
    let p = repo("stash-selection");
    write(&p, "base", "base");
    git::git(&p, &["add", "base"]).unwrap();
    git::git(&p, &["commit", "-qm", "base"]).unwrap();
    write(&p, "[a].txt", "selected");
    write(&p, "a.txt", "other");
    git::stash_push(&p, "selected", false, true, &["[a].txt"]).unwrap();
    assert!(!p.join("[a].txt").exists());
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "other");
    git::stash_apply(&p, 0, true).unwrap();
    assert_eq!(std::fs::read_to_string(p.join("[a].txt")).unwrap(), "selected");
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn discovers_nested_repositories() {
    let p = repo("nested");
    let inner = p.join("odoo15").join("odoo");
    std::fs::create_dir_all(&inner).unwrap();
    git::git(&inner, &["init", "-q"]).unwrap();
    write(&inner, "requirements.txt", "x\n");
    let roots = git::discover(&p);
    assert_eq!(roots.len(), 2);
    assert_eq!(git::norm(&roots[1]), git::norm(&inner));
    // The outer repository does not list the nested one as an untracked folder.
    let outer = git::status(0, &roots[0], &roots).unwrap();
    assert!(outer.is_empty(), "{outer:?}");
    let inner_status = git::status(1, &roots[1], &roots).unwrap();
    assert_eq!(inner_status[0].path, "requirements.txt");
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn selected_commit_preserves_staged_and_unicode() {
    let p = repo("unicode");
    let name = "đổi tên [1].py";
    std::fs::write(p.join(name), "one\n").unwrap();
    std::fs::write(p.join("staged"), "keep").unwrap();
    git::git(&p, &["add", "staged"]).unwrap();
    let files = git::status(0, &p, &[]).unwrap();
    let f = files.iter().find(|f| f.path == name).unwrap();
    git::commit(&p, "only one", false, &[CommitEntry { path: &f.path, check: Check::All }], &CommitOptions::default()).unwrap();
    assert_eq!(git::git(&p, &["diff", "--cached", "--name-only"]).unwrap().trim(), "staged");
    std::fs::write(p.join(name), "two\n").unwrap();
    let c = git::status(0, &p, &[]).unwrap().into_iter().find(|c| c.path == name).unwrap();
    let d = super::commit::change_diff(&p, &c, None).unwrap();
    assert_eq!(d.left.text, "one\n");
    assert_eq!(d.right.text, "two\n");
    std::fs::remove_dir_all(p).unwrap()
}

/// An Odoo-style workspace: the project folder is not a repository, the add-on folders are.
/// Commit and Git must still reach the stripes, and Git actions must run in the nested repo.
#[test]
fn nested_repositories_show_commit_and_git_tools() {
    use crate::win::app::App;
    use crate::win::tools::Tool;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let ws = std::env::temp_dir().join(format!("osiris-vcs-ws-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ws);
    std::fs::create_dir_all(ws.join("conf")).unwrap();
    let addon = ws.join("hrm-sonha");
    std::fs::create_dir_all(&addon).unwrap();
    for args in [&["init", "-q", "-b", "tuannv"][..], &["config", "user.name", "Test"], &["config", "user.email", "test@example.invalid"]] {
        git::git(&addon, args).unwrap();
    }
    write(&addon, "__manifest__.py", "{}\n");
    git::git(&addon, &["add", "."]).unwrap();
    git::git(&addon, &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]).unwrap();
    write(&addon, "models.py", "x = 1\n");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), windows::core::w!("STATIC"), windows::core::w!("nested"), WS_POPUP, 0, 0, 1280, 800, None, None, None, None).unwrap();
        let mut a = App::new(h, crate::win::gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1280.;
        a.height = 800.;
        a.open_project(&ws);
        // The toolbar follows the active file's repository (the temp folder itself may sit in
        // another checkout, which then is a root too).
        a.open_file(&addon.join("__manifest__.py"));
        let t0 = std::time::Instant::now();
        while a.branch.is_none() && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            a.poll_panels();
        }
        assert_eq!(a.branch.as_deref(), Some("tuannv"));
        assert_eq!(a.vcs_root.as_deref().map(git::norm), Some(git::norm(&addon)));
        assert!(a.on_stripe(Tool::Commit) && a.on_stripe(Tool::Git));
        a.paint();
        assert!(a.hits.iter().any(|(_, h)| *h == crate::win::app::Hit::Stripe(Tool::Commit)));
        // The branch popup lists the nested repository's branches.
        let names: Vec<String> = a.branch_menu().iter().map(|m| m.label.clone()).collect();
        assert!(names.iter().any(|n| n == "tuannv"), "{names:?}");
        let _ = DestroyWindow(h);
    }
    let _ = std::fs::remove_dir_all(&ws);
}
