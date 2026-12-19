use super::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    menu::{Action, MenuItem},
    ui::TextField,
};
use ide_core::remote_settings::{SshAuth as Auth, SshConfiguration as Config};
use ide_ssh::SshManager;
use std::sync::{OnceLock, mpsc};
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap())
}
pub fn manager() -> &'static SshManager {
    shared().as_ref()
}
pub fn shared()-> &'static std::sync::Arc<SshManager>{
    static M: OnceLock<std::sync::Arc<SshManager>> = OnceLock::new();
    M.get_or_init(|| {
        let dir = crate::state::data_dir().expect("APPDATA");
        #[cfg(not(test))]
        let m = SshManager::new(dir.join("ssh-passwords.json"));
        #[cfg(test)]
        let m = SshManager::with_files(
            dir.join("qa-ssh-passwords.json"),
            ide_ssh::SshFiles { known_hosts: dir.join("qa-known-hosts"), config: None },
        );
        m.set_configs(ide_workspace::settings::SettingsStore::load(&dir, None).effective().ssh.configs);
        std::sync::Arc::new(m)
    })
}
const AUTH: [(Auth, &str); 3] = [
    (Auth::Password, "Password"),
    (Auth::KeyPair, "Key pair (OpenSSH or PuTTY)"),
    (Auth::OpenSsh, "OpenSSH config and authentication agent"),
];
struct Draft {
    base: Config,
    f: [TextField; 6],
    changed: bool,
}
impl Draft {
    fn new(c: Config) -> Self {
        let f = [
            TextField::new(&c.name),
            TextField::new(&c.host),
            TextField::new(c.port.map(|x| x.to_string()).unwrap_or_default()).placeholder("22"),
            TextField::new(&c.user),
            TextField::new(&c.key_file),
            TextField::default().password().placeholder(if c.save_secret { "Saved" } else { "" }),
        ];
        Self { base: c, f, changed: false }
    }
    fn config(&self) -> Result<Config, String> {
        let mut c = self.base.clone();
        let v = |i: usize| self.f[i].text.trim().to_owned();
        c.name = v(0);
        c.host = v(1);
        c.user = v(3);
        c.key_file = v(4);
        if c.host.is_empty() {
            return Err("Enter an SSH host".into());
        }
        c.port = if v(2).is_empty() {
            None
        } else {
            Some(v(2).parse::<u16>().ok().filter(|p| *p > 0).ok_or("Port must be 1–65535")?)
        };
        if c.auth == Auth::KeyPair && c.key_file.is_empty() {
            return Err("Choose a private key file".into());
        }
        Ok(c)
    }
    fn secret(&self) -> Option<String> {
        if self.changed {
            (!self.f[5].text.is_empty()).then(|| self.f[5].text.clone())
        } else {
            manager().secret(&self.base)
        }
    }
    fn clear(&mut self) {
        self.changed = true;
        self.f[5] = TextField::default().password();
    }
}
pub struct Page {
    rows: Vec<Draft>,
    sel: usize,
    focus: Option<usize>,
    pub dirty: bool,
    status: String,
    rx: Option<mpsc::Receiver<String>>,
    offset: usize,
}
impl Page {
    pub fn new() -> Self {
        Self {
            rows: manager().configs().into_iter().map(Draft::new).collect(),
            sel: 0,
            focus: None,
            dirty: false,
            status: String::new(),
            rx: None,
            offset: 0,
        }
    }
    pub fn values(&self) -> Result<serde_json::Value, String> {
        self.rows.iter().map(Draft::config).collect::<Result<Vec<_>, _>>().map(|c| serde_json::to_value(c).unwrap())
    }
    pub fn saved(&mut self) -> Result<(), String> {
        let configs = self.rows.iter().map(Draft::config).collect::<Result<Vec<_>, _>>()?;
        for d in &self.rows {
            if d.changed {
                let m = manager();
                m.set_secret(&d.base.id, d.secret(), d.base.save_secret).map_err(|e| e.to_string())?;
                m.disconnect(&d.base.id);
            }
        }
        manager().set_configs(configs);
        for d in &mut self.rows {
            d.changed = false
        }
        self.dirty = false;
        Ok(())
    }
    pub fn paint(&mut self, a: &mut App, x: f32, top: f32, w: f32, clip: R) -> f32 {
        let mut y = top;
        let t = a.theme;
        let h = |i| Hit::Dialog(90000 + i);
        let visible = |r: R| r.y >= clip.y && r.b() <= clip.b();
        for (i, label) in ["+", "−", "Duplicate", "↑", "↓"].iter().enumerate() {
            let r = R::new(x + [0., 32., 64., 157., 189.][i], y, if i == 2 { 90. } else { 30. }, 26.);
            if visible(r) {
                a.ui_button(
                    r,
                    label,
                    false,
                    match i {
                        0 => true,
                        3 => self.offset > 0,
                        4 => self.offset + 4 < self.rows.len(),
                        _ => !self.rows.is_empty(),
                    },
                    h(i as u32),
                );
            }
        }
        y += 30.;
        let boxr = R::new(x, y, w, 100.);
        a.gfx.stroke_round(boxr, 3., t.border, 1.);
        if self.rows.is_empty() {
            a.ui_label(R::new(x + 10., y + 30., w - 20., 28.), "No SSH configurations. Click + to add one.");
            return 140.;
        }
        for (i, d) in self.rows.iter().enumerate().skip(self.offset).take(4) {
            let r = R::new(x + 1., y + 1. + (i - self.offset) as f32 * 24., w - 2., 24.);
            if i == self.sel {
                a.gfx.fill(r, t.tree_selected)
            }
            let label = format!("{}    {}", d.f[0].text, d.config().map(|c| c.label()).unwrap_or_default());
            a.ui_label(R::new(x + 8., r.y, w - 16., 24.), &label);
            if visible(r) {
                a.hit(r, h(100 + i as u32))
            }
        }
        y += 112.;
        let d = &mut self.rows[self.sel];
        let auth = d.base.auth;
        let lw = 135f32.min(w * 0.4);
        let fx = x + lw;
        let fw = w - lw;
        for (i, name) in [
            (0, "Name:"),
            (1, "Host:"),
            (3, "User name:"),
            (6, "Authentication type:"),
            (4, "Private key file:"),
            (5, if auth == Auth::Password { "Password:" } else { "Passphrase:" }),
        ] {
            if i == 4 && auth != Auth::KeyPair || i == 5 && auth == Auth::OpenSsh {
                continue;
            }
            let r = R::new(fx, y, fw, 27.);
            if visible(r) {
                a.ui_label(R::new(x, y, lw, 27.), name);
                if i == 6 {
                    a.ui_combo(r, AUTH.iter().find(|p| p.0 == auth).unwrap().1, h(6))
                } else {
                    let mut b = r;
                    if i == 1 {
                        b.w -= 105.;
                        a.ui_label(R::new(b.r() + 6., y, 40., 27.), "Port:");
                        a.ui_field(&mut d.f[2], R::new(b.r() + 48., y, 57., 27.), self.focus == Some(2), h(12))
                    }
                    if i == 4 {
                        b.w -= 34.;
                        a.ui_button(R::new(b.r() + 4., y, 30., 27.), "…", false, true, h(7))
                    }
                    a.ui_field(&mut d.f[i], b, self.focus == Some(i), h(10 + i as u32));
                }
            }
            y += 34.;
        }
        if auth != Auth::OpenSsh {
            if visible(R::new(x, y, w, 24.)) {
                a.ui_checkbox(
                    fx,
                    y,
                    if auth == Auth::Password { "Save password" } else { "Save passphrase" },
                    d.base.save_secret,
                    h(8),
                );
            }
            y += 30.;
        }
        let r = R::new(x, y, 139., 28.);
        if visible(r) {
            a.ui_button(r, "Test Connection", false, self.rx.is_none(), h(9));
            if self.status.contains("Unknown SSH host key") {
                a.ui_button(R::new(x + 145., y, 138., 28.), "Trust and Retry", false, true, h(20));
            }
        }
        y += 32.;
        let mut line = String::new();
        for ch in self.status.chars() {
            line.push(ch);
            if a.gfx.measure(&line, Font::Ui12) > w - 14. {
                a.gfx.text(&line, R::new(x, y, w, 20.), Font::Ui12, t.fg, Align::Left);
                line.clear();
                y += 20.;
            }
        }
        a.gfx.text(&line, R::new(x, y, w, 20.), Font::Ui12, t.fg, Align::Left);
        y - top + 32.
    }
    fn reset(&mut self) {
        self.rx = None;
        self.status.clear();
    }
    pub fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        let k = id - 90000;
        self.focus = None;
        if k == 6 {
            a.open_menu_below(
                AUTH.iter().enumerate().map(|(i, p)| MenuItem::new(p.1, Action::Dialog(90030 + i as u32))).collect(),
                a.hit_rect(Hit::Dialog(id)),
            );
            return;
        }
        if k == 9 || k == 20 {
            if self.rx.is_some() || (k == 20 && !self.status.contains("Unknown SSH host key")) {
                return;
            }
            let d = &self.rows[self.sel];
            let c = match d.config() {
                Ok(c) => c,
                Err(e) => {
                    self.status = e;
                    return;
                }
            };
            let secret = d.secret();
            let (tx, rx) = mpsc::channel();
            self.rx = Some(rx);
            self.status = "Connecting…".into();
            let wake = a.notify();
            runtime().spawn(async move {
                let m = manager();
                let result = async {
                    let mut probe = c;
                    probe.save_secret = false;
                    probe.id = format!("probe-{}", probe.id);
                    if k == 20 {
                        m.trust_host(&probe.id).await?
                    }
                    m.test(&probe, secret).await
                }
                .await;
                let _ = tx.send(result.unwrap_or_else(|e| e.to_string()));
                wake();
            });
            return;
        }
        if (10..16).contains(&k) {
            let i = (k - 10) as usize;
            self.focus = Some(i);
            self.rows[self.sel].f[i].click(a, a.hit_rect(Hit::Dialog(id)), x, y, false, n);
            return;
        }
        self.reset();
        match k {
            0 | 2 => {
                let mut c = Config { name: format!("SSH {}", self.rows.len() + 1), ..Default::default() };
                if k == 2 {
                    let Ok(old) = self.rows[self.sel].config() else { return };
                    c = old;
                    c.save_secret = false;
                    c.name.push_str(" copy");
                }
                c.id = uuid::Uuid::new_v4().to_string();
                self.sel = self.rows.len();
                self.rows.push(Draft::new(c));
                self.focus = Some(0);
                self.rows[self.sel].f[0].anchor = 0;
            }
            1 => {
                self.rows.remove(self.sel);
                self.sel = self.sel.min(self.rows.len().saturating_sub(1));
            }
            3 => {
                self.offset = self.offset.saturating_sub(1);
                return;
            }
            4 => {
                self.offset += 1;
                return;
            }
            7 => {
                if let Some(p) = super::sys::pick(a.hwnd, false) {
                    let d = &mut self.rows[self.sel];
                    d.f[4].set(p.display().to_string());
                    d.clear();
                }
            }
            8 => {
                let d = &mut self.rows[self.sel];
                let secret = d.secret();
                d.base.save_secret = !d.base.save_secret;
                d.changed = true;
                d.f[5].set(secret.unwrap_or_default());
            }
            30..=32 => {
                let d = &mut self.rows[self.sel];
                let auth = AUTH[k as usize - 30].0;
                if auth != d.base.auth {
                    d.clear();
                    d.base.auth = auth;
                    d.base.save_secret = false;
                }
            }
            100.. => {
                self.sel = (k - 100) as usize;
                return;
            }
            _ => return,
        }
        self.offset = self.sel.saturating_sub(3);
        self.dirty = true;
    }
    fn edited(&mut self, i: usize) {
        self.reset();
        self.dirty = true;
        let d = &mut self.rows[self.sel];
        if i == 5 {
            d.changed = true
        } else if i != 0 {
            d.clear()
        }
    }
    pub fn input(&mut self, ch: char) -> bool {
        if let Some(i) = self.focus
            && self.rows[self.sel].f[i].char(ch)
        {
            self.edited(i);
            return true;
        }
        false
    }
    pub fn key(&mut self, a: &App, v: u16, m: &Mods) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        if v == 9 {
            let auth = self.rows[self.sel].base.auth;
            let len = match auth {
                Auth::Password => 5,
                Auth::OpenSsh => 4,
                _ => 6,
            };
            let mut i = self.focus.unwrap_or(0);
            if len == 5 && i == 5 {
                i = 4
            }
            i = (i + if m.shift { len - 1 } else { 1 }) % len;
            self.focus = Some(if len == 5 && i == 4 { 5 } else { i });
            return true;
        }
        if let Some(i) = self.focus {
            let f = &mut self.rows[self.sel].f[i];
            let before = f.text.clone();
            let ok = f.key(v, m, a.hwnd);
            if before != f.text {
                self.edited(i)
            }
            return ok;
        }
        false
    }
    pub fn poll(&mut self, _: &App) {
        if let Some(rx) = &self.rx
            && let Ok(s) = rx.try_recv()
        {
            self.status = s;
            self.rx = None
        }
    }
}

