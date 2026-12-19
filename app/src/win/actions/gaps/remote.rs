use super::*;
use crate::win::ssh::Browser;
pub fn connect(a: &mut App, _: Option<String>) {
    a.show_tool(Tool::RemoteHost);
    a.panel::<Browser, _>(Tool::RemoteHost, |b, a| b.remote_menu(a, "remote.connect"));
}
pub fn execute(a: &mut App, c: &'static str) {
    match c {
        "file.syncSettings" => sync_settings(a, None),
        "remote.reopenInContainer" => {
            let Some(root) = a.project.clone() else { return };
            if !root.join(".devcontainer/devcontainer.json").exists() && !root.join(".devcontainer.json").exists() {
                a.flash("No devcontainer.json in this project");
                return;
            }
            a.open_dialog(Box::new(ConfirmDialog::new(
                "Dev Container",
                "Run devcontainer up? This can execute project scripts on this machine.",
                "Start",
                move |a| {
                    let root = root.clone();
                    spawn(a, move || {
                        use std::os::windows::process::CommandExt;
                        let r = std::process::Command::new("devcontainer")
                            .args(["up", "--workspace-folder"])
                            .arg(&root)
                            .current_dir(&root)
                            .creation_flags(0x08000000)
                            .output();
                        Box::new(move |a| match r {
                            Ok(o) if o.status.success() => {
                                if a.project.as_ref()!=Some(&root){return}
                                match ide_remote::devcontainer::parse_up(&String::from_utf8_lossy(&o.stdout)){
                                    Ok(up)=>{
                                        a.show_tool(Tool::Terminal);
                                        a.panel::<crate::win::terminal::Terminal,_>(Tool::Terminal,|t,a|t.container_tab(a,root,up));
                                    }
                                    Err(e)=>a.flash(e.to_string())
                                }
                            }
                            Ok(o) => a.flash(String::from_utf8_lossy(&o.stderr).to_string()),
                            Err(e) => a.flash(e.to_string()),
                        })
                    })
                },
            )))
        }
        _ => {
            a.panel::<Browser, _>(Tool::RemoteHost, |b, a| b.remote_menu(a, c));
        }
    }
}
pub fn jetbrains(a: &mut App, settings_only: bool, from: Option<PathBuf>) {
    let Some(p) = from.or_else(|| sys::pick(a.hwnd, settings_only)) else { return };
    let dir = settings::form::config_dir();
    if settings_only {
        let jb = match ide_workspace::settings::read_jetbrains_settings(&p) {
            Ok(v) => v,
            Err(e) => {
                a.flash(e.to_string());
                return;
            }
        };
        let re = regex::Regex::new(r#"name="(EDITOR_FONT_SIZE|FONT_SIZE|TAB_SIZE)"[^>]*value="([0-9]+)""#).unwrap();
        let mut values = std::collections::BTreeMap::new();
        for xml in jb.files.values() {
            for cap in re.captures_iter(xml) {
                if let Ok(n) = cap[2].parse::<u32>() {
                    let k = if &cap[1] == "TAB_SIZE" { "editor.tabSize" } else { "editor.fontSize" };
                    values.insert(k, n);
                }
            }
        }
        if values.is_empty() {
            a.flash("No editor size or tab settings found");
            return;
        }
        a.open_dialog(Box::new(ConfirmDialog::new(
            "Import JetBrains editor settings",
            &format!("Apply {values:?}?"),
            "Import",
            move |a| {
                let store = SettingsStore::load(&dir, a.project.as_deref());
                for (k, n) in &values {
                    match store.set(SettingsScope::Global, k, serde_json::json!(n)) {
                        Ok(s) => crate::state::install_options(s),
                        Err(e) => {
                            a.flash(e.to_string());
                            return;
                        }
                    }
                }
                a.apply_editor_font();
                a.flash("Editor settings imported")
            },
        )))
    } else {
        let xml = match std::fs::read_to_string(p) {
            Ok(v) => v,
            Err(e) => {
                a.flash(e.to_string());
                return;
            }
        };
        let r = ide_workspace::recent::RecentProjects::load(&dir);
        if let Err(e) = r.import_jetbrains(&xml, std::env::home_dir().as_deref(), &dir, false) {
            a.flash(e.to_string());
            return;
        }
        let mut paths = crate::state::recent_projects();
        for p in r.paths() {
            if p.is_dir() && !paths.contains(&p) {
                paths.push(p)
            }
        }
        crate::state::set("recent", &paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("|"));
        a.flash(format!("{} recent projects", paths.len()))
    }
}
pub fn sync_settings(a: &mut App, _: Option<usize>) {
    let Some(dir) = sys::pick(a.hwnd, true) else { return };
    let p = dir.join("osiris-settings.json");
    let import = p.exists();
    a.open_dialog(Box::new(ConfirmDialog::new(
        "Sync Settings",
        &format!("{} {}?", if import { "Import settings from" } else { "Export settings to" }, p.display()),
        "Sync",
        move |a| {
            let store = SettingsStore::load(&settings::form::config_dir(), a.project.as_deref());
            if import {
                match store.import_bundle(&p) {
                    Ok((s, _)) => {
                        crate::state::install_options(s);
                        a.apply_editor_font();
                        a.flash("Settings imported")
                    }
                    Err(e) => a.flash(e.to_string()),
                }
            } else if !p.exists() {
                match store.export_bundle(&p, Default::default()) {
                    Ok(_) => a.flash("Settings exported"),
                    Err(e) => a.flash(e.to_string()),
                }
            }
        },
    )))
}
