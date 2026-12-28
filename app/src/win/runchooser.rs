//! Run/Debug configuration chooser: the popup under the title-bar run widget
//! (and Alt+Shift+F10 / Alt+Shift+F9), ported from OpenIDEA's
//! `features/run/ConfigChooser.tsx`. Also owns the *selected* configuration
//! that the Run and Debug buttons start, plus the per-project Pinned, Recent
//! and folded-group state.

use super::app::{App, Hit, Tool};
use super::dialogs::ConfirmDialog;
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::ui::TextField;
use crate::icons::{self, Icon};
use crate::model::runconfig::{self, RunConfig};
use crate::model::runtypes::kind_label;
use std::any::Any;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const PIN: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/pin.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/pin_dark.svg"))),
};

/// The permanent "Current File" entry (runs the active file).
pub const CURRENT_FILE: &str = "";
const CURRENT_FILE_LABEL: &str = "Current File";
pub const MAX_RECENT: usize = 5;
const ROW: f32 = 24.0;
const SEPARATOR: f32 = 9.0;
const SEARCH: f32 = 41.0;
const MIN_WIDTH: f32 = 310.0;
const MAX_WIDTH: f32 = 500.0;
const ROW_CHROME_WIDTH: f32 = 160.0;

/// The id a configuration is remembered by (old files may lack ids).
pub fn key_of(c: &RunConfig) -> String {
    if c.id.is_empty() { format!("name:{}", c.name) } else { c.id.clone() }
}

// ------------------------------------------------------------------ state

fn skey(what: &str, project: &Path) -> String {
    format!("run.{what}:{}", project.to_string_lossy())
}

fn read_ids(what: &str, project: &Path) -> Vec<String> {
    crate::state::get(&skey(what, project))
        .map(|v| v.split('|').filter(|s| !s.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

fn write_ids(what: &str, project: &Path, ids: &[String]) {
    crate::state::set(&skey(what, project), &ids.join("|"));
}

/// Per-project chooser state, persisted in state.ini.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChooserState {
    pub selected: String,
    pub pinned: Vec<String>,
    pub recent: Vec<String>,
    pub collapsed: Vec<String>,
    pub all_expanded: bool,
}

impl ChooserState {
    pub fn load(project: &Path) -> Self {
        Self {
            selected: crate::state::get(&skey("selected", project)).unwrap_or_default(),
            pinned: read_ids("pinned", project),
            recent: read_ids("recent", project),
            collapsed: read_ids("collapsedGroups", project),
            all_expanded: crate::state::get(&skey("allExpanded", project)).is_some_and(|v| v == "1"),
        }
    }
}

pub fn select_config(project: &Path, key: &str) {
    crate::state::set(&skey("selected", project), key);
    CACHE.with(|c| c.borrow_mut().take());
}

/// A configuration was started: it leads the Recent group.
pub fn mark_recent(project: &Path, key: &str) {
    if key == CURRENT_FILE {
        return;
    }
    let mut recent = read_ids("recent", project);
    if recent.first().is_some_and(|r| r == key) {
        return;
    }
    recent.retain(|r| r != key);
    recent.insert(0, key.to_owned());
    recent.truncate(MAX_RECENT);
    write_ids("recent", project, &recent);
}

fn toggle_pinned(project: &Path, key: &str) {
    let mut v = read_ids("pinned", project);
    if v.iter().any(|p| p == key) {
        v.retain(|p| p != key)
    } else {
        v.push(key.to_owned())
    }
    write_ids("pinned", project, &v);
}

fn toggle_group(project: &Path, group: &str) {
    let mut v = read_ids("collapsedGroups", project);
    if v.iter().any(|p| p == group) {
        v.retain(|p| p != group)
    } else {
        v.push(group.to_owned())
    }
    write_ids("collapsedGroups", project, &v);
}

fn toggle_all(project: &Path) {
    let on = crate::state::get(&skey("allExpanded", project)).is_some_and(|v| v == "1");
    crate::state::set(&skey("allExpanded", project), if on { "0" } else { "1" });
}

/// The selected configuration, cached per project and `runConfigurations.json` mtime
/// (the run widget paints every frame; this keeps it to one `stat`).
struct Cached {
    project: PathBuf,
    mtime: Option<SystemTime>,
    selected: Option<(usize, RunConfig)>,
}

thread_local! {
    static CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

fn configs_file(project: &Path) -> PathBuf {
    project.join(".osiris").join("runConfigurations.json")
}

/// The configuration the Run/Debug buttons start (None: Current File).
pub fn selected(project: &Path) -> Option<(usize, RunConfig)> {
    let mtime = std::fs::metadata(configs_file(project)).and_then(|m| m.modified()).ok();
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(x) = c.as_ref().filter(|x| x.project == project && x.mtime == mtime) {
            return x.selected.clone();
        }
        let key = crate::state::get(&skey("selected", project)).unwrap_or_default();
        let sel = if key.is_empty() {
            None
        } else {
            runconfig::load(Some(project)).into_iter().enumerate().find(|(_, c)| key_of(c) == key)
        };
        *c = Some(Cached { project: project.to_path_buf(), mtime, selected: sel.clone() });
        sel
    })
}

// ------------------------------------------------------------------- rows

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A labelled group (collapsible when `group` is set) or a thin separator (empty label).
    Section {
        label: String,
        group: Option<String>,
        collapsed: bool,
        count: usize,
    },
    Config {
        index: usize,
        indices: Vec<usize>,
    },
    All {
        count: usize,
        expanded: bool,
    },
    Current {
        indices: Vec<usize>,
    },
    Edit,
}

