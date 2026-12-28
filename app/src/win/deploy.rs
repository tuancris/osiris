use super::{
    app::App,
    dialogs::{ConfirmDialog, InputDialog},
    diff::*,
    menu::{Action, MenuItem},
    ssh,
};
use crate::state;
use ide_core::{
    CancellationToken,
    remote_settings::{DeploymentMapping, DeploymentServer, DeploymentType},
    settings::Settings,
};
use ide_remote::{RemoteService, service};
use ide_workspace::settings::{SettingsScope, SettingsStore};
use std::{path::PathBuf, sync::mpsc};
enum Outcome {
    Report(String, bool),
    Diff(DiffSet),
    Url(String),
}
#[derive(Default)]
pub struct Jobs {
    pending: Vec<mpsc::Receiver<Result<Outcome, String>>>,
    auto: Option<(PathBuf, DeploymentServer)>,
}
impl App {
    pub fn poll_deploy(&mut self) {
        if self.deploy.pending.is_empty() {
            return;
        }
        for rx in std::mem::take(&mut self.deploy.pending) {
            match rx.try_recv() {
                Ok(Ok(Outcome::Report(s, download))) => {
                    if download {
                        self.reload_tree_files()
                    }
                    self.notice("Deployment", s.clone(), 0, vec![]);
                    self.flash(s)
                }
                Ok(Ok(Outcome::Url(url))) => super::update::open_url(&url),
                Ok(Ok(Outcome::Diff(d))) => open_diff(self, d),
                Ok(Err(e)) => {
                    self.notice("Deployment failed", e.clone(), 2, vec![]);
                    self.flash(e)
                }
                Err(mpsc::TryRecvError::Empty) => self.deploy.pending.push(rx),
                Err(_) => self.flash("Deployment worker stopped"),
            }
        }
    }
    pub fn explicit_save(&mut self) {
        self.save_with_actions();
    }
    pub fn save_and_upload(&mut self) {
        let Some((root, server)) = self.deploy.auto.clone() else {
            self.save_all();
            return;
        };
        let paths: Vec<_> = self.docs.iter().filter(|d| d.doc.dirty()).filter_map(|d| d.doc.path.clone()).collect();
        self.save_all();
        if self.project.as_ref() != Some(&root) || service::server(&state::options(), None).ok() != Some(server.clone())
        {
            self.deploy.auto = None;
            self.flash("Deployment changed; automatic upload disabled");
            return;
        }
        let paths = paths
            .into_iter()
            .filter(|p| {
                p.starts_with(&root) && self.docs.iter().any(|d| d.doc.path.as_ref() == Some(p) && !d.doc.dirty())
            })
            .collect::<Vec<_>>();
        if !paths.is_empty() {
            start(self, "deployment.uploadTo", server, paths)
        }
    }
    pub fn auto_upload(&self) -> bool {
        self.deploy.auto.is_some()
    }
}
pub fn menu(a: &mut App, c: &'static str, id: Option<String>) {
    let Some(root) = a.project.clone() else {
        a.flash("Open a project first");
        return;
    };
    let settings = state::options();
    let cfg = &settings.deployment;
    if c == "deployment.configure" {
        if let Some(id) = id {
            let Ok(host) = ssh::manager().config(&id) else { return };
            let mut deployment = cfg.clone();
            let key = format!("sftp-{id}");
            let old = deployment.servers.iter().find(|s| s.id == key).cloned();
            let initial = old.as_ref().map_or("", |s| s.root_path.as_str()).to_string();
            a.open_dialog(Box::new(InputDialog::new(
                "Deployment",
                "Absolute SFTP folder mapped to this project:",
                &initial,
                move |a, v| {
                    let v = v.trim();
                    if !v.starts_with('/') || v.split('/').any(|s| s == "..") || v == "/" {
                        a.flash("Choose an absolute directory below /");
                        return;
                    }
                    let mut server = old.unwrap_or_else(|| DeploymentServer {
                        id: key.clone(),
                        name: host.label(),
                        ssh_config: id,
                        mappings: vec![DeploymentMapping::default()],
                        ..Default::default()
                    });
                    server.root_path = v.to_owned();
                    let url = server.web_url.clone();
                    a.open_dialog(Box::new(
                        InputDialog::new("Deployment", "Web URL (optional):", &url, move |a, v| {
                            if !v.is_empty() && !web(&v) {
                                a.flash("Use http:// or https://");
                                return;
                            }
                            server.web_url = v;
                            deployment.servers.retain(|s| s.id != key);
                            deployment.servers.push(server);
                            deployment.default_server = key;
                            let store = SettingsStore::load(&super::settings::form::config_dir(), Some(&root));
                            match store.set(SettingsScope::Project, "deployment", serde_json::json!(deployment)) {
                                Ok(s) => {
                                    a.deploy.auto = None;
                                    state::install_options(s);
                                    a.flash("Default deployment server saved")
                                }
                                Err(e) => a.flash(e.to_string()),
                            }
                        })
                        .optional(),
                    ))
                },
            )));
            return;
        }
        let mut items = ssh::manager()
            .configs()
            .iter()
            .map(|h| MenuItem::new(h.label(), Action::Deploy(c, h.id.clone())))
            .collect::<Vec<_>>();
        items.push(MenuItem::new("SSH Configurations…", Action::Settings(Some("SSH Configurations".into()))));
        a.open_menu(items, a.mouse.0, a.mouse.1);
        return;
    }
    if c == "deployment.toggleAutoUpload" && a.deploy.auto.take().is_some() {
        a.flash("Automatic upload disabled");
        return;
    }
    if cfg.servers.is_empty() {
        menu(a, "deployment.configure", None);
        return;
    }
    if id.is_none()
        && matches!(
            c,
            "deployment.uploadTo" | "deployment.downloadFrom" | "deployment.compareWith" | "deployment.syncWith"
        )
    {
        let items =
            cfg.servers.iter().map(|s| MenuItem::new(s.name.clone(), Action::Deploy(c, s.id.clone()))).collect();
        a.open_menu(items, a.mouse.0, a.mouse.1);
        return;
    }
    let server = match service::server(&settings, id.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            a.flash(e.to_string());
            return;
        }
    };
    if server.kind == DeploymentType::Sftp
        && let Ok(host) = ssh::manager().config(&server.ssh_config)
        && ssh::manager().needs_secret(&host)
    {
        ssh::prompt_password(a, host, move |a| menu(a, c, Some(server.id)));
        return;
    }
    if c == "deployment.toggleAutoUpload" {
        a.open_dialog(Box::new(ConfirmDialog::new(
            "Automatic Upload",
            &format!(
                "Explicit Save All will overwrite mapped files on {} at {} for this session. Enable?",
                server.name, server.root_path
            ),
            "Enable",
            move |a| {
                a.deploy.auto = Some((root, server));
                a.flash("Automatic upload enabled for explicit saves")
            },
        )));
        return;
    }
    let Some(d) = a.doc() else {
        a.flash("Open a project file first");
        return;
    };
    let Some(p) = d.doc.path.clone().filter(|p| p.starts_with(&root) && p.is_file()) else {
        a.flash("Select a file inside this project");
        return;
    };
    if d.doc.dirty() {
        a.flash("Save the file first");
        return;
    }
    if c == "deployment.syncWith" {
        a.open_menu(
            vec![
                MenuItem::new("Compare", Action::Deploy("deployment.compareWith", server.id.clone())),
                MenuItem::new("Local → Server", Action::Deploy("deployment.uploadTo", server.id.clone())),
                MenuItem::new("Server → Local", Action::Deploy("deployment.downloadFrom", server.id)),
            ],
            a.mouse.0,
            a.mouse.1,
        );
        return;
    }
    if c.contains("compare") || c.ends_with("Browser") {
        start(a, c, server, vec![p]);
        return;
    }
    let verb = if c.contains("upload") {
        "Upload and overwrite remote file"
    } else if c.contains("download") {
        "Download and overwrite local file"
    } else {
        "Delete remote file"
    };
    a.open_dialog(Box::new(ConfirmDialog::new(
        "Deployment",
        &format!("{}?\n{}\n{} · {}", verb, p.display(), server.name, server.root_path),
        "Continue",
        move |a| start(a, c, server, vec![p]),
    )))
}
fn web(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !url.chars().any(char::is_control)
}
fn start(a: &mut App, c: &'static str, s: DeploymentServer, paths: Vec<PathBuf>) {
    let Some(root) = a.project.clone() else { return };
    let opt = state::options();
    if service::server(&opt, Some(&s.id)).ok() != Some(s.clone()) {
        a.flash("Deployment settings changed");
        return;
    }
    let (tx, rx) = mpsc::channel();
    a.deploy.pending.push(rx);
    let wake = a.notify();
    let opt = (*opt).clone();
    let manager = ssh::shared().clone();
    ssh::runtime().spawn(async move {
        static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _lock = LOCK.lock().await;
        let res = transfer(
            &RemoteService::new(manager, state::data_dir().unwrap_or_default().join("deploy-preview")),
            &opt,
            &root,
            &s,
            c,
            &paths,
        )
        .await;
        let _ = tx.send(res);
        wake()
    });
    a.flash("Deployment started")
}
async fn transfer(
    service: &RemoteService,
    opt: &Settings,
    root: &std::path::Path,
    s: &DeploymentServer,
    c: &str,
    paths: &[PathBuf],
) -> Result<Outcome, String> {
    let id = Some(s.id.as_str());
    let cancel = CancellationToken::new();
    let path = &paths[0];
    if paths
        .iter()
        .any(|p| !p.is_file() || !p.canonicalize().is_ok_and(|p| root.canonicalize().is_ok_and(|r| p.starts_with(r))))
    {
        return Err("Invalid local path".into());
    }
    if c.contains("compare") || c.ends_with("Browser") {
        let deployed =
            service.deployed(opt, root, id, path).await.map_err(|e| e.to_string())?.ok_or("File is not mapped")?;
        if c.ends_with("Browser") {
            return Ok(Outcome::Url(deployed.web_url.filter(|s| web(s)).ok_or("Set a web URL in Deployment")?));
        }
        let temp =
            service.open_remote(&service::connection(s), &deployed.remote_path).await.map_err(|e| e.to_string())?;
        let left = std::fs::read_to_string(&temp);
        let _ = std::fs::remove_file(&temp);
        return Ok(Outcome::Diff(DiffSet {
            title: "Compare with Deployed Version".into(),
            selected: 0,
            files: vec![DiffRequest {
                path: path.clone(),
                left: DiffSide { title: s.name.clone(), text: left.map_err(|e| e.to_string())? },
                right: DiffSide {
                    title: "Local".into(),
                    text: std::fs::read_to_string(path).map_err(|e| e.to_string())?,
                },
                right_editable: false, revs: Default::default(),
            }],
        }));
    }
    let down = c.contains("download");
    let report = if down {
        service.download(opt, root, id, paths, cancel, &mut |_, _, _| {}).await
    } else if c.contains("upload") {
        service.upload(opt, root, id, paths, cancel, &mut |_, _, _| {}).await
    } else if c == "deployment.deleteFromServer" {
        service.delete_remote(opt, root, id, paths).await
    } else {
        return Err("Unknown deployment command".into());
    };
    let r = report.map_err(|e| e.to_string())?;
    if let Some(e) = r.errors.first() {
        return Err(format!("{}: {}", e.path, e.message));
    }
    Ok(Outcome::Report(format!("{}: {} files, {} skipped", s.name, r.files, r.skipped), down))
}
#[test]
fn mapped_file_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let remote = tmp.path().join("server");
    for dir in [&root, &remote] {
        std::fs::create_dir(dir).unwrap()
    }
    let name = "ki\u{1ec3}m tra.py";
    let path = root.join(name);
    let target = remote.join(name);
    std::fs::write(&path, "first").unwrap();
    let s = DeploymentServer {
        kind: DeploymentType::Local,
        id: "fixture".into(),
        name: "test".into(),
        root_path: remote.to_string_lossy().replace('\\', "/"),
        mappings: vec![DeploymentMapping::default()],
        ..Default::default()
    };
    let mut opt = Settings::default();
    opt.deployment.servers.push(s.clone());
    opt.deployment.default_server = s.id.clone();
    let store = SettingsStore::load(&tmp.path().join("data"), Some(&root));
    let opt = store.set(SettingsScope::Project, "deployment", serde_json::json!(opt.deployment)).unwrap();
    assert_eq!(service::server(&opt, None).unwrap(), s);
    let svc = RemoteService::new(ssh::shared().clone(), tmp.path().join("preview"));
    let run =
        |c: &str| ssh::runtime().block_on(transfer(&svc, &opt, &root, &s, c, std::slice::from_ref(&path))).unwrap();
    run("deployment.uploadToDefault");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "first");
    std::fs::write(&target, "second").unwrap();
    let Outcome::Diff(diff) = run("deployment.compareWith") else { panic!() };
    assert_eq!(diff.files[0].left.text, "second");
    assert_eq!(diff.files[0].right.text, "first");
    run("deployment.downloadFrom");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
    run("deployment.deleteFromServer");
    assert!(!target.exists());
    assert!(path.exists());
}
