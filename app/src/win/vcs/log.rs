//! The Git tool window's Log tab: branches, commits and the files of the selected commit.

use super::git::{Res, git};
use crate::icons;
use crate::win::{
    app::{App, Focus, Hit},
    diff::*,
    gfx::{Align, Font, R},
    input::Mods,
    panel::Panel,
    tools::Tool,
};
use std::{any::Any, path::Path, sync::mpsc};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone)]
struct File {
    path: String,
    status: String,
}

fn diff(p: &Path, c: &File, rev: &str) -> Res<DiffRequest> {
    let path = &c.path;
    let old = format!("{rev}^");
    let left = if c.status.starts_with('A') { String::new() } else { git(p, &["show", &format!("{old}:{path}")])? };
    let right = if c.status.starts_with('D') { String::new() } else { git(p, &["show", &format!("{rev}:{path}")])? };
    if left.contains('\0') || right.contains('\0') {
        return Err("Binary file".into());
    }
    Ok(DiffRequest {
        path: path.into(),
        left: DiffSide { title: old, text: left },
        right: DiffSide { title: rev.chars().take(8).collect(), text: right },
        right_editable: false,
    })
}

enum Answer {
    Log(Vec<String>, Vec<String>),
    Files(String, Vec<File>),
    Diff(DiffRequest),
}

#[derive(Default)]
pub struct LogView {
    files: Vec<File>,
    graph:Vec<Lane>,
    rows: Vec<String>,
    branches: Vec<String>,
    filter: String,
    rev: Option<String>,
    scroll: usize,
    filescroll: usize,
    split: f32,
    rx: Option<mpsc::Receiver<Res<Answer>>>,
}

struct Lane{node:usize,enter:bool,through:Vec<usize>,parents:Vec<usize>}
fn lanes(rows:&[String])->Vec<Lane>{
    let mut slots:Vec<&str>=Vec::new();
    let mut graph=Vec::new();
    for row in rows{
        let mut parts=row.split('\t');
        let hash=parts.next().unwrap_or_default();
        let existing=slots.iter().position(|s|*s==hash);
        let node=existing.or_else(||slots.iter().position(|s|s.is_empty())).unwrap_or(slots.len());
        if node==slots.len(){slots.push("");}
        slots[node]="";
        let through=slots.iter().enumerate().filter_map(|(i,s)|(!s.is_empty()).then_some(i)).collect();
        let mut parents=Vec::new();
        for parent in parts.next().unwrap_or_default().split_whitespace(){
            let j=slots.iter().position(|s|*s==parent).unwrap_or_else(||{
                if parents.is_empty(){node}else{slots.iter().position(|s|s.is_empty()).unwrap_or(slots.len())}
            });
            if j==slots.len(){slots.push(parent)}else{slots[j]=parent}
            parents.push(j);
        }
        graph.push(Lane{node,enter:existing.is_some(),through,parents});
    }
    graph
}
#[test]fn merge_graph(){
    let g=lanes(&["m\ta b".into(),"a\tc".into(),"b\tc".into(),"c\t".into()]);
    assert_eq!(g[0].parents,[0,1]);assert_eq!(g[1].through,[1]);
    assert_eq!(g[2].parents,[0]);assert!(g[3].parents.is_empty());
}
impl LogView {
    fn request(&mut self, a: &App, f: impl FnOnce(&Path) -> Res<Answer> + Send + 'static) {
        let Some(p) = a.project.clone() else { return };
        let notify = a.notify();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(f(&p));
            notify()
        });
    }
    fn refresh(&mut self, a: &App) {
        let filter = self.filter.clone();
        self.request(a, move |p| {
            let branches = git(p, &["branch", "--format=%(refname:short)"])?;
            let rows = git(p, &["log", "-300", "--date=short", "--topo-order","--format=%H%x09%P%x09%s%d%x09%an%x09%ad", if filter.is_empty() { "--all" } else { &filter }, "--"])?;
            Ok(Answer::Log(rows.lines().map(str::to_owned).collect(), branches.lines().map(str::to_owned).collect()))
        })
    }
}

