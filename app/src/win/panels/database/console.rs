//! Query consoles: SQL files in `<data>\consoles\db\<data source>`, edited like any other file.
//! Ctrl+Enter runs the statement at the caret; results show in Database Output.

use super::engine::{consoles_dir, engine};
use super::sqltext::{safe_name, statements_to_run};
use crate::win::app::App;
use ide_db::DataSource;
use std::path::PathBuf;

/// Opens the console of a data source, creating it on first use.
pub fn open(a: &mut App, source: &DataSource) {
    let dir = consoles_dir().join(safe_name(&source.id));
    // The tab shows the file name: call the console after its data source.
    let name = safe_name(if source.name.trim().is_empty() { "console" } else { source.name.trim() });
    let old = std::fs::read_dir(&dir).ok().and_then(|d| d.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "sql")));
    let path = old.unwrap_or_else(|| dir.join(format!("{name}.sql")));
    let ready = path.is_file() || std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, "")).is_ok();
    if ready {
        a.open_file(&path);
    } else {
        a.notice("Cannot open the query console", path.to_string_lossy(), 2, vec![]);
    }
}

/// The active editor's data source, file and the statements Ctrl+Enter runs, when it is a console.
pub fn to_run(a: &App) -> Option<(DataSource, PathBuf, Vec<String>)> {
    let d = a.doc().filter(|d| d.page.is_none())?;
    let path = d.doc.path.clone()?;
    let folder = path.strip_prefix(consoles_dir()).ok()?.components().next()?.as_os_str().to_string_lossy().into_owned();
    let sources = engine(a.notify()).db(a.project.as_deref()).sources().unwrap_or_default();
    let source = sources.into_iter().find(|s| safe_name(&s.id) == folder)?;
    let text = d.doc.rope.to_string();
    let selection = d.doc.has_selection().then(|| d.doc.selection());
    let statements = statements_to_run(&text, d.doc.caret, selection, source.driver);
    Some((source, path, statements))
}
