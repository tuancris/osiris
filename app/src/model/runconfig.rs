//! Run/Debug configurations, stored per project in
//! `.osiris/runConfigurations.json` (a JSON array, hand-editable).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunConfig {
    pub name: String,
    pub folder: String,
    pub id: String,
    pub compound: Vec<String>,
    pub kind: String,
    pub values: super::runtypes::Params,
    /// Script or module to run (relative to the project or absolute).
    pub script: String,
    /// Arguments, split like a shell would (quotes group words).
    pub params: String,
    /// Working directory (empty: the script's folder for odoo-bin, else the project).
    pub cwd: String,
    /// Interpreter (empty: the project interpreter).
    pub interpreter: String,
    /// `KEY=value` pairs separated by `;`.
    pub env: String,
    /// Run `script` as a module (`python -m`).
    pub module: bool,
    /// Kept in the workspace only (`runConfigurations.local.json`), not in the project file.
    pub local: bool,
    /// Before launch tasks, in order.
    pub before: Vec<BeforeTask>,
}

/// One step of a configuration's "Before launch" list.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BeforeTask {
    /// `run` (another configuration's id), `command` (a shell line), `build` or `toolWindow`.
    pub kind: String,
    #[serde(default)]
    pub target: String,
}

fn file(project: &Path) -> PathBuf {
    project.join(".osiris").join("runConfigurations.json")
}

const LOCAL: &str = "runConfigurations.local.json";

pub fn load(project: Option<&Path>) -> Vec<RunConfig> {
    let mut all = read(project, "runConfigurations.json");
    // Local ones go back to their place in the list.
    for (at, mut c) in read_at(project, LOCAL) {
        c.local = true;
        all.insert(at.min(all.len()), c);
    }
    all
}
pub fn read(project: Option<&Path>, name: &str) -> Vec<RunConfig> {
    read_at(project, name).into_iter().map(|(_, c)| c).collect()
}
fn read_at(project: Option<&Path>, name: &str) -> Vec<(usize, RunConfig)> {
    let Some(project) = project else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(file(project).with_file_name(name)) else { return Vec::new() };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    items
        .iter()
        .map(|v| (v.get("at").and_then(|x| x.as_u64()).unwrap_or(0) as usize, RunConfig {
            name: s(v, "name"),
            folder: s(v, "folder"),
            id: s(v, "id"),
            compound: serde_json::from_value(v["compound"].clone()).unwrap_or_default(),
            kind: s(v, "kind"),
            values: serde_json::from_value(v["values"].clone()).unwrap_or_default(),
            script: s(v, "script"),
            params: s(v, "params"),
            cwd: s(v, "cwd"),
            interpreter: s(v, "interpreter"),
            env: s(v, "env"),
            module: v.get("module").and_then(|x| x.as_bool()).unwrap_or(false),
            local: false,
            before: serde_json::from_value(v["before"].clone()).unwrap_or_default(),
        }))
        .filter(|(_, c)| !c.name.is_empty())
        .collect()
}

pub fn save(project: &Path, configs: &[RunConfig]) -> std::io::Result<()> {
    let (local, shared): (Vec<_>, Vec<_>) = configs.iter().enumerate().partition(|(_, c)| c.local);
    let path = file(project).with_file_name(LOCAL);
    if !local.is_empty() || path.is_file() {
        write_at(project, &local, LOCAL)?;
        // Like `.idea/.gitignore`: what stays on this machine is not offered to Git.
        let ignore = path.with_file_name(".gitignore");
        if !local.is_empty() && !ignore.exists() {
            std::fs::write(ignore, "*.local.json\n")?;
        }
    }
    write_at(project, &shared, "runConfigurations.json")
}
pub fn write(project: &Path, configs: &[RunConfig], name: &str) -> std::io::Result<()> {
    write_at(project, &configs.iter().enumerate().collect::<Vec<_>>(), name)
}
fn write_at(project: &Path, configs: &[(usize, &RunConfig)], name: &str) -> std::io::Result<()> {
    let arr: Vec<serde_json::Value> = configs
        .iter()
        .map(|(at, c)| {
            let mut v = serde_json::json!({
                "name": c.name,"folder":c.folder,"id":c.id,"compound":c.compound, "kind":c.kind,"values":c.values, "script": c.script, "params": c.params, "cwd": c.cwd,
                "interpreter": c.interpreter, "env": c.env, "module": c.module,
            });
            if c.local {
                v["at"] = (*at).into();
            }
            if !c.before.is_empty() {
                v["before"] = serde_json::to_value(&c.before).unwrap_or_default();
            }
            v
        })
        .collect();
    let p = file(project).with_file_name(name);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, serde_json::to_string_pretty(&arr).unwrap_or_default())
}

