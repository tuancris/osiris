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
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

enum Output {
    Connecting(Vec<u8>),
    Ready(Box<dyn Write + Send>),
}
pub struct Wire {
    stdin: Arc<Mutex<Option<Output>>>,
    js: Option<(Arc<Mutex<Option<std::net::SocketAddr>>>, Notify)>,
    #[cfg(windows)]
    server_job: Mutex<Option<ide_core::process::Job>>,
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

// Queue initialize until Delve connects. The Win32 message loop never waits on accept.
fn accept_delve(
    listener: std::net::TcpListener,
    input: &Mutex<Option<Output>>,
) -> std::io::Result<std::net::TcpStream> {
    use std::io::{Error, ErrorKind};
    use std::time::{Duration, Instant};
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if input.lock().is_none() {
            return Err(ErrorKind::Interrupted.into());
        }
        match listener.accept() {
            Ok((mut socket, _)) => {
                socket.set_nonblocking(false)?;
                socket.set_nodelay(true)?;
                let mut lock = input.lock();
                let Some(Output::Connecting(bytes)) = lock.take() else { return Err(ErrorKind::Interrupted.into()) };
                socket.write_all(&bytes)?;
                *lock = Some(Output::Ready(Box::new(socket.try_clone()?)));
                return Ok(socket);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(e),
        }
    }
    Err(Error::new(ErrorKind::TimedOut, "Debug adapter did not connect"))
}
impl Wire {
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &[(&str, String)],
        notify: Notify,
    ) -> std::io::Result<Wire> {
        Self::open(program, args, cwd, env, notify, None)
    }
    pub fn delve(dlv: &Path, cwd: &Path, notify: Notify) -> std::io::Result<Wire> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        Self::open(
            dlv,
            &["dap".into(), format!("--client-addr={addr}")],
            cwd,
            &[],
            notify,
            Some(listener),
        )
    }
    pub fn native(codelldb: &Path, cwd: &Path, notify: Notify) -> std::io::Result<Self> {
        let l = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = l.local_addr()?.port();
        Self::open(codelldb, &["--connect".into(), port.to_string()], cwd, &[], notify, Some(l))
    }

    /// A debug adapter that is already listening (Delve headless, `debugpy --listen`, Godot's
    /// editor): DAP straight over TCP, nothing spawned.
    pub fn connect(host: &str, port: u16, notify: Notify) -> std::io::Result<Self> {
        use std::net::ToSocketAddrs;
        let host = host.trim_matches(['[', ']']);
        let addrs: Vec<_> = (host, port).to_socket_addrs()?.collect();
        let mut last = std::io::Error::other(format!("Cannot resolve {host}"));
        for a in addrs {
            match std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(5)) {
                Ok(socket) => return Self::over(socket, notify),
                Err(e) => last = e,
            }
        }
        Err(std::io::Error::new(last.kind(), format!("Cannot connect to {host}:{port}: {last}")))
    }

    pub fn js_child(&self) -> std::io::Result<Self> {
        let (addr, notify) = self.js.as_ref().unwrap();
        let addr = addr.lock().ok_or_else(|| std::io::Error::other("Node adapter not ready"))?;
        let socket = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200))?;
        Self::over(socket, notify.clone())
    }

    fn over(socket: std::net::TcpStream, notify: Notify) -> std::io::Result<Self> {
        socket.set_nodelay(true)?;
        let wire = Wire {
            js: None,
            #[cfg(windows)]
            server_job: Mutex::new(None),
            child: Mutex::new(None),
            stdin: Arc::new(Mutex::new(Some(Output::Ready(Box::new(socket.try_clone()?))))),
            inbox: Arc::default(),
            alive: Arc::new(AtomicBool::new(true)),
            stderr: Arc::default(),
        };
        let (q, alive, wake) = (wire.inbox.clone(), wire.alive.clone(), notify.clone());
        std::thread::spawn(move || {
            let mut r = BufReader::new(socket);
            while let Some(v) = read_frame(&mut r) {
                q.lock().push_back(v);
                wake();
            }
            alive.store(false, Ordering::SeqCst);
            wake();
        });
        Ok(wire)
    }

    fn open(
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &[(&str, String)],
        notify: Notify,
        listener: Option<std::net::TcpListener>,
    ) -> std::io::Result<Wire> {
        let mut cmd = Command::new(program);
        super::run::sdk_env(&mut cmd,cwd);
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
        let ruby = args.first().is_some_and(|a| a == "-rdebug/open");
        let js = args
            .first()
            .is_some_and(|a| ruby || a.ends_with("dapDebugServer.js"))
            .then(|| (Arc::new(Mutex::new(None)), notify.clone()));
        let stdin = Arc::new(Mutex::new(if listener.is_some() || js.is_some() {
            Some(Output::Connecting(Vec::new()))
        } else {
            child.stdin.take().map(|w| Output::Ready(Box::new(w)))
        }));
        let mut stdout = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();
        let inbox: Arc<Mutex<VecDeque<Value>>> = Arc::default();
        let banner = if ruby {
            let output = stdout.take().unwrap();
            forward_output(BufReader::new(output), inbox.clone(), notify.clone(), "stdout");
            stderr_pipe.take()
        } else {
            None
        };
        let alive = Arc::new(AtomicBool::new(true));
        let stderr: Arc<Mutex<VecDeque<String>>> = Arc::default();
        {
            let inbox = inbox.clone();
            let alive = alive.clone();
            let notify = notify.clone();
            let input = stdin.clone();
            let server = js.clone();
            let errors = stderr.clone();
            std::thread::spawn(move || {
                let stream: Option<Box<dyn Read + Send>> = if let Some((addr, _)) = server {
                    let connect = || -> std::io::Result<std::net::TcpStream> {
                        let mut line = String::new();
                        let address = if let Some(pipe) = banner {
                            let mut reader = BufReader::new(pipe);
                            loop {
                                line.clear();
                                if reader.read_line(&mut line)? == 0 {
                                    return Err(std::io::Error::other(
                                        "Ruby debugger failed to start. Check the debug gem.",
                                    ));
                                }
                                if let Some((_, a)) = line.trim().split_once("Debugger can attach via TCP/IP (") {
                                    forward_output(reader, inbox.clone(), notify.clone(), "stderr");
                                    break a.strip_suffix(')');
                                }
                                errors.lock().push_back(line.clone());
                            }
                        } else {
                            BufReader::new(stdout.unwrap()).read_line(&mut line)?;
                            line.trim().strip_prefix("Debug server listening at ")
                        };
                        let a = address
                            .and_then(|s| s.parse::<std::net::SocketAddr>().ok())
                            .filter(|a| a.ip().is_loopback())
                            .ok_or_else(|| std::io::Error::other("Invalid adapter address"))?;
                        *addr.lock() = Some(a);
                        let mut socket = std::net::TcpStream::connect(a)?;
                        socket.set_nodelay(true)?;
                        let mut lock = input.lock();
                        let Some(Output::Connecting(bytes)) = lock.take() else {
                            return Err(std::io::ErrorKind::Interrupted.into());
                        };
                        socket.write_all(&bytes)?;
                        *lock = Some(Output::Ready(Box::new(socket.try_clone()?)));
                        Ok(socket)
                    };
                    match connect() {
                        Ok(s) => Some(Box::new(s)),
                        Err(e) => {
                            errors.lock().push_back(e.to_string());
                            None
                        }
                    }
                } else if let Some(l) = listener {
                    match accept_delve(l, &input) {
                        Ok(s) => Some(Box::new(s)),
                        Err(e) => {
                            errors.lock().push_back(e.to_string());
                            None
                        }
                    }
                } else {
                    stdout.map(|out| Box::new(out) as _)
                };
                if let Some(out) = stream {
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
        #[cfg(windows)]
        let server_job = Mutex::new(js.as_ref().and_then(|_| ide_core::process::Job::for_child(&child)));
        Ok(Wire {
            #[cfg(windows)]
            server_job,
            js,
            stdin,
            child: Mutex::new(Some(child)),
            inbox,
            alive,
            stderr,
        })
    }

    pub fn send(&self, v: &Value) -> bool {
        let mut g = self.stdin.lock();
        match g.as_mut() {
            Some(Output::Ready(w)) => write_frame(w, v).is_ok(),
            Some(Output::Connecting(bytes)) => write_frame(bytes, v).is_ok(),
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
            // The standalone Node server accepts more sessions after disconnect.
            // Close the job here, even when the IDE exits before a reaper can run.
            if self.js.is_some() {
                #[cfg(windows)]
                drop(self.server_job.lock().take());
                let _ = c.kill();
            }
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

fn forward_output(
    reader: impl BufRead + Send + 'static,
    queue: Arc<Mutex<VecDeque<Value>>>,
    notify: Notify,
    category: &'static str,
) {
    std::thread::spawn(move || {
        for line in reader.split(b'\n').map_while(Result::ok) {
            queue.lock().push_back(serde_json::json!({"type":"event","event":"output","body":{"category":category,"output":format!("{}\n",String::from_utf8_lossy(&line))}}));
            notify();
        }
    });
}
