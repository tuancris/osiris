use super::*;
use ide_agent::AgentCliInstallResult;
use crate::compat::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

impl Hub {
    pub fn signing_in(&self, id: &str) -> bool {
        self.signing.lock().contains(id)
    }

    pub fn sign_in(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let install = {
            let store = self.store.lock();
            let p = store.provider(id).ok_or("Unknown agent")?;
            if p.installed {
                None
            } else {
                Some(p.cli_install_command.clone().ok_or("Configure the agent executable first")?)
            }
        };
        if !self.signing.lock().insert(id.to_owned()) {
            return Err("Sign-in already in progress".into());
        }
        self.store.lock().login_status.remove(id);
        let me = self.clone();
        let id = id.to_owned();
        std::thread::spawn(move || {
            let result = me.login(&id, install);
            me.signing.lock().remove(&id);
            let mut s = me.store.lock();
            s.probes.remove(&id);
            let message = format!("{id}: {}", result.unwrap_or_else(|e| format!("Sign-in failed. {e}")));
            s.login_status.insert(id, message.clone());
            s.messages.push(message);
            drop(s);
            me.wake();
        });
        Ok(())
    }

    fn login(&self, id: &str, install: Option<String>) -> Result<String, String> {
        if let Some(cmd) = install {
            let run = || self.mgr.cli_install(id, &cmd, &self.cancel).map_err(|e| e.to_string());
            let mut result = run()?;
            if matches!(result, AgentCliInstallResult::NodeRequired) {
                private_node(&data_dir().join("agents/cli"), &self.cancel)?;
                result = run()?;
            }
            match result {
                AgentCliInstallResult::Installed => (),
                AgentCliInstallResult::Error { code } => return Err(format!("npm: {code}")),
                _ => return Err("Install Node.js with npm first.".into()),
            }
            self.mgr.reload_providers();
            let list = self.mgr.providers();
            self.store.lock().providers = list;
            self.wake();
        }
        let launch = self.mgr.login_launch(id).map_err(|e| e.to_string())?;
        if self.cancel.is_cancelled() {
            return Err("Cancelled".into());
        }
        if !matches!(id, "claude" | "codex") {
            open_console(&launch.program, &launch.args, &launch.env, &self.root)?;
            return Ok("Finish sign-in in the agent console.".into());
        }
        let (login, status) = browser_args(id, launch.args)?;
        let run = |args: &[String]| {
            let mut cmd = Command::new(&launch.program);
            cmd.args(args).envs(&launch.env).current_dir(&self.root);
            for k in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "OPENAI_API_KEY", "CODEX_API_KEY"] {
                cmd.env_remove(k);
            }
            hidden(cmd, &self.cancel)
        };
        // Keep an authenticated CLI session and only open the browser on request
        // when the CLI says authentication is required.
        if run(&status)? {
            return Ok("Signed in (verified by CLI).".into());
        }
        if !run(&login)? {
            return Err("Browser sign-in cancelled or unavailable. Try the CLI in Terminal.".into());
        }
        if !run(&status)? {
            return Err("The CLI could not confirm authentication.".into());
        }
        Ok("Signed in (verified by CLI).".into())
    }
}

// Preserve npm shim prefixes when node_runtime has rewritten the executable.
fn browser_args(id: &str, mut prefix: Vec<String>) -> Result<(Vec<String>, Vec<String>), String> {
    match id {
        "claude" => prefix.push("auth".into()),
        "codex" if prefix.last().is_some_and(|s| s == "login") => {}
        _ => return Err("Unsupported browser sign-in command".into()),
    }
    let mut status = prefix.clone();
    if id == "claude" {
        prefix.push("login".into());
    }
    status.push("status".into());
    Ok((prefix, status))
}

