//! Data sources of a JetBrains IDE: the project's `.idea/dataSources.xml`, with the user names of
//! `dataSources.local.xml`. JetBrains keeps the passwords in its own credential store.

use super::vendors;
use ide_db::{DataSource, DbDriver as D};
use std::collections::HashMap;
use std::path::Path;

/// The state key of the sources the user does not want in a project.
fn ignored_key(root: &Path) -> String {
    format!("db.idea.ignored:{}", root.display())
}
pub fn ignore(root: &Path, sources: &[DataSource]) {
    let key = ignored_key(root);
    let old = crate::state::get(&key).unwrap_or_default();
    let mut ids: Vec<&str> = old.split('\t').filter(|s| !s.is_empty()).collect();
    ids.extend(sources.iter().map(|s| s.id.as_str()).filter(|i| !old.split('\t').any(|o| o == *i)));
    crate::state::set(&key, &ids.join("\t"));
}
pub fn ignored(root: &Path, s: &DataSource) -> bool {
    crate::state::get(&ignored_key(root)).is_some_and(|v| v.split('\t').any(|i| i == s.id))
}

/// What the project's file lists and `known` does not have.
pub fn found(root: &Path, known: &[DataSource]) -> Vec<DataSource> {
    let dir = root.join(".idea");
    let Ok(xml) = std::fs::read_to_string(dir.join("dataSources.xml")) else { return vec![] };
    let local = std::fs::read_to_string(dir.join("dataSources.local.xml")).unwrap_or_default();
    let mut v = parse(&xml, &local, root);
    v.retain(|s| !known.iter().any(|k| k.id == s.id));
    v
}

fn elements<'a>(doc: &'a roxmltree::Document<'a>, components: &[&str]) -> Vec<roxmltree::Node<'a, 'a>> {
    doc.descendants()
        .filter(|n| n.has_tag_name("component") && n.attribute("name").is_some_and(|c| components.contains(&c)))
        .flat_map(|n| n.children().filter(|c| c.has_tag_name("data-source")))
        .collect()
}
fn child(n: roxmltree::Node, tag: &str) -> String {
    n.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text()).unwrap_or_default().trim().to_owned()
}
fn user(n: roxmltree::Node) -> String {
    let name = child(n, "user-name");
    if !name.is_empty() {
        return name;
    }
    let property = n.children().find(|c| c.has_tag_name("properties")).and_then(|p| p.children().find(|c| c.attribute("name") == Some("user")));
    property.and_then(|p| p.attribute("value")).unwrap_or_default().trim().to_owned()
}
fn uuid(n: roxmltree::Node) -> String {
    n.attribute("uuid").unwrap_or_default().trim().to_lowercase()
}

/// `$PROJECT_DIR$` and `$USER_HOME$`; `None` with a macro only the IDE knows.
fn expand(path: &str, root: &Path) -> Option<String> {
    let mut p = path.replace("$PROJECT_DIR$", &root.to_string_lossy());
    if let Some(home) = std::env::home_dir() {
        p = p.replace("$USER_HOME$", &home.to_string_lossy())
    }
    let unknown = p.split('$').skip(1).step_by(2).any(|m| !m.is_empty() && m.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '-'));
    (!(unknown && p.matches('$').count() > 1)).then_some(p)
}
fn sqlite(path: &str, working: &str, root: &Path) -> Option<DataSource> {
    let mut file = path.to_owned();
    let mut read_only = false;
    if let Some(uri) = file.strip_prefix("file:") {
        let (p, query) = uri.split_once('?').unwrap_or((uri, ""));
        read_only = query.split('&').any(|q| q == "mode=ro");
        if query.split('&').any(|q| !q.is_empty() && !["mode=ro", "mode=rw", "mode=rwc"].contains(&q)) {
            return None;
        }
        file = p.trim_start_matches("//localhost").to_owned();
        file = file.strip_prefix("//").filter(|f| f.starts_with('/')).map(str::to_owned).unwrap_or(file);
    }
    file = expand(&file, root)?;
    // `/C:/data/app.db`
    if file.starts_with('/') && file.as_bytes().get(2) == Some(&b':') {
        file.remove(0);
    }
    if file.is_empty() || file == ":memory:" {
        return None;
    }
    let mut p = std::path::PathBuf::from(&file);
    if !p.is_absolute() && !file.starts_with('/') {
        let dir = expand(working, root).filter(|w| !w.is_empty())?;
        p = Path::new(&dir).join(p);
    }
    let mut s = vendors::file(p);
    s.read_only = read_only;
    Some(s)
}

