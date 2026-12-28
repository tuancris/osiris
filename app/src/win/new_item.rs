//! Alt+Insert: the New popup and the small dialogs behind its rows ("New Python file" with a name
//! and a kind), filled from OpenIDEA's file templates and the user's own.

use super::app::{App, Focus, Hit};
use super::file_ops::{elided, name_error};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::ui::TextField;
use crate::icons::{self, Icon};
use std::any::Any;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// One choice of a template's kind list: label, extension, body (`$END$` is the caret).
type Kind = (&'static str, &'static str, &'static str);

pub struct Template {
    pub cmd: &'static str,
    pub label: &'static str,
    /// The dialog's title after "New ".
    title: &'static str,
    /// Its icon is the one of this file name.
    sample: &'static str,
    /// Project types it belongs to; empty: every project.
    types: &'static [&'static str],
    /// Created at once under this name.
    fixed: Option<&'static str>,
    kinds: &'static [Kind],
}

const NOTEBOOK: &str = "{\n \"cells\": [],\n \"metadata\": {\n  \"kernelspec\": {\n   \"display_name\": \"Python 3\",\n   \"language\": \"python\",\n   \"name\": \"python3\"\n  },\n  \"language_info\": {\n   \"name\": \"python\"\n  }\n },\n \"nbformat\": 4,\n \"nbformat_minor\": 5\n}\n";

const fn t(cmd: &'static str, label: &'static str, title: &'static str, sample: &'static str, types: &'static [&'static str], kinds: &'static [Kind]) -> Template {
    Template { cmd, label, title, sample, types, fixed: None, kinds }
}
const fn fixed(cmd: &'static str, label: &'static str, name: &'static str, body: &'static [Kind]) -> Template {
    Template { cmd, label, title: label, sample: name, types: &[], fixed: Some(name), kinds: body }
}

