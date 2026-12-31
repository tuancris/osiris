//! Query consoles: SQL files in `<data>\consoles\db\<data source>`, edited like any other file.
//! Ctrl+Enter runs the statement at the caret; results show in Database Output.

use super::engine::consoles_dir;
use super::sqltext::safe_name;
use crate::win::app::App;
use ide_db::DataSource;
use std::path::PathBuf;

/// Opens the console of a data source, creating it on first use.
pub fn open(a: &mut App, source: &DataSource) {
    let dir = consoles_dir().join(safe_name(&source.id));
    let path = files(source).into_iter().next().unwrap_or_else(|| dir.join(format!("{}.sql", name(source))));
    show(a, source, path);
}

/// The tab shows the file name: a console is called after its data source.
fn name(source: &DataSource) -> String {
    safe_name(if source.name.trim().is_empty() { "console" } else { source.name.trim() })
}
/// The consoles of a data source, by name.
pub fn files(source: &DataSource) -> Vec<PathBuf> {
    let dir = consoles_dir().join(safe_name(&source.id));
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "sql")).collect();
    v.sort_by_key(|p| (p.as_os_str().len(), p.clone()));
    v
}
/// New Query Console: one more next to those there are.
pub fn create(a: &mut App, source: &DataSource) {
    let (dir, name) = (consoles_dir().join(safe_name(&source.id)), name(source));
    let path = std::iter::once(dir.join(format!("{name}.sql"))).chain((1..).map(|i| dir.join(format!("{name}_{i}.sql")))).find(|p| !p.exists());
    if let Some(p) = path {
        show(a, source, p)
    }
}
fn show(a: &mut App, source: &DataSource, path: PathBuf) {
    let dir = path.parent().map(PathBuf::from).unwrap_or_default();
    let ready = path.is_file() || std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, "")).is_ok();
    if ready {
        if ide_db::split_target(&source.id).1.is_some() {
            super::sqlbar::attach(&path, &source.id);
        }
        a.open_file(&path);
    } else {
        a.notice("Cannot open the query console", path.to_string_lossy(), 2, vec![]);
    }
}