use ide_core::IdeResult;
pub async fn channel(
    id: &str,
    cwd: Option<&str>,
    cols: u16,
    rows: u16,
    closed: crate::model::run::Notify,
) -> IdeResult<(String, Box<dyn ide_terminal::TerminalChannel>, ide_terminal::FeedReceiver)> {
    let config = manager().config(id)?;
    if config.host.trim().is_empty() {
        return Err(ide_core::IdeError::invalid(format!("SSH configuration {} has no host", config.name)));
    }
    let size = (if cols == 0 { 80 } else { cols }, if rows == 0 { 24 } else { rows });
    let session = manager().session(id).await?;
    let (feed, output) = ide_terminal::feed();
    let out = feed.clone();
    let process = session
        .spawn(
            &ssh_shell_command(cwd),
            Some(size),
            Box::new(move |chunk| match chunk {
                ide_ssh::Output::Stdout(data) | ide_ssh::Output::Stderr(data) => out.output(data),
            }),
        )
        .await?;
    let exit = process.exit_status();
    let (input, mut inputs) = tokio::sync::mpsc::unbounded_channel();
    runtime().spawn(async move {
        let p = process;
        while let Some(op) = inputs.recv().await {
            let result = match op {
                SshInput::Data(data) => p.write(&data).await,
                SshInput::Resize(cols, rows) => p.resize(cols, rows).await,
                SshInput::Close => {
                    p.close().await;
                    break;
                }
            };
            if let Err(e) = result {
                tracing::debug!("ssh terminal: {e}");
                p.close().await;
                break;
            }
        }
    });
    runtime().spawn(async move {
        let code = exit.await;
        closed();
        feed.exited(code.and_then(|c| i32::try_from(c).ok()));
    });
    let title = if config.name.trim().is_empty() { config.label() } else { config.name.clone() };
    Ok((title, Box::new(SshTerminal(input)), output))
}
fn ssh_shell_command(cwd: Option<&str>) -> String {
    match cwd.map(str::trim).filter(|d| !d.is_empty()) {
        None => String::new(),
        Some(dir) => format!("cd -- {}; exec \"${{SHELL:-/bin/sh}}\" -l", ide_ssh::shell::tilde_quote(dir)),
    }
}

