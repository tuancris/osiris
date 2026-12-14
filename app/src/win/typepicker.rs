//! "Add New Configuration": the searchable list of configuration types the `+`
//! of Run/Debug Configurations opens, ported from OpenIDEA's
//! `features/run/AddConfigPopup.tsx` (types by label, grouped ones such as
//! Docker under a section header, fuzzy search, hover selects, Enter adds).

use super::app::{App, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::ui::TextField;
use crate::icons;
use crate::model::runtypes::{RunType, all};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const ROW: f32 = 24.0;
const WIDTH: f32 = 280.0;
const MAX_ROWS: usize = 30;
/// Hit ids (inside the owning dialog's id space).
pub const H_SEARCH: u32 = 3_000_000;
pub const H_AREA: u32 = 3_000_001;
pub const H_ROW: u32 = 3_100_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Group(&'static str),
    Type { index: usize, indices: Vec<usize>, nested: bool },
}

/// The rows for `query`: types sorted by label, each group placed (by its own
/// label) among them with its members nested under it. A group whose name
/// matches keeps all its members.
pub fn rows(types: &[RunType], query: &str) -> Vec<Row> {
    let q = query.trim();
    let fuzzy = |s: &str| super::runchooser::fuzzy_match(s, q);
    let matches = |t: &RunType| -> Option<Vec<usize>> {
        if q.is_empty() {
            return Some(vec![]);
        }
        fuzzy(t.label).or_else(|| t.group.and_then(|g| fuzzy(g)).map(|_| vec![]))
    };
    // (sort label, group, type index)
    let mut entries: Vec<(&str, Option<&'static str>, Option<usize>)> = vec![];
    for (i, t) in types.iter().enumerate() {
        match t.group {
            None => entries.push((t.label, None, Some(i))),
            Some(g) if !entries.iter().any(|e| e.1 == Some(g) && e.2.is_none()) => entries.push((g, Some(g), None)),
            Some(_) => {}
        }
    }
    entries.sort_by_key(|e| e.0.to_lowercase());
    let mut out = vec![];
    for (_, group, index) in entries {
        if let Some(i) = index {
            if let Some(indices) = matches(&types[i]) {
                out.push(Row::Type { index: i, indices, nested: false });
            }
            continue;
        }
        let g = group.unwrap();
        let mut members: Vec<(usize, Vec<usize>)> =
            types.iter().enumerate().filter(|(_, t)| t.group == Some(g)).filter_map(|(i, t)| matches(t).map(|m| (i, m))).collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by_key(|(i, _)| types[*i].label.to_lowercase());
        out.push(Row::Group(g));
        out.extend(members.into_iter().map(|(index, indices)| Row::Type { index, indices, nested: true }));
    }
    out
}

fn selectable(rows: &[Row], i: usize) -> bool {
    matches!(rows.get(i), Some(Row::Type { .. }))
}

fn first(rows: &[Row]) -> usize {
    (0..rows.len()).find(|&i| selectable(rows, i)).unwrap_or(0)
}

/// Next selectable row from `from` (wrapping), like OpenIDEA's `listNavigate`.
fn step(rows: &[Row], from: usize, down: bool, by: usize) -> usize {
    let n = rows.len();
    if n == 0 {
        return 0;
    }
    let mut i = from;
    let mut moved = 0;
    for _ in 0..n * 2 {
        i = if down { (i + 1) % n } else { (i + n - 1) % n };
        if selectable(rows, i) {
            moved += 1;
            if moved >= by {
                return i;
            }
        }
    }
    from
}

pub struct TypePicker {
    query: TextField,
    rows: Vec<Row>,
    active: usize,
    scroll: f32,
    at: (f32, f32),
    last_mouse: (f32, f32),
    list: R,
}

impl TypePicker {
    pub fn new(app: &App, x: f32, y: f32) -> Self {
        let mut query = TextField::default();
        query.placeholder = "Search types".into();
        let rows = rows(all(), "");
        let active = first(&rows);
        Self { query, rows, active, scroll: 0.0, at: (x, y), last_mouse: app.mouse, list: R::default() }
    }

    fn refilter(&mut self) {
        self.rows = rows(all(), &self.query.text);
        self.active = first(&self.rows);
        self.scroll = 0.0;
    }

    fn reveal(&mut self) {
        let top = self.active as f32 * ROW;
        if top < self.scroll {
            self.scroll = top;
        } else if top + ROW > self.scroll + self.list.h {
            self.scroll = top + ROW - self.list.h;
        }
    }

    /// The type under row `i`, if it is one.
    fn type_at(&self, i: usize) -> Option<&'static RunType> {
        match self.rows.get(i) {
            Some(Row::Type { index, .. }) => all().get(*index),
            _ => None,
        }
    }

    pub fn paint(&mut self, app: &mut App) {
        let t = app.theme;
        let dark = t.dark;
        if app.mouse != self.last_mouse {
            self.last_mouse = app.mouse;
            if let Some(Hit::Dialog(id)) = app.hover
                && id >= H_ROW
                && selectable(&self.rows, (id - H_ROW) as usize)
            {
                self.active = (id - H_ROW) as usize;
            }
        }
        let caption = 30.0;
        let search = 34.0;
        let n = self.rows.len().clamp(1, MAX_ROWS);
        let avail = (app.height - self.at.1 - 12.0 - caption - search - 6.0).max(ROW * 4.0);
        let lh = (n as f32 * ROW).min((avail / ROW).floor() * ROW);
        let h = caption + search + lh + 6.0;
        let x = self.at.0.min(app.width - WIDTH - 8.0).max(4.0);
        let y = self.at.1.min(app.height - h - 8.0).max(4.0);
        let r = R::new(x, y, WIDTH, h);
        for i in 1..=4 {
            let s = i as f32 * 2.0;
            app.gfx.fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 2.0, r.w + s, r.h + s), 8.0 + s / 2.0, 0x00000014);
        }
        app.gfx.fill_round(r, 8.0, t.popup);
        app.gfx.stroke_round(r, 8.0, t.border_popup, 1.0);
        app.hit(r, Hit::Dialog(H_AREA));
        app.gfx.text("Add New Configuration", R::new(r.x + 12.0, r.y + 8.0, r.w - 24.0, 20.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        // Search (bare, like the popup search of IDEA).
        let sr = R::new(r.x, r.y + caption, r.w, search);
        app.gfx.icon(icons::SEARCH, dark, sr.x + 12.0, sr.y + 9.0, 16.0);
        let fr = R::new(sr.x + 34.0, sr.y + 4.0, sr.w - 46.0, 26.0);
        app.gfx.clip(fr);
        if self.query.text.is_empty() {
            app.gfx.text(&self.query.placeholder, fr, Font::Ui13, t.fg_faint, Align::Left);
        } else {
            app.gfx.text(&self.query.text, fr, Font::Ui13, t.fg_strong, Align::Left);
        }
        if app.caret_on {
            let cx = app.gfx.measure(&self.query.text[..self.query.caret.min(self.query.text.len())], Font::Ui13);
            app.gfx.fill(R::new(fr.x + cx, fr.y + 5.0, 1.0, fr.h - 10.0), t.caret);
        }
        app.gfx.unclip();
        app.hit(sr, Hit::Dialog(H_SEARCH));
        app.gfx.fill(R::new(r.x, sr.b() - 1.0, r.w, 1.0), t.border_popup);
        // List.
        let list = R::new(r.x, sr.b() + 2.0, r.w, lh);
        self.list = list;
        let content = self.rows.len() as f32 * ROW;
        self.scroll = self.scroll.clamp(0.0, (content - lh).max(0.0));
        if self.rows.is_empty() {
            app.gfx.text("Nothing found", R::new(list.x + 12.0, list.y, list.w - 24.0, ROW), Font::Ui13, t.fg_muted, Align::Left);
            return;
        }
        app.gfx.clip(list);
        for (i, row) in self.rows.iter().enumerate() {
            let ry = list.y + i as f32 * ROW - self.scroll;
            if ry + ROW < list.y || ry > list.b() {
                continue;
            }
            let rr = R::new(list.x + 6.0, ry, list.w - 12.0, ROW);
            match row {
                Row::Group(label) => {
                    app.gfx.text(label, R::new(rr.x + 8.0, ry, rr.w - 16.0, ROW), Font::Ui12, t.fg_muted, Align::Left);
                }
                Row::Type { index, indices, nested } => {
                    let ty = &all()[*index];
                    let active = i == self.active;
                    if active {
                        app.gfx.fill_round(rr, 4.0, t.selection);
                    }
                    let mut tx = rr.x + 8.0 + if *nested { 16.0 } else { 0.0 };
                    app.gfx.icon(icons::run_type(ty.icon), dark, tx, ry + 4.0, 16.0);
                    tx += 22.0;
                    let lr = R::new(tx, ry, rr.r() - tx - 6.0, ROW);
                    app.gfx.text(ty.label, lr, Font::Ui13, t.fg_strong, Align::Left);
                    // Matched characters, like HighlightedText.
                    for &ci in indices {
                        let Some((b, ch)) = ty.label.char_indices().nth(ci) else { continue };
                        let off = app.gfx.measure(&ty.label[..b], Font::Ui13);
                        let s = ch.to_string();
                        let w = app.gfx.measure(&s, Font::Ui13);
                        app.gfx.fill(R::new(lr.x + off, ry + 4.0, w, ROW - 8.0), (t.accent & 0xffffff00) | 0x40);
                        app.gfx.text(&s, R::new(lr.x + off, ry, w + 2.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                    }
                    app.hit(R::new(rr.x, ry.max(list.y), rr.w, (ry + ROW).min(list.b()) - ry.max(list.y)), Hit::Dialog(H_ROW + i as u32));
                }
            }
        }
        app.gfx.unclip();
        if content > lh {
            app.ui_vscroll(R::new(r.r() - 8.0, list.y, 6.0, lh), content, self.scroll, None);
        }
    }

    pub fn wheel(&mut self, lines: f32) {
        self.scroll = (self.scroll + lines * ROW * 3.0).max(0.0);
    }

    /// A click on one of the picker's hits; `Some` when a type was picked.
    pub fn click(&mut self, id: u32) -> Option<&'static RunType> {
        if id >= H_ROW {
            return self.type_at((id - H_ROW) as usize);
        }
        None
    }

    /// `Err(())`: the popup closes (Escape); `Ok(Some)`: a type was picked.
    pub fn key(&mut self, vk: u16, m: &Mods, hwnd: windows::Win32::Foundation::HWND) -> Result<Option<&'static RunType>, ()> {
        let page = ((self.list.h / ROW) as usize).saturating_sub(1).max(1);
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => return Err(()),
            VK_RETURN => return Ok(self.type_at(self.active)),
            VK_DOWN => self.active = step(&self.rows, self.active, true, 1),
            VK_UP => self.active = step(&self.rows, self.active, false, 1),
            VK_NEXT => self.active = step(&self.rows, self.active, true, page),
            VK_PRIOR => self.active = step(&self.rows, self.active, false, page),
            VK_HOME if m.ctrl => self.active = first(&self.rows),
            VK_END if m.ctrl => self.active = (0..self.rows.len()).rev().find(|&i| selectable(&self.rows, i)).unwrap_or(0),
            _ => {
                let before = self.query.text.clone();
                self.query.key(vk, m, hwnd);
                if self.query.text != before {
                    self.refilter();
                }
                return Ok(None);
            }
        }
        self.reveal();
        Ok(None)
    }

    pub fn char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.query.char(ch) {
            self.refilter();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Group(g) => format!("[{g}]"),
                Row::Type { index, nested, .. } => format!("{}{}", if *nested { "  " } else { "" }, all()[*index].label),
            })
            .collect()
    }

    #[test]
    fn groups_sit_among_types_with_members_nested() {
        let l = labels(&rows(all(), ""));
        assert_eq!(l[0], ".NET Project");
        assert_eq!(&l[1..4], ["Application", "Attach to Godot", "Attach to Node.js"]);
        let d = l.iter().position(|s| s == "[Docker]").unwrap();
        assert_eq!(l[d - 1], "Django tests");
        assert_eq!(&l[d + 1..d + 4], ["  Docker Compose", "  Docker Image", "  Dockerfile"]);
        assert_eq!(l[d + 4], "dotnet test");
        assert!(l.contains(&"[Servers]".to_string()) && l.contains(&"  Tomcat Server".to_string()));
        assert_eq!(l.iter().filter(|s| !s.starts_with('[')).count(), all().len());
    }

    #[test]
    fn search_filters_and_group_name_keeps_members() {
        let l = labels(&rows(all(), "docker"));
        assert_eq!(l, ["[Docker]", "  Docker Compose", "  Docker Image", "  Dockerfile"]);
        let l = labels(&rows(all(), "remote"));
        assert!(l.contains(&"Go Remote".to_string()) && l.contains(&"Remote JVM Debug".to_string()));
        assert!(rows(all(), "zzzqqq").is_empty());
    }

    #[test]
    fn keyboard_skips_group_headers_and_wraps() {
        let r = rows(all(), "docker");
        assert_eq!(first(&r), 1);
        assert_eq!(step(&r, 3, true, 1), 1);
        assert_eq!(step(&r, 1, false, 1), 3);
    }
}
