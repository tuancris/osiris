//! `Content-Length`-framed JSON over a child process's stdio: the transport the
//! Language Server Protocol and the Debug Adapter Protocol share.
//!
//! One reader thread per child parses frames into an inbox and wakes the UI;
//! everything else (request bookkeeping, state) runs on the UI thread, so the
//! clients need no async runtime and no locks beyond the inbox.

use super::run::Notify;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Wire {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    inbox: Arc<Mutex<VecDeque<Value>>>,
    alive: Arc<AtomicBool>,
    /// The last lines the child wrote to stderr, to explain a crash.
    pub stderr: Arc<Mutex<VecDeque<String>>>,
}

/// Writes one frame.
pub fn write_frame(w: &mut impl Write, v: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(v)?;
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(&body)?;
    w.flush()
}

/// Reads one frame; `None` at end of stream or on a broken header.
pub fn read_frame(r: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut len: Option<usize> = None;
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let l = line.trim_end();
            if l.is_empty() {
                if len.is_some() {
                    break;
                }
                continue;
            }
            if let Some((k, v)) = l.split_once(':')
                && k.trim().eq_ignore_ascii_case("content-length")
            {
                len = v.trim().parse().ok();
            }
        }
        let mut body = vec![0u8; len?];
        r.read_exact(&mut body).ok()?;
        // A frame that isn't JSON is skipped rather than ending the session.
        if let Ok(v) = serde_json::from_slice(&body) {
            return Some(v);
        }
    }
}

impl Wire {
    pub fn spawn(program: &Path, args: &[String], cwd: &Path, env: &[(&str, String)], notify: Notify) -> std::io::Result<Wire> {
        let mut cmd = Command::new(program);
        cmd.args(args).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let inbox: Arc<Mutex<VecDeque<Value>>> = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        let stderr: Arc<Mutex<VecDeque<String>>> = Arc::default();
        {
            let inbox = inbox.clone();
            let alive = alive.clone();
            let notify = notify.clone();
            std::thread::spawn(move || {
                if let Some(out) = stdout {
                    let mut r = BufReader::with_capacity(64 * 1024, out);
                    while let Some(v) = read_frame(&mut r) {
                        inbox.lock().push_back(v);
                        notify();
                    }
                }
                alive.store(false, Ordering::SeqCst);
                notify();
            });
        }
        if let Some(err) = stderr_pipe {
            let stderr = stderr.clone();
            std::thread::spawn(move || {
                let r = BufReader::new(err);
                for line in r.split(b'\n').map_while(Result::ok) {
                    let mut q = stderr.lock();
                    q.push_back(String::from_utf8_lossy(&line).trim_end().to_owned());
                    if q.len() > 40 {
                        q.pop_front();
                    }
                }
            });
        }
        Ok(Wire { stdin: Mutex::new(stdin), child: Mutex::new(Some(child)), inbox, alive, stderr })
    }

    pub fn send(&self, v: &Value) -> bool {
        let mut g = self.stdin.lock();
        match g.as_mut() {
            Some(w) => write_frame(w, v).is_ok(),
            None => false,
        }
    }

    pub fn drain(&self) -> Vec<Value> {
        self.inbox.lock().drain(..).collect()
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn last_stderr(&self) -> String {
        self.stderr.lock().iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join("\n")
    }

    /// Closes stdin (a polite server exits on its own) and kills the process after a grace period.
    pub fn shutdown(&self) {
        self.stdin.lock().take();
        if let Some(mut c) = self.child.lock().take() {
            std::thread::spawn(move || {
                for _ in 0..60 {
                    if matches!(c.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn frames_round_trip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &json!({"a": "xin chào", "n": 1})).unwrap();
        write_frame(&mut buf, &json!([1, 2])).unwrap();
        let mut r = std::io::Cursor::new(buf);
        assert_eq!(read_frame(&mut r).unwrap()["a"], "xin chào");
        assert_eq!(read_frame(&mut r).unwrap()[1], 2);
        assert!(read_frame(&mut r).is_none());
    }

    #[test]
    fn extra_headers_and_bad_bodies_are_tolerated() {
        let raw = b"Content-Type: x\r\nContent-Length: 3\r\n\r\nxyzContent-Length: 2\r\n\r\n{}";
        let mut r = std::io::Cursor::new(raw.to_vec());
        assert_eq!(read_frame(&mut r).unwrap(), json!({}));
    }
}
