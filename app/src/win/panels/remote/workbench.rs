use super::*;
use crate::model::nav::search;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
pub(super) const TASKS: &[(Tool, &[&str])] = &[
    (Maven, &["validate", "compile", "test", "package", "verify", "install", "dependency:tree"]),
    (Gradle, &["tasks", "assemble", "build", "check", "test", "dependencies"]),
    (Sbt, &["projects", "compile", "test", "package", "dependencyTree"]),
    (Flutter, &["devices", "analyze", "test", "pub deps", "doctor", "build apk"]),
];
pub(super) fn plan(t: Tool, root: &Path, q: &str, b: &str) -> Result<Job, String> {
    if t == HttpClient {
        if !q.starts_with("http://") && !q.starts_with("https://") {
            return Err("Enter an HTTP or HTTPS URL".into());
        }
        let mut args = vec![
            "-q",
            "--globoff",
            "--silent",
            "--show-error",
            "--include",
            "--max-time",
            "30",
            "--max-filesize",
            "2097152",
        ];
        if !b.is_empty() {
            serde_json::from_str::<serde_json::Value>(b).map_err(|e| e.to_string())?;
            args.extend(["-H", "Content-Type: application/json", "--data-raw", b]);
        }
        args.extend(["--url", q]);
        return Ok(((if cfg!(windows) { "curl.exe" } else { "/usr/bin/curl" }).into(), args.into_iter().map(str::to_owned).collect()));
    }
    let has = |f: &str| root.join(f).is_file();
    let (t, q) = if t == Dependencies {
        if has("pom.xml") {
            (Maven, "dependency:tree")
        } else if has("build.gradle") || has("build.gradle.kts") {
            (Gradle, "dependencies")
        } else if has("build.sbt") {
            (Sbt, "dependencyTree")
        } else if has("pubspec.yaml") {
            (Flutter, "pub deps")
        } else if has("Cargo.toml") {
            return Ok(("cargo".into(), vec!["tree".into(), "--offline".into()]));
        } else if has("package.json") {
            return Ok(("npm.cmd".into(), vec!["ls".into(), "--all".into()]));
        } else {
            return Ok((python_for(root), vec!["-m".into(), "pip".into(), "list".into()]));
        }
    } else {
        (t, q)
    };
    let (wrapper, exe) = match t {
        Maven => ("mvnw.cmd", "mvn.cmd"),
        Gradle => ("gradlew.bat", "gradle.bat"),
        Sbt => ("", "sbt.bat"),
        Flutter => ("", "flutter.bat"),
        _ => return Err("Unknown project tool".into()),
    };
    let tasks = TASKS.iter().find(|x| x.0 == t).unwrap().1;
    let task = if q.is_empty() { tasks[0] } else { q };
    if !task.bytes().all(|x| x.is_ascii_alphanumeric() || b" _-:./".contains(&x))
        || task.split_whitespace().any(|s| s.starts_with('-'))
    {
        return Err("Enter task names without command-line options".into());
    }
    Ok((
        if !wrapper.is_empty() && has(wrapper) { root.join(wrapper) } else { exe.into() },
        task.split_whitespace().map(str::to_owned).collect(),
    ))
}