fn parse(xml: &str, local: &str, root: &Path) -> Vec<DataSource> {
    let mut users = HashMap::new();
    if let Ok(doc) = roxmltree::Document::parse(local.trim_start_matches('\u{feff}')) {
        for n in elements(&doc, &["dataSourceStorageLocal"]) {
            let u = user(n);
            if !u.is_empty() {
                users.insert(uuid(n), u);
            }
        }
    }
    let Ok(doc) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) else { return vec![] };
    let mut out = Vec::new();
    for n in elements(&doc, &["dataSourceStorage", "DataSourceManagerImpl"]) {
        let (name, id, url) = (n.attribute("name").unwrap_or_default().trim(), uuid(n), child(n, "jdbc-url"));
        if name.is_empty() || id.is_empty() || url.is_empty() {
            continue;
        }
        let bare = url.strip_prefix("jdbc:").unwrap_or(&url);
        let s = match bare.strip_prefix("sqlite:") {
            Some(path) => sqlite(path, &child(n, "working-dir"), root),
            None => vendors::parse(&url).map(|p| p.0).or_else(|| Some(DataSource { driver: D::Jdbc, url: url.clone(), url_only: true, ..Default::default() })),
        };
        let Some(mut s) = s else { continue };
        s.name = name.to_owned();
        let user = users.get(&id).cloned().unwrap_or_else(|| user(n));
        if !user.is_empty() {
            s.user = user
        }
        s.comment = child(n, "remarks");
        s.id = format!("jetbrains-{id}");
        out.push(s);
    }
    out
}

#[test]
fn reads_a_projects_data_sources() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
    <data-source source="LOCAL" name="shop@localhost" uuid="AB-1">
      <driver-ref>postgresql</driver-ref>
      <remarks>The shop</remarks>
      <jdbc-url>jdbc:postgresql://localhost:5433/shop?sslmode=require</jdbc-url>
      <working-dir>$ProjectFileDir$</working-dir>
    </data-source>
    <data-source source="LOCAL" name="files" uuid="AB-2">
      <jdbc-url>jdbc:sqlite:$PROJECT_DIR$/data/app.db</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="odd" uuid="AB-3">
      <jdbc-url>jdbc:somedb://host/x</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="unknown folder" uuid="AB-4">
      <jdbc-url>jdbc:sqlite:$MODULE_DIR$/app.db</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="no url" uuid="AB-5"/>
  </component>
</project>"#;
    let local = r#"<project><component name="dataSourceStorageLocal"><data-source name="shop@localhost" uuid="ab-1"><user-name>dev</user-name></data-source></component></project>"#;
    let root = std::env::temp_dir().join("p");
    let v = parse(xml, local, &root);
    assert_eq!(v.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["shop@localhost", "files", "odd"]);
    assert_eq!((v[0].driver, v[0].host.as_str(), v[0].port, v[0].database.as_str(), v[0].user.as_str(), v[0].comment.as_str()), (D::Postgres, "localhost", Some(5433), "shop", "dev", "The shop"));
    assert_eq!(v[0].id, "jetbrains-ab-1");
    assert_eq!((v[1].driver, v[1].file.as_ref().map(|f| f.0.clone())), (D::Sqlite, Some(root.join("data/app.db"))));
    assert_eq!((v[2].driver, v[2].url.as_str()), (D::Jdbc, "jdbc:somedb://host/x"));
    assert!(parse("<broken", "", &root).is_empty());
}