pub const TEMPLATES: &[Template] = &[
    t("new.python", "Python File", "Python file", "a.py", &["python"], &[
        ("Python file", "py", "$END$"),
        ("Python unit test", "py", "import unittest\n\n\nclass MyTestCase(unittest.TestCase):\n    def test_something(self):\n        self.assertEqual(True, False)  # add assertion here$END$\n\n\nif __name__ == '__main__':\n    unittest.main()\n"),
        ("Python stub", "pyi", "$END$"),
        ("Class", "py", "class $CLASS$:\n    def __init__(self):\n        $END$\n"),
        ("Test (pytest)", "py", "def $TEST$():\n    $END$\n"),
        ("Script", "py", "def main():\n    $END$\n\n\nif __name__ == \"__main__\":\n    main()\n"),
    ]),
    t("new.jupyter", "Jupyter Notebook", "Jupyter Notebook", "a.ipynb", &["python"], &[("Notebook", "ipynb", NOTEBOOK)]),
    t("new.rust", "Rust File", "Rust File", "a.rs", &["cargo"], &[
        ("Module", "rs", "$END$\n"),
        ("Struct", "rs", "pub struct $CLASS$ {\n    $END$\n}\n"),
        ("Test module", "rs", "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn it_works() {\n        $END$\n    }\n}\n"),
    ]),
    t("new.go", "Go File", "Go File", "a.go", &["go"], &[
        ("Empty file", "go", "package $PACKAGE$\n\n$END$\n"),
        ("Test file", "go", "package $PACKAGE$\n\nimport \"testing\"\n\nfunc Test$CLASS$(t *testing.T) {\n\t$END$\n}\n"),
        ("Main", "go", "package main\n\nfunc main() {\n\t$END$\n}\n"),
    ]),
    t("new.typescript", "TypeScript File", "TypeScript File", "a.ts", &[], &[
        ("File", "ts", "$END$\n"),
        ("Class", "ts", "export class $CLASS$ {\n  $END$\n}\n"),
        ("Test", "ts", "import { describe, expect, it } from \"vitest\";\n\ndescribe(\"$NAME$\", () => {\n  it(\"works\", () => {\n    $END$\n  });\n});\n"),
    ]),
    t("new.tsx", "React Component", "React Component", "a.tsx", &[], &[
        ("Function component", "tsx", "export interface $CLASS$Props {}\n\nexport function $CLASS$(props: $CLASS$Props) {\n  return <div>$END$</div>;\n}\n"),
        ("Component with CSS module", "tsx", "import styles from \"./$NAME$.module.css\";\n\nexport function $CLASS$() {\n  return <div className={styles.root}>$END$</div>;\n}\n"),
    ]),
    t("new.vue", "Vue Component", "Vue Component", "a.vue", &["node"], &[
        ("Composition API", "vue", "<script setup lang=\"ts\">\n$END$\n</script>\n\n<template>\n  <div></div>\n</template>\n\n<style scoped>\n\n</style>\n"),
        ("Options API", "vue", "<script lang=\"ts\">\nimport { defineComponent } from \"vue\";\n\nexport default defineComponent({\n  name: \"$NAME$\",\n});\n</script>\n\n<template>\n  <div>$END$</div>\n</template>\n\n<style scoped>\n\n</style>\n"),
    ]),
    t("new.javascript", "JavaScript File", "JavaScript File", "a.js", &[], &[("File", "js", "$END$\n")]),
    t("new.html", "HTML File", "HTML File", "a.html", &[], &[
        ("HTML 5 file", "html", "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"UTF-8\">\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n  <title>$NAME$</title>\n</head>\n<body>\n$END$\n</body>\n</html>\n"),
        ("Fragment", "html", "$END$\n"),
    ]),
    t("new.xml", "XML File", "XML File", "a.xml", &[], &[("XML file", "xml", "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n$END$\n")]),
    t("new.markdown", "Markdown File", "Markdown File", "a.md", &[], &[("Markdown file", "md", "# $NAME$\n\n$END$\n")]),
    t("new.stylesheet", "Stylesheet", "Stylesheet", "a.css", &[], &[
        ("CSS File", "css", "$END$\n"),
        ("SCSS File", "scss", "$END$\n"),
        ("Sass File", "sass", "$END$\n"),
        ("Less File", "less", "$END$\n"),
    ]),
    t("new.json", "JSON File", "JSON File", "a.json", &[], &[("JSON file", "json", "{\n  $END$\n}\n")]),
    t("new.yaml", "YAML File", "YAML File", "a.yaml", &[], &[("YAML file", "yaml", "$END$\n")]),
    t("new.toml", "TOML File", "TOML File", "a.toml", &[], &[("TOML file", "toml", "$END$\n")]),
    t("new.shell", "Shell Script", "Shell Script", "a.sh", &[], &[
        ("Bash script", "sh", "#!/usr/bin/env bash\nset -euo pipefail\n\n$END$\n"),
        ("POSIX sh script", "sh", "#!/bin/sh\n\n$END$\n"),
        ("Zsh script", "zsh", "#!/usr/bin/env zsh\n\n$END$\n"),
    ]),
    fixed("new.dockerfile", "Dockerfile", "Dockerfile", &[("Dockerfile", "", "FROM $END$\n")]),
    fixed("new.editorconfig", "EditorConfig File", ".editorconfig", &[("Default", "", "root = true\n\n[*]\ncharset = utf-8\nend_of_line = lf\nindent_style = space\nindent_size = 4\ninsert_final_newline = true\ntrim_trailing_whitespace = true\n$END$")]),
    fixed("new.gitignore", ".gitignore File", ".gitignore", &[(".gitignore file", "", "$END$\n")]),
    t("new.http", "HTTP Request", "HTTP Request", "a.http", &[], &[("HTTP Request", "http", "### $NAME$\nGET $END$\n")]),
];

/// What the folder's project is written in: the nearest folder with a build file decides.
fn project_types(root: &Path, dir: &Path) -> Vec<&'static str> {
    for d in dir.ancestors().take_while(|d| d.starts_with(root)) {
        let has = |n: &str| d.join(n).exists();
        let mut v = vec![];
        if ["pyproject.toml", "setup.py", "requirements.txt", "Pipfile", "manage.py", "__manifest__.py", "odoo-bin", "tox.ini", "__init__.py", ".venv", "venv"].iter().any(|n| has(n)) { v.push("python") }
        if has("Cargo.toml") { v.push("cargo") }
        if has("go.mod") { v.push("go") }
        if has("package.json") { v.push("node") }
        if !v.is_empty() { return v }
        // No build file up to the project: any Python file says enough.
        if d == root && std::fs::read_dir(d).is_ok_and(|r| r.flatten().any(|e| {
            let p = e.path();
            p.extension().is_some_and(|e| e == "py") || p.join("__init__.py").is_file() || p.join("__manifest__.py").is_file()
        })) { return vec!["python"] }
    }
    vec![]
}

