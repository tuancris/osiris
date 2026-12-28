//! The Project tool window: its views (Project, Open Files, All Changed Files), options, excluded
//! and ignored colours, selecting rows, and moving files by dragging (OpenIDEA's project-tree).

use super::app::{App, Drag, Focus, Hit, OpenDoc, Tool};
use super::gfx::{Align, Font, R};
use super::menu::{Action, MenuItem};
use super::paint::HEADER_H;
use crate::icons;
use crate::model::tree::{self, Node};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const VIEWS: [(&str, &str); 3] = [("Project", "tree.view0"), ("Open Files", "tree.view1"), ("All Changed Files", "tree.view2")];

/// Folders of tools and builds: shown as excluded when git ignores them.
const EXCLUDED: &[&str] = &["build", "dist", "out", "target", "bin", "obj", ".gradle", ".next", "coverage", "htmlcov"];
/// Never sources, ignored or not.
const ALWAYS: &[&str] = &["node_modules", "venv", ".venv", ".tox", ".mypy_cache", ".pytest_cache", ".ruff_cache", "__pycache__"];

#[derive(Default)]
pub struct ProjectUi {
    pub view: usize,
    /// The Project view's tree while a filtered view shows its own.
    saved: Option<Node>,
    /// The files the current filtered view lists, to notice a change.
    listed: Vec<PathBuf>,
    last_active: Option<PathBuf>,
    /// `.gitignore` matcher per folder (none: no such file), and what they said per path.
    rules: HashMap<PathBuf, Option<Gitignore>>,
    ignored: HashMap<PathBuf, bool>,
    /// Files being dragged and the folder under the pointer.
    pub drop: Option<(Vec<PathBuf>, Option<PathBuf>)>,
    /// Rows selected one by one, valid while the first path is the current row's.
    pub picked: Option<(PathBuf, HashSet<PathBuf>)>,
    /// A press on one of several selected rows: releasing selects it alone, dragging takes all.
    press: Option<PathBuf>,
    /// What Ctrl+Z takes back, latest last.
    pub undo: Vec<super::file_ops::Undo>,
}

impl ProjectUi {
    pub fn forget_ignored(&mut self) {
        self.rules.clear();
        self.ignored.clear();
    }

    /// Whether git ignores `p`: the repository's `.gitignore` files, deepest first; everything in
    /// an ignored folder is ignored.
    pub fn is_ignored(&mut self, p: &Path, dir: bool) -> bool {
        if let Some(v) = self.ignored.get(p) {
            return *v;
        }
        let v = self.compute_ignored(p, dir);
        self.ignored.insert(p.into(), v);
        v
    }

    fn compute_ignored(&mut self, p: &Path, dir: bool) -> bool {
        // The repository's own root is never ignored by it.
        if dir && p.join(".git").exists() {
            return false;
        }
        let Some(parent) = p.parent() else { return false };
        if self.is_ignored(parent, true) {
            return true;
        }
        let mut at = Some(parent);
        while let Some(d) = at {
            let rules = self.rules.entry(d.into()).or_insert_with(|| {
                let mut b = GitignoreBuilder::new(d);
                let mut any = d.join(".gitignore").is_file() && b.add(d.join(".gitignore")).is_none();
                let info = d.join(".git").join("info").join("exclude");
                any |= info.is_file() && b.add(info).is_none();
                if any { b.build().ok() } else { None }
            });
            if let Some(m) = rules.as_ref().map(|g| g.matched(p, dir)) {
                if m.is_ignore() { return true }
                if m.is_whitelist() { return false }
            }
            if d.join(".git").exists() {
                return false;
            }
            at = d.parent();
        }
        false
    }
}

fn ignored_color(dark: bool) -> u32 {
    if dark { 0xd69a6bff } else { 0x8c4f00ff }
}

impl App {
    /// Whether a folder (or one it is in) is left out of the project.
    pub fn tree_excluded(&mut self, p: &Path, dir: bool) -> bool {
        let root = self.project.clone().unwrap_or_default();
        let marked = self.excluded_dirs();
        for a in p.ancestors().take_while(|a| *a != root && a.starts_with(&root)) {
            if marked.iter().any(|m| m == a) {
                return true;
            }
            if a == p && !dir { continue }
            let name = a.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if ALWAYS.contains(&name.as_str()) || (EXCLUDED.contains(&name.as_str()) && self.proj.is_ignored(a, true)) {
                return true;
            }
        }
        false
    }

