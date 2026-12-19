//! MCP servers given to every coding agent session (Settings › Agents › MCP Servers).
//!
//! They are kept like OpenIDEA's Global scope: `mcp-servers.json` in Osiris's data folder holds
//! the servers with the *names* of their environment variables and HTTP headers, and the
//! values (tokens, API keys) go to the Windows Credential Manager. Editing goes through
//! `ide_agent::mcp`, the same code OpenIDEA uses, so pasted `{"mcpServers": …}` JSON from Claude,
//! Cursor or VS Code is understood the same way.

use ide_agent::{AgentMcpServer, McpImportSelection, McpProbeResult, McpScope, McpServer, McpServerInput};
use ide_ssh::secrets::SecretFile;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Map = BTreeMap<String, AgentMcpServer>;

fn file() -> PathBuf {
    super::hub::data_dir().join("mcp-servers.json")
}

fn secret_key(server: &str, kind: &str, name: &str) -> String {
    format!("mcp/{server}/{kind}/{name}")
}

/// The saved servers, without secret values.
fn read_raw() -> Map {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The saved servers with their secret values filled in.
pub fn load(secrets: &SecretFile) -> Map {
    let mut map = read_raw();
    for (name, srv) in &mut map {
        for (k, v) in srv.env.iter_mut() {
            if v.is_empty() {
                *v = secrets.get(&secret_key(name, "env", k)).unwrap_or_default();
            }
        }
        for (k, v) in srv.headers.iter_mut() {
            if v.is_empty() {
                *v = secrets.get(&secret_key(name, "header", k)).unwrap_or_default();
            }
        }
    }
    map
}

/// Writes `map`, moving every non-empty value into the credential store.
pub fn store(secrets: &SecretFile, map: &Map) -> Result<(), String> {
    let old = read_raw();
    let mut out = map.clone();
    for (name, srv) in &mut out {
        for (kind, values) in [("env", &mut srv.env), ("header", &mut srv.headers)] {
            for (k, v) in values.iter_mut() {
                if v.is_empty() {
                    // Empty means "unchanged": a failed credential read also loads as "", and
                    // must not erase the token. Removing the variable's line forgets it below.
                } else {
                    secrets.set(&secret_key(name, kind, k), v).map_err(|e| e.to_string())?;
                    v.clear();
                }
            }
        }
    }
    // Forget the secrets of removed servers and variables.
    for (name, srv) in &old {
        let now = out.get(name);
        for k in srv.env.keys() {
            if now.is_none_or(|n| !n.env.contains_key(k)) {
                secrets.delete(&secret_key(name, "env", k));
            }
        }
        for k in srv.headers.keys() {
            if now.is_none_or(|n| !n.headers.contains_key(k)) {
                secrets.delete(&secret_key(name, "header", k));
            }
        }
    }
    let path = file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let json = serde_json::to_vec_pretty(&out).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())
}

/// What agent sessions get: the enabled servers, with values.
pub fn session_servers(secrets: &SecretFile) -> Vec<McpServer> {
    list(secrets).into_iter().filter(|s| s.enabled).collect()
}

/// For the settings page (values included, shown masked).
pub fn list(secrets: &SecretFile) -> Vec<McpServer> {
    ide_agent::mcp::servers_from_settings(&load(secrets), &Map::new())
}

fn edit(secrets: &SecretFile, f: impl FnOnce(&mut Map, &mut Map) -> Result<(), String>) -> Result<(), String> {
    let mut user = load(secrets);
    let mut ws = Map::new();
    f(&mut user, &mut ws)?;
    store(secrets, &user)
}

pub fn save(secrets: &SecretFile, input: McpServerInput) -> Result<(), String> {
    edit(secrets, |u, w| ide_agent::mcp::apply_save(u, w, false, input))
}

/// Adds the servers of a pasted `{"mcpServers": {...}}` (or single server) snippet.
pub fn save_json(secrets: &SecretFile, raw: &str, fallback_name: Option<&str>) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    edit(secrets, |u, w| {
        names = ide_agent::mcp::apply_save_json(u, w, false, McpScope::User, raw, fallback_name, Vec::new())?;
        Ok(())
    })?;
    Ok(names)
}

pub fn remove(secrets: &SecretFile, id: &str) -> Result<(), String> {
    edit(secrets, |u, w| ide_agent::mcp::apply_remove(u, w, id).map(|_| ()))
}

pub fn set_enabled(secrets: &SecretFile, id: &str, on: bool) -> Result<(), String> {
    edit(secrets, |u, w| ide_agent::mcp::apply_set_enabled(u, w, id, on).map(|_| ()))
}