impl Row {
    fn is_section(&self) -> bool {
        matches!(self, Row::Section { .. })
    }
    fn height(&self) -> f32 {
        match self {
            Row::Section { label, .. } if label.is_empty() => SEPARATOR,
            _ => ROW,
        }
    }
}

/// Character indices of `query` matched in order inside `text` (case-insensitive), as
/// OpenIDEA's fuzzy matcher highlights them. Spaces in the query are ignored.
pub fn fuzzy_match(text: &str, query: &str) -> Option<Vec<usize>> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    let mut qi = 0;
    for (i, ch) in text.chars().enumerate() {
        if qi < q.len() && ch.to_lowercase().eq(std::iter::once(q[qi])) {
            out.push(i);
            qi += 1;
        }
    }
    (qi == q.len()).then_some(out)
}

/// Groups configurations by kind, in first-seen order (OpenIDEA `groupConfigs`).
fn group_configs(list: &[usize], configs: &[RunConfig]) -> Vec<(String, String, Vec<usize>)> {
    let mut groups: Vec<(String, String, Vec<usize>)> = Vec::new();
    for &i in list {
        let kind = configs[i].kind.clone();
        match groups.iter_mut().find(|g| g.0 == kind) {
            Some(g) => g.2.push(i),
            None => groups.push((kind.clone(), kind_label(&kind), vec![i])),
        }
    }
    groups
}

/// The chooser rows (OpenIDEA `buildRows`).
pub fn build_rows(configs: &[RunConfig], query: &str, st: &ChooserState) -> Vec<Row> {
    let mut rows = Vec::new();
    let matching = |list: &[usize]| -> Vec<(usize, Vec<usize>)> {
        list.iter()
            .filter_map(|&i| {
                if query.is_empty() {
                    Some((i, Vec::new()))
                } else {
                    fuzzy_match(&configs[i].name, query).map(|m| (i, m))
                }
            })
            .collect()
    };
    let push_group = |rows: &mut Vec<Row>, label: Option<String>, list: &[usize], group: Option<String>| {
        let matched = matching(list);
        if matched.is_empty() {
            return;
        }
        let collapsible = label.is_some() && group.is_some() && query.is_empty();
        let collapsed = collapsible && group.as_ref().is_some_and(|g| st.collapsed.contains(g));
        if let Some(label) = label {
            rows.push(Row::Section {
                label,
                group: if collapsible { group } else { None },
                collapsed,
                count: matched.len(),
            });
        }
        if !collapsed {
            for (index, indices) in matched {
                rows.push(Row::Config { index, indices });
            }
        }
    };
    let find = |key: &String| configs.iter().position(|c| &key_of(c) == key);
    let pinned: Vec<usize> = st.pinned.iter().filter_map(find).collect();
    push_group(&mut rows, Some("Pinned".into()), &pinned, Some("pinned".into()));
    let recent: Vec<usize> = st.recent.iter().filter(|k| !st.pinned.contains(k)).filter_map(find).collect();
    push_group(&mut rows, Some("Recent".into()), &recent, Some("recent".into()));
    let rest: Vec<usize> = (0..configs.len()).filter(|i| !pinned.contains(i) && !recent.contains(i)).collect();
    let folded = (!pinned.is_empty() || !recent.is_empty()) && configs.len() >= MAX_RECENT;
    if folded && query.is_empty() {
        rows.push(Row::All { count: configs.len(), expanded: st.all_expanded });
        if st.all_expanded {
            let all: Vec<usize> = (0..configs.len()).collect();
            for (kind, label, list) in group_configs(&all, configs) {
                push_group(&mut rows, Some(label), &list, Some(format!("kind:{kind}")));
            }
        }
    } else {
        for (kind, label, list) in group_configs(&rest, configs) {
            push_group(&mut rows, Some(label), &list, Some(format!("kind:{kind}")));
        }
    }
    let current = if query.is_empty() { Some(Vec::new()) } else { fuzzy_match(CURRENT_FILE_LABEL, query) };
    if let Some(indices) = current {
        if !rows.is_empty() {
            rows.push(Row::Section { label: String::new(), group: None, collapsed: false, count: 0 });
        }
        rows.push(Row::Current { indices });
    }
    if !rows.is_empty() {
        rows.push(Row::Section { label: String::new(), group: None, collapsed: false, count: 0 });
    }
    rows.push(Row::Edit);
    rows
}

/// Numeric mnemonics 1–9 for the configurations above "All Configurations".
fn mnemonics(rows: &[Row]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        match r {
            Row::All { .. } => break,
            Row::Config { .. } if out.len() < 9 => out.push((i, out.len() + 1)),
            _ => {}
        }
    }
    out
}

fn first_selectable(rows: &[Row]) -> usize {
    rows.iter().position(|r| !r.is_section()).unwrap_or(0)
}

fn step(rows: &[Row], from: usize, down: bool) -> usize {
    let n = rows.len();
    if n == 0 {
        return 0;
    }
    let mut i = from;
    for _ in 0..n {
        i = if down { (i + 1) % n } else { (i + n - 1) % n };
        if !rows[i].is_section() {
            return i;
        }
    }
    from
}