    pub fn project_view_title(&self) -> &'static str {
        VIEWS[self.proj.view.min(2)].0
    }

    pub fn project_view_menu(&self) -> Vec<MenuItem> {
        VIEWS.iter().enumerate().map(|(i, (l, c))| MenuItem::new(*l, Action::Cmd(c)).checked(self.proj.view == i)).collect()
    }

    /// The ⋮ menu: Behavior, Appearance and Sort By.
    pub fn project_options(&self) -> Vec<MenuItem> {
        let o = tree::options();
        let t = |l: &str, c, bit| MenuItem::new(l, Action::Cmd(c)).checked(o & bit != 0);
        let sort = |l: &str, c, k| MenuItem::new(l, Action::Cmd(c)).checked(tree::sort_of(o) == k);
        vec![
            MenuItem::sub("Behavior", vec![
                t("Open Files with Single Click", "tree.opt.click", tree::CLICK_OPEN),
                t("Open Directories with Single Click", "tree.opt.dirclick", tree::CLICK_EXPAND),
                t("Always Select Opened File", "tree.opt.follow", tree::FOLLOW),
            ]),
            MenuItem::sub("Appearance", vec![
                t("Show Hidden Files", "tree.opt.hidden", tree::SHOW_HIDDEN),
                t("Show Excluded Files", "tree.opt.excluded", tree::SHOW_EXCLUDED),
                t("Show Root Paths", "tree.opt.rootpath", tree::ROOT_PATH),
                MenuItem::sep(),
                MenuItem::new("File Nesting", Action::Cmd("tree.nest")).checked(crate::state::get("tree.nest").as_deref() == Some("1")),
            ]),
            MenuItem::sub("Sort By", vec![
                sort("Name", "tree.sort0", 0),
                sort("Type", "tree.sort1", 1),
                sort("Modification Time", "tree.sort2", 2),
                MenuItem::sep(),
                t("Sort Folders First", "tree.opt.dirs", tree::DIRS_FIRST),
            ]),
        ]
    }

    /// `tree.view*`, `tree.sort*` and `tree.opt.*`. False for any other command.
    pub fn project_view_command(&mut self, c: &str) -> bool {
        let flip = |b| tree::set_options(tree::options() ^ b);
        match c {
            "tree.view0" | "tree.view1" | "tree.view2" => return { self.set_project_view((c.as_bytes()[9] - b'0') as usize); true },
            "tree.sort0" | "tree.sort1" | "tree.sort2" => tree::set_sort((c.as_bytes()[9] - b'0') as u32),
            "tree.opt.click" => flip(tree::CLICK_OPEN),
            "tree.opt.dirclick" => flip(tree::CLICK_EXPAND),
            "tree.opt.follow" => { flip(tree::FOLLOW); self.proj.last_active = None }
            "tree.opt.hidden" => flip(tree::SHOW_HIDDEN),
            "tree.opt.excluded" => flip(tree::SHOW_EXCLUDED),
            "tree.opt.rootpath" => flip(tree::ROOT_PATH),
            "tree.opt.dirs" => flip(tree::DIRS_FIRST),
            "tree.expandSelected" => { self.tree_expand_selected(); return true }
            _ => return false,
        }
        let at = self.rows.get(self.tree_sel).map(|r| r.path.clone());
        if let Some(t) = self.tree.as_mut() { t.refresh() }
        if let Some(t) = self.proj.saved.as_mut() { t.refresh() }
        self.refresh_rows();
        self.select_tree_path(at.as_deref());
        true
    }

    fn select_tree_path(&mut self, p: Option<&Path>) {
        if let Some(i) = self.rows.iter().position(|r| Some(r.path.as_path()) == p) {
            self.tree_sel = i;
            self.tree_anchor = None;
            self.proj.picked = None;
        }
    }

    pub fn set_project_view(&mut self, v: usize) {
        if v == self.proj.view { return }
        let Some(root) = self.project.clone() else { return };
        if self.proj.view == 0 {
            self.proj.saved = self.tree.take();
        }
        self.proj.view = v;
        self.proj.listed.clear();
        self.tree_sel = 0;
        self.tree_scroll = 0.0;
        if v == 0 {
            self.tree = self.proj.saved.take();
            if let Some(t) = self.tree.as_mut() { t.refresh() }
        } else {
            self.tree = Some(Node::new(root, true));
            self.proj.listed = self.view_files();
            self.build_view();
        }
        self.refresh_rows();
    }

    /// The files a filtered view lists.
    fn view_files(&self) -> Vec<PathBuf> {
        let Some(root) = self.project.as_ref() else { return vec![] };
        let mut v: Vec<PathBuf> = match self.proj.view {
            1 => self.docs.iter().filter_map(|d: &OpenDoc| d.doc.path.clone()).collect(),
            // Like IDEA: what is in the change list and still on disk.
            2 => self.git_colors.keys().filter(|p| p.is_file()).cloned().collect(),
            _ => vec![],
        };
        v.retain(|p| p.starts_with(root));
        v.sort();
        v.dedup();
        v
    }

    fn build_view(&mut self) {
        if let Some(t) = self.tree.as_mut() {
            t.load();
            t.expanded = true;
            for p in &self.proj.listed { t.reveal(p); }
        }
    }

    /// Follows open files, git changes and the active editor. Called before painting.
    pub fn project_sync(&mut self) {
        if self.proj.view != 0 {
            let now = self.view_files();
            if now != self.proj.listed {
                self.proj.listed = now;
                self.build_view();
                self.refresh_rows();
            }
        }
        if tree::options() & tree::FOLLOW != 0 {
            let at = self.doc().and_then(|d| d.doc.path.clone());
            if at.is_some() && at != self.proj.last_active {
                self.proj.last_active = at;
                if self.focus != Focus::Tree { self.locate_active() }
            }
        }
    }

    /// Leaves out what the view and the options hide from the flattened tree.
    pub fn filter_tree_rows(&mut self) {
        if self.proj.view != 0 {
            let keep: HashSet<&Path> = self.proj.listed.iter().flat_map(|p| p.ancestors()).collect();
            self.rows.retain(|r| r.depth == 0 || keep.contains(r.path.as_path()));
        } else if tree::options() & tree::SHOW_EXCLUDED == 0 {
            let mut rows = std::mem::take(&mut self.rows);
            let mut under = usize::MAX;
            rows.retain(|r| {
                if r.depth > under { return false }
                let hide = r.depth > 0 && r.is_dir && self.tree_excluded(&r.path, true);
                under = if hide { r.depth } else { usize::MAX };
                !hide
            });
            self.rows = rows;
        }
    }

    /// Expand Selected: the selected folders with everything below, leaving excluded ones closed.
    pub fn tree_expand_selected(&mut self) {
        let mut left = 3000usize;
        let picked: Vec<_> = self.picked_rows().filter(|r| r.is_dir).map(|r| r.index.clone()).collect();
        let Some(mut t) = self.tree.take() else { return };
        fn open(a: &mut App, n: &mut Node, left: &mut usize) {
            if !n.is_dir || *left == 0 { return }
            *left -= 1;
            n.load();
            n.expanded = true;
            for k in n.children.iter_mut().flatten().filter(|k| k.is_dir) {
                if !k.name.starts_with('.') && !a.tree_excluded(&k.path, true) { open(a, k, left) }
            }
        }
        for i in picked {
            if let Some(n) = t.at_mut(&i) { open(self, n, &mut left) }
        }
        self.tree = Some(t);
        let sel = self.rows.get(self.tree_sel).map(|r| r.path.clone());
        self.refresh_rows();
        self.select_tree_path(sel.as_deref());
    }

    // ------------------------------------------------------------- selection

    fn picked(&self) -> Option<&HashSet<PathBuf>> {
        let (lead, set) = self.proj.picked.as_ref()?;
        (self.tree_anchor.is_none() && self.rows.get(self.tree_sel)?.path == *lead).then_some(set)
    }

    /// Whether row `i` is selected: in the Shift range, or added with Ctrl+click.
    pub fn tree_picked(&self, i: usize) -> bool {
        self.tree_range().contains(&i) || self.picked().is_some_and(|s| self.rows.get(i).is_some_and(|r| r.member.is_none() && s.contains(&r.path)))
    }

    pub fn picked_rows(&self) -> impl Iterator<Item = &tree::Row> {
        self.rows.iter().enumerate().filter(|(i, _)| self.tree_picked(*i)).map(|(_, r)| r)
    }

    /// The selection when it has several rows, to find it again in a new listing.
    pub fn picked_paths(&self) -> Option<HashSet<PathBuf>> {
        let v: HashSet<PathBuf> = self.picked_rows().map(|r| r.path.clone()).collect();
        (v.len() > 1).then_some(v)
    }

    /// The selected files and folders for a file operation: no class or function rows, and
    /// nothing twice.
    pub fn tree_files(&self) -> Vec<PathBuf> {
        super::actions::top_paths(self.picked_rows().filter(|r| r.member.is_none()).map(|r| r.path.clone()).collect())
    }

    /// Ctrl+click adds or removes a row; a press on one of several selected rows waits for the
    /// release. True when the press is dealt with.
    pub fn tree_press(&mut self, i: usize, x: f32, y: f32, clicks: u32) -> bool {
        let m = super::input::mods();
        self.proj.press = None;
        let Some(row) = self.rows.get(i) else { return true };
        let path = row.path.clone();
        if m.ctrl && !m.shift {
            let mut set: HashSet<PathBuf> = self.picked_rows().map(|r| r.path.clone()).collect();
            if !self.tree_picked(i) {
                set.insert(path.clone());
                self.select_tree_row(i, false);
                self.proj.picked = Some((path, set));
            } else if set.len() > 1 {
                set.remove(&path);
                // The current row must be a selected one.
                let near = (0..self.rows.len()).filter(|j| set.contains(&self.rows[*j].path)).min_by_key(|j| j.abs_diff(i));
                if let Some(j) = near {
                    self.select_tree_row(j, false);
                    self.proj.picked = Some((self.rows[j].path.clone(), set));
                }
            }
            return true;
        }
        let arrow = self.hit_rect(Hit::TreeRow(i)).x + 22.0 + row.depth as f32 * crate::win::shell::tree_step();
        if m.shift || clicks != 1 || x < arrow || !self.tree_picked(i) || self.picked_paths().is_none() { return false }
        self.proj.press = Some(path);
        self.drag = Drag::TreeMove { x0: x, y0: y };
        true
    }

    /// A click on a file with the preview tab enabled: the file is shown, the tree keeps the keyboard.
    pub fn tree_look(&mut self, i: usize) {
        let Some(row) = self.rows.get(i).filter(|r| !r.is_dir && crate::state::options().editor.tabs.preview_tab) else { return };
        if row.path.is_file() { let p = row.path.clone(); self.preview_file(&p); }
    }

    pub fn tree_release(&mut self) {
        if let Some(p) = self.proj.press.take() && self.proj.drop.is_none() { self.select_tree_path(Some(&p)) }
    }

    // ---------------------------------------------------------- drag and drop

    /// The pointer moved with the button down on a row: past a few pixels its files are dragged.
    pub fn tree_drag(&mut self, x: f32, y: f32) {
        let Drag::TreeMove { x0, y0 } = self.drag else { return };
        if self.proj.drop.is_none() {
            if (x - x0).hypot(y - y0) < 5.0 { return }
            let root = self.project.clone().unwrap_or_default();
            let files = self.tree_files();
            if files.is_empty() || files.contains(&root) { self.drag = Drag::None; return }
            self.proj.drop = Some((files, None));
        }
        // Near the edges the tree scrolls under the pointer.
        if let Some(l) = self.layout().left {
            let h = self.project_row_height();
            if y < l.y + HEADER_H + 12.0 { self.tree_scroll = (self.tree_scroll - h).max(0.0) }
            if y > l.b() - 16.0 { self.tree_scroll += h }
        }
        let over = match self.hit_at(x, y) {
            Some(Hit::TreeRow(i)) => Some(i),
            Some(Hit::TreeArea) => Some(0),
            _ => None,
        };
        // A file row stands for its folder.
        let over = over.and_then(|i| self.rows.get(i)).and_then(|r| if r.is_dir { Some(r.path.clone()) } else { r.path.parent().map(Path::to_path_buf) });
        if let Some((files, at)) = self.proj.drop.as_mut() {
            *at = over.filter(|d| files.iter().all(|f| !d.starts_with(f)) && files.iter().any(|f| f.parent() != Some(d)));
        }
    }

    /// Escape gives up a drag.
    pub fn drag_files_key(&mut self, vk: u16) -> bool {
        if VIRTUAL_KEY(vk) != VK_ESCAPE || self.proj.drop.is_none() { return false }
        self.proj.drop = None;
        self.drag = Drag::None;
        true
    }

    /// Releasing over a folder opens the Move dialog, or the Copy dialog with Ctrl.
    pub fn tree_drop(&mut self, copy: bool) {
        let Some((mut files, Some(dest))) = self.proj.drop.take() else { return };
        if copy { return self.copy_dialog(files, &dest) }
        files.retain(|f| f.parent() != Some(&dest));
        self.move_dialog(files, &dest, |_| {});
    }

    // ----------------------------------------------------------------- paint

    pub fn paint_project(&mut self, r: R) {
        let t = self.theme;
        self.project_sync();
        let follow = tree::options() & tree::FOLLOW != 0;
        let mut buttons = vec![(Hit::ProjLocate, icons::LOCATE), (Hit::ProjExpand, icons::EXPAND_ALL), (Hit::ProjCollapse, icons::COLLAPSE_ALL)];
        if follow { buttons.remove(0); }
        self.panel_header(r, Tool::Project, &buttons);
        let body = R::new(r.x, r.y + HEADER_H, r.w, r.h - HEADER_H - 4.0);
        self.hit(body, Hit::TreeArea);
        if self.rows.is_empty() {
            let br = R::new(body.x + 24.0, body.y + 24.0, body.w - 48.0, 28.0);
            self.gfx.fill_round(br, 4.0, t.accent);
            self.gfx.text("Open Project…", br, Font::Ui13, 0xffffffff, Align::Center);
            self.hit(br, Hit::WelcomeOpen);
            return;
        }
        let row_height = self.project_row_height();
        let max_scroll = (self.rows.len() as f32 * row_height + 8.0 - body.h).max(0.0);
        self.tree_scroll = self.tree_scroll.clamp(0.0, max_scroll);
        self.gfx.clip(body);
        let first = (self.tree_scroll / row_height) as usize;
        let visible = (body.h / row_height) as usize + 2;
        let ignored_c = ignored_color(t.dark);
        let drop = self.proj.drop.as_ref().and_then(|d| d.1.clone());
        let cut = self.tree_clipboard.as_ref().filter(|c| c.1).map(|c| c.0.clone()).unwrap_or_default();
        for i in first..(first + visible).min(self.rows.len()) {
            let y = body.y + 4.0 + i as f32 * row_height - self.tree_scroll;
            let row_r = R::new(r.x + 6.0, y, r.w - 12.0, row_height);
            let row = &self.rows[i];
            let (path, name, is_dir, depth, expanded, nested) = (row.path.clone(), row.name.clone(), row.is_dir, row.depth, row.expanded, row.nested);
            let excluded = depth > 0 && self.tree_excluded(&path, is_dir);
            let ignored = depth > 0 && (excluded || self.proj.is_ignored(&path, is_dir));
            if excluded {
                // Excluded folders and what is in them sit on a muted band across the window.
                self.gfx.fill(R::new(r.x, y, r.w, row_height), (ignored_c & 0xffffff00) | 0x1a);
            } else if let Some(color) = self.tree_tint(&path) {
                self.gfx.fill(R::new(r.x, y, r.w, row_height), color);
            }
            if self.tree_picked(i) {
                let c = if self.focus == Focus::Tree && self.active_window { t.tree_selected } else { t.tree_selected_inactive };
                self.gfx.fill_round(row_r, 4.0, c);
            } else if self.is_hover(Hit::TreeRow(i)) && drop.is_none() {
                self.gfx.fill_round(row_r, 4.0, t.tree_hover);
            }
            if is_dir && drop.as_ref() == Some(&path) {
                self.gfx.stroke_round(row_r, 4.0, t.accent, 1.0);
            }
            let x = r.x + 12.0 + depth as f32 * crate::win::shell::tree_step();
            let iy = y + (row_height - 16.0) / 2.0;
            if is_dir || nested {
                self.gfx.icon(if expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, iy, 16.0);
            }
            let ic = if depth == 0 { icons::MODULE } else if is_dir { if excluded { EXCLUDE_ROOT } else { self.marked_icon(&path).unwrap_or(icons::FOLDER) } } else { icons::for_file(&name) };
            self.gfx.icon(ic, t.dark, x + 18.0, iy, 16.0);
            let label_x = x + 38.0;
            let font = if depth == 0 { Font::Ui13Bold } else { Font::Ui13 };
            let color = self.git_colors.get(&path).copied().unwrap_or(if ignored { ignored_c } else { t.fg_strong });
            // Cut files fade until they are pasted.
            let color = if cut.iter().any(|c| path.starts_with(c)) { (color & 0xffffff00) | 0x80 } else { color };
            let lw = self.gfx.measure(&name, font);
            self.gfx.text(&name, R::new(label_x, y, (r.r() - 8.0 - label_x).max(0.0), row_height), font, color, Align::Left);
            if depth == 0 && tree::options() & tree::ROOT_PATH != 0 {
                let px = label_x + lw + 6.0;
                self.gfx.text(&path.to_string_lossy(), R::new(px, y, (r.r() - 8.0 - px).max(0.0), row_height), Font::Ui13, t.fg_muted, Align::Left);
            }
            self.hits.push((row_r, Hit::TreeRow(i)));
        }
        if self.proj.view != 0 && self.rows.len() == 1 {
            let msg = if self.proj.view == 1 { "No open files" } else { "No changed files" };
            self.empty_state(body, msg);
        }
        self.gfx.unclip();
        self.vscroll(body, self.rows.len() as f32 * row_height + 8.0, self.tree_scroll, Some(Hit::TreeVScroll));
        if let Some((files, _)) = &self.proj.drop {
            // What is being dragged, beside the pointer.
            let label = match files.as_slice() { [f] => f.file_name().unwrap_or_default().to_string_lossy().into_owned(), v => format!("{} files", v.len()) };
            let w = self.gfx.measure(&label, Font::Ui13) + 20.0;
            let b = R::new(self.mouse.0 + 12.0, self.mouse.1 + 8.0, w, 24.0);
            self.gfx.fill_round(b, 6.0, t.popup);
            self.gfx.stroke_round(b, 6.0, t.border_popup, 1.0);
            self.gfx.text(&label, b, Font::Ui13, t.fg_strong, Align::Center);
        }
    }

    /// The icon of a folder marked as a source, test, resource or excluded root.
    fn marked_icon(&self, p: &Path) -> Option<icons::Icon> {
        Some(match self.tree_mark(p)? {
            "Sources Root" => SOURCE_ROOT,
            "Test Sources Root" => TEST_ROOT,
            "Resource Root" => RESOURCE_ROOT,
            "Excluded" => EXCLUDE_ROOT,
            _ => return None,
        })
    }
}

