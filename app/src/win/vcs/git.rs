//! Git command-line plumbing for the Commit and Git tool windows. Everything here
//! blocks, so it only runs on worker threads.

use super::tree::{Change, Check, Kind};
use crate::compat::CommandExt;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type Res<T> = Result<T, String>;

fn exe() -> String {
    crate::state::get("git.path").filter(|s| !s.is_empty()).unwrap_or_else(|| "git".into())
}

/// A `git` process in `dir`, without prompts or a console window.
pub fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(exe());
    cmd.current_dir(dir)
        .creation_flags(0x08000000)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        // stash push invokes git clean with its own pathspecs. A global
        // --literal-pathspecs prevents clean from matching untracked files.
        .args((!args.starts_with(&["stash", "push"])).then_some("--literal-pathspecs"))
        .arg("-c")
        .arg("core.quotepath=false")
        .args(args);
    crate::compat::english(&mut cmd);
    cmd
}

/// Runs `git` and returns whether it succeeded with its raw standard output and error.
pub fn git_raw(dir: &Path, args: &[&str], env: &[(&str, &str)], input: Option<&[u8]>) -> Res<(bool, Vec<u8>, String)> {
    let mut cmd = command(dir, args);
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Cannot run git: {e}"))?;
    // Written on its own thread: git may answer before it has read everything.
    let writer = child.stdin.take().zip(input.map(<[u8]>::to_vec)).map(|(mut stdin, text)| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&text);
        })
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if let Some(w) = writer {
        let _ = w.join();
    }
    Ok((out.status.success(), out.stdout, String::from_utf8_lossy(&out.stderr).trim().to_string()))
}

/// Runs `git` in `dir` with extra environment and optional standard input.
pub fn git_with(dir: &Path, args: &[&str], env: &[(&str, &str)], input: Option<&str>) -> Res<String> {
    let (ok, out, err) = git_raw(dir, args, env, input.map(str::as_bytes))?;
    if !ok {
        let msg = if err.is_empty() { String::from_utf8_lossy(&out).trim().to_string() } else { err };
        return Err(if msg.is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { msg });
    }
    String::from_utf8(out).map_err(|_| "Git output is not UTF-8".into())
}

/// The contents of many objects (`rev:path`) from one process; None for a missing one.
pub fn blobs(root: &Path, specs: &[String]) -> Res<Vec<Option<Vec<u8>>>> {
    if specs.is_empty() {
        return Ok(vec![]);
    }
    let input: String = specs.iter().map(|s| format!("{s}\n")).collect();
    let (ok, out, err) = git_raw(root, &["cat-file", "--batch"], &[], Some(input.as_bytes()))?;
    if !ok {
        return Err(err);
    }
    let mut res = Vec::new();
    let mut p = 0;
    while res.len() < specs.len() && p < out.len() {
        let end = out[p..].iter().position(|b| *b == b'\n').map_or(out.len(), |n| p + n);
        let head = String::from_utf8_lossy(&out[p..end]).into_owned();
        p = end + 1;
        let mut f = head.rsplit(' ');
        match (f.next().and_then(|n| n.parse::<usize>().ok()), f.next()) {
            (Some(n), Some("blob" | "commit" | "tree" | "tag")) => {
                res.push(Some(out[p.min(out.len())..(p + n).min(out.len())].to_vec()));
                p += n + 1;
            }
            _ => res.push(None),
        }
    }
    res.resize(specs.len(), None);
    Ok(res)
}

pub fn git(dir: &Path, args: &[&str]) -> Res<String> {
    git_with(dir, args, &[], None)
}

/// Canonicalizes Unix aliases such as `/var` and `/private/var` for repository matching.
pub fn norm(p: &Path) -> String {
    #[cfg(windows)]
    { p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase() }
    #[cfg(target_os = "macos")]
    { p.canonicalize().as_deref().unwrap_or(p).to_string_lossy().into_owned() }
}

/// Folders never searched for nested repositories (dependencies, build output), as OpenIDEA's VCS roots.
const SKIPPED: &[&str] = &["node_modules", "target", "build", "dist", "out", "vendor", "venv", "__pycache__"];
const MAX_DEPTH: usize = 4;