fn templates_dir() -> PathBuf {
    super::settings::form::config_dir().join("fileTemplates")
}

fn pascal(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect()
}

/// Fills a template in: the text and the caret's char position (`$END$`).
pub fn render(body: &str, path: &Path, project: &str) -> (String, usize) {
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let now = jiff::Zoned::now();
    let test = if name.starts_with("test_") { name.clone() } else { format!("test_{name}") };
    let package = path.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_lowercase().replace(|c: char| !c.is_alphanumeric(), "")).filter(|s| !s.is_empty()).unwrap_or_else(|| "main".into());
    let user = std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default();
    let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut out = body.to_owned();
    for (k, v) in [("NAME", &name), ("CLASS", &pascal(&name)), ("TEST", &test), ("PACKAGE", &package), ("FILE_NAME", &file), ("USER", &user), ("PROJECT_NAME", &project.to_owned()),
        ("DATE", &now.strftime("%Y-%m-%d").to_string()), ("TIME", &now.strftime("%H:%M").to_string()), ("YEAR", &now.strftime("%Y").to_string())] {
        out = out.replace(&format!("${k}$"), v).replace(&format!("${{{k}}}"), v);
    }
    let out = out.replace("${END}", "$END$");
    match out.find("$END$") {
        Some(i) => (out.replace("$END$", ""), out[..i].chars().count()),
        None => { let n = out.chars().count(); (out, n) }
    }
}

const PACKAGE: Icon = icons::PACKAGE;

/// The rows of the New popup and of New › in menus.
pub fn new_items(app: &App, dir: &Path) -> Vec<MenuItem> {
    let root = app.project.clone().unwrap_or_default();
    let types = project_types(&root, dir);
    let item = |l: &str, c: &'static str, i: Icon| MenuItem::new(l, Action::PathCmd(c, dir.into())).icon(i);
    let mut v = vec![item("File", "new.file", icons::FT_TEXT), item("Directory", "new.dir", icons::FOLDER)];
    if types.contains(&"python") || types.is_empty() { v.push(item("Python Package", "new.package", PACKAGE)) }
    v.push(MenuItem::sep());
    for t in TEMPLATES {
        if t.types.is_empty() || types.is_empty() || t.types.iter().any(|x| types.contains(x)) { v.push(item(t.label, t.cmd, icons::for_file(t.sample))) }
    }
    v.push(MenuItem::new("Scratch File", Action::Cmd("file.scratch")).icon(icons::SCRATCH).key("Ctrl+Alt+Shift+Insert"));
    let mut own: Vec<String> = std::fs::read_dir(templates_dir()).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    own.sort();
    if !own.is_empty() { v.push(MenuItem::sep()) }
    for n in own { v.push(MenuItem::new(n.clone(), Action::PathCmd("new.user", dir.join(&n))).icon(icons::for_file(&n))) }
    v
}

// ------------------------------------------------------------------ popup

const ROW: f32 = 24.0;
const ROWS: u32 = 100;

/// "New": every kind of file under a field that filters them.
pub struct NewPopup {
    items: Vec<MenuItem>,
    /// (item, matched characters)
    rows: Vec<(usize, Vec<usize>)>,
    query: TextField,
    sel: usize,
    scroll: f32,
    at: (f32, f32),
    view: f32,
    mouse: (f32, f32),
    done: bool,
}