enum SshInput {
    Data(Vec<u8>),
    Resize(u16, u16),
    Close,
}

/// Input of an SSH shell, sent in order by one task.
struct SshTerminal(tokio::sync::mpsc::UnboundedSender<SshInput>);

impl ide_terminal::TerminalChannel for SshTerminal {
    fn write(&self, data: &[u8]) -> IdeResult<()> {
        self.0.send(SshInput::Data(data.to_vec())).map_err(|_| ide_core::IdeError::invalid("the SSH session has ended"))
    }

    fn resize(&self, cols: u16, rows: u16) -> IdeResult<()> {
        let _ = self.0.send(SshInput::Resize(cols, rows));
        Ok(())
    }

    fn close(&self) {
        let _ = self.0.send(SshInput::Close);
    }
}

use super::{
    dialogs::{ConfirmDialog, InputDialog},
    panel::Panel,
    tools::Tool,
};
use ide_ssh::{
    RemoteEntry,
    sftp::{self, SftpFs},
};
use std::path::PathBuf;
const HOST: Tool = Tool::RemoteHost;
enum Op {
    List,
    Upload(PathBuf),
    Download(String, PathBuf, bool),
    Mkdir(String),
    Rename(String, String),
    Delete(String),
}
struct Listing {
    root: String,
    items: Vec<RemoteEntry>,
    open: Option<(PathBuf, [u8; 32])>,
}
pub fn prompt_password(a: &mut App, c: Config, resume: impl FnOnce(&mut App) + 'static) {
    let label = format!("Password for {}", c.label());
    a.open_dialog(Box::new(
        InputDialog::new("SSH Session", &label, "", move |a, pw| {
            if manager().config(&c.id).as_ref().ok() != Some(&c) {
                a.flash("SSH configuration changed");
                return;
            }
            if let Err(e) = manager().set_secret(&c.id, Some(pw), c.save_secret) {
                a.flash(e.to_string());
                return;
            }
            resume(a)
        })
        .masked(),
    ))
}
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.ends_with([' ', '.'])
        && !name.chars().any(char::is_control)
}
async fn operate(fs: &SftpFs, path: &str, op: Op) -> IdeResult<Listing> {
    let root = if path.starts_with('/') { path.to_owned() } else { fs.resolve(path).await? };
    let mut open = None;
    match op {
        Op::List => (),
        Op::Upload(local) => {
            let name = local
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| safe_name(s))
                .ok_or_else(|| ide_core::IdeError::invalid("Invalid file name"))?;
            fs.upload_new(&local, &sftp::join(&root, name), &Default::default()).await?;
        }
        Op::Download(name, dir, edit) => {
            if !safe_name(&name) {
                return Err(ide_core::IdeError::invalid("Invalid local file name"));
            }
            let dst = dir.join(&name);
            let tmp = dir.join(format!(".osiris-{}.part", uuid::Uuid::new_v4()));
            fs.download(&sftp::join(&root, &name), &tmp).await?;
            let result = tokio::fs::hard_link(&tmp, &dst).await;
            let _ = tokio::fs::remove_file(tmp).await;
            result?;
            if edit {
                open = Some((dst.clone(), hash(&tokio::fs::read(dst).await?)))
            }
        }
        Op::Mkdir(name) => fs.create_dir(&sftp::join(&root, &name)).await?,
        Op::Rename(old, name) => {
            let dest = sftp::join(&root, &name);
            if fs.stat(&dest).await?.is_some() {
                return Err(ide_core::IdeError::invalid("Destination already exists"));
            }
            fs.rename(&old, &dest).await?
        }
        Op::Delete(path) => fs.remove(&path).await?,
    }
    let mut items = fs.list(&root).await?;
    items.retain(|e| !matches!(e.name.as_str(), "." | "..") && !e.name.contains('/'));
    items.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    Ok(Listing { root, items, open })
}
fn hash(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(data).into()
}
#[derive(Clone)]
struct Edit {
    host: Config,
    path: String,
    digest: [u8; 32],
}
async fn upload_edit(fs: &SftpFs, edit: &Edit, data: &[u8]) -> IdeResult<[u8; 32]> {
    let err = || ide_core::IdeError::invalid("Remote file changed or missing. Reopen it before uploading.");
    let info = fs.stat(&edit.path).await?.ok_or_else(err)?;
    if info.is_dir
        || info.is_symlink
        || info.size > 16 * 1024 * 1024
        || hash(&fs.read(&edit.path).await?) != edit.digest
    {
        return Err(err());
    }
    let digest = hash(data);
    if digest != edit.digest {
        fs.write(&edit.path, data, None).await?;
    }
    Ok(digest)
}
#[derive(Default)]
pub struct Browser {
    edits: std::collections::HashMap<PathBuf, Edit>,
    saving: Option<(PathBuf, mpsc::Receiver<IdeResult<[u8; 32]>>)>,
    target: Option<Config>,
    id: String,
    root: String,
    items: Vec<RemoteEntry>,
    sel: Option<usize>,
    off: f32,
    hosts: Vec<Config>,
    status: String,
    rx: Option<mpsc::Receiver<IdeResult<Listing>>>,
}
impl Browser {
    pub(crate) fn remote_menu(&mut self,a:&mut App,c:&str){
        if c=="remote.connect"{self.hosts(a,160.,70.,false);return}
        if c=="remote.stopBackend"{a.flash("No remote project backend is attached to this window");return}
        if self.id.is_empty(){a.flash("No SSH browser session is connected");return}
        if c=="remote.reloadEnvironment"{self.run(a,self.root.clone(),Op::List);return}
        manager().disconnect(&self.id);self.rx=None;self.items.clear();self.id.clear();self.target=None;self.sel=None;self.root.clear();self.status="Disconnected".into();
        a.hide_tool(Tool::RemoteHost);
    }
    fn run(&mut self, a: &mut App, root: String, op: Op) {
        if self.rx.is_some() {
            return;
        }
        let id = self.id.clone();
        let Ok(config) = manager().config(&id) else {
            a.flash("Select an SSH configuration");
            return;
        };
        if manager().needs_secret(&config) {
            prompt_password(a, config, move |a| {
                a.panel::<Browser, _>(HOST, |p, a| {
                    if p.id == id {
                        p.run(a, root, op)
                    }
                });
            });
            return;
        }
        if self.target.as_ref().is_some_and(|old| old != &config) {
            self.items.clear();
            self.sel = None;
            self.id.clear();
            a.flash("SSH configuration changed. Select the host again.");
            return;
        }
        self.target = Some(config);
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.status = "Working…".into();
        let wake = a.notify();
        runtime().spawn(async move {
            let r = async {
                let session = manager().session(&id).await?;
                let fs = SftpFs::new(session.sftp().await?);
                let r = operate(&fs, &root, op).await;
                fs.close().await;
                r
            }
            .await;
            let _ = tx.send(r);
            wake();
        });
    }
    fn hosts(&mut self, a: &mut App, x: f32, y: f32, shell: bool) {
        self.hosts = manager().configs();
        let mut rows = self
            .hosts
            .iter()
            .enumerate()
            .map(|(i, c)| {
                MenuItem::new(
                    format!("{}   {}", c.name, c.label()),
                    Action::Panel(HOST, if shell { 20000 } else { 10000 } + i as u32),
                )
            })
            .collect::<Vec<_>>();
        rows.push(MenuItem::new("SSH Configurations…", Action::Settings(Some("SSH Configurations".into()))));
        a.open_menu(rows, x, y);
    }
    fn shell(a: &mut App, id: String, cwd: Option<String>) {
        if let Ok(c) = manager().config(&id)
            && manager().needs_secret(&c)
        {
            prompt_password(a, c, move |a| Self::shell(a, id, cwd));
            return;
        }
        a.panel::<super::terminal::Terminal, _>(Tool::Terminal, |p, a| p.ssh_tab(a, id, cwd));
        a.show_tool(Tool::Terminal);
    }
    fn selected(&self) -> Option<&RemoteEntry> {
        self.sel.and_then(|i| self.items.get(i))
    }
}
impl Panel for Browser {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn paint(&mut self, a: &mut App, _: Tool, b: R) {
        let h = |i| Hit::Panel(HOST, i);
        let t = a.theme;
        let title = manager()
            .config(&self.id)
            .map(|c| if c.name.is_empty() { c.label() } else { c.name })
            .unwrap_or_else(|_| "Select SSH host".into());
        let w = (b.w - 80.).max(60.);
        a.ui_combo(R::new(b.x + 6., b.y + 6., w, 27.), &title, h(1));
        a.ui_icon_button(b.x + w + 9., b.y + 7., crate::icons::REFRESH, h(2), !self.id.is_empty());
        a.ui_icon_button(b.x + w + 42., b.y + 7., crate::icons::SETTINGS16, h(3), true);
        if self.id.is_empty() {
            a.ui_button(R::new(b.x + 8., b.y + 50., b.w - 16., 28.), "SSH Configurations…", false, true, h(3));
            return;
        }
        let y = b.y + 39.;
        for (i, label) in ["↑", "⌂", "…"].iter().enumerate() {
            a.ui_button(R::new(b.x + 5. + i as f32 * 30., y, 28., 24.), label, false, true, h(4 + i as u32));
        }
        let r = R::new(b.x + 98., y, b.w - 102., 24.);
        a.ui_label(r, &self.root);
        a.hit(r, h(7));
        let area = R::new(b.x, y + 28., b.w, (b.h - 94.).max(0.));
        let height = self.items.len() as f32 * 23.;
        self.off = self.off.clamp(0., (height - area.h).max(0.));
        a.gfx.clip(area);
        for (i, e) in self.items.iter().enumerate().skip((self.off / 23.) as usize) {
            let r = R::new(b.x, area.y + i as f32 * 23. - self.off, b.w - 6., 23.);
            if r.y >= area.b() {
                break;
            }
            if r.y < area.y {
                continue;
            }
            let suffix = if e.is_dir { String::new() } else { format!("{} B", e.size) };
            a.ui_tree_row(
                r,
                0,
                e.is_dir,
                false,
                Some(if e.is_dir { crate::icons::FOLDER } else { crate::icons::for_file(&e.name) }),
                &e.name,
                &suffix,
                self.sel == Some(i),
                true,
                h(100 + i as u32),
            );
        }
        a.gfx.unclip();
        a.ui_vscroll(area, height, self.off, None);
        a.gfx.text(&self.status, R::new(b.x + 6., b.b() - 25., b.w - 12., 23.), Font::Ui12, t.fg, Align::Left);
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.off = (self.off + lines * 23.).max(0.)
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        match id {
            1 => self.hosts(a, x, y, false),
            6 => self.context(a, 0, x, y),
            100.. => {
                self.sel = Some((id - 100) as usize);
                if n >= 2 || self.selected().is_some_and(|e| e.is_dir) && x < a.hit_rect(Hit::Panel(HOST, id)).x + 24. {
                    self.action(a, 10)
                }
            }
            _ => self.action(a, id),
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id >= 100 {
            self.sel = Some((id - 100) as usize)
        }
        let mut v = vec![];
        for (i, name) in [
            (11, "Upload Files…"),
            (10, "Open"),
            (12, "Download to…"),
            (13, "Start SSH Session in Directory"),
            (14, "New Folder…"),
            (15, "Rename…"),
            (16, "Delete…"),
            (2, "Refresh"),
            (17, "Copy Path"),
        ] {
            if matches!(i, 10 | 15 | 16) && self.selected().is_none()
                || i == 12 && !self.selected().is_some_and(|e| !e.is_dir)
            {
                continue;
            }
            v.push(MenuItem::new(name, Action::Panel(HOST, i)));
        }
        a.open_menu(v, x, y)
    }
    fn action(&mut self, a: &mut App, id: u32) {
        if id == 81 {
            let Some(p) = a.doc().and_then(|d| d.doc.path.clone()) else { return };
            let Some(edit) = self.edits.get(&p).cloned() else {
                a.flash("Reopen this file from Remote Host");
                return;
            };
            if self.saving.is_some() {
                a.flash("An upload is still in progress");
                return;
            }
            if a.doc().is_some_and(|d| d.doc.dirty()) {
                a.save_all();
                if a.doc().is_some_and(|d| d.doc.dirty()) {
                    return;
                }
            }
            a.open_dialog(Box::new(ConfirmDialog::new(
                "Upload to SSH Host",
                &format!("Replace file on {}?\n{}", edit.host.label(), edit.path),
                "Upload",
                move |a| {
                    a.panel::<Browser, _>(HOST, |b, a| {
                        let (tx, rx) = mpsc::channel();
                        b.saving = Some((p.clone(), rx));
                        let wake = a.notify();
                        runtime().spawn(async move {
                            let result = async {
                                if manager().config(&edit.host.id)? != edit.host {
                                    return Err(ide_core::IdeError::invalid("SSH configuration changed"));
                                }
                                let session = manager().session(&edit.host.id).await?;
                                let fs = SftpFs::new(session.sftp().await?);
                                let data = tokio::fs::read(p).await?;
                                let r = upload_edit(&fs, &edit, &data).await;
                                fs.close().await;
                                r
                            }
                            .await;
                            let _ = tx.send(result);
                            wake();
                        });
                    });
                },
            )));
            return;
        }
        if id == 80 {
            self.hosts(a, 160., 70., true);
            return;
        }
        if id >= 20000 {
            if let Some(c) = self.hosts.get((id - 20000) as usize) {
                Self::shell(a, c.id.clone(), None)
            }
            return;
        }
        if id == 3 {
            a.open_dialog(Box::new(super::settings::SettingsDialog::new(
                Some("SSH Configurations".into()),
                a.project.clone(),
            )));
            return;
        }
        if self.rx.is_some() {
            return;
        }
        let root = self.root.clone();
        let host = self.id.clone();
        let path = self.selected().map(|e| e.path.clone()).unwrap_or_else(|| root.clone());
        let dir = self.selected().filter(|e| e.is_dir).map(|e| e.path.clone()).unwrap_or_else(|| root.clone());
        match id {
            10000.. => {
                if let Some(c) = self.hosts.get((id - 10000) as usize) {
                    self.target = None;
                    self.id = c.id.clone();
                    self.items.clear();
                    self.root.clear();
                    self.sel = None;
                    self.run(a, String::new(), Op::List)
                }
            }
            2 => self.run(a, root, Op::List),
            4 => self.run(a, sftp::parent(&root).unwrap_or("/").into(), Op::List),
            5 => self.run(a, String::new(), Op::List),
            7 | 14 | 15 => {
                let initial = if id == 7 {
                    self.root.as_str()
                } else if id == 15 {
                    self.selected().map_or("", |e| &e.name)
                } else {
                    ""
                };
                a.open_dialog(Box::new(InputDialog::new(
                    match id {
                        7 => "Go to Folder",
                        14 => "New Folder",
                        _ => "Rename",
                    },
                    "Remote path or name",
                    initial,
                    move |a, name| {
                        if id != 7 && !safe_name(&name) {
                            a.flash("Invalid name");
                            return;
                        }
                        a.panel::<Browser, _>(HOST, |p, a| {
                            if p.id == host {
                                match id {
                                    7 => p.run(a, name, Op::List),
                                    14 => p.run(a, dir, Op::Mkdir(name)),
                                    _ => p.run(a, root, Op::Rename(path, name)),
                                }
                            }
                        });
                    },
                )))
            }
            10 | 12 => {
                if let Some(e) = self.selected() {
                    if id == 10 && !e.is_dir && e.size > 16 * 1024 * 1024 {
                        a.flash("Use Download to… for files over 16 MiB");
                        return;
                    }
                    if e.is_dir {
                        self.run(a, path, Op::List)
                    } else {
                        let dst = if id == 10 {
                            let d = std::env::temp_dir().join(format!("osiris-ssh-{}", uuid::Uuid::new_v4()));
                            std::fs::create_dir(&d).ok().map(|_| d)
                        } else {
                            super::sys::pick(a.hwnd, true)
                        };
                        if let Some(d) = dst {
                            self.run(a, root, Op::Download(e.name.clone(), d, id == 10))
                        }
                    }
                }
            }
            11 => {
                if let Some(p) = super::sys::pick(a.hwnd, false) {
                    self.run(a, dir, Op::Upload(p))
                }
            }
            13 => Self::shell(a, host, Some(dir)),
            16 => {
                if self.selected().is_some() {
                    a.open_dialog(Box::new(ConfirmDialog::new(
                        "Delete on SSH host",
                        &format!(
                            "Permanently delete from {}?\n{}",
                            manager().config(&host).map(|c| c.label()).unwrap_or_default(),
                            path
                        ),
                        "Delete",
                        move |a| {
                            a.panel::<Browser, _>(HOST, |p, a| {
                                if p.id == host {
                                    p.run(a, root, Op::Delete(path))
                                }
                            });
                        },
                    )))
                }
            }
            17 => super::sys::clipboard_set(a.hwnd, &path),
            _ => (),
        }
    }
    fn poll(&mut self, a: &mut App) {
        if let Some((p, rx)) = &self.saving
            && let Ok(res) = rx.try_recv()
        {
            match res {
                Ok(digest) => {
                    if let Some(e) = self.edits.get_mut(p) {
                        e.digest = digest
                    }
                    a.flash("Uploaded to SSH host")
                }
                Err(e) => a.flash(e.to_string()),
            }
            self.saving = None;
        }
        if let Some(rx) = &self.rx
            && let Ok(res) = rx.try_recv()
        {
            self.rx = None;
            match res {
                Err(e) => {
                    self.status = e.to_string();
                    a.flash(format!("{} — Check SSH Configurations › Test Connection", self.status))
                }
                Ok(l) => {
                    if self.root != l.root {
                        self.off = 0.
                    }
                    self.sel = None;
                    self.items = l.items;
                    self.root = l.root;
                    self.status = format!("{} entries", self.items.len());
                    if let Some((p, digest)) = l.open
                        && let Some(host) = self.target.clone()
                    {
                        let path = sftp::join(&self.root, &p.file_name().unwrap().to_string_lossy());
                        self.edits.insert(p.clone(), Edit { host, path, digest });
                        a.open_file(&p);
                        a.flash("Local working copy. Right-click the editor → Upload to SSH Host… to publish edits.")
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fields_validate_and_never_serialize_credentials() {
        let mut d = Draft::new(Config { auth: Auth::Password, ..Default::default() });
        assert!(d.config().is_err());
        d.f[1].set("my-host");
        d.f[5].set("never-serialize");
        d.changed = true;
        for invalid in ["0", "-1", "65536", "abc"] {
            d.f[2].set(invalid);
            assert!(d.config().is_err());
        }
        d.f[2].set("2222");
        assert_eq!(d.config().unwrap().port, Some(2222));
        assert!(!serde_json::to_string(&d.config().unwrap()).unwrap().contains("never-serialize"));
        d.base.auth = Auth::KeyPair;
        assert!(d.config().is_err());
        for name in ["..", "../x", "..\\x", "C:secret", "a:b", ""] {
            assert!(!safe_name(name))
        }
        assert!(safe_name("đường dẫn.py"));
        assert_eq!(ssh_shell_command(None), "");
        assert!(ssh_shell_command(Some("/a b")).contains("'/a b'"));
    }
    #[test]
    #[ignore = "Uses the isolated profile created by hidden_tests.py"]
    fn ssh_native_session() {
        assert!(std::env::var("OSIRIS_QA_DESKTOP").unwrap().starts_with("OsirisQA-"));
        let tmp = tempfile::tempdir().unwrap();
        let port =
            runtime().block_on(ide_ssh::testing::sshd(tmp.path().into(), std::sync::Arc::new(|_| ("test".into(), 0))));
        let c = Config {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Odoo QA".into(),
            host: "127.0.0.1".into(),
            port: Some(port),
            user: "dev".into(),
            auth: Auth::Password,
            ..Default::default()
        };
        let mut page = Page::new();
        let mut d = Draft::new(c.clone());
        d.f[5].set("secret");
        d.changed = true;
        page.rows.push(d);
        let dir = crate::state::data_dir().unwrap();
        use ide_workspace::settings::{SettingsScope, SettingsStore};
        SettingsStore::load(&dir, None).set(SettingsScope::Global, "ssh.configs", page.values().unwrap()).unwrap();
        page.saved().unwrap();
        assert_eq!(SettingsStore::load(&dir, None).effective().ssh.configs.last(), Some(&c));
        assert!(!std::fs::read_to_string(dir.join("settings.toml")).unwrap().contains("secret"));
        let m = manager();
        runtime().block_on(async {
            if let Err(e) = m.test(&c, None).await {
                assert!(e.to_string().contains("Unknown SSH host key"), "{e}");
                m.trust_host(&c.id).await.unwrap();
            }
            let (tx, rx) = mpsc::channel();
            let (_, ch, feed) = channel(&c.id, None, 80, 24, std::sync::Arc::new(|| {})).await.unwrap();
            let term = ide_terminal::TerminalManager::new();
            let tab = term
                .attach(
                    "qa".into(),
                    (80, 24),
                    ch,
                    feed,
                    ("qa".into(), "qa".into()),
                    std::sync::Arc::new(|_| {}),
                    Box::new(move |s| {
                        let _ = tx.send(s);
                    }),
                )
                .unwrap();
            term.write(tab.id, "osiris-ssh-qa").unwrap();
            term.resize(tab.id, 90, 35).unwrap();
            let mut out = String::new();
            while !out.contains("osiris-ssh-qa") || !out.contains("90x35") {
                out.push_str(&rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
            }
            term.write(tab.id, "exit").unwrap();
        });
    }
    #[test]
    fn ssh_loopback() {
        runtime().block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(35), async {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path().join("host");
                std::fs::create_dir(&root).unwrap();
                let port =
                    ide_ssh::testing::sshd(root.clone(), std::sync::Arc::new(|_| ("Osiris test".into(), 0))).await;
                let c = Config {
                    id: uuid::Uuid::new_v4().to_string(),
                    host: "127.0.0.1".into(),
                    port: Some(port),
                    user: "dev".into(),
                    auth: Auth::Password,
                    ..Default::default()
                };
                let m = SshManager::with_files(
                    dir.path().join("secrets"),
                    ide_ssh::SshFiles { known_hosts: dir.path().join("hosts"), config: None },
                );
                m.set_configs(vec![c.clone()]);
                let err = m.test(&c, Some("secret".into())).await.unwrap_err();
                assert!(err.to_string().contains("Unknown SSH host key"), "{err}");
                m.trust_host(&c.id).await.unwrap();
                assert!(m.test(&c, Some("wrong".into())).await.is_err());
                assert!(m.test(&c, Some("secret".into())).await.unwrap().contains("Osiris test"));
                m.set_secret(&c.id, Some("secret".into()), false).unwrap();
                let s = m.session(&c.id).await.unwrap();
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                let sh = s
                    .spawn(
                        "",
                        Some((90, 24)),
                        Box::new(move |o| {
                            if let ide_ssh::Output::Stdout(b) = o {
                                let _ = tx.send(b.to_vec());
                            }
                        }),
                    )
                    .await
                    .unwrap();
                sh.write(b"hello osiris").await.unwrap();
                sh.resize(110, 30).await.unwrap();
                let mut out = String::new();
                while !out.contains("hello osiris") || !out.contains("110x30") {
                    out.push_str(&String::from_utf8_lossy(&rx.recv().await.unwrap()))
                }
                sh.write(b"exit").await.unwrap();
                assert_eq!(sh.wait().await, Some(0));
                let fs = SftpFs::new(s.sftp().await.unwrap());
                let local = dir.path().join("đơn.py");
                std::fs::write(&local, b"v1").unwrap();
                operate(&fs, "/", Op::Mkdir("addons".into())).await.unwrap();
                let l = operate(&fs, "/addons", Op::Upload(local.clone())).await.unwrap();
                assert_eq!(l.items[0].name, "đơn.py");
                assert!(operate(&fs, "/addons", Op::Upload(local.clone())).await.is_err());
                assert!(
                    operate(&fs, "/addons", Op::Download("đơn.py".into(), dir.path().into(), false)).await.is_err()
                );
                let copy = dir.path().join("copy");
                let (dst, digest) =
                    operate(&fs, "/addons", Op::Download("đơn.py".into(), copy, true)).await.unwrap().open.unwrap();
                assert_eq!(std::fs::read(dst).unwrap(), b"v1");
                let mut edit = Edit { host: c, path: "/addons/đơn.py".into(), digest };
                edit.digest = upload_edit(&fs, &edit, b"v2").await.unwrap();
                assert_eq!(std::fs::read(root.join("addons/đơn.py")).unwrap(), b"v2");
                std::fs::write(root.join("addons/đơn.py"), b"v3").unwrap();
                assert!(upload_edit(&fs, &edit, b"v4").await.is_err());
                assert_eq!(std::fs::read(root.join("addons/đơn.py")).unwrap(), b"v3");
                operate(&fs, "/addons", Op::Rename(edit.path, "new.py".into())).await.unwrap();
                operate(&fs, "/addons", Op::Delete("/addons/new.py".into())).await.unwrap();
                assert!(!root.join("addons/new.py").exists());
                fs.close().await;
            })
            .await
            .unwrap();
        });
    }
}