/// The repository containing `project` and those nested below it (IDEA's VCS roots), sorted by root.
pub fn discover(project: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(top) = git(project, &["rev-parse", "--show-toplevel"]) {
        let top = top.trim();
        if !top.is_empty() {
            // Keep the project's own spelling when the repository is the project itself.
            roots.push(if norm(Path::new(top)) == norm(project) { project.to_path_buf() } else { PathBuf::from(top) });
        }
    }
    let mut stack = vec![(project.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || SKIPPED.contains(&name.as_str()) {
                continue;
            }
            let path = e.path();
            if path.join(".git").exists() && !roots.iter().any(|r| norm(r) == norm(&path)) {
                roots.push(path.clone());
            }
            if depth + 1 < MAX_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }
    roots.sort_by_key(|r| norm(r));
    roots
}

/// Current branch, or the short HEAD commit when detached; None in a repository without commits.
pub fn head(root: &Path) -> (Option<String>, bool) {
    let branch = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let has_commit = git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
    match branch {
        Some(b) => (Some(b), has_commit),
        None => (git(root, &["rev-parse", "--short=8", "HEAD"]).ok().map(|s| s.trim().to_string()), has_commit),
    }
}

/// `git status` of one repository. Nested repositories show up as untracked folders and are left out.
pub fn status(repo: usize, root: &Path, nested: &[PathBuf]) -> Res<Vec<Change>> {
    let s = git(root, &["status", "--porcelain=v1", "--no-renames", "-z", "-uall"])?;
    let mut out = Vec::new();
    for e in s.split_terminator('\0') {
        if e.len() < 4 {
            continue;
        }
        let (xy, path) = e.split_at(3);
        let mut c = xy.chars();
        let (x, y) = (c.next().unwrap_or(' '), c.next().unwrap_or(' '));
        if x == '!' {
            continue;
        }
        if path.ends_with('/') && nested.iter().any(|n| norm(n) == norm(&root.join(path))) {
            continue;
        }
        out.push(Change { repo, path: path.to_string(), x, y });
    }
    Ok(out)
}

/// One file of a commit and how it is taken: its working-tree content, or what is staged.
pub struct CommitEntry<'a> {
    pub path: &'a str,
    pub check: Check,
}

