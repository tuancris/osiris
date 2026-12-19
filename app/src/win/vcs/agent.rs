//! Generate Commit Message with Agent: the coding agent CLI the user has installed
//! (Claude Code, Codex or Gemini) reads the changes and writes the message. The prompt
//! and the cleanup of the reply follow OpenIDEA's `agents/commitMessage.ts`.

use super::git::Res;
use crate::compat::CommandExt;
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const PATCH_BUDGET: usize = 48_000;
const FILE_BUDGET: usize = 8_000;
const TIMEOUT: Duration = Duration::from_secs(180);

/// `patch` within the budget: long files keep their beginning, the rest are listed by name.
pub fn fit_patch(patch: &str) -> String {
    if patch.len() <= PATCH_BUDGET {
        return patch.to_string();
    }
    let mut left = PATCH_BUDGET;
    let mut out = String::new();
    let mut omitted = Vec::new();
    let mut files: Vec<&str> = Vec::new();
    let mut start = 0;
    for (i, _) in patch.match_indices("diff --git ") {
        if i > start && (i == 0 || patch.as_bytes()[i - 1] == b'\n') {
            files.push(&patch[start..i]);
            start = i;
        }
    }
    files.push(&patch[start..]);
    for f in files {
        let head = f.lines().next().unwrap_or("");
        if f.len() <= FILE_BUDGET && f.len() <= left {
            out.push_str(f);
            left -= f.len();
        } else if left >= 1000 {
            let mut cut = FILE_BUDGET.min(left).min(f.len());
            while !f.is_char_boundary(cut) {
                cut -= 1;
            }
            let part = &f[..cut];
            let part = part.rfind('\n').map(|k| &part[..k]).unwrap_or(part);
            out.push_str(part);
            out.push_str("\n… (rest of this file's diff omitted)\n");
            left = left.saturating_sub(part.len());
        } else {
            omitted.push(head.rsplit(" b/").next().unwrap_or(head).to_string());
        }
    }
    if !omitted.is_empty() {
        out.push_str(&format!("\nDiff omitted for: {}\n", omitted.join(", ")));
    }
    out
}

pub fn prompt(patch: &str, recent: &str) -> String {
    let mut lines = vec![
        "Write a commit message".to_string(),
        String::new(),
        "Write the commit message for the changes below, which are about to be committed:".into(),
        "- A subject line of at most 72 characters, in the imperative mood (\"Add …\", \"Fix …\"), without a trailing period.".into(),
        "- Only when the subject can't say it all: a blank line and a short body on what changed and why.".into(),
        "- Don't edit files or run commands. The whole diff is below.".into(),
        "- Reply with the commit message only: no quotes, no code fence, no commentary.".into(),
    ];
    let recent: Vec<&str> = recent.lines().map(str::trim).filter(|s| !s.is_empty()).take(5).collect();
    if !recent.is_empty() {
        lines.push(String::new());
        lines.push("Subjects of the latest commits here, for the style to follow:".into());
        lines.extend(recent.iter().map(|s| format!("- {s}")));
    }
    lines.push(String::new());
    lines.push("<changes>".into());
    lines.push(fit_patch(patch).trim_end().to_string());
    lines.push("</changes>".into());
    lines.join("\n")
}

/// The commit message in a reply, without the quotes, fence or label wrapped around it.
pub fn message_of(reply: &str) -> String {
    let mut text = reply.replace("\r\n", "\n").trim().to_string();
    if let Some(start) = text.find("```") {
        let after = &text[start + 3..];
        if let Some(nl) = after.find('\n')
            && let Some(end) = after[nl + 1..].find("\n```")
        {
            text = after[nl + 1..nl + 1 + end].trim().to_string();
        }
    }
    if text.to_lowercase().starts_with("commit message:") {
        text = text["commit message:".len()..].trim().to_string();
    }
    for q in ['"', '\'', '`'] {
        if text.len() > 1 && text.starts_with(q) && text.ends_with(q) {
            text = text[1..text.len() - 1].to_string();
        }
    }
    let mut out = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().to_string()
}

fn find(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for &name in names {
            let name = if cfg!(windows) { name } else { name.split_once('.').map_or(name, |(stem, _)| stem) };
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// The installed agent CLI and the arguments that make it answer one prompt from stdin, read-only.
fn agent() -> Option<(PathBuf, Vec<&'static str>)> {
    if let Some(p) = find(&["claude.exe", "claude.cmd"]) {
        return Some((p, vec!["-p", "--output-format", "text"]));
    }
    if let Some(p) = find(&["codex.exe", "codex.cmd"]) {
        return Some((p, vec!["exec", "--sandbox", "read-only", "--skip-git-repo-check", "-"]));
    }
    if let Some(p) = find(&["gemini.exe", "gemini.cmd"]) {
        return Some((p, vec!["-p", " "]));
    }
    None
}

pub fn commit_message(patch: &str, recent: &str) -> Res<String> {
    if patch.trim().is_empty() {
        return Err("There are no changes to describe".into());
    }
    let (exe, args) = agent().ok_or("No coding agent was found. Install Claude Code, Codex or Gemini CLI to generate commit messages.")?;
    let mut child = Command::new(&exe)
        .args(&args)
        .creation_flags(0x08000000)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start {}: {e}", exe.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt(patch, recent).as_bytes());
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                return Err("The agent did not answer in time".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let reply = String::from_utf8_lossy(&out.stdout);
    let msg = message_of(&reply);
    if !out.status.success() || msg.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "The agent returned no message".into() } else { err });
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    #[test]
    fn cleans_replies() {
        assert_eq!(super::message_of("```\nFix crash\n```"), "Fix crash");
        assert_eq!(super::message_of("Commit message: \"Add login\""), "Add login");
        assert_eq!(super::message_of("Add x\n\n\n\nBody  "), "Add x\n\nBody");
    }
}
