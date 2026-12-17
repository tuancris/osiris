//! Diff viewer (side-by-side and unified), shared by Commit, Git Log, Local
//! History and Compare actions. Owned by the diff work stream; other code only
//! calls [`open_diff`].

pub(crate) mod algo;
pub mod merge;
use super::app::App;
use std::path::PathBuf;

/// One side of a comparison.
#[derive(Clone, Debug, Default)]
pub struct DiffSide {
    /// Header title, e.g. "HEAD (27f72aa)", "Your version", "Staged".
    pub title: String,
    /// Full file text of this side ("" for an added/deleted file).
    pub text: String,
}

/// A comparison of one file. `files` in [`DiffSet`] lets the viewer step
/// between files (F7 / Shift+F7 style "next/previous file").
#[derive(Clone, Debug, Default)]
pub struct DiffRequest {
    /// Project-relative or absolute path, used for the tab title and syntax colours.
    pub path: PathBuf,
    pub left: DiffSide,
    pub right: DiffSide,
    /// The right side is the working-tree file and may be edited in place.
    pub right_editable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DiffSet {
    pub title: String,
    pub files: Vec<DiffRequest>,
    pub selected: usize,
}

use super::{
    app::Hit,
    gfx::{Align, Font, R},
    input::Mods,
    panel::Dialog,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
pub fn open_diff(app: &mut App, set: DiffSet) {
    open_view(app,set,false)
}
pub fn open_preview(app:&mut App,set:DiffSet){open_view(app,set,true)}
fn open_view(app:&mut App,set:DiffSet,preview:bool){
    if set.selected >= set.files.len() {
        app.flash("No differences");
        return;
    }
    let mut v = Viewer {
        set, preview,
        offsets: Default::default(),
        rows: vec![],
        changes: vec![],
        top: 0,
        offset: 0,
        policy: 0,
        unified: false,
        done: false,
    };
    v.rebuild();
    app.open_dialog(Box::new(v))
}
type Row = (Option<usize>, Option<usize>, bool);
struct Viewer {
    preview:bool,
    set: DiffSet,
    offsets: [Vec<std::ops::Range<usize>>; 2],
    rows: Vec<Row>,
    changes: Vec<usize>,
    top: usize,
    offset: usize,
    policy: usize,
    unified: bool,
    done: bool,
}
impl Viewer {
    fn rebuild(&mut self) {
        let f = &self.set.files[self.set.selected];
        let a = algo::lines(&f.left.text);
        let b = algo::lines(&f.right.text);
        for (i, (src, parts)) in [(&f.left.text, &a), (&f.right.text, &b)].into_iter().enumerate() {
            self.offsets[i] = parts
                .iter()
                .map(|line| {
                    let start = line.as_ptr() as usize - src.as_ptr() as usize;
                    start..start + line.len()
                })
                .collect();
        }
        let mut l = 0;
        let mut r = 0;
        self.rows.clear();
        self.changes.clear();
        for c in algo::diff_lines(&a, &b, algo::Ignore::ALL[self.policy]) {
            while l < c.l0 || r < c.r0 {
                self.rows.push(((l < c.l0).then_some(l), (r < c.r0).then_some(r), false));
                l += (l < c.l0) as usize;
                r += (r < c.r0) as usize
            }
            self.changes.push(self.rows.len());
            if self.unified {
                self.rows.extend((l..c.l1).map(|i| (Some(i), None, true)));
                self.rows.extend((r..c.r1).map(|i| (None, Some(i), true)))
            } else {
                for k in 0..(c.l1 - l).max(c.r1 - r) {
                    self.rows.push(((l + k < c.l1).then_some(l + k), (r + k < c.r1).then_some(r + k), true))
                }
            }
            l = c.l1;
            r = c.r1;
        }
        for k in 0..(a.len() - l).max(b.len() - r) {
            self.rows.push(((l + k < a.len()).then_some(l + k), (r + k < b.len()).then_some(r + k), false))
        }
        self.top = self.changes.first().copied().unwrap_or_default().saturating_sub(3);
        self.offset = 0;
    }
    fn jump(&mut self, back: bool) {
        let cur = self.top + 3;
        let pos = if back {
            self.changes.iter().rev().find(|&&i| i < cur).or(self.changes.last())
        } else {
            self.changes.iter().find(|&&i| i > cur).or(self.changes.first())
        };
        self.top = pos.copied().unwrap_or_default().saturating_sub(3)
    }
}
impl Dialog for Viewer {
    fn title(&self) -> String {
        format!("{} — {}", self.set.title, self.set.files[self.set.selected].path.display())
    }
    fn size(&self) -> (f32, f32) {
        (1150., 740.)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let f = &self.set.files[self.set.selected];
        let w = if self.unified { b.w } else { b.w / 2. };
        for (i, (x, width, label)) in [
            (10., 106., if self.unified { "Unified" } else { "Side-by-side" }),
            (122., 162., algo::Ignore::ALL[self.policy].label()),
            (290., 86., "Previous"),
            (382., 86., "Next"),
        ]
        .into_iter()
        .enumerate()
        {
            a.ui_button(
                R::new(b.x + x, b.y, width, 26.),
                label,
                false,
                i < 2 || !self.changes.is_empty(),
                Hit::Dialog(i as u32 + 1),
            )
        }
        a.gfx.text(
            &format!("{} differences", self.changes.len()),
            R::new(b.x + 482., b.y, 180., 26.),
            Font::Ui13,
            t.fg_muted,
            Align::Left,
        );

        if self.preview {
            a.ui_button(R::new(b.r()-120.,b.y,110.,26.),"Apply All",true,true,Hit::Dialog(5));
        }
        for (j, title) in [&f.left.title, &f.right.title].into_iter().enumerate() {
            a.gfx.text(
                title,
                R::new(b.x + 10. + j as f32 * b.w / 2., b.y + 30., b.w / 2. - 15., 24.),
                Font::Ui13Bold,
                t.fg_strong,
                Align::Left,
            )
        }
        let body = R::new(b.x, b.y + 56., b.w, b.h - 62.);
        a.gfx.clip(body);
        for (i, &(l, r, changed)) in self.rows.iter().skip(self.top).take((body.h / 20.).ceil() as usize).enumerate() {
            for (j, n) in [l, r].into_iter().enumerate() {
                let Some(n) = n else { continue };
                if self.unified && j == 1 && l.is_some() {
                    continue;
                }
                let x = body.x + if self.unified { 0. } else { j as f32 * w };
                let y = body.y + i as f32 * 20.;
                if changed {
                    a.gfx.fill(R::new(x, y, w, 20.), if j == 0 { 0xe0525230 } else { 0x3dbd7230 })
                }
                let text = &(if j == 0 { &f.left.text } else { &f.right.text })[self.offsets[j][n].clone()];
                a.gfx.text(&(n + 1).to_string(), R::new(x, y, 48., 20.), Font::Code12, t.fg_muted, Align::Right);
                a.gfx.text(
                    &text.chars().skip(self.offset).take(350).collect::<String>(),
                    R::new(x + 56., y, w - 60., 20.),
                    Font::Code,
                    t.fg_strong,
                    Align::Left,
                )
            }
        }
        if !self.unified {
            a.gfx.fill(R::new(body.x + w, body.y, 1., body.h), t.border)
        }
        a.gfx.unclip()
    }
    fn click(&mut self, app: &mut App, id: u32, _: f32, _: f32, _: u32) {
        match id {
            5 if self.preview => {
                super::actions::project_menu::apply_preview(app,&self.set);
                self.done=true;
                return;
            }
            1 => self.unified = !self.unified,
            2 => self.policy = (self.policy + 1) % 4,
            3 | 4 => return self.jump(id == 3),
            _ => return,
        }
        self.rebuild()
    }
    fn key(&mut self, _: &mut App, v: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(v) {
            VK_F7 if self.set.files.len() > 1 => {
                let n = self.set.files.len();
                self.set.selected = (self.set.selected + if m.shift { n - 1 } else { 1 }) % n;
                self.rebuild()
            }
            VK_F7 | VK_F3 => self.jump(m.shift),
            VK_LEFT => self.offset = self.offset.saturating_sub(4),
            VK_RIGHT => self.offset += 4,
            VK_UP | VK_PRIOR => self.top = self.top.saturating_sub(if VIRTUAL_KEY(v) == VK_UP { 1 } else { 20 }),
            VK_DOWN | VK_NEXT => {
                self.top =
                    (self.top + if VIRTUAL_KEY(v) == VK_DOWN { 1 } else { 20 }).min(self.rows.len().saturating_sub(1))
            }
            _ => return false,
        }
        true
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        self.top = ((self.top as f32 + l).max(0.) as usize).min(self.rows.len().saturating_sub(1))
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