impl NewPopup {
    pub fn new(app: &App, dir: &Path, at: (f32, f32)) -> Self {
        let mut query = TextField::new("").placeholder("Search for file type");
        query.bare = true;
        let mut p = Self { items: new_items(app, dir), rows: vec![], query, sel: 0, scroll: 0.0, at, view: 0.0, mouse: app.mouse, done: false };
        p.filter();
        p
    }
    fn filter(&mut self) {
        let q = self.query.text.trim();
        let ext = q.trim_start_matches('.').to_lowercase();
        let mut other = vec![];
        self.rows.clear();
        for (i, it) in self.items.iter().enumerate() {
            if q.is_empty() { self.rows.push((i, vec![])); continue }
            if it.separator { continue }
            if let Some(m) = super::runchooser::fuzzy_match(&it.label, q) { self.rows.push((i, m)) }
            // `py`, `css`: the extension finds its template too.
            else if matches!(&it.action, Action::PathCmd(c, _) if TEMPLATES.iter().any(|t| t.cmd == *c && t.kinds.iter().any(|k| k.1.starts_with(&ext)))) { other.push((i, vec![])) }
        }
        self.rows.extend(other);
        self.sel = 0;
        self.scroll = 0.0;
    }
    fn height(&self, r: &(usize, Vec<usize>)) -> f32 {
        if self.items[r.0].separator { 9.0 } else { ROW }
    }
    fn step(&mut self, down: bool) {
        let n = self.rows.len();
        for _ in 0..n {
            self.sel = if down { (self.sel + 1) % n } else { (self.sel + n - 1) % n };
            if !self.items[self.rows[self.sel].0].separator { break }
        }
        let top: f32 = self.rows[..self.sel.min(n)].iter().map(|r| self.height(r)).sum();
        self.scroll = self.scroll.clamp((top + ROW - self.view).max(0.0), top.max(0.0));
    }
    fn pick(&mut self, app: &mut App) {
        let Some((i, _)) = self.rows.get(self.sel) else { return };
        self.done = true;
        match self.items[*i].action.clone() {
            Action::PathCmd(c, p) => app.new_command(c, p),
            a => app.pending_action = Some(a),
        }
    }
}

impl Dialog for NewPopup {
    fn chromeless(&self) -> bool { true }
    fn title(&self) -> String { "New".into() }
    fn floating(&self) -> Option<R> { Some(R::new(self.at.0, self.at.1, 1.0, 1.0)) }
    fn size(&self) -> (f32, f32) {
        let h: f32 = self.rows.iter().map(|r| self.height(r)).sum();
        (280.0, 38.0 + h.clamp(ROW, 22.0 * ROW) + 12.0)
    }
    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        app.gfx.icon(icons::SEARCH, t.dark, r.x + 12.0, r.y + 10.0, 16.0);
        app.ui_field(&mut self.query, R::new(r.x + 34.0, r.y + 5.0, r.w - 46.0, 26.0), true, Hit::Dialog(3));
        app.gfx.fill(R::new(r.x, r.y + 36.0, r.w, 1.0), t.border_popup);
        let list = R::new(r.x, r.y + 42.0, r.w, r.h - 48.0);
        self.view = list.h;
        let total: f32 = self.rows.iter().map(|r| self.height(r)).sum();
        self.scroll = self.scroll.clamp(0.0, (total - list.h).max(0.0));
        if app.mouse != self.mouse {
            self.mouse = app.mouse;
            if let Some(Hit::Dialog(i)) = app.hover && i >= ROWS && ((i - ROWS) as usize) < self.rows.len() { self.sel = (i - ROWS) as usize }
        }
        if self.rows.is_empty() {
            app.gfx.text("Nothing found", R::new(list.x + 14.0, list.y, list.w, ROW), Font::Ui13, t.fg_muted, Align::Left);
        }
        app.gfx.clip(list);
        let mut y = list.y - self.scroll;
        for (n, row) in self.rows.iter().enumerate() {
            let h = self.height(row);
            let it = &self.items[row.0];
            if y + h > list.y && y < list.b() {
                if it.separator {
                    app.gfx.fill(R::new(r.x + 12.0, y + 4.0, r.w - 24.0, 1.0), t.border_popup);
                } else {
                    let rr = R::new(r.x + 6.0, y, r.w - 12.0, h);
                    if n == self.sel { app.gfx.fill_round(rr, 4.0, t.selection) }
                    if let Some(i) = it.icon { app.gfx.icon(i, t.dark, rr.x + 8.0, y + 4.0, 16.0) }
                    let lr = R::new(rr.x + 32.0, y, rr.w - 38.0, h);
                    super::search::fuzzy_text(app, &it.label, &row.1, lr, Font::Ui13, t.fg_strong);
                    if !it.shortcut.is_empty() { app.gfx.text(&it.shortcut, R::new(rr.x, y, rr.w - 8.0, h), Font::Ui11, t.fg_muted, Align::Right) }
                    app.hit(R::new(rr.x, y.max(list.y), rr.w, (y + h).min(list.b()) - y.max(list.y)), Hit::Dialog(ROWS + n as u32));
                }
            }
            y += h;
        }
        app.gfx.unclip();
        app.ui_vscroll(list, total, self.scroll, None);
    }
    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        if id >= ROWS { self.sel = (id - ROWS) as usize; self.pick(app) }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_RETURN => self.pick(app),
            VK_DOWN => self.step(true),
            VK_UP => self.step(false),
            VK_NEXT => for _ in 0..10 { self.step(true) },
            VK_PRIOR => for _ in 0..10 { self.step(false) },
            _ => {
                let old = self.query.text.clone();
                let used = self.query.key(vk, m, app.hwnd);
                if old != self.query.text { self.filter() }
                return used;
            }
        }
        true
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        let r = self.query.char(ch);
        self.filter();
        r
    }
    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, lines: f32) { self.scroll += lines * ROW }
    fn done(&self) -> bool { self.done }
    fn as_any(&mut self) -> &mut dyn Any { self }
}

