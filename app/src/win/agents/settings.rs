//! Settings › Agents: **Coding Agents** (which agent CLIs are installed, signing in to their
//! accounts, API keys kept in the Windows Credential Manager, the command each one runs, and
//! custom ACP agents for any other AI) and **MCP Servers** (tools given to every agent: add,
//! paste JSON from Claude/Cursor/VS Code, import what other tools already configure, test).
//! Embedded in the Settings dialog; its hits are `Hit::Dialog(BASE + n)`.

use super::hub::{self, Hub};
use super::mcp;
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::MenuItem;
use crate::win::ui::TextField;
use ide_agent::{AgentProvider, McpProbeResult, McpScope, McpServer, McpServerInput, McpTransport};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// First dialog hit id of these pages (the Settings dialog forwards ids from here on).
pub const BASE: u32 = 5000;
/// Menu actions: `Action::Dialog(MENU + n)`.
pub const MENU: u32 = 9000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Agents,
    Mcp,
}

#[derive(Clone, Debug, PartialEq)]
enum T {
    AgentRow(String),
    AddAgent,
    Field(usize),
    SignIn,

    Check,
    SaveKey,
    RemoveKey,
    KeyLink(String),
    SaveCommand,
    SaveCustom,
    McpRow(usize),
    McpAdd,
    Registry,SearchRegistry,RegistryOption(usize,usize),McpJson,
    McpImport,
    McpEnabled(usize),
    McpTransport,
    McpSave,
    McpTest,
    McpDelete,
    McpCopy,
    McpAddJson,
}

/// Text fields of the pages, by index.
const F_KEY: usize = 0;
const F_COMMAND: usize = 1;
const F_NAME: usize = 2;
const F_CUSTOM_CMD: usize = 3;
const F_CUSTOM_ARGS: usize = 4;
const F_M_NAME: usize = 5;
const F_M_CMD: usize = 6;
const F_M_ARGS: usize = 7;
const F_M_ENV: usize = 8;
const F_M_URL: usize = 9;
const F_M_HEADERS: usize = 10;
const F_JSON: usize = 11;
const FIELDS: usize = 13;

pub struct Page {
    browse:bool,
    registry:Vec<ide_agent::mcp_registry::McpRegistryServer>,
    loading:Option<std::sync::mpsc::Receiver<Result<ide_agent::mcp_registry::McpRegistryPage,String>>>,
    hub: Option<Arc<Hub>>,
    error: Option<String>,
    selected: String,
    adding: bool,
    fields: Vec<TextField>,
    field_r: Vec<R>,
    focus: Option<usize>,
    targets: Vec<T>,
    status: Option<(String, bool)>,
    seen: u64,
    loaded_for: String,
    // MCP
    servers: Vec<McpServer>,
    mcp_sel: Option<usize>,
    mcp_new: bool,
    mcp_json: bool,
    transport: McpTransport,
    probe: Option<McpProbeResult>,
    probe_rx: Option<std::sync::mpsc::Receiver<McpProbeResult>>,

    list_scroll: f32,
}