macro_rules! node_icon {
    ($n:literal) => {
        icons::Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/nodes/", $n, ".svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/nodes/", $n, "_dark.svg"))) }
    };
}
const EXCLUDE_ROOT: icons::Icon = node_icon!("excludeRoot");
const SOURCE_ROOT: icons::Icon = node_icon!("sourceRoot");
const TEST_ROOT: icons::Icon = node_icon!("testRoot");
const RESOURCE_ROOT: icons::Icon = node_icon!("resourcesRoot");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitignore_rules_nest_and_inherit() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        for p in [".git/info", "addons/x/build", "logs", "keep"] { std::fs::create_dir_all(r.join(p)).unwrap() }
        std::fs::write(r.join(".gitignore"), "*.log\nlogs/\nbuild\n").unwrap();
        std::fs::write(r.join("addons/.gitignore"), "!keep.log\n").unwrap();
        std::fs::write(r.join(".git/info/exclude"), "local.txt\n").unwrap();
        let mut u = ProjectUi::default();
        assert!(u.is_ignored(&r.join("a.log"), false));
        assert!(!u.is_ignored(&r.join("addons/keep.log"), false), "a deeper file wins");
        assert!(u.is_ignored(&r.join("logs"), true));
        assert!(u.is_ignored(&r.join("logs/deep/file.txt"), false), "inherited from the folder");
        assert!(u.is_ignored(&r.join("addons/x/build"), true));
        assert!(u.is_ignored(&r.join("local.txt"), false));
        assert!(!u.is_ignored(&r.join("keep"), true) && !u.is_ignored(r, true));
    }
}