// ------------------------------------------------------------------ name and kind

enum What {
    File,
    Dir,
    Package,
    Template(&'static Template),
    /// A file of the user's templates folder.
    User(PathBuf),
}

/// "New Python file": a name, the kinds below it, and the path it makes or what is wrong with it.
pub struct NewFile {
    what: What,
    dir: PathBuf,
    name: TextField,
    kind: usize,
    /// An error from creating the file; the live check shows as soon as something is typed.
    error: Option<String>,
    tried: bool,
    done: bool,
    field: R,
}

impl NewFile {
    fn new(what: What, dir: PathBuf) -> Self {
        let hint = match &what { What::File => "File name with extension", What::User(_) => "File name", _ => "Name" };
        let mut name = TextField::new(match &what { What::User(p) => p.file_name().unwrap_or_default().to_string_lossy().into_owned(), _ => String::new() }).placeholder(hint);
        name.bare = true;
        name.anchor = 0;
        name.caret = name.text.rfind('.').unwrap_or(name.text.len());
        Self { what, dir, name, kind: 0, error: None, tried: false, done: false, field: R::default() }
    }
    fn kinds(&self) -> &'static [Kind] {
        match &self.what { What::Template(t) if t.kinds.len() > 1 => t.kinds, _ => &[] }
    }
    fn icon(&self) -> Icon {
        match &self.what {
            What::File => icons::FT_TEXT,
            What::Dir => icons::FOLDER,
            What::Package => PACKAGE,
            What::Template(t) => icons::for_file(t.sample),
            What::User(p) => icons::for_file(&p.to_string_lossy()),
        }
    }
    /// The typed name as a path below the folder, with the kind's extension.
    fn relative(&self) -> String {
        let n = self.name.text.trim().replace('\\', "/");
        match &self.what {
            What::Package => n.replace('.', "/"),
            What::Template(t) => {
                let ext = format!(".{}", t.kinds[self.kind].1);
                let given = t.kinds.iter().map(|k| format!(".{}", k.1)).find(|e| n.to_lowercase().ends_with(e.as_str()));
                let stem = given.map_or(n.as_str(), |e| &n[..n.len() - e.len()]);
                if stem.is_empty() { String::new() } else { format!("{stem}{ext}") }
            }
            _ => n,
        }
    }
    fn check(&self) -> Option<String> {
        let rel = self.relative();
        if let What::Package = self.what && !rel.is_empty() {
            const WORDS: &[&str] = &["and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield", "None", "True", "False"];
            let ok = |s: &str| s.chars().next().is_some_and(|c| c == '_' || c.is_alphabetic()) && s.chars().all(|c| c == '_' || c.is_alphanumeric()) && !WORDS.contains(&s);
            if !rel.split('/').all(ok) { return Some(format!("Not a valid package name: '{}'", self.name.text.trim())) }
        }
        name_error(&rel, true, |n| self.dir.join(n).symlink_metadata().is_ok())
    }
    fn accept(&mut self, app: &mut App) {
        self.tried = true;
        if self.check().is_some() { return }
        let to = self.dir.join(self.relative().replace('/', std::path::MAIN_SEPARATOR_STR));
        let project = app.project_label();
        let made = match &self.what {
            What::Dir => std::fs::create_dir_all(&to).map(|_| None),
            What::Package => make_package(&self.dir, &to).map(Some),
            What::File => {
                let body = if to.extension().is_some_and(|e| e.eq_ignore_ascii_case("ipynb")) { NOTEBOOK } else { "" };
                create(app, &to, body, 0).map(|_| None)
            }
            What::Template(t) => {
                let (text, caret) = render(t.kinds[self.kind].2, &to, &project);
                create(app, &to, &text, caret).map(|_| None)
            }
            What::User(p) => std::fs::read_to_string(p).and_then(|b| { let (text, caret) = render(&b, &to, &project); create(app, &to, &text, caret) }).map(|_| None),
        };
        match made {
            Err(e) => self.error = Some(e.to_string()),
            Ok(files) => {
                self.done = true;
                if matches!(self.what, What::Dir | What::Package) {
                    app.refresh_tree_keep();
                    app.reveal_in_tree(&to);
                    app.focus_before_dialog = Some(Focus::Tree);
                }
                if let Some(f) = files { app.ask_git_add(f) }
            }
        }
    }
}