/// Commits `entries` of the repository at `root` through a temporary index, so files the user
/// staged but did not include stay staged and out of the commit (as `git commit --only`).
/// A partially staged file included with `Check::Staged` commits its staged part only.
pub fn commit(root: &Path, msg: &str, amend: bool, entries: &[CommitEntry], opts: &CommitOptions) -> Res<String> {
    if msg.trim().is_empty() {
        return Err("Specify commit message".into());
    }
    if entries.is_empty() && !amend {
        return Err("No changes selected for commit".into());
    }
    let tmp = {
        let p = git(root, &["rev-parse", "--git-path", "osiris-commit-index"])?;
        let p = PathBuf::from(p.trim());
        if p.is_absolute() { p } else { root.join(p) }
    };
    let _ = std::fs::remove_file(&tmp);
    let tmp_s = tmp.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", tmp_s.as_str())];
    let result = (|| {
        if git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok() {
            git_with(root, &["read-tree", "HEAD"], &env, None)?;
        }
        let worktree: Vec<&str> = entries.iter().filter(|e| e.check == Check::All).map(|e| e.path).collect();
        let staged: Vec<&str> = entries.iter().filter(|e| e.check == Check::Staged).map(|e| e.path).collect();
        for chunk in worktree.chunks(200) {
            let mut args = vec!["add", "-A", "--"];
            args.extend(chunk);
            git_with(root, &args, &env, None)?;
        }
        if !staged.is_empty() {
            let mut args = vec!["ls-files", "-s", "-z", "--"];
            args.extend(&staged);
            let info = git(root, &args)?;
            let present: Vec<&str> = info.split_terminator('\0').filter_map(|l| l.split_once('\t').map(|(_, p)| p)).collect();
            // Staged deletions: not in the real index, so out of the commit's tree too.
            let gone: Vec<&str> = staged.iter().copied().filter(|p| !present.contains(p)).collect();
            if !gone.is_empty() {
                let mut args = vec!["rm", "--cached", "-q", "--ignore-unmatch", "--"];
                args.extend(&gone);
                git_with(root, &args, &env, None)?;
            }
            if !info.is_empty() {
                let lines: String = info.split_terminator('\0').map(|l| format!("{l}\0")).collect();
                git_with(root, &["update-index", "-z", "--index-info"], &env, Some(&lines))?;
            }
        }
        let mut args = vec!["commit", "-F", "-", "--cleanup=strip"];
        if amend {
            args.push("--amend");
        }
        if opts.sign_off {
            args.push("--signoff");
        }
        if !opts.run_hooks {
            args.push("--no-verify");
        }
        let author;
        if !opts.author.trim().is_empty() {
            author = format!("--author={}", opts.author.trim());
            args.push(&author);
        }
        git_with(root, &args, &env, Some(msg))
    })();
    let _ = std::fs::remove_file(&tmp);
    let out = result?;
    // The real index follows the new HEAD for the files committed from the working tree.
    let worktree: Vec<&str> = entries.iter().filter(|e| e.check == Check::All).map(|e| e.path).collect();
    for chunk in worktree.chunks(200) {
        let mut args = vec!["reset", "-q", "HEAD", "--"];
        args.extend(chunk);
        let _ = git(root, &args);
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct CommitOptions {
    pub sign_off: bool,
    pub run_hooks: bool,
    pub author: String,
}

impl Default for CommitOptions {
    fn default() -> Self {
        Self { sign_off: false, run_hooks: true, author: String::new() }
    }
}

/// Pushes the current branch; without an upstream it is pushed to the only (or `origin`) remote.
pub fn push(root: &Path) -> Res<String> {
    let upstream = git(root, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).is_ok();
    if upstream {
        return git(root, &["push", "--porcelain"]);
    }
    let remotes = git(root, &["remote"])?;
    let remotes: Vec<&str> = remotes.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    let remote = if remotes.contains(&"origin") { "origin" } else { remotes.first().copied().ok_or("No remote to push to")? };
    git(root, &["push", "--porcelain", "-u", remote, "HEAD"])
}

/// Rollback: unstages and restores tracked files; added files become unversioned, or are deleted
/// when `delete_added` is set.
pub fn rollback(root: &Path, files: &[&Change], delete_added: bool) -> Res<()> {
    let has_head = git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
    let staged: Vec<&str> = files.iter().filter(|c| c.x != ' ' && c.x != '?').map(|c| c.path.as_str()).collect();
    for chunk in staged.chunks(200) {
        if has_head {
            let mut args = vec!["reset", "-q", "HEAD", "--"];
            args.extend(chunk);
            git(root, &args)?;
        } else {
            let mut args = vec!["rm", "--cached", "-q", "-r", "--ignore-unmatch", "--"];
            args.extend(chunk);
            git(root, &args)?;
        }
    }
    let added: Vec<&Change> = files.iter().copied().filter(|c| c.kind() == Some(Kind::Added)).collect();
    let restore: Vec<&str> = files.iter().filter(|c| c.kind() != Some(Kind::Added)).map(|c| c.path.as_str()).collect();
    for chunk in restore.chunks(200) {
        let mut args = vec!["checkout", "-q", "--"];
        args.extend(chunk);
        git(root, &args)?;
    }
    if delete_added {
        for c in added {
            let p = root.join(&c.path);
            if p.is_file() {
                std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", c.path))?;
            }
        }
    }
    Ok(())
}

/// The commit message of HEAD (for Amend).
pub fn last_message(root: &Path) -> Res<String> {
    Ok(git(root, &["log", "-1", "--format=%B"])?.trim_end().to_string())
}

// ------------------------------------------------------------------ stashes

#[derive(Clone, Debug, PartialEq)]
pub struct Stash {
    pub repo: usize,
    pub index: usize,
    pub id: String,
    pub message: String,
    /// Committer time (Unix seconds).
    pub time: i64,
    pub has_untracked: bool,
}

pub fn stashes(repo: usize, root: &Path) -> Res<Vec<Stash>> {
    let s = git(root, &["stash", "list", "--format=%H%x1f%ct%x1f%P%x1f%gs%x1e"])?;
    Ok(s.split('\x1e')
        .map(|r| r.trim_start_matches(['\n', '\r']))
        .filter(|r| !r.is_empty())
        .enumerate()
        .map(|(index, r)| {
            let f: Vec<&str> = r.split('\x1f').collect();
            Stash {
                repo,
                index,
                id: f.first().unwrap_or(&"").to_string(),
                time: f.get(1).and_then(|t| t.trim().parse().ok()).unwrap_or(0),
                has_untracked: f.get(2).is_some_and(|p| p.split_whitespace().count() > 2),
                message: f.get(3).unwrap_or(&"").trim_end().to_string(),
            }
        })
        .collect())
}

/// Splits `On main: msg` / `WIP on main: 1a2b3c subject` into the branch and the text.
pub fn stash_label(message: &str) -> (Option<String>, String) {
    let rest = message.strip_prefix("WIP on ").or_else(|| message.strip_prefix("On "));
    if let Some(rest) = rest
        && let Some((branch, text)) = rest.split_once(':')
    {
        let text = text.trim();
        return (Some(branch.to_string()), if text.is_empty() { message.to_string() } else { text.to_string() });
    }
    (None, message.to_string())
}

pub fn stash_push(root: &Path, message: &str, keep_index: bool, untracked: bool, paths: &[&str]) -> Res<String> {
    let mut args = vec!["stash", "push"];
    if keep_index {
        args.push("--keep-index");
    }
    if untracked {
        args.push("--include-untracked");
    }
    if !message.trim().is_empty() {
        args.push("-m");
        args.push(message.trim());
    }
    let literal: Vec<_> = paths.iter().map(|p| format!(":(literal){p}")).collect();
    if !literal.is_empty() {
        args.push("--");
        args.extend(literal.iter().map(String::as_str));
    }
    git(root, &args)
}

pub fn stash_apply(root: &Path, index: usize, pop: bool) -> Res<String> {
    let r = format!("stash@{{{index}}}");
    git(root, &["stash", if pop { "pop" } else { "apply" }, &r])
}

pub fn stash_drop(root: &Path, index: usize) -> Res<String> {
    let r = format!("stash@{{{index}}}");
    git(root, &["stash", "drop", &r])
}

/// The files a stash changes (its untracked snapshot included), as `(status letter, path)`.
pub fn stash_files(root: &Path, s: &Stash) -> Res<Vec<(char, String)>> {
    let mut out = Vec::new();
    let parse = |text: String, out: &mut Vec<(char, String)>| {
        let parts: Vec<&str> = text.split_terminator('\0').collect();
        for p in parts.chunks_exact(2) {
            out.push((p[0].chars().next().unwrap_or('M'), p[1].to_string()));
        }
    };
    let base = format!("{}^1", s.id);
    parse(git(root, &["diff-tree", "-r", "--no-renames", "--name-status", "-z", &base, &s.id])?, &mut out);
    if s.has_untracked {
        let u = format!("{}^3", s.id);
        if let Ok(t) = git(root, &["ls-tree", "-r", "--name-only", "-z", &u]) {
            out.extend(t.split_terminator('\0').map(|p| ('?', p.to_string())));
        }
    }
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    Ok(out)
}

/// Text of `path` at `rev` ("" when it does not exist there).
pub fn show(root: &Path, rev: &str, path: &str) -> String {
    git(root, &["show", &format!("{rev}:{path}")]).unwrap_or_default()
}

/// Update Project: `git pull` in every repository with an upstream.
pub fn update(root: &Path) -> Res<String> {
    if git(root, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).is_err() {
        return Ok(String::new());
    }
    git(root, &["pull", "--no-edit"])
}

/// The diff the agent reads to write the commit message.
pub fn patch_of(root: &Path, paths: &[&str]) -> String {
    let mut args = vec!["diff", "HEAD", "--no-color", "--"];
    args.extend(paths);
    let mut s = git(root, &args).unwrap_or_default();
    for p in paths {
        if s.contains(&format!(" b/{p}\n")) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(root.join(p)) {
            s.push_str(&format!("diff --git a/{p} b/{p}\nnew file\n--- /dev/null\n+++ b/{p}\n"));
            for l in text.lines().take(400) {
                s.push('+');
                s.push_str(l);
                s.push('\n');
            }
        }
    }
    s
}