/// Imports every server found in other tools' configuration (Claude Code, Cursor, VS Code,
/// Copilot CLI, the project's `.mcp.json`…) that isn't configured yet. Returns the names.
pub fn import_detected(secrets: &SecretFile, project: Option<&Path>) -> Result<Vec<String>, String> {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let sources = ide_agent::mcp::discover_external_sources(home.as_deref(), project);
    let have = read_raw();
    let picks: Vec<McpImportSelection> = sources
        .iter()
        .flat_map(|s| s.servers.iter().map(move |srv| (s, srv)))
        .filter(|(_, srv)| !have.contains_key(&srv.name))
        .map(|(s, srv)| McpImportSelection { source_id: s.id.clone(), name: srv.name.clone() })
        .collect();
    if picks.is_empty() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    edit(secrets, |u, w| {
        names = ide_agent::mcp::apply_import_selected(u, w, home.as_deref(), project, McpScope::User, &picks, false)?;
        Ok(())
    })?;
    Ok(names)
}

/// Starts a stdio server, lists its tools and stops it. HTTP servers are checked with a plain
/// `initialize` request.
pub async fn probe(secrets: &SecretFile, name: &str, cwd: &Path) -> McpProbeResult {
    let map = load(secrets);
    let Some(srv) = map.get(name) else {
        return McpProbeResult {
            ok: false,
            server_name: None,
            server_version: None,
            protocol_version: None,
            tools: Vec::new(),
            duration_ms: 0,
            error: Some("Server not found".into()),
        };
    };
    match srv.transport {
        ide_agent::McpTransport::Stdio => ide_agent::mcp::probe_stdio_server(srv, cwd).await,
        transport => {
            let (url, headers) = (srv.url.clone().unwrap_or_default(), srv.headers.clone());
            let sse = transport == ide_agent::McpTransport::Sse;
            tokio::task::spawn_blocking(move || probe_remote(&url, &headers, sse))
                .await
                .unwrap_or_else(|e| failed(e.to_string(), 0))
        }
    }
}

fn failed(error: String, duration_ms: u32) -> McpProbeResult {
    McpProbeResult {
        ok: false,
        server_name: None,
        server_version: None,
        protocol_version: None,
        tools: Vec::new(),
        duration_ms,
        error: Some(error),
    }
}

/// Checks a remote server with Windows' curl.exe: Streamable HTTP gets a JSON-RPC
/// `initialize` POST; SSE must open its stream with an `endpoint` event. Headers (often
/// bearer tokens) go through a temporary file, never the command line other processes see.
fn probe_remote(url: &str, headers: &std::collections::BTreeMap<String, String>, sse: bool) -> McpProbeResult {
    use std::io::Write;
    use crate::compat::CommandExt;
    let start = std::time::Instant::now();
    let ms = || start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return failed("URL must start with http:// or https://".into(), 0);
    }
    let mut file = match tempfile::NamedTempFile::new() {
        Ok(f) => f,
        Err(e) => return failed(e.to_string(), 0),
    };
    let mut lines = String::new();
    for (k, v) in headers {
        if k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) {
            return failed(format!("Invalid header {k}"), 0);
        }
        lines.push_str(&format!("{k}: {v}\r\n"));
    }
    if sse {
        lines.push_str("Accept: text/event-stream\r\n");
    } else {
        lines.push_str("Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n");
    }
    if file.write_all(lines.as_bytes()).and_then(|_| file.flush()).is_err() {
        return failed("Cannot write request headers".into(), 0);
    }
    let mut cmd = std::process::Command::new(if cfg!(windows) { "curl.exe" } else { "/usr/bin/curl" });
    cmd.args(["-q", "-sS", "--globoff", "--max-time", "10", "--max-filesize", "1048576", "-H"])
        .arg(format!("@{}", file.path().display()))
        .creation_flags(0x0800_0000)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if !sse {
        cmd.args(["--data-binary", "@-"]);
    }
    cmd.arg("--url").arg(url);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("Cannot start curl.exe: {e}"), ms()),
    };
    if let Some(mut stdin) = child.stdin.take()
        && !sse
    {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"Osiris","version":"1"}}}"#;
        let _ = stdin.write_all(body.as_bytes());
    }
    let out = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => return failed(e.to_string(), ms()),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    if sse {
        // The stream stays open, so curl ends at --max-time: success is the endpoint event.
        return if text.contains("event: endpoint") || text.contains("event:endpoint") {
            McpProbeResult { ok: true, server_name: None, server_version: None, protocol_version: None, tools: Vec::new(), duration_ms: ms(), error: None }
        } else {
            failed(first_line(&out.stderr, &text, "No endpoint event from the SSE stream"), ms())
        };
    }
    // The reply is plain JSON or one SSE `data:` line carrying it.
    let reply = text
        .lines()
        .map(|l| l.strip_prefix("data:").unwrap_or(l).trim())
        .find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok().filter(|v| v.get("result").is_some() || v.get("error").is_some()));
    match reply {
        Some(v) if v.get("result").is_some() => {
            let r = &v["result"];
            let s = |p: &str| r.pointer(p).and_then(|x| x.as_str()).map(str::to_owned);
            McpProbeResult {
                ok: true,
                server_name: s("/serverInfo/name"),
                server_version: s("/serverInfo/version"),
                protocol_version: s("/protocolVersion"),
                tools: Vec::new(),
                duration_ms: ms(),
                error: None,
            }
        }
        Some(v) => failed(v["error"]["message"].as_str().unwrap_or("Server returned an error").to_owned(), ms()),
        None => failed(first_line(&out.stderr, &text, "No initialize reply"), ms()),
    }
}