/// Every new folder of a package gets an `__init__.py`.
fn make_package(from: &Path, to: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(to)?;
    let mut made = vec![];
    for d in to.ancestors().take_while(|d| *d != from) {
        let f = d.join("__init__.py");
        if !f.exists() { std::fs::write(&f, "")?; made.push(f) }
    }
    Ok(made)
}

fn create(app: &mut App, p: &Path, text: &str, caret: usize) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)? }
    std::fs::File::create_new(p)?.write_all(text.as_bytes())?;
    app.refresh_tree_keep();
    app.reveal_in_tree(p);
    app.open_file(p);
    if let Some(d) = app.doc_mut() && d.doc.path.as_deref() == Some(p) {
        d.doc.caret = caret.min(d.doc.rope.len_chars());
        d.doc.anchor = d.doc.caret;
    }
    app.focus = Focus::Editor;
    app.focus_before_dialog = Some(Focus::Editor);
    app.ask_git_add(vec![p.into()]);
    Ok(())
}

impl Dialog for NewFile {
    fn chromeless(&self) -> bool { true }
    fn title(&self) -> String {
        format!("New {}", match &self.what { What::File => "File", What::Dir => "Directory", What::Package => "Python Package", What::Template(t) => t.title, What::User(_) => "File from Template" })
    }
    fn floating(&self) -> Option<R> { Some(R::new(0.0, 0.0, 0.0, 0.0)) }
    fn size(&self) -> (f32, f32) {
        let k = self.kinds().len() as f32;
        (340.0, 34.0 + 36.0 + if k > 0.0 { k * ROW + 12.0 } else { 0.0 } + 27.0)
    }
    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        app.gfx.text(&self.title(), R::new(r.x, r.y + 4.0, r.w, 28.0), Font::Ui13Bold, t.fg_strong, Align::Center);
        let line = |app: &App, y: f32| app.gfx.fill(R::new(r.x, y, r.w, 1.0), t.border_popup);
        line(app, r.y + 34.0);
        app.gfx.icon(self.icon(), t.dark, r.x + 12.0, r.y + 45.0, 16.0);
        self.field = R::new(r.x + 34.0, r.y + 40.0, r.w - 46.0, 26.0);
        app.ui_field(&mut self.name, self.field, true, Hit::Dialog(3));
        let mut y = r.y + 71.0;
        line(app, y);
        let kinds = self.kinds();
        if !kinds.is_empty() {
            y += 6.0;
            for (i, k) in kinds.iter().enumerate() {
                let rr = R::new(r.x + 6.0, y, r.w - 12.0, ROW);
                app.ui_row_bg(rr, i == self.kind, true, Hit::Dialog(ROWS + i as u32));
                app.gfx.icon(icons::for_file(&format!("a.{}", k.1)), t.dark, rr.x + 8.0, y + 4.0, 16.0);
                app.gfx.text(k.0, R::new(rr.x + 32.0, y, rr.w - 38.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                y += ROW;
            }
            y += 6.0;
            line(app, y);
        }
        let error = self.error.clone().or_else(|| if self.tried || !self.name.text.trim().is_empty() { self.check() } else { None });
        let (text, c) = match error {
            Some(e) => (e, t.danger),
            None => {
                let p = self.dir.join(self.relative());
                let rel = app.project.as_ref().and_then(|root| p.strip_prefix(root).ok()).unwrap_or(&p).display().to_string().replace('\\', "/");
                (if rel.is_empty() { app.project_label() } else { rel }, t.fg_muted)
            }
        };
        elided(app, &text, R::new(r.x + 12.0, r.b() - 25.0, r.w - 24.0, 22.0), Font::Ui12, c);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if id >= ROWS {
            self.kind = (id - ROWS) as usize;
            if clicks == 2 { self.accept(app) }
        } else if id == 3 {
            self.name.click(app, self.field, x, y, super::input::mods().shift, clicks);
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let n = self.kinds().len();
        self.error = None;
        match VIRTUAL_KEY(vk) {
            VK_RETURN => self.accept(app),
            VK_DOWN if n > 0 => self.kind = (self.kind + 1) % n,
            VK_UP if n > 0 => self.kind = (self.kind + n - 1) % n,
            _ => return self.name.key(vk, m, app.hwnd),
        }
        true
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        self.error = None;
        self.name.char(ch)
    }
    fn text_cursor(&self, id: u32) -> bool { id == 3 }
    fn done(&self) -> bool { self.done }
    fn as_any(&mut self) -> &mut dyn Any { self }
}

impl App {
    /// Alt+Insert in the Project view, Ctrl+Alt+Insert in the editor.
    pub fn open_new_popup(&mut self) {
        let Some(dir) = self.new_item_dir() else { return };
        let mut at = ((self.width - 280.0) / 2.0, 120.0);
        if self.focus == Focus::Tree && let Some(r) = self.rows.get(self.tree_sel) {
            let b = self.hit_rect(Hit::TreeRow(self.tree_sel));
            at = if b.w > 0.0 { (b.x + 24.0 + r.depth as f32 * crate::win::shell::tree_step(), b.b() + 2.0) } else { (60.0, 90.0) };
        }
        let p = NewPopup::new(self, &dir, at);
        self.open_dialog(Box::new(p));
    }

    /// `new.*` rows of the popup and of the New › menus, on a folder.
    pub fn new_command(&mut self, c: &'static str, mut dir: PathBuf) {
        let what = match c {
            "new.file" => What::File,
            "new.dir" => What::Dir,
            "new.package" => What::Package,
            "new.user" => {
                let name = dir.file_name().unwrap_or_default().to_owned();
                dir.pop();
                What::User(templates_dir().join(name))
            }
            _ => match TEMPLATES.iter().find(|t| t.cmd == c) { Some(t) => What::Template(t), None => return },
        };
        if let What::Template(Template { fixed: Some(name), kinds, .. }) = what {
            let to = dir.join(name);
            if to.exists() { return self.open_file(&to) }
            let (text, caret) = render(kinds[0].2, &to, "");
            if let Err(e) = create(self, &to, &text, caret) { self.notice("Cannot create", format!("{}: {e}", to.display()), 2, vec![]) }
            return;
        }
        let d = Box::new(NewFile::new(what, dir));
        // From the popup this dialog replaces it.
        if self.focus == Focus::Dialog { self.open_child_dialog(d) } else { self.open_dialog(d) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_render_names_and_caret() {
        let (s, at) = render("class $CLASS$:\n    $END$\n", Path::new("x/sale_order.py"), "p");
        assert_eq!((s.as_str(), at), ("class SaleOrder:\n    \n", 21));
        assert_eq!(render("${NAME} $PROJECT_NAME$", Path::new("a.txt"), "hrm").0, "a hrm");
        let mut ids: Vec<_> = TEMPLATES.iter().map(|t| t.cmd).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), TEMPLATES.len());
    }

    #[test]
    fn names_get_the_kind_s_extension() {
        let t = TEMPLATES.iter().find(|t| t.cmd == "new.python").unwrap();
        let mut d = NewFile::new(What::Template(t), "C:/none".into());
        for (typed, kind, want) in [("a", 0, "a.py"), ("a.py", 0, "a.py"), ("a.py", 2, "a.pyi"), ("m/b\\c", 1, "m/b/c.py"), ("a.b", 0, "a.b.py"), (".py", 0, "")] {
            d.name.set(typed);
            d.kind = kind;
            assert_eq!(d.relative(), want);
        }
        let mut p = NewFile::new(What::Package, "C:/none".into());
        p.name.set("com.my.app");
        assert_eq!((p.relative().as_str(), p.check()), ("com/my/app", None));
        p.name.set("my-app");
        assert_eq!(p.check().as_deref(), Some("Not a valid package name: 'my-app'"));
    }
}