impl Page {
    pub fn new(app: &App) -> Self {
        let root = app
            .project
            .clone()
            .or_else(|| std::env::var_os("USERPROFILE").map(Into::into))
            .unwrap_or_else(std::env::temp_dir);
        let (hub, error) = match hub::hub(&root, &app.notify()) {
            Ok(h) => (Some(h), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let mut fields: Vec<TextField> = (0..FIELDS).map(|_| TextField::default()).collect();
        fields[F_KEY] = TextField::default().password().placeholder("Paste an API key");
        fields[F_COMMAND] = TextField::default().placeholder("Default (found on PATH)");
        fields[F_NAME] = TextField::default().placeholder("My Agent");
        fields[F_CUSTOM_CMD] = TextField::default().placeholder("Path or command, e.g. my-agent");
        fields[F_CUSTOM_ARGS] = TextField::default().placeholder("acp");
        fields[F_M_NAME] = TextField::default().placeholder("filesystem");
        fields[F_M_CMD] = TextField::default().placeholder("npx");
        fields[F_M_ARGS] = TextField::default().placeholder("-y @modelcontextprotocol/server-filesystem .");
        fields[F_M_ENV] = TextField::default().multiline().placeholder("API_TOKEN=…   (one per line)");
        fields[F_M_URL] = TextField::default().placeholder("https://example.com/mcp");
        fields[F_M_HEADERS] = TextField::default().multiline().placeholder("Authorization: Bearer …   (one per line)");
        fields[F_JSON] = TextField::default().multiline().placeholder(
            "{\n  \"mcpServers\": {\n    \"name\": { \"command\": \"npx\", \"args\": [\"-y\", \"…\"] }\n  }\n}",
        );
        let mut me = Self {
            hub,
            error,
            selected: crate::state::get("agents.settings.selected").unwrap_or_else(|| "claude".into()),
            adding: false,
            fields,
            field_r: vec![R::default(); FIELDS],
            focus: None,
            targets: Vec::new(),
            status: None,
            seen: 0,
            loaded_for: String::new(),
            browse:false,registry:vec![],loading:None,servers: Vec::new(),
            mcp_sel: None,
            mcp_new: false,
            mcp_json: false,
            transport: McpTransport::Stdio,
            probe: None,
            probe_rx: None,

            list_scroll: 0.0,
        };
        me.reload_mcp();
        me
    }

    fn t(&mut self, t: T) -> Hit {
        self.targets.push(t);
        Hit::Dialog(BASE + self.targets.len() as u32 - 1)
    }

    fn providers(&self) -> Vec<AgentProvider> {
        let mut v = self.hub.as_ref().map(|h| h.store.lock().providers.clone()).unwrap_or_default();
        // Installed first, then the well-known accounts, then the rest by name.
        let rank = |p: &AgentProvider| {
            let known = ["claude", "codex", "gemini", "grok", "copilot", "cursor", "opencode"]
                .iter()
                .position(|k| *k == p.id)
                .unwrap_or(99);
            (!p.installed, known, p.name.to_lowercase())
        };
        v.sort_by_key(rank);
        v
    }

    fn reload_mcp(&mut self) {
        if let Some(h) = &self.hub {
            self.servers = mcp::list(h.secrets());
        }
    }

    fn load_agent(&mut self, p: &AgentProvider) {
        if self.loaded_for == p.id {
            return;
        }
        self.loaded_for = p.id.clone();
        let key = self.hub.as_ref().and_then(|h| h.api_key(&p.id)).unwrap_or_default();
        self.fields[F_KEY].set(key);
        self.fields[F_COMMAND].set(if p.command_overridden { p.program.clone() } else { String::new() });
        self.fields[F_COMMAND].placeholder =
            p.default_program.clone().unwrap_or_else(|| "Default (found on PATH)".into());
        self.status = None;
    }

    fn load_server(&mut self, i: Option<usize>) {
        self.mcp_sel = i;
        self.probe = None;
        let s = i.and_then(|i| self.servers.get(i)).cloned();
        let s = s.as_ref();
        self.transport = s.map(|s| s.transport).unwrap_or(McpTransport::Stdio);
        self.fields[F_M_NAME].set(s.map(|s| s.name.clone()).unwrap_or_default());
        self.fields[F_M_CMD].set(s.and_then(|s| s.command.clone()).unwrap_or_default());
        self.fields[F_M_ARGS].set(s.map(|s| join_args(&s.args)).unwrap_or_default());
        self.fields[F_M_ENV].set(
            s.map(|s| s.env.iter().map(|kv| format!("{}={}", kv.name, kv.value)).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default(),
        );
        self.fields[F_M_URL].set(s.and_then(|s| s.url.clone()).unwrap_or_default());
        self.fields[F_M_HEADERS].set(
            s.map(|s| s.headers.iter().map(|kv| format!("{}: {}", kv.name, kv.value)).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default(),
        );
    }

    fn field(&mut self, app: &mut App, i: usize, r: R) {
        self.field_r[i] = r;
        let h = self.t(T::Field(i));
        let focused = self.focus == Some(i);
        app.ui_field(&mut self.fields[i], r, focused, h);
    }

    fn button(&mut self, app: &mut App, x: f32, y: f32, label: &str, primary: bool, enabled: bool, t: T) -> f32 {
        let w = app.button_w(label);
        let h = self.t(t);
        app.ui_button(R::new(x, y, w, 28.0), label, primary, enabled, h);
        w
    }

    fn link(&mut self, app: &mut App, x: f32, y: f32, label: &str, t: T) -> f32 {
        let th = app.theme;
        let w = app.gfx.measure(label, Font::Ui12);
        let h = self.t(t);
        app.gfx.text(label, R::new(x, y, w, 20.0), Font::Ui12, th.link, Align::Left);
        app.push_hit(R::new(x, y, w, 20.0), h);
        w
    }

    pub fn poll(&mut self) {
        if let Some(rx)=&self.loading && let Ok(result)=rx.try_recv(){
            self.loading=None;
            match result{
                Ok(page)=>{self.registry=page.servers;self.status=Some((format!("{} servers · Review the command and permissions before saving",self.registry.len()),false));}
                Err(e)=>self.status=Some((e,true))
            }
        }
        if let Some(rx) = &self.probe_rx
            && let Ok(p) = rx.try_recv()
        {
            self.probe = Some(p);
            self.probe_rx = None;
        }
    }

    pub fn paint(&mut self, app: &mut App, which: Which, r: R) {
        self.targets.clear();
        self.poll();
        if let Some(h) = &self.hub {
            let v = h.version.load(Ordering::Relaxed);
            if v != self.seen {
                self.seen = v;
                for m in h.take_messages() {
                    self.status = Some((m, false));
                }
            }
        }
        if let Some(e) = &self.error {
            app.gfx.text(e, R::new(r.x, r.y, r.w, 24.0), Font::Ui13, app.theme.danger, Align::Left);
            return;
        }
        match which {
            Which::Agents => self.paint_agents(app, r),
            Which::Mcp => self.paint_mcp(app, r),
        }
    }

    fn paint_agents(&mut self, app: &mut App, r: R) {
        let th = app.theme;
        let providers = self.providers();
        let list = R::new(r.x, r.y, 210.0, r.h - 40.0);
        app.gfx.fill_round(list, 6.0, th.island);
        app.gfx.clip(list);
        let mut y = list.y + 4.0 - self.list_scroll;
        for p in &providers {
            let row = R::new(list.x + 4.0, y, list.w - 8.0, 26.0);
            let h = self.t(T::AgentRow(p.id.clone()));
            let sel = !self.adding && p.id == self.selected;
            app.ui_row_bg(row, sel, true, h);
            app.gfx.icon(super::provider_icon(&p.id), th.dark, row.x + 6.0, row.y + 5.0, 16.0);
            app.gfx.text(
                &p.name,
                R::new(row.x + 28.0, row.y, row.w - 44.0, 26.0),
                Font::Ui13,
                if p.installed { th.fg_strong } else { th.fg_muted },
                Align::Left,
            );
            if p.installed {
                app.gfx.ellipse(row.r() - 10.0, row.y + 13.0, 3.5, th.success);
            }
            y += 26.0;
        }
        app.gfx.unclip();
        self.button(app, list.x, list.b() + 8.0, "Add Agent…", false, true, T::AddAgent);
        let x = list.r() + 20.0;
        let w = r.r() - x;
        if self.adding {
            self.paint_custom(app, x, r.y, w);
            return;
        }
        let Some(p) = providers.iter().find(|p| p.id == self.selected).or(providers.first()).cloned() else {
            app.gfx.text(
                "Looking for installed agents…",
                R::new(x, r.y, w, 24.0),
                Font::Ui13,
                th.fg_muted,
                Align::Left,
            );
            return;
        };
        self.selected = p.id.clone();
        self.load_agent(&p);
        let mut y = r.y;
        app.gfx.icon(super::provider_icon(&p.id), th.dark, x, y + 4.0, 20.0);
        app.gfx.text(&p.name, R::new(x + 28.0, y, w - 28.0, 28.0), Font::Ui15, th.fg_strong, Align::Left);
        y += 32.0;
        let (status, ok) = if p.installed {
            (format!("Installed · {} {}", p.program, p.args.join(" ")), true)
        } else {
            (format!("{} was not found on PATH", p.command.split_whitespace().next().unwrap_or(&p.command)), false)
        };
        app.gfx.text(&status, R::new(x, y, w, 22.0), Font::Ui12, if ok { th.fg_muted } else { th.danger }, Align::Left);
        y += 30.0;
        // Account.
        app.gfx.text("Account", R::new(x, y, w, 22.0), Font::Ui13Bold, th.fg_strong, Align::Left);
        y += 26.0;
        let busy = self.hub.as_ref().is_some_and(|h| h.signing_in(&p.id));
        let mut bx = x;
        if p.installed {
            bx += self.button(app, bx, y, if busy { "Signing in..." } else { "Sign In" }, true, !busy, T::SignIn) + 8.0;
            bx += self.button(app, bx, y, "Check Connection", false, true, T::Check) + 8.0;
        } else if p.cli_install_command.is_some() {
            bx +=
                self.button(app, bx, y, if busy { "Installing…" } else { "Install & Sign In" }, true, !busy, T::SignIn)
                    + 8.0;
        }
        let _ = bx;
        y += 34.0;
        if let Some(message) = self.hub.as_ref().and_then(|h| h.store.lock().login_status.get(&p.id).cloned()) {
            let color = if message.contains("failed.") { th.danger } else { th.fg_muted };
            app.gfx.text(&message, R::new(x, y, w, 22.0), Font::Ui12, color, Align::Left);
            y += 24.0;
        }
        let probe = self.hub.as_ref().and_then(|h| h.store.lock().probes.get(&p.id).cloned());
        if let Some(pr) = probe {
            let (msg, good) = match &pr.error {
                Some(e) => (format!("Didn't start: {}", e.lines().next().unwrap_or(e)), false),
                None => (
                    format!(
                        "CLI ready · {} {} · {}{}",
                        pr.name.clone().unwrap_or_else(|| p.name.clone()),
                        pr.version.clone().unwrap_or_default(),
                        pr.protocol,
                        if pr.auth_methods.is_empty() {
                            String::new()
                        } else {
                            format!(" · sign-in: {}", pr.auth_methods.join(", "))
                        }
                    ),
                    true,
                ),
            };
            app.gfx.text(
                &msg,
                R::new(x, y, w, 20.0),
                Font::Ui12,
                if good { th.success } else { th.danger },
                Align::Left,
            );
            y += 26.0;
        }
        app.gfx.text(
            "Claude and Codex open your browser. Other agents may use a console. Setup can download a private Node.js runtime.",
            R::new(x, y, w, 20.0),
            Font::Ui12,
            th.fg_muted,
            Align::Left,
        );
        y += 30.0;
        // API key.
        if let Some(var) = hub::api_key_var(&p.id) {
            app.gfx.text("API key", R::new(x, y, w, 22.0), Font::Ui13Bold, th.fg_strong, Align::Left);
            y += 26.0;
            let fw = (w - 200.0).min(420.0);
            self.field(app, F_KEY, R::new(x, y, fw, 30.0));
            let mut bx = x + fw + 8.0;
            bx += self.button(app, bx, y + 1.0, "Save", false, true, T::SaveKey) + 6.0;
            self.button(app, bx, y + 1.0, "Remove", false, !self.fields[F_KEY].text.is_empty(), T::RemoveKey);
            y += 36.0;
            let hint = if p.id == "codex" {
                "Save also signs the Codex CLI in. Remove only clears the Osiris key.".to_owned()
            } else {
                format!("Stored in Windows Credential Manager and passed as {var}.")
            };
            app.gfx.text(&hint, R::new(x, y, w, 20.0), Font::Ui12, th.fg_muted, Align::Left);
            y += 20.0;
            if let Some(url) = hub::api_key_url(&p.id) {
                self.link(app, x, y, &format!("Get an API key: {url}"), T::KeyLink(url.into()));
                y += 22.0;
            }
            y += 10.0;
        }
        // Command.
        app.gfx.text("Command", R::new(x, y, w, 22.0), Font::Ui13Bold, th.fg_strong, Align::Left);
        y += 26.0;
        let fw = (w - 100.0).min(520.0);
        if p.command_editable {
            self.field(app, F_COMMAND, R::new(x, y, fw, 30.0));
            self.button(app, x + fw + 8.0, y + 1.0, "Apply", false, true, T::SaveCommand);
            y += 36.0;
            app.gfx.text(
                "Leave empty to use the CLI found on PATH (npm global, ~/.local/bin, Map AI…).",
                R::new(x, y, w, 20.0),
                Font::Ui12,
                th.fg_muted,
                Align::Left,
            );
        } else {
            app.gfx.text(&p.command, R::new(x, y, w, 22.0), Font::Code12, th.fg, Align::Left);
        }
        self.paint_status(app, x, r.b() - 30.0, w);
    }

    fn paint_status(&mut self, app: &mut App, x: f32, y: f32, w: f32) {
        if let Some((m, err)) = &self.status {
            let c = if *err { app.theme.danger } else { app.theme.fg_muted };
            app.gfx.text(m, R::new(x, y, w, 22.0), Font::Ui12, c, Align::Left);
        }
    }

    fn paint_custom(&mut self, app: &mut App, x: f32, y0: f32, w: f32) {
        let th = app.theme;
        let mut y = y0;
        app.gfx.text("Add Agent", R::new(x, y, w, 28.0), Font::Ui15, th.fg_strong, Align::Left);
        y += 34.0;
        app.gfx.text(
            "Any agent that speaks the Agent Client Protocol (ACP) over stdio can be added: Grok, DeepSeek, Kimi, local models through OpenCode or Goose, your own…",
            R::new(x, y, w, 20.0),
            Font::Ui12,
            th.fg_muted,
            Align::Left,
        );
        y += 30.0;
        let lw = 110.0;
        let fw = (w - lw).min(480.0);
        for (label, f) in [("Name:", F_NAME), ("Command:", F_CUSTOM_CMD), ("Arguments:", F_CUSTOM_ARGS)] {
            app.ui_label(R::new(x, y, lw, 30.0), label);
            self.field(app, f, R::new(x + lw, y, fw, 30.0));
            y += 40.0;
        }
        self.button(
            app,
            x + lw,
            y,
            "Add Agent",
            true,
            !self.fields[F_NAME].text.trim().is_empty() && !self.fields[F_CUSTOM_CMD].text.trim().is_empty(),
            T::SaveCustom,
        );
        self.paint_status(app, x, y + 40.0, w);
    }

    fn paint_mcp(&mut self, app: &mut App, r: R) {
        let th = app.theme;
        let mut bx = r.x;
        bx += self.button(app, bx, r.y, "Add Server…", false, true, T::McpAdd) + 8.0;
        bx += self.button(app, bx, r.y, "Add from JSON…", false, true, T::McpJson) + 8.0;
        bx+=self.button(app,bx,r.y,"Import…",false,true,T::McpImport)+8.;
        self.button(app,bx,r.y,if self.browse{"Back to servers"}else{"MCP Registry"},false,true,T::Registry);
        if self.browse{
            self.field(app,12,R::new(r.x,r.y+42.,r.w-112.,30.));
            self.button(app,r.r()-104.,r.y+42.,if self.loading.is_some(){"Loading…"}else{"Search"},true,self.loading.is_none(),T::SearchRegistry);
            let mut y=r.y+86.;
            for i in ((self.list_scroll/54.)as usize).min(self.registry.len().saturating_sub(1))..self.registry.len(){
                if y+50.>r.b()-40.{break}
                let s=&self.registry[i];
                let title=format!("{}   {}",s.name,s.version);
                let desc=s.description.clone();
                let options=s.install_options.iter().map(|o|o.label.clone()).collect::<Vec<_>>();
                app.ui_label(R::new(r.x,y,r.w-220.,24.),&title);
                app.gfx.text(&desc,R::new(r.x,y+24.,r.w,22.),Font::Ui12,th.fg_muted,Align::Left);
                let mut x=r.r()-216.;
                for (j,label) in options.iter().take(2).enumerate(){
                    x+=self.button(app,x,y,label,false,true,T::RegistryOption(i,j))+6.;
                }
                y+=54.;
            }
            self.paint_status(app,r.x,r.b()-36.,r.w);
            return
        }
        let top = r.y + 40.0;
        let list = R::new(r.x, top, 230.0, r.b() - top - 36.0);
        app.gfx.fill_round(list, 6.0, th.island);
        if self.servers.is_empty() {
            app.gfx.text(
                "No MCP servers yet",
                R::new(list.x, list.y + 10.0, list.w, 22.0),
                Font::Ui12,
                th.fg_muted,
                Align::Center,
            );
        }
        let servers = self.servers.clone();
        for (i, s) in servers.iter().enumerate() {
            let row = R::new(list.x + 4.0, list.y + 4.0 + i as f32 * 28.0, list.w - 8.0, 28.0);
            if row.b() > list.b() {
                break;
            }
            let h = self.t(T::McpRow(i));
            app.ui_row_bg(row, !self.mcp_new && !self.mcp_json && self.mcp_sel == Some(i), true, h);
            let eh = self.t(T::McpEnabled(i));
            app.ui_checkbox(row.x + 4.0, row.y + 2.0, "", s.enabled, eh);
            app.gfx.text(
                &s.name,
                R::new(row.x + 28.0, row.y, row.w - 80.0, 28.0),
                Font::Ui13,
                if s.enabled { th.fg_strong } else { th.fg_muted },
                Align::Left,
            );
            let kind = match s.transport {
                McpTransport::Stdio => "stdio",
                McpTransport::Http => "http",
                McpTransport::Sse => "sse",
            };
            app.gfx.text(kind, R::new(row.r() - 50.0, row.y, 46.0, 28.0), Font::Ui11, th.fg_muted, Align::Right);
        }
        app.gfx.text(
            "Global · secrets in Windows Credential Manager",
            R::new(list.x, list.b() + 6.0, 330.0, 20.0),
            Font::Ui11,
            th.fg_muted,
            Align::Left,
        );
        let x = list.r() + 20.0;
        let w = r.r() - x;
        let mut y = top;
        if self.mcp_json {
            app.gfx.text("Add from JSON", R::new(x, y, w, 24.0), Font::Ui13Bold, th.fg_strong, Align::Left);
            y += 28.0;
            app.gfx.text(
                "Paste the \"mcpServers\" JSON from a server's README, Claude Desktop, Cursor or VS Code.",
                R::new(x, y, w, 20.0),
                Font::Ui12,
                th.fg_muted,
                Align::Left,
            );
            y += 26.0;
            self.field(app, F_JSON, R::new(x, y, w, (r.b() - y - 90.0).max(120.0)));
            y = self.field_r[F_JSON].b() + 10.0;
            self.button(app, x, y, "Add", true, !self.fields[F_JSON].text.trim().is_empty(), T::McpAddJson);
            self.paint_status(app, x, y + 36.0, w);
            return;
        }
        if !self.mcp_new && self.mcp_sel.is_none() {
            app.gfx.text(
                "Add an external MCP server to give agents access to tools.",
                R::new(x, y, w, 22.0),
                Font::Ui13,
                th.fg_muted,
                Align::Left,
            );
            self.paint_status(app, x, y + 30.0, w);
            return;
        }
        app.gfx.text(
            if self.mcp_new { "New MCP Server" } else { "Configuration" },
            R::new(x, y, w, 24.0),
            Font::Ui13Bold,
            th.fg_strong,
            Align::Left,
        );
        y += 32.0;
        let lw = 100.0;
        let fw = (w - lw).max(160.0);
        app.ui_label(R::new(x, y, lw, 30.0), "Name:");
        self.field(app, F_M_NAME, R::new(x + lw, y, fw.min(320.0), 30.0));
        y += 40.0;
        app.ui_label(R::new(x, y, lw, 30.0), "Transport:");
        let tl = match self.transport {
            McpTransport::Stdio => "stdio (local command)",
            McpTransport::Http => "HTTP (Streamable)",
            McpTransport::Sse => "SSE",
        };
        let h = self.t(T::McpTransport);
        app.ui_combo(R::new(x + lw, y, 220.0, 30.0), tl, h);
        y += 40.0;
        if self.transport == McpTransport::Stdio {
            for (label, f) in [("Command:", F_M_CMD), ("Arguments:", F_M_ARGS)] {
                app.ui_label(R::new(x, y, lw, 30.0), label);
                self.field(app, f, R::new(x + lw, y, fw, 30.0));
                y += 40.0;
            }
            app.ui_label(R::new(x, y, lw, 30.0), "Environment:");
            self.field(app, F_M_ENV, R::new(x + lw, y, fw, 72.0));
            y += 82.0;
        } else {
            app.ui_label(R::new(x, y, lw, 30.0), "URL:");
            self.field(app, F_M_URL, R::new(x + lw, y, fw, 30.0));
            y += 40.0;
            app.ui_label(R::new(x, y, lw, 30.0), "Headers:");
            self.field(app, F_M_HEADERS, R::new(x + lw, y, fw, 72.0));
            y += 82.0;
        }
        let mut bx = x + lw;
        bx += self.button(app, bx, y, "Save", true, !self.fields[F_M_NAME].text.trim().is_empty(), T::McpSave) + 8.0;
        if !self.mcp_new {
            let testing = self.probe_rx.is_some();
            bx += self.button(
                app,
                bx,
                y,
                if testing { "Testing…" } else { "Test Connection" },
                false,
                !testing,
                T::McpTest,
            ) + 8.0;
            bx += self.button(app, bx, y, "Copy JSON", false, true, T::McpCopy) + 8.0;
            self.button(app, bx, y, "Delete Server", false, true, T::McpDelete);
        }
        y += 40.0;
        if let Some(p) = &self.probe {
            let (msg, c) = if p.ok {
                (
                    format!(
                        "Connected · {} {} · {} tools{}",
                        p.server_name.clone().unwrap_or_default(),
                        p.server_version.clone().unwrap_or_default(),
                        p.tools.len(),
                        if p.tools.is_empty() {
                            String::new()
                        } else {
                            format!(
                                ": {}",
                                p.tools.iter().map(|t| t.name.as_str()).take(12).collect::<Vec<_>>().join(", ")
                            )
                        }
                    ),
                    th.success,
                )
            } else {
                (format!("Connection failed: {}", p.error.clone().unwrap_or_default()), th.danger)
            };
            app.gfx.text(&msg, R::new(x, y, w, 20.0), Font::Ui12, c, Align::Left);
            y += 24.0;
        }
        self.paint_status(app, x, y, w);
    }

    // ------------------------------------------------------------ input

    /// A click on one of this page's hits (`id` ≥ [`BASE`]).
    pub fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let Some(t) = self.targets.get((id - BASE) as usize).cloned() else { return };
        if !matches!(t, T::Field(_)) {
            self.focus = None;
        }
        match t {
            T::AgentRow(pid) => {
                self.adding = false;
                self.selected = pid.clone();
                crate::state::set("agents.settings.selected", &pid);
            }
            T::AddAgent => {
                self.adding = true;
                self.status = None;
                self.focus = Some(F_NAME);
            }
            T::Field(i) => {
                self.focus = Some(i);
                let r = self.field_r[i];
                self.fields[i].click(app, r, x, y, crate::win::input::mods().shift, clicks);
            }
            T::SignIn => {
                if let Some(h) = &self.hub {
                    self.status = Some(match h.sign_in(&self.selected) {
                        Ok(()) => (String::new(), false),
                        Err(e) => (e, true),
                    });
                }
            }
            T::Check => {
                if let Some(h) = &self.hub {
                    h.store.lock().probes.remove(&self.selected);
                    h.probe(&self.selected, true);
                    self.status = Some(("Starting the agent…".into(), false));
                }
            }
            T::SaveKey | T::RemoveKey => {
                let Some(h) = self.hub.clone() else { return };
                if t == T::RemoveKey {
                    self.fields[F_KEY].set("");
                }
                let key = self.fields[F_KEY].text.clone();
                self.status = Some(match h.set_api_key(&self.selected, &key) {
                    Ok(()) if key.trim().is_empty() => ("API key removed".into(), false),
                    Ok(()) => ("API key saved. New tasks use it.".into(), false),
                    Err(e) => (e, true),
                });
            }
            T::KeyLink(url) => crate::win::update::open_url(&url),
            T::SaveCommand => {
                let Some(h) = self.hub.clone() else { return };
                let c = self.fields[F_COMMAND].text.trim().to_string();
                self.status = Some(match h.set_command(&self.selected, (!c.is_empty()).then_some(c)) {
                    Ok(()) => ("Command saved".into(), false),
                    Err(e) => (e, true),
                });
                self.loaded_for.clear();
            }
            T::SaveCustom => {
                let Some(h) = self.hub.clone() else { return };
                let name = self.fields[F_NAME].text.trim().to_string();
                let id: String = name
                    .to_lowercase()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect::<String>()
                    .trim_matches('-')
                    .to_string();
                let input = ide_agent::CustomAgentInput {
                    id: if id.is_empty() { "custom-agent".into() } else { id.clone() },
                    name,
                    base: None,
                    command: self.fields[F_CUSTOM_CMD].text.trim().to_string(),
                    args: split_args(&self.fields[F_CUSTOM_ARGS].text),
                    env: Default::default(),
                };
                match h.mgr.save_custom_agent(input) {
                    Ok(()) => {
                        h.refresh_providers();
                        self.adding = false;
                        self.selected = id;
                        self.status = Some(("Agent added".into(), false));
                        for f in [F_NAME, F_CUSTOM_CMD, F_CUSTOM_ARGS] {
                            self.fields[f].set("");
                        }
                    }
                    Err(e) => self.status = Some((e.to_string(), true)),
                }
            }
            T::McpRow(i) => {
                self.mcp_new = false;
                self.mcp_json = false;
                self.status = None;
                self.load_server(Some(i));
            }
            T::Registry=>{self.list_scroll=0.;self.browse=!self.browse;self.focus=self.browse.then_some(12);}
            T::SearchRegistry if self.loading.is_none()=>{
                use ide_agent::mcp_registry::*;
                let (tx,rx)=std::sync::mpsc::channel();self.loading=Some(rx);self.list_scroll=0.;
                let q=self.fields[12].text.clone();
                let notify=app.notify();self.registry.clear();self.status=None;
                std::thread::spawn(move||{
                    let path=std::env::var_os("PATH").unwrap_or_default();
                    let result=HttpMcpRegistryFetcher::new(&path).and_then(|client|search_registry(&client,None,Some(&q),None,Some(10),&path,&ide_core::CancellationToken::new()));
                    let _=tx.send(result.map_err(|e|e.to_string()));notify();
                });
            }
            T::SearchRegistry=>{}
            T::RegistryOption(i,j)=>{
                // The list may have been cleared by a new search since the last paint.
                let Some(s)=self.registry.get(i) else{return};
                let Some(opt)=s.install_options.get(j).cloned() else{return};
                let name=s.suggested_name.clone();
                self.mcp_new=true;self.browse=false;self.mcp_json=false;self.load_server(None);
                self.transport=opt.transport;
                self.fields[F_M_NAME].set(name);
                self.fields[F_M_CMD].set(opt.command.unwrap_or_default());
                self.fields[F_M_ARGS].set(join_args(&opt.args));
                self.fields[F_M_URL].set(opt.url.unwrap_or_default());
                self.fields[F_M_HEADERS].set(opt.headers.iter().map(|kv|format!("{}: {}",kv.name,kv.value)).collect::<Vec<_>>().join("\n"));
                // Declared env inputs become NAME=default lines to fill in, so a server needing a
                // token is not saved without it.
                let env=opt.inputs.iter().filter(|f|matches!(f.kind,ide_agent::mcp_registry::McpRegistryInputKind::Env))
                    .map(|f|format!("{}={}",f.label,f.default_value.clone().unwrap_or_default())).collect::<Vec<_>>();
                if !env.is_empty(){self.fields[F_M_ENV].set(env.join("\n"));}
                let required=opt.inputs.iter().filter(|f|f.required).map(|f|f.label.as_str()).collect::<Vec<_>>();
                let mut note=if required.is_empty(){format!("Review before saving · {} inputs to check",opt.inputs.len())}
                    else{format!("Fill in before saving: {}",required.join(", "))};
                if !opt.runtime_available{note.push_str(" · runtime not found on PATH");}
                self.status=Some((note,!opt.runtime_available));
            }
            T::McpAdd => {
                self.browse=false;
                self.mcp_new = true;
                self.mcp_json = false;
                self.status = None;
                self.load_server(None);
                self.focus = Some(F_M_NAME);
            }
            T::McpJson => {self.browse=false;
                self.mcp_json = true;
                self.mcp_new = false;
                self.status = None;
                self.focus = Some(F_JSON);
            }
            T::McpImport => {
                let Some(h) = self.hub.clone() else { return };
                self.status = Some(match mcp::import_detected(h.secrets(), app.project.as_deref()) {
                    Ok(n) if n.is_empty() => ("No new MCP servers found in Claude Code, Cursor, VS Code, Copilot CLI or the project's .mcp.json.".into(), false),
                    Ok(n) => (format!("Imported {}", n.join(", ")), false),
                    Err(e) => (e, true),
                });
                self.changed();
            }
            T::McpEnabled(i) => {
                let Some(h) = self.hub.clone() else { return };
                if let Some(s) = self.servers.get(i).cloned() {
                    if let Err(e) = mcp::set_enabled(h.secrets(), &s.id, !s.enabled) {
                        self.status = Some((e, true));
                    }
                    self.changed();
                }
            }
            T::McpTransport => {
                let items = vec![
                    MenuItem::new("stdio (local command)", crate::win::menu::Action::Dialog(MENU))
                        .checked(self.transport == McpTransport::Stdio),
                    MenuItem::new("HTTP (Streamable)", crate::win::menu::Action::Dialog(MENU + 1))
                        .checked(self.transport == McpTransport::Http),
                    MenuItem::new("SSE", crate::win::menu::Action::Dialog(MENU + 2))
                        .checked(self.transport == McpTransport::Sse),
                ];
                app.open_menu(items, x, y + 12.0);
            }
            T::McpSave => {
                let Some(h) = self.hub.clone() else { return };
                // Registry templates such as `Bearer {TOKEN}` must be filled in, not saved as is.
                let open_var = [F_M_URL, F_M_HEADERS, F_M_ARGS, F_M_ENV].iter().find_map(|&f| {
                    let t = &self.fields[f].text;
                    let a = t.find('{')?;
                    let b = t[a..].find('}')?;
                    let v = &t[a + 1..a + b];
                    // `${VAR}` is shell expansion, not a registry placeholder.
                    (!t[..a].ends_with('$') && !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                        .then(|| v.to_owned())
                });
                if let Some(v) = open_var {
                    self.status = Some((format!("Replace the {{{v}}} placeholder before saving"), true));
                    return;
                }
                let input = McpServerInput {
                    id: if self.mcp_new {
                        None
                    } else {
                        self.mcp_sel.and_then(|i| self.servers.get(i)).map(|s| s.id.clone())
                    },
                    name: self.fields[F_M_NAME].text.trim().to_string(),
                    scope: McpScope::User,
                    transport: self.transport,
                    enabled: self.mcp_sel.and_then(|i| self.servers.get(i)).map(|s| s.enabled).unwrap_or(true)
                        || self.mcp_new,
                    command: Some(self.fields[F_M_CMD].text.trim().to_string()).filter(|s| !s.is_empty()),
                    args: split_args(&self.fields[F_M_ARGS].text),
                    env: pairs(&self.fields[F_M_ENV].text, '='),
                    url: Some(self.fields[F_M_URL].text.trim().to_string()).filter(|s| !s.is_empty()),
                    headers: pairs(&self.fields[F_M_HEADERS].text, ':'),
                    agents: Vec::new(),
                    registry_name: None,
                    registry_url: None,
                };
                let name = input.name.clone();
                match mcp::save(h.secrets(), input) {
                    Ok(()) => {
                        self.changed();
                        self.mcp_new = false;
                        let i = self.servers.iter().position(|s| s.name == name);
                        self.load_server(i);
                        self.status = Some((format!("Saved {name}. New agent sessions get its tools."), false));
                    }
                    Err(e) => self.status = Some((e, true)),
                }
            }
            T::McpTest => {
                let (Some(h), Some(s)) = (self.hub.clone(), self.mcp_sel.and_then(|i| self.servers.get(i)).cloned())
                else {
                    return;
                };
                let (tx, rx) = std::sync::mpsc::channel();
                self.probe_rx = Some(rx);
                self.probe = None;
                let notify = app.notify();
                let cwd = h.root.clone();
                let h2 = h.clone();
                h.rt.spawn(async move {
                    let r = mcp::probe(h2.secrets(), &s.name, &cwd).await;
                    let _ = tx.send(r);
                    notify();
                });
            }
            T::McpDelete => {
                let (Some(h), Some(s)) = (self.hub.clone(), self.mcp_sel.and_then(|i| self.servers.get(i)).cloned())
                else {
                    return;
                };
                match mcp::remove(h.secrets(), &s.id) {
                    Ok(()) => {
                        self.status = Some((format!("Removed {}", s.name), false));
                        self.changed();
                        self.load_server(None);
                    }
                    Err(e) => self.status = Some((e, true)),
                }
            }
            T::McpCopy => {
                if let Some(s) = self.mcp_sel.and_then(|i| self.servers.get(i)) {
                    crate::win::sys::clipboard_set(app.hwnd, &mcp::to_json(s));
                    self.status = Some((format!("Copied JSON for {}", s.name), false));
                }
            }
            T::McpAddJson => {
                let Some(h) = self.hub.clone() else { return };
                match mcp::save_json(h.secrets(), &self.fields[F_JSON].text, None) {
                    Ok(names) => {
                        self.status = Some((format!("Added {}", names.join(", ")), false));
                        self.fields[F_JSON].set("");
                        self.mcp_json = false;
                        self.changed();
                        let i = names.first().and_then(|n| self.servers.iter().position(|s| &s.name == n));
                        self.load_server(i);
                    }
                    Err(e) => self.status = Some((e, true)),
                }
            }
        }
    }

    fn changed(&mut self) {
        self.reload_mcp();
        if let Some(h) = &self.hub {
            h.mgr.notify_mcp_servers_changed();
        }
    }

    /// A pick from a menu this page opened (`Action::Dialog(MENU + n)`).
    pub fn action(&mut self, id: u32) {
        self.transport = match id - MENU {
            0 => McpTransport::Stdio,
            1 => McpTransport::Http,
            _ => McpTransport::Sse,
        };
    }

    pub fn has_focus(&self) -> bool {
        self.focus.is_some()
    }

    pub fn click_away(&mut self) {
        self.focus = None;
    }

    pub fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let Some(i) = self.focus else { return false };
        if VIRTUAL_KEY(vk) == VK_RETURN && !self.fields[i].multiline {
            match i {
                12 => self.click_target(app,T::SearchRegistry),
                F_KEY => self.click_target(app, T::SaveKey),
                F_COMMAND => self.click_target(app, T::SaveCommand),
                F_NAME | F_CUSTOM_CMD | F_CUSTOM_ARGS => self.click_target(app, T::SaveCustom),
                _ => self.click_target(app, T::McpSave),
            }
            return true;
        }
        if VIRTUAL_KEY(vk) == VK_ESCAPE {
            self.focus = None;
            return true;
        }
        self.fields[i].key(vk, m, app.hwnd)
    }

    fn click_target(&mut self, app: &mut App, t: T) {
        self.targets.push(t);
        let id = BASE + self.targets.len() as u32 - 1;
        self.click(app, id, 0.0, 0.0, 1);
    }

    pub fn char(&mut self, ch: char) -> bool {
        let Some(i) = self.focus else { return false };
        if ch == '\r' && !self.fields[i].multiline {
            return true;
        }
        self.fields[i].char(if ch == '\r' { '\n' } else { ch })
    }

    pub fn text_cursor(&self, id: u32) -> bool {
        matches!(self.targets.get(id.wrapping_sub(BASE) as usize), Some(T::Field(_)))
    }

    pub fn wheel(&mut self, lines: f32) {
        self.list_scroll = (self.list_scroll + lines * 26.0).max(0.0);
    }
}

/// Splits a command line into arguments (double quotes group).
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|a| if a.is_empty() || a.contains(char::is_whitespace) { format!("\"{a}\"") } else { a.clone() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `KEY=value` (or `Name: value`) lines.
fn pairs(s: &str, sep: char) -> Vec<ide_agent::McpKeyValue> {
    s.lines()
        .filter_map(|l| l.split_once(sep))
        .map(|(k, v)| ide_agent::McpKeyValue { name: k.trim().to_string(), value: v.trim().to_string() })
        .filter(|kv| !kv.name.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_and_pairs_parse() {
        assert_eq!(split_args(r#"-y @scope/pkg "C:\My Files" """#), vec!["-y", "@scope/pkg", r"C:\My Files", ""]);
        assert_eq!(join_args(&split_args(r#"a "b c""#)), r#"a "b c""#);
        let p = pairs("A=1\n\nB = two=2\nbad", '=');
        assert_eq!(p.len(), 2);
        assert_eq!((p[1].name.as_str(), p[1].value.as_str()), ("B", "two=2"));
        let h = pairs("Authorization: Bearer x:y", ':');
        assert_eq!(h[0].value, "Bearer x:y");
    }
}

#[test]
#[ignore]
fn registry_listing(){
    use ide_agent::mcp_registry::*;
    let path=std::env::var_os("PATH").unwrap_or_default();
    let client=HttpMcpRegistryFetcher::new(&path).unwrap();
    let page=search_registry(&client,None,Some("github"),None,Some(10),&path,&ide_core::CancellationToken::new()).unwrap();
    assert!(page.servers.iter().any(|s|!s.install_options.is_empty()));
}
