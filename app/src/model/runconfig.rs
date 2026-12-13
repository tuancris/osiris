//! Run/Debug configurations, stored per project in
//! `.osiris/runConfigurations.json` (a JSON array, hand-editable).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunConfig {
    pub name: String,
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
}

fn file(project: &Path) -> PathBuf {
    project.join(".osiris").join("runConfigurations.json")
}

pub fn load(project: Option<&Path>) -> Vec<RunConfig> {
    let Some(project) = project else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(file(project)) else { return Vec::new() };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(&text) else { return Vec::new() };
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    items
        .iter()
        .map(|v| RunConfig {
            name: s(v, "name"),
            script: s(v, "script"),
            params: s(v, "params"),
            cwd: s(v, "cwd"),
            interpreter: s(v, "interpreter"),
            env: s(v, "env"),
            module: v.get("module").and_then(|x| x.as_bool()).unwrap_or(false),
        })
        .filter(|c| !c.name.is_empty())
        .collect()
}

pub fn save(project: &Path, configs: &[RunConfig]) -> std::io::Result<()> {
    let arr: Vec<serde_json::Value> = configs
        .iter()
        .map(|c| {
            serde_json::json!({
                "name": c.name, "script": c.script, "params": c.params, "cwd": c.cwd,
                "interpreter": c.interpreter, "env": c.env, "module": c.module,
            })
        })
        .collect();
    let p = file(project);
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
    s.split([';', '\n']).filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|(k, _)| !k.is_empty()).collect()
}

impl RunConfig {
    /// (interpreter, args, cwd, env) to start this configuration.
    pub fn command(&self, project: &Path) -> (PathBuf, Vec<String>, PathBuf, Vec<(String, String)>) {
        let python = if self.interpreter.trim().is_empty() { super::run::python_for(project) } else { PathBuf::from(self.interpreter.trim()) };
        let script = if Path::new(&self.script).is_absolute() { PathBuf::from(&self.script) } else { project.join(&self.script) };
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
        assert_eq!(split_args(r#"-c odoo.conf -u "my module" -d db"#), vec!["-c", "odoo.conf", "-u", "my module", "-d", "db"]);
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
        let c = RunConfig { name: "odoo".into(), script: "odoo-bin".into(), params: "-c odoo.conf".into(), module: false, ..Default::default() };
        save(&dir, std::slice::from_ref(&c)).unwrap();
        assert_eq!(load(Some(&dir)), vec![c.clone()]);
        let (_, args, cwd, _) = c.command(&dir);
        assert_eq!(args.last().unwrap(), "odoo.conf");
        assert_eq!(cwd, dir);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