// ------------------------------------------------------------------ popup

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Opened from the widget: Enter selects.
    Select,
    Run,
    Debug,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Select,
    Run,
    Debug,
    Edit,
}

const H_SEARCH: u32 = 1;
const H_RUN: u32 = 2;
const H_DEBUG: u32 = 3;
const H_MORE: u32 = 4;
const H_STOP: u32 = 5;
const H_RERUN: u32 = 6;
const H_ROW: u32 = 1000;
// Menu actions on the ⋮ configuration (offset by the row).
const M_RUN: u32 = 100;
const M_DEBUG: u32 = 101;
const M_EDIT: u32 = 102;
const M_PIN: u32 = 103;
const M_DELETE: u32 = 104;

pub struct ConfigChooser {
    mode: Mode,
    project: PathBuf,
    configs: Vec<RunConfig>,
    st: ChooserState,
    query: TextField,
    rows: Vec<Row>,
    active: usize,
    scroll: f32,
    anchor: (f32, f32),
    width: f32,
    /// The row whose ⋮ menu is open.
    menu_row: Option<usize>,
    last_mouse: (f32, f32),
    done: bool,
}

fn shift_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

impl ConfigChooser {
    pub fn new(app: &App, mode: Mode, anchor: R) -> Option<Self> {
        let project = app.project.clone()?;
        let configs = runconfig::load(Some(&project));
        let st = ChooserState::load(&project);
        let owner = anchor.w.ceil();
        let name_w = configs.iter().map(|c| app.gfx.measure(&c.name, Font::Ui13)).fold(0.0, f32::max);
        let width = MAX_WIDTH.max(owner).min(MIN_WIDTH.max(owner).max(name_w.ceil() + ROW_CHROME_WIDTH));
        let mut c = Self {
            mode,
            project,
            configs,
            st,
            query: TextField::new("").placeholder("Search configurations"),
            rows: Vec::new(),
            active: 0,
            scroll: 0.0,
            anchor: (anchor.x, anchor.b() + 4.0),
            width,
            menu_row: None,
            last_mouse: app.mouse,
            done: false,
        };
        c.rebuild();
        let sel = c.st.selected.clone();
        c.active = c
            .rows
            .iter()
            .position(|r| match r {
                Row::Config { index, .. } => key_of(&c.configs[*index]) == sel,
                Row::Current { .. } => sel == CURRENT_FILE,
                _ => false,
            })
            .unwrap_or_else(|| first_selectable(&c.rows));
        c.reveal();
        Some(c)
    }

    fn rebuild(&mut self) {
        self.rows = build_rows(&self.configs, &self.query.text, &self.st);
        if self.active >= self.rows.len() || self.rows.get(self.active).is_some_and(Row::is_section) {
            self.active = first_selectable(&self.rows);
        }
    }

    fn reload(&mut self) {
        self.configs = runconfig::load(Some(&self.project));
        self.st = ChooserState::load(&self.project);
        self.rebuild();
    }

    fn executor(&self) -> How {
        match (self.mode, shift_down()) {
            (Mode::Select, _) => How::Select,
            (Mode::Run, false) | (Mode::Debug, true) => How::Run,
            _ => How::Debug,
        }
    }

    fn active_config(&self) -> Option<RunConfig> {
        match self.rows.get(self.active)? {
            Row::Config { index, .. } => self.configs.get(*index).cloned(),
            _ => None,
        }
    }

    fn running(&self, app: &App, c: &RunConfig) -> bool {
        app.run_live(&c.name)
    }

    fn activate(&mut self, app: &mut App, row: usize, how: How) {
        let Some(r) = self.rows.get(row).cloned() else { return };
        match r {
            Row::All { .. } => {
                toggle_all(&self.project);
                self.reload();
            }
            Row::Section { group: Some(g), .. } => {
                toggle_group(&self.project, &g);
                self.reload();
            }
            Row::Section { .. } => {}
            Row::Edit => {
                self.done = true;
                app.pending_action = Some(Action::Cmd("run.configs"));
            }
            Row::Current { .. } => {
                self.done = true;
                select_config(&self.project, CURRENT_FILE);
                match how {
                    How::Run => app.run_current(),
                    How::Debug => app.debug_current(),
                    _ => {}
                }
            }
            Row::Config { index, .. } => {
                let c = &self.configs[index];
                if how == How::Debug && !super::runconfigs::debuggable(c) {
                    app.flash(format!("'{}' can't be debugged", c.name));
                    return;
                }
                self.done = true;
                select_config(&self.project, &key_of(c));
                match how {
                    How::Edit => app.open_run_configs_at(&key_of(c)),
                    How::Run => app.run_config(index, false),
                    How::Debug => app.run_config(index, true),
                    How::Select => {}
                }
            }
        }
    }