fn first_line(stderr: &[u8], body: &str, fallback: &str) -> String {
    let err = String::from_utf8_lossy(stderr);
    let line = err.lines().chain(body.lines()).map(str::trim).find(|l| !l.is_empty()).unwrap_or(fallback);
    line.chars().take(200).collect()
}

/// JSON of one server as Claude Code and Cursor take it (values included), for Copy JSON.
pub fn to_json(srv: &McpServer) -> String {
    let mut o = serde_json::Map::new();
    match srv.transport {
        ide_agent::McpTransport::Stdio => {
            o.insert("command".into(), srv.command.clone().unwrap_or_default().into());
            if !srv.args.is_empty() {
                o.insert("args".into(), srv.args.clone().into());
            }
            if !srv.env.is_empty() {
                o.insert(
                    "env".into(),
                    srv.env
                        .iter()
                        .map(|kv| (kv.name.clone(), kv.value.clone().into()))
                        .collect::<serde_json::Map<_, _>>()
                        .into(),
                );
            }
        }
        _ => {
            o.insert("type".into(), if srv.transport == ide_agent::McpTransport::Sse { "sse" } else { "http" }.into());
            o.insert("url".into(), srv.url.clone().unwrap_or_default().into());
            if !srv.headers.is_empty() {
                o.insert(
                    "headers".into(),
                    srv.headers
                        .iter()
                        .map(|kv| (kv.name.clone(), kv.value.clone().into()))
                        .collect::<serde_json::Map<_, _>>()
                        .into(),
                );
            }
        }
    }
    let mut root = serde_json::Map::new();
    root.insert(srv.name.clone(), o.into());
    let mut top = serde_json::Map::new();
    top.insert("mcpServers".into(), root.into());
    serde_json::to_string_pretty(&serde_json::Value::Object(top)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_claude_json_round_trips() {
        let mut user = Map::new();
        let names = ide_agent::mcp::apply_save_json(
            &mut user,
            &mut Map::new(),
            false,
            McpScope::User,
            r#"{"mcpServers":{"fs":{"command":"npx","args":["-y","@modelcontextprotocol/server-filesystem","."],"env":{"TOKEN":"abc"}},"web":{"type":"http","url":"https://example.com/mcp","headers":{"Authorization":"Bearer x"}}}}"#,
            None,
            Vec::new(),
        )
        .unwrap();
        assert_eq!(names.len(), 2);
        let list = ide_agent::mcp::servers_from_settings(&user, &Map::new());
        let fs = list.iter().find(|s| s.name == "fs").unwrap();
        assert_eq!(fs.command.as_deref(), Some("npx"));
        assert_eq!(fs.env[0].value, "abc");
        let json = to_json(fs);
        assert!(json.contains("\"mcpServers\"") && json.contains("server-filesystem") && json.contains("TOKEN"));
        let web = list.iter().find(|s| s.name == "web").unwrap();
        assert!(to_json(web).contains("https://example.com/mcp"));
    }
}

#[test]
#[ignore = "isolated process with Python and Windows Credential Manager"]
fn mcp_stdio_cycle() {
    let tmp = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("OSIRIS_AGENT_DATA", tmp.path()) }
    let secrets = SecretFile::new(tmp.path().join("test.json"));
    std::fs::write(tmp.path().join("fixture.py"), include_str!("fixture.py")).unwrap();
    save_json(&secrets,r#"{"mcpServers":{"fixture":{"command":"python","args":["-u","fixture.py"],"env":{"TOKEN":"example-secret-12345"}}}}"#,None).unwrap();
    let srv = list(&secrets).pop().unwrap();
    let ok = srv.env[0].value == "example-secret-12345"
        && !std::fs::read_to_string(file()).unwrap().contains("example-secret-12345");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let result = rt.block_on(probe(&secrets, "fixture", tmp.path()));
    set_enabled(&secrets, &srv.id, false).unwrap();
    let disabled = session_servers(&secrets).is_empty() && list(&secrets).len() == 1;
    remove(&secrets, &srv.id).unwrap();
    assert!(ok && disabled && list(&secrets).is_empty());
    assert!(result.ok && !result.tools.is_empty(), "{:?}", result.error);
}