pub(super) fn detail(t: Tool, key: &str, index: u32) -> Option<Job> {
    // `docker ps` lists linked containers as "name,other/alias": use the container's own name.
    let key = if t == Services { key.split(',').next().unwrap_or_default().trim() } else { key };
    if key.is_empty()
        || key.starts_with('-')
        || !key
            .bytes()
            .all(|v| if t == Services { v.is_ascii_alphanumeric() || b"._-".contains(&v) } else { v.is_ascii_digit() })
    {
        return None;
    }
    let args = match (t, index) {
        (Services, 0) => vec!["logs", "--tail", "200", key],
        (Services, 1) => vec!["stats", "--no-stream", key],
        (Services, 2) => vec!["top", key],
        (Services, 3) => vec!["start",key],
        (Services, 4) => vec!["stop",key],
        (Services, 5) => vec!["restart",key],
        (PullRequests, 0) => vec!["pr", "view", key, "--comments"],
        (PullRequests, 1) => vec!["pr", "diff", key],
        (PullRequests, 2) => vec!["pr", "checks", key],
        (GitHubIssues, 0) => vec!["issue", "view", key, "--comments"],
        (GitHubActions, 0) => vec!["run", "view", key],
        (GitHubActions, 1) => vec!["run", "view", key, "--log"],
        _ => return None,
    };
    Some((if t == Services { "docker" } else { "gh" }.into(), args.into_iter().map(str::to_owned).collect()))
}
#[test]
fn details() {
    assert!(detail(Services, "--help", 0).is_none());
    assert_eq!(detail(Services,"db-test",5).unwrap().1,["restart","db-test"]);
    assert!(detail(PullRequests, "foo", 1).is_none());
    assert_eq!(detail(GitHubActions, "42", 1).unwrap().1, ["run", "view", "42", "--log"]);
    assert_eq!(detail(Services, "web-2", 1).unwrap().1, ["stats", "--no-stream", "web-2"]);
}
type Rows = Vec<Vec<String>>;
pub(super) struct Scan {
    pub rx: mpsc::Receiver<Result<Rows, String>>,
    stop: Arc<AtomicBool>,
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed)
    }
}
impl Scan {
    pub fn start(t: Tool, root: PathBuf, file: Option<PathBuf>, q: String, notify: crate::model::run::Notify) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        std::thread::spawn(move || {
            let rows = if t == Notebook { notebook(&root, file, &q) } else { endpoints(&root, &q, &cancel) };
            if tx.send(rows).is_ok() {
                notify()
            }
        });
        Self { rx, stop }
    }
}
fn notebook(root: &Path, file: Option<PathBuf>, q: &str) -> Result<Rows, String> {
    let p = if q.is_empty() { file.ok_or("Select a saved notebook")? } else { root.join(q) };
    if p.extension().is_none_or(|s| s != "ipynb") || p.metadata().map_err(|e| e.to_string())?.len() > 16 * 1024 * 1024 {
        return Err("Choose an .ipynb file up to 16 MiB".into());
    }
    let doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let cells = doc["cells"].as_array().ok_or("Missing notebook cells")?;
    Ok(cells
        .iter()
        .take(5000)
        .enumerate()
        .map(|(i, c)| {
            let src = &c["source"];
            let text = if let Some(lines) = src.as_array() {
                lines.iter().filter_map(|v| v.as_str()).collect::<String>()
            } else {
                src.as_str().unwrap_or("").to_owned()
            };
            vec![
                (i + 1).to_string(),
                c["cell_type"].as_str().unwrap_or("?").to_owned(),
                text,
                c["outputs"].as_array().map_or(0, Vec::len).to_string(),
            ]
        })
        .collect())
}
fn endpoints(root: &Path, q: &str, stop: &AtomicBool) -> Result<Rows, String> {
    let re=regex::Regex::new(r#"(?i)^\s*(?:@(?:\w+\.)*|(?:app|router|server)\.)(route|get|post|put|delete|patch|requestmapping|getmapping|postmapping|putmapping|deletemapping|patchmapping)\s*\(\s*(?:(?:value|path)\s*=\s*)?\[?['"]([^'"]+)['"]"#).unwrap();
    let rows = parking_lot::Mutex::new(Rows::new());
    let query = q.to_lowercase();
    search::walk(root, root, stop, &|p, rel| {
        if !matches!(p.extension().and_then(|x| x.to_str()), Some("py" | "java" | "kt" | "ts" | "js")) {
            return;
        }
        let Some(text) = search::read_text(p) else { return };
        for (i, line) in text.lines().enumerate() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Some(m) = re.captures(line) else { continue };
            let method = m[1].to_uppercase();
            let method = match method.trim_end_matches("MAPPING") {
                "REQUEST" | "ROUTE" => "ANY",
                v => v,
            };
            if !query.is_empty() && !format!("{method} {} {rel}", &m[2]).to_lowercase().contains(&query) {
                continue;
            }
            let mut data = rows.lock();
            if data.len() >= 5000 {
                stop.store(true, Ordering::Relaxed);
                break;
            }
            data.push(vec![method.into(), m[2].into(), rel.into(), (i + 1).to_string()]);
        }
    });
    let mut data = rows.into_inner();
    // By file, then numerically by line (as text "10" sorted before "2").
    data.sort_unstable_by(|a, b| (&a[2], a[3].parse::<usize>().unwrap_or(0), &a[1]).cmp(&(&b[2], b[3].parse::<usize>().unwrap_or(0), &b[1])));
    Ok(data)
}
#[test]
fn project_actions() {
    let root = std::env::temp_dir().join(format!("osiris-tools-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let write = |name: &str, s: &str| std::fs::write(root.join(name), s).unwrap();
    write("pom.xml", "");
    write("mvnw.cmd", "");
    assert_eq!(plan(Dependencies, &root, "", "").unwrap(), (root.join("mvnw.cmd"), vec!["dependency:tree".into()]));
    assert!(plan(Gradle, &root, "build & exit", "").is_err());
    assert!(plan(HttpClient, &root, "file:///a", "").is_err());
    assert!(plan(HttpClient, &root, "http://localhost", "@x").is_err());
    write("demo.py", "# @app.get('/ignore')\n@http.route(['/odoo'])\n@app.post('/api')");
    write("App.java", "@GetMapping(path = \"/api\")");
    let rows = endpoints(&root, "api", &AtomicBool::new(false)).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][0], "GET");
    assert_eq!(endpoints(&root, "odoo", &AtomicBool::new(false)).unwrap()[0][3], "2");
    write("n.ipynb", r#"{"cells":[{"cell_type":"code","source":["x=1\n","x"],"outputs":[{}]}]}"#);
    assert_eq!(notebook(&root, None, "n.ipynb").unwrap()[0], ["1", "code", "x=1\nx", "1"]);
    std::fs::remove_dir_all(root).unwrap();
}