fn hidden(mut cmd: Command, cancel: &ide_core::CancellationToken) -> Result<bool, String> {
    let mut child = cmd
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Keep the tail of the output: when no browser opens, the CLI prints the sign-in URL or a
    // prompt, and the user must see it instead of a bare timeout.
    let tail = std::sync::Arc::new(parking_lot::Mutex::new(String::new()));
    for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
                 child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
        let tail = tail.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(pipe).lines().map_while(Result::ok) {
                let mut t = tail.lock();
                t.push_str(line.trim());
                t.push('\n');
                if t.len() > 8192 {
                    let cut = t.len() - 4096;
                    let cut = (cut..t.len()).find(|&i| t.is_char_boundary(i)).unwrap_or(t.len());
                    t.drain(..cut);
                }
            }
        });
    }
    let hint = || {
        let t = tail.lock();
        let url = t.split_whitespace().find(|w| w.starts_with("https://")).map(|u| format!(" Open {u} to continue."));
        url.or_else(|| t.lines().rev().find(|l| !l.is_empty()).map(|l| format!(" {}", l.chars().take(200).collect::<String>())))
            .unwrap_or_default()
    };
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) if !cancel.is_cancelled() && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(200))
            }
            _ => {
                ide_core::process::kill_tree(&mut child);
                let _ = child.wait();
                return Err(format!("Cancelled or timed out.{}", hint()));
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn private_node(_root: &Path, _cancel: &ide_core::CancellationToken) -> Result<(), String> {
    Err("Install Node.js with npm first.".into())
}

#[cfg(windows)]
fn private_node(root: &Path, cancel: &ide_core::CancellationToken) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    if !cfg!(target_arch = "x86_64") {
        return Err("Install Node.js with npm for this architecture.".into());
    }
    let dest = root.join("node-runtime");
    if dest.join("npm.cmd").is_file() {
        return Ok(());
    }
    let io = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(root).map_err(io)?;
    let tmp = tempfile::tempdir_in(root).map_err(io)?;
    let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot missing")?).join("System32");
    let mut curl = Command::new(system.join("curl.exe"));
    curl.current_dir(tmp.path()).args([
        "-q",
        "-fsS",
        "--max-time",
        "120",
        "-o",
        "node.zip",
        "https://nodejs.org/dist/v22.24.0/node-v22.24.0-win-x64.zip",
    ]);
    if !hidden(curl, cancel)? {
        return Err("Node.js download failed.".into());
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut std::fs::File::open(tmp.path().join("node.zip")).map_err(io)?, &mut digest).map_err(io)?;
    if format!("{:x}", digest.finalize()) != "4263b6f719b291ceec663d4416100e745429f3981e76eb97d362409e635e3366" {
        return Err("Node.js checksum mismatch.".into());
    }
    let mut tar = Command::new(system.join("tar.exe"));
    tar.current_dir(tmp.path()).args(["-xf", "node.zip"]);
    if !hidden(tar, cancel)? {
        return Err("Could not unpack Node.js.".into());
    }
    std::fs::rename(tmp.path().join("node-v22.24.0-win-x64"), &dest)
        .or_else(|e| if dest.join("npm.cmd").is_file() { Ok(()) } else { Err(e) })
        .map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_login_and_verification_keep_node_prefix() {
        let (login, status) = browser_args("claude", vec!["cli.js".into()]).unwrap();
        assert_eq!(login, ["cli.js", "auth", "login"]);
        assert_eq!(status, ["cli.js", "auth", "status"]);
        let (login, status) = browser_args("codex", vec!["login".into()]).unwrap();
        assert_eq!(login, ["login"]);
        assert_eq!(status, ["login", "status"]);
        assert!(browser_args("codex", vec![]).is_err());
    }

    #[test]
    fn hidden_process_checks_exit_code() {
        for n in [0, 1] {
            let mut cmd = Command::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
            if cfg!(windows) { cmd.arg("/d"); }
            cmd.args([if cfg!(windows) { "/c" } else { "-c" }, &format!("exit {n}")]);
            assert_eq!(hidden(cmd, &ide_core::CancellationToken::new()).unwrap(), n == 0);
        }
    }

    // Run in its own test process with isolated OSIRIS_AGENT_DATA and npm cache.
    #[test]
    #[ignore]
    fn managed_gemini_install() {
        let root = data_dir();
        assert!(std::env::var_os("OSIRIS_AGENT_DATA").is_some() && !root.exists());
        std::fs::create_dir_all(&root).unwrap();
        private_node(&root.join("agents/cli"), &ide_core::CancellationToken::new()).unwrap();
        let h = Hub::new(&root, Arc::new(|| {})).unwrap();
        let p = h.mgr.providers().into_iter().find(|p| p.id == "gemini").unwrap();
        let cmd = p.cli_install_command.unwrap();
        let result = h.mgr.cli_install("gemini", &cmd, &h.cancel).unwrap();
        assert!(matches!(result, AgentCliInstallResult::Installed), "{result:?}");
        h.mgr.reload_providers();
        let launch = h.mgr.login_launch("gemini").unwrap();
        assert!(launch.program.starts_with(&root));
        let mut cmd = Command::new(launch.program);
        cmd.envs(launch.env).args(launch.args).arg("--version").current_dir(&root);
        assert!(hidden(cmd, &h.cancel).unwrap());
        h.mgr.cli_remove_managed("gemini").unwrap();
        h.mgr.shutdown();
    }
}