/// Splits a parameter string like a shell: whitespace separates, quotes group.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn parse_env(s: &str) -> Vec<(String, String)> {
    s.split([';', '\n'])
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

/// The path macros offered for a working directory, as in OpenIDEA.
pub const MACROS: [(&str, &str); 3] =
    [("$PROJECT_DIR$", "Project root"), ("$ContentRoot$", "Content root"), ("$USER_HOME$", "User home directory")];

fn expand_macros(s: &str, project: &Path) -> String {
    if !s.contains('$') {
        return s.into();
    }
    let root = project.to_string_lossy();
    let mut out = s.to_string();
    for m in ["$PROJECT_DIR$", "$ProjectFileDir$", "$ContentRoot$"] {
        out = out.replace(m, &root);
    }
    if out.contains("$USER_HOME$")
        && let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
    {
        out = out.replace("$USER_HOME$", &home.to_string_lossy());
    }
    out
}

impl RunConfig {
    pub fn upgrade(&mut self) {
        if !self.kind.is_empty() {
            return;
        }
        self.kind = "python".into();
        self.values = super::runtypes::Params::from([
            ("mode".into(), if self.module { "module" } else { "script" }.into()),
            (if self.module { "module" } else { "script" }.into(), self.script.clone()),
            ("args".into(), self.params.clone()),
            ("command".into(), self.interpreter.clone()),
        ]);
    }
    pub fn launch(&self, project: &Path) -> Result<super::run::Launch, String> {
        self.prepare(project, true)
    }
    pub fn resolve(&self, project: &Path) -> Result<super::run::Launch, String> {
        self.prepare(project, false)
    }
    fn prepare(&self, project: &Path, launch: bool) -> Result<super::run::Launch, String> {
        let (mut exe, mut args, cwd, mut env) = self.local(project)?;
        if self.kind == "jar-application"
            && let Some(at) = args.iter().position(|a| a == "-jar")
            && let Some(jar) = args.get_mut(at + 1)
            && !jar.is_ascii()
        {
            // java.exe reads argv in the ANSI code page; the short name survives it.
            let path = cwd.join(&*jar);
            if let Some(short) = super::dap::short_path(&path) {
                *jar = short;
            }
        }
        if launch && self.kind == "tomcat" {
            let mut rc = ide_run::RunConfig {
                id: if self.id.is_empty() { self.name.clone() } else { self.id.clone() },
                name: self.name.clone(),
                kind: "tomcat".into(),
                cwd: Some(ide_core::IpcPath(cwd.clone())),
                command: String::new(),
                args: vec![],
                env: env.iter().cloned().collect(),
                detected: false,
                is_test: false,
                debug_adapter: None,
                allow_parallel: false,
                extras: Default::default(),
            };
            rc.extras.params = self.values.clone();
            let cache = super::adapters::data_root().join("cache");
            ide_run::tomcat::prepare(project, &cache, &mut rc).map_err(|e| e.message)?;
            env = rc.env.into_iter().collect();
            // `script_command` quotes the batch file for cmd; run it directly instead.
            exe = rc
                .extras
                .params
                .get("tomcatHome")
                .map(|h| project.join(h.trim()).join("bin").join(if cfg!(windows) { "catalina.bat" } else { "catalina.sh" }))
                .ok_or("Choose a Tomcat installation directory")?;
            args = vec!["run".into()];
        }
        if launch && let Some(files) = self.values.get("$envFiles").filter(|s| !s.trim().is_empty()) {
            let paths: Vec<_> =
                files.split(';').map(str::trim).filter(|s| !s.is_empty()).map(|s| project.join(s)).collect();
            let mut vars = ide_run::envfile::load(&paths, &std::env::vars().collect())
                .map_err(|e| format!("Environment files: {e}"))?;
            vars.extend(env);
            env = vars.into_iter().collect();
        }
        if launch && self.kind == "python" {
            add_python_roots(&self.values, project, &mut env);
        }
        let get = |k: &str| self.values.get(k).map(String::as_str).unwrap_or("").trim();
        let mode = get("$target");
        if mode.is_empty() || mode == "local" {
            return Ok((exe, args, cwd, env));
        }
        use ide_core::remote_settings::{RunTarget, RunTargetKind as K};
        use ide_remote::{docker, wsl};
        let kind = match mode {
            "docker" => K::Docker,
            "compose" => K::Compose,
            "wsl" => K::Wsl,
            _ => return Err("Unknown run target".into()),
        };
        let name = get("$destination");
        if name.is_empty() || name.starts_with('-') {
            return Err("Specify the run target".into());
        }
        let target = RunTarget {
            kind,
            id: mode.into(),
            name: name.into(),
            image: name.into(),
            service: name.into(),
            distro: name.into(),
            ..Default::default()
        };
        let command = if self.kind == "python" && super::runtypes::interpreter_choice(&self.values).is_empty() {
            "python3".to_string()
        } else {
            exe.to_string_lossy().to_string()
        };
        let config = ide_run::RunConfig {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind.clone(),
            command,
            args,
            cwd: Some(ide_core::IpcPath(cwd)),
            env: env.into_iter().collect(),
            detected: false,
            is_test: false,
            debug_adapter: None,
            allow_parallel: false,
            extras: Default::default(),
        };
        let empty = std::collections::BTreeMap::new();
        let result = if mode == "wsl" {
            let linux = wsl::project_root(&target, project).map_err(|e| e.message)?;
            wsl::wsl_config(
                &config,
                &target,
                project,
                &linux,
                "wsl.exe",
                &empty,
                std::env::var("WSLENV").ok().as_deref(),
            )
        } else {
            docker::container_config(
                &config,
                &docker::ContainerRun {
                    target: &target,
                    root: project,
                    container_root: "/workspace",
                    docker: "docker",
                    endpoint_env: &empty,
                    file_env: &empty,
                    service_env: &empty,
                    service_ports: &[],
                    name: &docker::container_name(&self.id, &fresh_id()),
                    user: None,
                    debug: None,
                    xdebug: None,
                },
            )
        }
        .map_err(|e| e.message)?;
        Ok((
            result.command.into(),
            result.args,
            result.cwd.map(|p| p.0).unwrap_or_else(|| project.into()),
            result.env.into_iter().collect(),
        ))
    }
    /// Required fields of the form that are empty (visible ones only).
    pub fn check_required(&self) -> Result<(), String> {
        let Some(ty) = super::runtypes::by_id(&self.kind) else { return Ok(()) };
        for f in &ty.fields {
            if f.required && (f.visible)(&self.values) && self.values.get(f.key).is_none_or(|s| s.trim().is_empty()) {
                return Err(format!("{} is required", f.label));
            }
        }
        Ok(())
    }
    fn local(&self, project: &Path) -> Result<super::run::Launch, String> {
        use super::runtypes::*;
        if self.cwd.contains('$') || self.env.contains('$') {
            let (cwd, env) = (expand_macros(&self.cwd, project), expand_macros(&self.env, project));
            if cwd != self.cwd || env != self.env {
                return RunConfig { cwd, env, ..self.clone() }.local(project);
            }
        }
        if self.kind.is_empty() {
            return Ok(self.command(project));
        }
        let ty = by_id(&self.kind).ok_or("Unknown configuration type")?;
        for f in &ty.fields {
            if f.required && (f.visible)(&self.values) && self.values.get(f.key).is_none_or(|s| s.trim().is_empty()) {
                return Err(format!("{} is required", f.label));
            }
        }
        let line = (ty.command_line)(&self.values).ok_or("No executable command")?;
        if line.command.trim().is_empty() {
            return Err("Command is required".into());
        }
        if ty.id == "shell" && self.values.get("mode").is_some_and(|m| m == "text") {
            #[cfg(windows)]
            let (shell, opts) = ("cmd.exe", vec!["/D".into(), "/S".into(), "/C".into(), line.command]);
            #[cfg(not(windows))]
            let (shell, opts) = ("/bin/sh", vec!["-c".into(), line.command]);
            return Ok((shell.into(), opts, project.join(self.cwd.trim()), parse_env(&self.env)));
        }
        let exe = if ty.fields.iter().any(|f| f.control == Control::Interpreter)
            && interpreter_choice(&self.values).is_empty()
        {
            super::run::python_for(project)
        } else {
            PathBuf::from(line.command)
        };
        let mut env = parse_env(&self.env);
        for (key, value) in line.set_env {
            env.retain(|(k, _)| k != key);
            if let Some(v) = value {
                env.push((key.into(), v))
            }
        }
        let mut cwd = project.join(line.cwd.as_deref().unwrap_or(self.cwd.trim()));
        let mut args = line.args;
        if ty.id == "python" && self.values.get("mode").is_none_or(|v| v != "module") {
            let path = project.join(self.values.get("script").ok_or("Missing script")?.trim());
            if self.cwd.trim().is_empty() && path.file_name().is_some_and(|n| n == "odoo-bin") {
                cwd = path.parent().unwrap_or(project).into()
            }
            let pos = self.values.get("runnerArgs").map_or(0, |v| parse_args(v).len());
            if pos > 0 && args.first().is_some_and(|v| project.join(v) == path) {
                return Err("Script repeated in Runner arguments. Keep it in Script path and move its options to Arguments.".into());
            }
            *args.get_mut(pos).ok_or("Missing script argument")? = path.to_string_lossy().into_owned();
        }
        let mut exe = exe;
        match ty.id {
            "junit" => {
                let (cmd, a) = super::runtypes::junit_build_command(&cwd, &args)?;
                exe = PathBuf::from(cmd);
                args = a;
            }
            "xcode" if !cfg!(target_os = "macos") => return Err("Xcode App configurations run on macOS with Xcode".into()),
            "unreal" if exe.as_os_str() == "UnrealEditor.exe" => {
                if let Some(found) = super::runtypes::find_unreal_editor() {
                    exe = found;
                }
            }
            _ => {}
        }
        Ok((exe, args, cwd, env))
    }
    /// (interpreter, args, cwd, env) to start this configuration.
    pub fn command(&self, project: &Path) -> (PathBuf, Vec<String>, PathBuf, Vec<(String, String)>) {
        let python = if self.interpreter.trim().is_empty() {
            super::run::python_for(project)
        } else {
            PathBuf::from(self.interpreter.trim())
        };
        let script = if Path::new(&self.script).is_absolute() {
            PathBuf::from(&self.script)
        } else {
            project.join(&self.script)
        };
        let mut args = Vec::new();
        if self.module {
            args.push("-m".to_string());
            args.push(self.script.clone());
        } else {
            args.push(script.to_string_lossy().into_owned());
        }
        args.extend(split_args(&self.params));
        let cwd = if !self.cwd.trim().is_empty() {
            let c = PathBuf::from(self.cwd.trim());
            if c.is_absolute() { c } else { project.join(c) }
        } else if script.file_name().is_some_and(|n| n == "odoo-bin") {
            script.parent().unwrap_or(project).to_path_buf()
        } else {
            project.to_path_buf()
        };
        (python, args, cwd, parse_env(&self.env))
    }