    fn open_more(&mut self, app: &mut App, row: usize, at: (f32, f32)) {
        if let Some(Row::Current { .. }) = self.rows.get(row) {
            self.menu_row = Some(row);
            let items = vec![
                MenuItem::new("Run", Action::Dialog(M_RUN)).icon(icons::RUN),
                MenuItem::new("Debug", Action::Dialog(M_DEBUG)).icon(icons::DEBUG),
            ];
            return app.open_menu(items, at.0, at.1);
        }
        let Some(Row::Config { index, .. }) = self.rows.get(row) else { return };
        let c = &self.configs[*index];
        let pinned = self.st.pinned.contains(&key_of(c));
        self.menu_row = Some(row);
        let mut items = vec![MenuItem::new("Run", Action::Dialog(M_RUN)).icon(icons::RUN)];
        if super::runconfigs::debuggable(c) {
            items.push(MenuItem::new("Debug", Action::Dialog(M_DEBUG)).icon(icons::DEBUG));
        }
        items.push(MenuItem::new("Configuration", Action::None).enabled(false));
        items.push(MenuItem::new("Edit…", Action::Dialog(M_EDIT)).icon(icons::EDIT));
        items.push(MenuItem::new(if pinned { "Unpin" } else { "Pin" }, Action::Dialog(M_PIN)).icon(PIN));
        items.push(MenuItem::new("Delete", Action::Dialog(M_DELETE)));
        app.open_menu(items, at.0, at.1);
    }

    fn ask_delete(&mut self, app: &mut App, row: usize) {
        let Some(Row::Config { index, .. }) = self.rows.get(row) else { return };
        let c = self.configs[*index].clone();
        let project = self.project.clone();
        self.done = true;
        app.pending_dialog_after_close(Box::new(ConfirmDialog::new(
            "Confirmation",
            &format!("Are you sure you want to delete {}?", c.name),
            "Delete",
            move |app: &mut App| {
                let mut all = runconfig::load(Some(&project));
                let key = key_of(&c);
                all.retain(|x| key_of(x) != key);
                for x in &mut all {
                    x.compound.retain(|id| *id != c.id);
                }
                if let Err(e) = runconfig::save(&project, &all) {
                    app.flash(format!("Couldn't save run configurations: {e}"));
                    return;
                }
                let st = ChooserState::load(&project);
                if st.selected == key {
                    select_config(&project, CURRENT_FILE);
                }
                for what in ["pinned", "recent"] {
                    let mut v = read_ids(what, &project);
                    v.retain(|k| *k != key);
                    write_ids(what, &project, &v);
                }
                CACHE.with(|c| c.borrow_mut().take());
            },
        )));
    }

    fn list_height(&self) -> f32 {
        self.rows.iter().map(Row::height).sum::<f32>().min(14.0 * ROW)
    }

    fn row_y(&self, i: usize) -> f32 {
        self.rows[..i].iter().map(Row::height).sum()
    }

    fn reveal(&mut self) {
        let y = self.row_y(self.active);
        let h = self.list_height();
        if y < self.scroll {
            self.scroll = y;
        } else if y + ROW > self.scroll + h {
            self.scroll = y + ROW - h;
        }
    }

    fn caption_h(&self) -> f32 {
        if self.mode == Mode::Select { 0.0 } else { 24.0 }
    }

    fn hint_h(&self) -> f32 {
        if self.mode == Mode::Select { 0.0 } else { 22.0 }
    }

    fn total_height(&self) -> f32 {
        self.caption_h() + SEARCH + self.list_height() + self.hint_h() + 6.0
    }

    fn paint_name(&self, app: &mut App, text: &str, indices: &[usize], r: R, font: Font, color: u32) {
        if indices.is_empty() {
            app.gfx.text(text, r, font, color, Align::Left);
            return;
        }
        let w: Vec<u16> = text.encode_utf16().collect();
        if let Some(l) = app.gfx.layout(&w, font, r.h) {
            let mut utf16 = Vec::with_capacity(text.chars().count());
            let mut off = 0u32;
            for ch in text.chars() {
                utf16.push((off, ch.len_utf16() as u32));
                off += ch.len_utf16() as u32;
            }
            for &i in indices {
                if let Some((s, n)) = utf16.get(i) {
                    app.gfx.color_range(&l, *s, *n, app.theme.accent);
                }
            }
            app.gfx.clip(r);
            app.gfx.draw_layout(&l, r.x, r.y, color);
            app.gfx.unclip();
        }
    }
}

