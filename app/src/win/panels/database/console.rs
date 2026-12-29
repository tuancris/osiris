//! Query consoles: SQL files in `<data>\consoles\db\<data source>`, edited like any other file.
//! Ctrl+Enter runs the statement at the caret; results show in Database Output.

use super::engine::consoles_dir;
use super::sqltext::safe_name;
use crate::win::app::App;
use ide_db::DataSource;

/// Opens the console of a data source, creating it on first use.
pub fn open(a: &mut App, source: &DataSource) {
    let dir = consoles_dir().join(safe_name(&source.id));
    // The tab shows the file name: call the console after its data source.
    let name = safe_name(if source.name.trim().is_empty() { "console" } else { source.name.trim() });
    let old = std::fs::read_dir(&dir).ok().and_then(|d| d.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "sql")));
    let path = old.unwrap_or_else(|| dir.join(format!("{name}.sql")));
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