    pub fn script_path(&self, project: &Path) -> PathBuf {
        if Path::new(&self.script).is_absolute() { PathBuf::from(&self.script) } else { project.join(&self.script) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_a_shell() {
        assert_eq!(
            split_args(r#"-c odoo.conf -u "my module" -d db"#),
            vec!["-c", "odoo.conf", "-u", "my module", "-d", "db"]
        );
        assert_eq!(split_args("  "), Vec::<String>::new());
        assert_eq!(split_args(r#"--name="" x"#), vec!["--name=", "x"]);
    }

    #[test]
    fn parses_env() {
        assert_eq!(parse_env("A=1; B = two ;bad"), vec![("A".into(), "1".into()), ("B".into(), "two".into())]);
    }

    #[test]
    fn round_trips() {
        let dir = std::env::temp_dir().join(format!("osiris-rc-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let c = RunConfig {
            name: "odoo".into(),
            script: "odoo-bin".into(),
            params: "-c odoo.conf".into(),
            module: false,
            ..Default::default()
        };
        save(&dir, std::slice::from_ref(&c)).unwrap();
        assert_eq!(load(Some(&dir)), vec![c.clone()]);
        let (_, args, cwd, _) = c.command(&dir);
        assert_eq!(args.last().unwrap(), "odoo.conf");
        assert_eq!(cwd, dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn odoo_python_matches_program() {
        let root = std::path::Path::new(r"C:\Dev\odoo17");
        let python = r"C:\Dev\odoo17\.venv\Scripts\python.exe";
        let script = r"C:\Dev\odoo17\odoo\odoo-bin";
        let options = "-c C:/Dev/odoo17/conf/hrm.conf";
        let mut c = RunConfig { kind: "python".into(), cwd: "C:/Dev/odoo17".into(), ..Default::default() };
        for (k, v) in [("script", script), ("command", python), ("args", options)] {
            c.values.insert(k.into(), v.into());
        }
        let (exe, args, cwd, _) = c.resolve(root).unwrap();
        assert_eq!(exe, std::path::Path::new(python));
        assert_eq!(args, [script, "-c", "C:/Dev/odoo17/conf/hrm.conf"]);
        assert_eq!(cwd, root);
        c.values.insert("runnerArgs".into(), format!("C:/Dev/odoo17/odoo/odoo-bin {options}"));
        assert!(c.resolve(root).unwrap_err().contains("Runner arguments"));
        c.values.insert("runnerArgs".into(), "-u".into());
        assert_eq!(c.resolve(root).unwrap().1[0], "-u");
    }

    #[test]
    fn legacy_python_preserves_launch() {
        let dir = std::env::temp_dir();
        for module in [false, true] {
            let mut c = RunConfig {
                name: "legacy".into(),
                script: if module { "pytest" } else { "src/odoo-bin" }.into(),
                params: r#"-c "my config.conf""#.into(),
                interpreter: "custom-python".into(),
                env: "TEST=yes".into(),
                module,
                ..Default::default()
            };
            let expected = c.command(&dir);
            c.upgrade();
            assert_eq!(c.resolve(&dir).unwrap(), expected);
        }
    }
    #[test]
    fn npm_requires_script_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("osiris-npm-{}", std::process::id()));
        let ty = super::super::runtypes::by_id("npm").unwrap();
        let mut c = RunConfig { name: "web".into(), kind: "npm".into(), values: (ty.defaults)(), ..Default::default() };
        assert!(c.resolve(&dir).is_err());
        c.values.insert("script".into(), "dev".into());
        c.values.insert("packageDir".into(), "frontend".into());
        save(&dir, &[c.clone()]).unwrap();
        let loaded = load(Some(&dir));
        assert_eq!(loaded, vec![c]);
        let (exe, args, cwd, _) = loaded[0].resolve(&dir).unwrap();
        assert_eq!(exe, PathBuf::from("npm"));
        assert_eq!(args, ["run", "dev"]);
        assert_eq!(cwd, dir.join("frontend"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

pub fn fresh_id() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "{}-{}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn plan(all: &[RunConfig], root: usize, project: &Path) -> Result<Vec<(String, super::run::Launch)>, String> {
    let mut state = vec![0; all.len()];
    let mut stack = vec![(root, false)];
    let mut jobs = vec![];
    while let Some((i, exit)) = stack.pop() {
        let c = all.get(i).ok_or("Missing configuration")?;
        if exit {
            state[i] = 2;
            continue;
        }
        match state[i] {
            2 => continue,
            1 => return Err(format!("Circular reference to {}", c.name)),
            _ => {}
        }
        state[i] = 1;
        stack.push((i, true));
        if c.kind == "compound" {
            if c.compound.is_empty() {
                return Err("Add at least one configuration".into());
            }
            for id in c.compound.iter().rev() {
                let j = all
                    .iter()
                    .position(|x| !id.is_empty() && x.id == *id)
                    .ok_or("Some configurations no longer exist")?;
                stack.push((j, false));
            }
        } else {
            jobs.push((c.name.clone(), c.resolve(project).map_err(|e| format!("{}: {e}", c.name))?));
        }
    }
    Ok(jobs)
}

#[test]
fn compound_order_validation_and_persistence() {
    let dir = std::env::temp_dir().join(fresh_id());
    let group = |id: &str, ids: &[&str]| RunConfig {
        id: id.into(),
        name: id.into(),
        kind: "compound".into(),
        compound: ids.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let leaf = |id: &str| RunConfig { id: id.into(), name: id.into(), script: "main.py".into(), ..Default::default() };
    let mut all = vec![group("root", &["nested", "a"]), group("nested", &["b", "a"]), leaf("a"), leaf("b")];
    all[2].name = "renamed".into();
    save(&dir, &all).unwrap();
    assert_eq!(load(Some(&dir)), all);
    assert_eq!(plan(&all, 0, &dir).unwrap().iter().map(|j| j.0.as_str()).collect::<Vec<_>>(), ["b", "renamed"]);
    for ids in [vec![], vec!["missing"], vec!["root"], vec!["nested"]] {
        all[1] = group("nested", &ids);
        assert!(plan(&all, 0, &dir).is_err());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn all_templates_persist_and_plan() {
    let dir = std::env::temp_dir().join(fresh_id());
    let mut configs = Vec::new();
    for t in super::runtypes::all() {
        let mut values = (t.defaults)();
        for f in &t.fields {
            if f.required && (f.visible)(&values) && values.get(f.key).is_none_or(String::is_empty) {
                values.insert(f.key.into(), "example".into());
            }
        }
        let mut c =
            RunConfig { id: t.id.into(), name: t.label.into(), kind: t.id.into(), values, ..Default::default() };
        c.folder = "Development".into();
        if t.id == "compound" {
            c.compound = vec!["program".into(), "python".into()]
        }
        configs.push(c);
    }
    assert_eq!(configs.len(), 46 + usize::from(cfg!(target_os = "macos")));
    save(&dir, &configs).unwrap();
    let loaded = load(Some(&dir));
    assert_eq!(loaded, configs);
    for (i, c) in loaded.iter().enumerate() {
        // Debug-only kinds and JUnit without a build module report why they cannot launch.
        // Xcode can only produce a local launch plan on macOS.
        if super::runtypes::debug_only(&c.kind) || c.kind == "junit"
            || (c.kind == "xcode" && !cfg!(target_os = "macos"))
        {
            let e = plan(&loaded, i, &dir).err().unwrap_or_else(|| panic!("{} planned", c.kind));
            assert!(!e.is_empty());
            continue;
        }
        let jobs = plan(&loaded, i, &dir).unwrap_or_else(|e| panic!("{}: {e}", c.kind));
        assert_eq!(jobs.len(), if c.kind == "compound" { 2 } else { 1 });
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn run_target_and_template() {
    let dir = std::env::temp_dir().join(fresh_id());
    std::fs::create_dir_all(&dir).unwrap();
    let mut c = RunConfig { name: "Python".into(), kind: "python".into(), id: "py".into(), ..Default::default() };
    c.values.insert("script".into(), "app.py".into());
    c.values.insert("$target".into(), "docker".into());
    assert!(c.resolve(&dir).is_err());
    c.values.insert("$destination".into(), "python:3.12".into());
    let (exe, args, _, _) = c.resolve(&dir).unwrap();
    assert_eq!(exe, PathBuf::from("docker"));
    assert!(args.iter().any(|a| a == "python:3.12"));
    c.values.insert("$target".into(), "wsl".into());
    c.values.insert("$destination".into(), "Ubuntu".into());
    if cfg!(windows) {
        assert_eq!(c.resolve(&dir).unwrap().0, PathBuf::from("wsl.exe"));
    } else {
        assert!(c.resolve(&dir).unwrap_err().contains("can't reach"));
    }
    write(&dir, &[c.clone()], "runTemplates.json").unwrap();
    assert_eq!(read(Some(&dir), "runTemplates.json"), vec![c]);
    assert!(load(Some(&dir)).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
#[test]
fn run_redirect_and_env() {
    use super::run::Runner;
    let dir = std::env::temp_dir().join(fresh_id());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.py"), "import os;print(input(),os.environ['A'],os.environ['B'])").unwrap();
    std::fs::write(dir.join("in"), "test").unwrap();
    std::fs::write(dir.join(".env"), "A=1\nB=2").unwrap();
    let mut c = RunConfig { name: "Python".into(), kind: "python".into(), env: "B=3".into(), ..Default::default() };
    for (k, v) in [("script", "app.py"), ("$envFiles", ".env"), ("$stdin", "in"), ("$output", "log")] {
        c.values.insert(k.into(), v.into());
    }
    let runner = Runner::new();
    runner.configured(
        "test".into(),
        vec![(c.name.clone(), c.launch(&dir).unwrap())],
        false,
        std::sync::Arc::new(|| {}),
        &[c],
        &dir,
    );
    for _ in 0..300 {
        if !runner.is_running() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert_eq!(std::fs::read_to_string(dir.join("log")).unwrap().trim(), "test 1 3");
    let _ = std::fs::remove_dir_all(dir);
}

/// Key under which the Project view stores "Mark Directory as" marks for `root`.
pub(crate) fn marks_key(root: &Path) -> String {
    format!("project.marks.{}", root.display().to_string().replace('%', "%25").replace('=', "%3D"))
}

/// Directories marked as (test) sources roots in the Project view.
pub fn source_roots(root: &Path) -> Vec<PathBuf> {
    crate::state::get(&marks_key(root))
        .and_then(|s| serde_json::from_str::<std::collections::BTreeMap<PathBuf, (String, String)>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(p, (kind, _))| kind.ends_with("Sources Root") && p.is_dir())
        .map(|(p, _)| p)
        .collect()
}

/// PyCharm's "Add content/source roots to PYTHONPATH": prepends them to the run's `PYTHONPATH`.
fn add_python_roots(values: &super::runtypes::Params, project: &Path, env: &mut Vec<(String, String)>) {
    let on = |k: &str| values.get(k).is_some_and(|v| v == "true");
    let mut roots = vec![];
    if on("$contentRoots") {
        roots.push(project.to_path_buf());
    }
    if on("$sourceRoots") {
        for p in source_roots(project) {
            if !roots.contains(&p) {
                roots.push(p);
            }
        }
    }
    if roots.is_empty() {
        return;
    }
    let at = env.iter().position(|(k, _)| k.eq_ignore_ascii_case("PYTHONPATH"));
    let old = at.map(|i| env[i].1.clone()).or_else(|| std::env::var("PYTHONPATH").ok()).unwrap_or_default();
    for p in std::env::split_paths(&old) {
        if !p.as_os_str().is_empty() && !roots.contains(&p) {
            roots.push(p);
        }
    }
    let Ok(joined) = std::env::join_paths(&roots) else { return };
    let value = joined.to_string_lossy().into_owned();
    match at {
        Some(i) => env[i].1 = value,
        None => env.push(("PYTHONPATH".into(), value)),
    }
}

#[test]
fn python_roots_prepend_to_pythonpath() {
    let dir = std::env::temp_dir().join(format!("osiris-roots-{}", fresh_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut v = super::runtypes::Params::new();
    let lib = dir.join("lib");
    let mut env = vec![("PYTHONPATH".to_string(), lib.to_string_lossy().into_owned())];
    add_python_roots(&v, &dir, &mut env);
    assert_eq!(std::env::split_paths(&env[0].1).collect::<Vec<_>>(), [lib.clone()]);
    v.insert("$contentRoots".into(), "true".into());
    add_python_roots(&v, &dir, &mut env);
    let expected = [dir.clone(), lib];
    assert_eq!(std::env::split_paths(&env[0].1).collect::<Vec<_>>(), expected);
    add_python_roots(&v, &dir, &mut env);
    assert_eq!(std::env::split_paths(&env[0].1).collect::<Vec<_>>(), expected, "no duplicates");
    std::fs::remove_dir_all(&dir).ok();
}