impl Panel for LogView {
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(1, icons::REFRESH, "Refresh")]
    }
    fn action(&mut self, a: &mut App, _: u32) {
        self.refresh(a)
    }
    fn opened(&mut self, a: &mut App) {
        self.refresh(a)
    }
    fn subtitle(&self, _: &App) -> String {
        if self.rx.is_some() { "Loading…" } else { "Log" }.into()
    }
    fn poll(&mut self, a: &mut App) {
        let Some(rx) = &self.rx else { return };
        let ans = match rx.try_recv() {
            Ok(x) => x,
            Err(mpsc::TryRecvError::Empty) => return,
            _ => Err("Git worker exited".into()),
        };
        self.rx = None;
        match ans {
            Err(e) => a.flash(e),
            Ok(Answer::Log(rows, branches)) => {
                self.graph=lanes(&rows);
                self.rows = rows;
                self.branches = branches;
                self.files.clear();
                self.rev = None;
                self.scroll = 0;
            }
            Ok(Answer::Files(rev, files)) => {
                self.rev = Some(rev);
                self.files = files;
                self.filescroll = 0
            }
            Ok(Answer::Diff(d)) => open_diff(a, DiffSet { title: "Diff".into(), files: vec![d], selected: 0 }),
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        let hit = |id| Hit::Panel(t, id);
        let theme = a.theme;
        let focus = a.focus == Focus::Panel(t);
        a.gfx.clip(b);
        let w = (b.w * 0.19).min(212.);
        let end = b.x + b.w * 0.73;
        self.split = end;
        let list = R::new(end, b.y, b.r() - end, b.h);
        for (i, s) in std::iter::once("All Branches").chain(self.branches.iter().map(String::as_str)).take((b.h / 24.) as usize).enumerate() {
            let r = R::new(b.x, b.y + i as f32 * 24., w, 24.);
            let sel = if i == 0 { self.filter.is_empty() } else { self.filter == s };
            a.ui_tree_row(r, 0, false, false, Some(icons::BRANCH), s, "", sel, focus, hit(100 + i as u32))
        }
        for (i, line) in self.rows.iter().enumerate().skip(self.scroll).take((b.h / 24.) as usize) {
            let mut it = line.split('\t');
            let hash = it.next().unwrap_or_default();
            it.next();
            let subject = it.next().unwrap_or_default();
            let author = it.next().unwrap_or_default();
            let date = it.next().unwrap_or_default();
            let r = R::new(b.x + w, b.y + (i - self.scroll) as f32 * 24., end - b.x - w, 24.);
            a.ui_row_bg(r, self.rev.as_deref() == Some(hash), focus, hit(1000 + i as u32));
            let width=(r.w*0.25).min(96.);
            if let Some(l)=self.graph.get(i){
                let x=|j:usize|r.x+9.+j as f32*11.;
                let color=|j:usize|[theme.accent,0x65b576ff,0xdf9252ff,0xb086daff][j%4];
                a.gfx.clip(R::new(r.x,r.y,width,r.h));
                for &j in &l.through{a.gfx.segment(x(j),r.y,x(j),r.b(),color(j));}
                if l.enter{a.gfx.segment(x(l.node),r.y,x(l.node),r.y+12.,color(l.node));}
                for &j in &l.parents{a.gfx.segment(x(l.node),r.y+12.,x(j),r.b(),color(j));}
                a.gfx.ellipse(x(l.node),r.y+12.,4.,color(l.node));
                a.gfx.unclip();
            }
            a.gfx.text(subject, R::new(r.x+width, r.y, r.w * 0.62-width, r.h), Font::Ui13, theme.fg_strong, Align::Left);
            a.gfx.text(&format!("{author}   {date}  "), R::new(r.x + r.w * 0.62, r.y, r.w * 0.38, r.h), Font::Code12, theme.fg_muted, Align::Right)
        }
        for x in [end, b.x + w] {
            a.gfx.fill(R::new(x, b.y, 1., b.h), theme.border)
        }
        let visible = (list.h / 24.) as usize;
        self.filescroll = self.filescroll.min(self.files.len().saturating_sub(visible));
        for (i, c) in self.files.iter().enumerate().skip(self.filescroll).take(visible) {
            let y = list.y + (i - self.filescroll) as f32 * 24.;
            let x = list.x + 6.;
            let name = c.path.rsplit('/').next().unwrap_or_default();
            let r = R::new(x, y, list.r() - x, 24.);
            a.ui_row_bg(r, false, focus, hit(10000000 + i as u32));
            a.gfx.icon(icons::for_file(name), theme.dark, x, y + 4., 16.);
            let color = if c.status.starts_with('D') {
                theme.fg_muted
            } else if c.status.starts_with('A') {
                if theme.dark { 0x73bd79ff } else { 0x067d17ff }
            } else {
                theme.vcs_modified
            };
            a.gfx.text(&format!("{}  {}", name, c.path.rsplit_once('/').map(|p| p.0).unwrap_or("")), R::new(x + 22., y, r.w - 22., 24.), Font::Ui13, color, Align::Left)
        }
        a.gfx.unclip()
    }
    fn click(&mut self, a: &mut App, id: u32, _x: f32, _y: f32, _n: u32) {
        match id {
            100..=999 => {
                self.filter = if id == 100 { String::new() } else { self.branches[(id - 101) as usize].clone() };
                self.refresh(a)
            }
            1000..=9999 => {
                let Some(line) = self.rows.get((id - 1000) as usize) else { return };
                let hash = line.split('\t').next().unwrap_or_default().to_owned();
                self.request(a, move |p| {
                    let data = git(p, &["diff-tree", "--root", "--first-parent", "-m", "--no-commit-id", "--no-renames", "--name-status", "-r", "-z", &hash])?;
                    let files = data.split_terminator('\0').collect::<Vec<_>>().chunks_exact(2).map(|s| File { status: s[0].into(), path: s[1].into() }).collect();
                    Ok(Answer::Files(hash, files))
                })
            }
            10000000.. => {
                if let (Some(f), Some(rev)) = (self.files.get((id - 10000000) as usize).cloned(), self.rev.clone()) {
                    self.request(a, move |p| Ok(Answer::Diff(diff(p, &f, &rev)?)))
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, v: u16, _m: &Mods) -> bool {
        if VIRTUAL_KEY(v) == VK_F5 {
            self.refresh(a);
            return true;
        }
        false
    }
    fn wheel(&mut self, _: &mut App, x: f32, _: f32, l: f32) {
        if x < self.split {
            self.scroll = ((self.scroll as f32 + l).max(0.) as usize).min(self.rows.len().saturating_sub(1))
        } else {
            self.filescroll = (self.filescroll as f32 + l).max(0.) as usize
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