impl Dialog for ConfigChooser {
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(R::new(self.anchor.0, self.anchor.1, 1.0, 1.0))
    }
    fn title(&self) -> String {
        "Run/Debug Configurations".into()
    }
    fn size(&self) -> (f32, f32) {
        (self.width, self.total_height())
    }

    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let dark = t.dark;
        // Hover selects (only when the pointer actually moved, so keys keep working).
        if app.mouse != self.last_mouse {
            self.last_mouse = app.mouse;
            if let Some(Hit::Dialog(id)) = app.hover
                && id >= H_ROW
                && app.menu.is_none()
            {
                let i = (id - H_ROW) as usize;
                if self.rows.get(i).is_some_and(|r| !r.is_section()) {
                    self.active = i;
                }
            }
        }
        let mut y = body.y;
        let how = self.executor();
        if self.mode != Mode::Select {
            let cap = if how == How::Debug { "Debug" } else { "Run" };
            app.gfx.text(
                cap,
                R::new(body.x + 10.0, y + 6.0, body.w - 20.0, 18.0),
                Font::Ui13Bold,
                t.fg_secondary,
                Align::Left,
            );
            y += self.caption_h();
        }
        // Search field (bare, like IDEA's popup search).
        let sr = R::new(body.x, y, body.w, SEARCH);
        app.gfx.icon(icons::SEARCH, dark, sr.x + 17.0, sr.y + 13.0, 14.0);
        let fr = R::new(sr.x + 37.0, sr.y + 7.0, sr.w - 48.0, 26.0);
        {
            let f = &mut self.query;
            let font = Font::Ui13;
            app.gfx.clip(fr);
            if f.text.is_empty() {
                app.gfx.text(&f.placeholder, fr, font, t.fg_faint, Align::Left);
            } else {
                app.gfx.text(&f.text, fr, font, t.fg_strong, Align::Left);
            }
            if app.caret_on {
                let cx = app.gfx.measure(&f.text[..f.caret.min(f.text.len())], font);
                app.gfx.fill(R::new(fr.x + cx, fr.y + 5.0, 1.0, fr.h - 10.0), t.caret);
            }
            app.gfx.unclip();
        }
        app.push_hit(sr, Hit::Dialog(H_SEARCH));
        app.gfx.fill(R::new(body.x, sr.b() - 1.0, body.w, 1.0), t.border_popup);
        y = sr.b();
        // List.
        let lh = self.list_height();
        let list = R::new(body.x, y, body.w, lh);
        let content: f32 = self.rows.iter().map(Row::height).sum();
        self.scroll = self.scroll.clamp(0.0, (content - lh).max(0.0));
        let numbers =
            if self.mode == Mode::Select || !self.query.text.is_empty() { Vec::new() } else { mnemonics(&self.rows) };
        app.gfx.clip(list);
        let mut ry = list.y - self.scroll;
        for i in 0..self.rows.len() {
            let row = self.rows[i].clone();
            let h = row.height();
            if ry + h < list.y {
                ry += h;
                continue;
            }
            if ry > list.b() {
                break;
            }
            let rr = R::new(list.x + 6.0, ry, list.w - 12.0, h);
            let inner = R::new(rr.x + 9.0, ry, rr.w - 18.0, h);
            let active = i == self.active;
            match &row {
                Row::Section { label, group, collapsed, count } => {
                    if label.is_empty() {
                        app.gfx.fill(R::new(rr.x + 4.0, ry + 4.0, rr.w - 8.0, 1.0), t.border_popup);
                    } else {
                        let mut x = inner.x;
                        if group.is_some() {
                            let hover = app.hover == Some(Hit::Dialog(H_ROW + i as u32));
                            app.gfx.icon(
                                if *collapsed { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN },
                                dark,
                                x - 2.0,
                                ry + 5.5,
                                13.0,
                            );
                            x += 16.0;
                            let col = if hover { t.fg_secondary } else { t.fg_muted };
                            app.gfx.text(label, R::new(x, ry, inner.r() - x, h), Font::Ui12, col, Align::Left);
                            let lw = app.gfx.measure(label, Font::Ui12);
                            app.gfx.text(
                                &count.to_string(),
                                R::new(x + lw + 6.0, ry, 40.0, h),
                                Font::Ui12,
                                t.fg_faint,
                                Align::Left,
                            );
                            app.push_hit(rr, Hit::Dialog(H_ROW + i as u32));
                        } else {
                            app.gfx.text(label, inner, Font::Ui12, t.fg_muted, Align::Left);
                        }
                    }
                }
                _ => {
                    if active {
                        app.gfx.fill_round(rr, 4.0, t.tree_selected);
                    }
                    app.push_hit(rr, Hit::Dialog(H_ROW + i as u32));
                    let sel = &self.st.selected;
                    match &row {
                        Row::Edit => {
                            // Text only, like Current File (PyCharm).
                            app.gfx.text(
                                "Edit Configurations…",
                                R::new(inner.x + 19.0, ry, inner.w - 19.0, h),
                                Font::Ui13,
                                t.fg_secondary,
                                Align::Left,
                            );
                        }
                        Row::Current { indices } => {
                            let selected = sel.is_empty();
                            let f = if selected { Font::Ui13Bold } else { Font::Ui13 };
                            self.paint_name(
                                app,
                                CURRENT_FILE_LABEL,
                                indices,
                                R::new(inner.x + 19.0, ry, inner.w - 19.0, h),
                                f,
                                t.fg_strong,
                            );
                            if active {
                                let b = R::new(inner.r() - 16.0, ry + 2.0, 20.0, 20.0);
                                if app.hover == Some(Hit::Dialog(H_MORE)) {
                                    app.gfx.fill_round(b, 4.0, t.toolbar_hover);
                                }
                                app.gfx.icon(icons::MORE_V, dark, b.x + 3.5, ry + 5.5, 13.0);
                                app.push_hit(b, Hit::Dialog(H_MORE));
                            }
                        }
                        Row::All { count, expanded } => {
                            app.gfx.icon(
                                if *expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT },
                                dark,
                                inner.x,
                                ry + 5.5,
                                13.0,
                            );
                            app.gfx.text(
                                "All Configurations",
                                R::new(inner.x + 19.0, ry, inner.w - 19.0, h),
                                Font::Ui13,
                                t.fg_secondary,
                                Align::Left,
                            );
                            let lw = app.gfx.measure("All Configurations", Font::Ui13);
                            app.gfx.text(
                                &count.to_string(),
                                R::new(inner.x + 19.0 + lw + 6.0, ry, 40.0, h),
                                Font::Ui13,
                                t.fg_faint,
                                Align::Left,
                            );
                        }
                        Row::Config { index, indices } => {
                            let c = self.configs[*index].clone();
                            let running = self.running(app, &c);
                            let mut x = inner.x;
                            app.gfx.icon(super::runconfigs::config_icon(&c), dark, x, ry + 5.5, 13.0);
                            if running {
                                app.gfx.ellipse(x + 12.0, ry + 17.0, 3.5, t.popup);
                                app.gfx.ellipse(x + 12.0, ry + 17.0, 3.0, t.success);
                            }
                            x += 19.0;
                            if let Some((_, n)) = numbers.iter().find(|(r, _)| *r == i) {
                                app.gfx.text(
                                    &n.to_string(),
                                    R::new(x, ry, 10.0, h),
                                    Font::Ui12,
                                    t.fg_muted,
                                    Align::Left,
                                );
                                x += 14.0;
                            }
                            let actions_w = if active { 62.0 } else { 0.0 };
                            let target = c
                                .values
                                .get("$target")
                                .filter(|v| !v.is_empty() && *v != "local")
                                .map(|v| format!("@ {v}"));
                            let tag_w = |app: &App, s: &str| app.gfx.measure(s, Font::Ui12) + 6.0;
                            let mut tags: Vec<String> = Vec::new();
                            if let Some(tg) = &target {
                                tags.push(tg.clone());
                            }
                            tags.push("user".into());
                            let tags_w: f32 = tags.iter().map(|s| tag_w(app, s).min(inner.w * 0.35)).sum();
                            let name_w = app
                                .gfx
                                .measure(&c.name, Font::Ui13)
                                .min(inner.r() - x - tags_w - actions_w - 4.0)
                                .max(20.0);
                            let selected = *sel == key_of(&c);
                            let f = if selected { Font::Ui13Bold } else { Font::Ui13 };
                            self.paint_name(
                                app,
                                &c.name,
                                indices,
                                R::new(x, ry, name_w + 2.0, h),
                                f,
                                if selected { t.fg_strong } else { t.fg },
                            );
                            x = inner.r() - actions_w - tags_w + 6.0;
                            for s in &tags {
                                let w = tag_w(app, s).min(inner.w * 0.35);
                                app.gfx.text(s, R::new(x, ry, w, h), Font::Ui12, t.fg_faint, Align::Left);
                                x += w;
                            }
                            if active {
                                let mut bx = inner.r() - 56.0;
                                let btn = |app: &mut App, bx: f32, ic: Icon, id: u32, enabled: bool| {
                                    let b = R::new(bx, ry + 2.0, 20.0, 20.0);
                                    if enabled && app.hover == Some(Hit::Dialog(id)) {
                                        app.gfx.fill_round(b, 4.0, t.toolbar_hover);
                                    }
                                    app.gfx.icon(ic, dark, bx + 3.5, ry + 5.5, 13.0);
                                    app.push_hit(b, Hit::Dialog(id));
                                };
                                if running {
                                    btn(app, bx, icons::RERUN, H_RERUN, true);
                                    bx += 20.0;
                                    btn(app, bx, icons::STOP, H_STOP, true);
                                } else {
                                    btn(app, bx, icons::RUN, H_RUN, true);
                                    bx += 20.0;
                                    if super::runconfigs::debuggable(&c) {
                                        btn(app, bx, icons::DEBUG, H_DEBUG, true);
                                    }
                                }
                                bx += 20.0;
                                btn(app, bx, icons::MORE_V, H_MORE, true);
                            }
                        }
                        Row::Section { .. } => {}
                    }
                }
            }
            ry += h;
        }
        app.gfx.unclip();
        if content > lh {
            app.ui_vscroll(R::new(list.r() - 8.0, list.y, 6.0, lh), content, self.scroll, None);
        }
        y = list.b();
        if self.mode != Mode::Select {
            app.gfx.fill(R::new(body.x, y, body.w, 1.0), t.border_popup);
            let hint = if self.mode == Mode::Run {
                "Hold Shift to Debug, F4 to edit, Delete to remove"
            } else {
                "Hold Shift to Run, F4 to edit, Delete to remove"
            };
            app.gfx.text(
                hint,
                R::new(body.x + 10.0, y + 4.0, body.w - 20.0, 18.0),
                Font::Ui12,
                t.fg_faint,
                Align::Left,
            );
        }
    }

    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let _ = clicks;
        match id {
            H_RUN | H_DEBUG | H_RERUN => {
                let how = if id == H_DEBUG { How::Debug } else { How::Run };
                if id == H_RERUN {
                    if let Some(c) = self.active_config().filter(|c| app.run_live(&c.name)) {
                        let name = c.name.clone();
                        let at = crate::model::runconfig::load(app.project.as_deref()).iter().position(|x| x.id == c.id);
                        self.done = true;
                        return super::runopts::confirm_rerun(app, &name.clone(), move |a| {
                            a.stop_run_named(&name, true);
                            if let Some(i) = at { a.run_config(i, false); }
                        });
                    }
                }
                self.activate(app, self.active, how);
            }
            H_STOP => {
                // The row's Stop ends that configuration only, not every run and debugger.
                match self.active_config() {
                    Some(c) => app.stop_run_named(&c.name, false),
                    None => app.stop_all(),
                }
            }
            H_MORE => self.open_more(app, self.active, (x, y)),
            i if i >= H_ROW => {
                let row = (i - H_ROW) as usize;
                if self.rows.get(row).is_some_and(|r| !r.is_section()) {
                    self.active = row;
                }
                let how = self.executor();
                self.activate(app, row, how);
            }
            _ => {}
        }
    }

    fn action(&mut self, app: &mut App, id: u32) {
        let Some(row) = self.menu_row.take() else { return };
        match id {
            M_RUN => self.activate(app, row, How::Run),
            M_DEBUG => self.activate(app, row, How::Debug),
            M_EDIT => self.activate(app, row, How::Edit),
            M_PIN => {
                if let Some(Row::Config { index, .. }) = self.rows.get(row) {
                    toggle_pinned(&self.project, &key_of(&self.configs[*index]));
                    self.reload();
                }
            }
            M_DELETE => self.ask_delete(app, row),
            _ => {}
        }
    }

    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let k = VIRTUAL_KEY(vk);
        match k {
            VK_RETURN => {
                let how = if self.mode != Mode::Select {
                    self.executor()
                } else if m.shift {
                    How::Debug
                } else if m.alt {
                    How::Run
                } else {
                    How::Select
                };
                self.activate(app, self.active, how);
                true
            }
            VK_UP | VK_DOWN => {
                self.active = step(&self.rows, self.active, k == VK_DOWN);
                self.reveal();
                true
            }
            VK_PRIOR | VK_NEXT => {
                for _ in 0..10 {
                    self.active = step(&self.rows, self.active, k == VK_NEXT);
                }
                self.reveal();
                true
            }
            VK_RIGHT
                if self.query.caret == self.query.text.len()
                    && matches!(self.rows.get(self.active), Some(Row::Config { .. })) =>
            {
                let ry = self.caption_h() + 34.0 + self.row_y(self.active) - self.scroll;
                let at = (self.anchor.0.min(app.width - self.width) + self.width - 30.0, self.anchor.1 + ry);
                self.open_more(app, self.active, at);
                true
            }
            VK_F4 if matches!(self.rows.get(self.active), Some(Row::Config { .. })) => {
                self.activate(app, self.active, How::Edit);
                true
            }
            VK_DELETE
                if self.query.caret == self.query.text.len()
                    && matches!(self.rows.get(self.active), Some(Row::Config { .. })) =>
            {
                self.ask_delete(app, self.active);
                true
            }
            VK_SHIFT => true,
            _ => {
                if k == VK_ESCAPE {
                    return false;
                }
                let before = self.query.text.clone();
                let used = self.query.key(vk, m, app.hwnd);
                if self.query.text != before {
                    self.active = usize::MAX;
                    self.scroll = 0.0;
                    self.rebuild();
                }
                used
            }
        }
    }

    fn char(&mut self, app: &mut App, ch: char) -> bool {
        // IDEA: 1–9 start the Nth configuration while the search is empty.
        if self.mode != Mode::Select && self.query.text.is_empty() && ('1'..='9').contains(&ch) {
            let n = ch as usize - '0' as usize;
            if let Some((row, _)) = mnemonics(&self.rows).into_iter().find(|(_, k)| *k == n) {
                let how = self.executor();
                self.activate(app, row, how);
                return true;
            }
        }
        if ch.is_control() {
            return false;
        }
        self.query.char(ch);
        self.active = usize::MAX;
        self.scroll = 0.0;
        self.rebuild();
        true
    }

    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, lines: f32) {
        self.scroll = (self.scroll + lines * ROW * 3.0).max(0.0);
    }

    fn text_cursor(&self, id: u32) -> bool {
        id == H_SEARCH
    }

    fn done(&self) -> bool {
        self.done
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

// ------------------------------------------------------------ workbench glue

impl App {
    /// Opens the chooser under the run widget (`Select`) or for Alt+Shift+F10 / F9.
    pub fn open_config_chooser(&mut self, mode: Mode) {
        if self.project.is_none() {
            self.flash("Open a project first");
            return;
        }
        let anchor = self.hit_rect(Hit::RunConfig);
        let anchor = if anchor.w > 0.0 { anchor } else { R::new((self.width / 2.0 - 150.0).round(), 8.0, 0.0, 30.0) };
        if let Some(c) = ConfigChooser::new(self, mode, anchor) {
            self.open_dialog(Box::new(c));
        }
    }

    /// Run (Shift+F10) / Debug (Shift+F9) the selected configuration, or the current file.
    pub fn run_selected(&mut self, debug: bool) {
        let sel = self.project.clone().and_then(|p| selected(&p));
        match sel {
            Some((i, _)) => self.run_config(i, debug),
            None if debug => self.debug_current(),
            None => self.run_current(),
        }
    }

    /// Name and icon shown in the run widget.
    pub fn run_widget(&self) -> Option<(String, Icon)> {
        let p = self.project.as_ref()?;
        selected(p).map(|(_, c)| (c.name.clone(), super::runconfigs::config_icon(&c)))
    }

    /// Opens Edit Configurations with one configuration selected.
    pub fn open_run_configs_at(&mut self, key: &str) {
        let mut d = super::runconfigs::RunConfigsDialog::new(self);
        d.select_key(key);
        self.pending_dialog_after_close(Box::new(d));
    }

    /// Opens `d` once the current dialog (the chooser) has closed.
    pub fn pending_dialog_after_close(&mut self, d: Box<dyn Dialog>) {
        self.open_dialog(d);
    }

    /// Called after a configuration starts (Recent group).
    pub fn note_config_started(&mut self, c: &RunConfig) {
        if let Some(p) = self.project.clone() {
            mark_recent(&p, &key_of(c));
        }
    }
}

#[allow(dead_code)]
fn _tool_unused(_: Tool) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(name: &str, kind: &str, id: &str) -> RunConfig {
        RunConfig { name: name.into(), kind: kind.into(), id: id.into(), ..Default::default() }
    }

    fn labels(rows: &[Row], configs: &[RunConfig]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Section { label, .. } if label.is_empty() => "---".into(),
                Row::Section { label, collapsed, count, .. } => {
                    format!("[{label}{} {count}]", if *collapsed { "+" } else { "" })
                }
                Row::Config { index, .. } => configs[*index].name.clone(),
                Row::All { count, expanded } => format!("All {count}{}", if *expanded { "v" } else { ">" }),
                Row::Current { .. } => "Current File".into(),
                Row::Edit => "Edit".into(),
            })
            .collect()
    }

    #[test]
    fn empty_project_has_current_file_and_edit() {
        let rows = build_rows(&[], "", &ChooserState::default());
        assert_eq!(labels(&rows, &[]), ["Current File", "---", "Edit"]);
    }

    #[test]
    fn groups_by_kind_then_current_file() {
        let c = vec![cfg("odoo", "python", "a"), cfg("tests", "pytest", "b"), cfg("api", "python", "c")];
        let rows = build_rows(&c, "", &ChooserState::default());
        assert_eq!(
            labels(&rows, &c),
            ["[Python 2]", "odoo", "api", "[pytest 1]", "tests", "---", "Current File", "---", "Edit"]
        );
    }

    #[test]
    fn pinned_and_recent_lead_and_fold_the_rest() {
        let c: Vec<RunConfig> = (0..6).map(|i| cfg(&format!("c{i}"), "python", &format!("id{i}"))).collect();
        let st =
            ChooserState { pinned: vec!["id3".into()], recent: vec!["id5".into(), "id3".into()], ..Default::default() };
        let rows = build_rows(&c, "", &st);
        assert_eq!(
            labels(&rows, &c),
            ["[Pinned 1]", "c3", "[Recent 1]", "c5", "All 6>", "---", "Current File", "---", "Edit"]
        );
        let st = ChooserState { all_expanded: true, ..st };
        let rows = build_rows(&c, "", &st);
        assert_eq!(labels(&rows, &c)[4..7], ["All 6v".to_string(), "[Python 6]".into(), "c0".into()]);
    }

    #[test]
    fn collapsed_group_hides_rows_but_search_finds_them() {
        let c = vec![cfg("odoo", "python", "a"), cfg("tests", "pytest", "b")];
        let st = ChooserState { collapsed: vec!["kind:python".into()], ..Default::default() };
        assert_eq!(
            labels(&build_rows(&c, "", &st), &c)[..3],
            ["[Python+ 1]".to_string(), "[pytest 1]".into(), "tests".into()]
        );
        let rows = build_rows(&c, "od", &st);
        assert_eq!(labels(&rows, &c), ["[Python 1]", "odoo", "---", "Edit"]);
    }

    #[test]
    fn fuzzy_match_indices_and_current_file() {
        assert_eq!(fuzzy_match("Odoo server", "osv"), Some(vec![0, 5, 8]));
        assert_eq!(fuzzy_match("Odoo", "x"), None);
        assert_eq!(fuzzy_match("Ghi chú", "CHÚ"), Some(vec![4, 5, 6]));
        let rows = build_rows(&[], "cur", &ChooserState::default());
        assert_eq!(labels(&rows, &[]), ["Current File", "---", "Edit"]);
    }

    #[test]
    fn keyboard_skips_sections_and_wraps() {
        let c = vec![cfg("a", "python", "a"), cfg("b", "pytest", "b")];
        let rows = build_rows(&c, "", &ChooserState::default());
        let first = first_selectable(&rows);
        assert_eq!(rows[first], Row::Config { index: 0, indices: vec![] });
        let n = step(&rows, first, true);
        assert_eq!(rows[n], Row::Config { index: 1, indices: vec![] });
        let last = step(&rows, first, false);
        assert_eq!(rows[last], Row::Edit);
        assert_eq!(mnemonics(&rows).len(), 2);
    }

    #[test]
    fn state_round_trip_and_recent_order() {
        let dir = std::env::temp_dir().join(format!("osiris-chooser-{}", std::process::id()));
        let p = dir.as_path();
        select_config(p, "id2");
        mark_recent(p, "a");
        mark_recent(p, "b");
        mark_recent(p, "a");
        mark_recent(p, CURRENT_FILE);
        toggle_pinned(p, "x");
        let st = ChooserState::load(p);
        assert_eq!(st.selected, "id2");
        assert_eq!(st.recent, ["a", "b"]);
        assert_eq!(st.pinned, ["x"]);
        toggle_pinned(p, "x");
        assert!(ChooserState::load(p).pinned.is_empty());
        for _ in 0..7 {
            mark_recent(p, &format!("r{}", rand_ish()));
        }
        assert_eq!(ChooserState::load(p).recent.len(), MAX_RECENT);
    }

    fn rand_ish() -> u128 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    }
}
