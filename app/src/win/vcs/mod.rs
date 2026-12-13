use super::{
    app::{App, Focus, Hit},
    diff::*,
    gfx::{Align, Font, R},
    input::Mods,
    panel::Panel,
    tools::Tool,
    ui::TextField,
};
use crate::icons;
use std::{any::Any, collections::HashSet, os::windows::process::CommandExt, path::Path, process::Command, sync::mpsc};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
type Res<T> = Result<T, String>;
fn git(p: &Path, args: &[&str]) -> Res<String> {
    let out = Command::new(crate::state::get("git.path").filter(|s| !s.is_empty()).unwrap_or_else(|| "git".into()))
        .current_dir(p)
        .creation_flags(0x08000000)
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("--literal-pathspecs")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout));
    }
    String::from_utf8(out.stdout).map_err(|_| "Not UTF-8".into())
}
#[derive(Clone)]
struct Change {
    path: String,
    status: String,
}
fn changes(p: &Path) -> Res<Vec<Change>> {
    let s = git(p, &["status", "--porcelain=v1", "--no-renames", "-z", "-uall"])?;
    Ok(s.split_terminator('\0')
        .filter(|s| s.len() > 3)
        .map(|s| Change { path: s[3..].into(), status: s[..2].into() })
        .collect())
}
fn commit(p: &Path, msg: &str, files: &[Change]) -> Res<String> {
    if files.is_empty() || msg.trim().is_empty() {
        return Err("Select files and enter a commit message".into());
    }
    let mut add = vec!["add", "-N", "--"];
    add.extend(files.iter().filter(|c| c.status == "??").map(|c| c.path.as_str()));
    if add.len() > 3 {
        git(p, &add)?;
    }
    let mut cmd = vec!["commit", "--only", "-m", msg, "--"];
    cmd.extend(files.iter().map(|c| c.path.as_str()));
    git(p, &cmd)
}
fn diff(p: &Path, c: &Change, rev: Option<&str>) -> Res<DiffRequest> {
    let path = &c.path;
    let old = rev.map(|r| format!("{r}^")).unwrap_or_else(|| "HEAD".into());
    let left = if c.status == "??" || c.status.contains('A') {
        String::new()
    } else {
        git(p, &["show", &format!("{old}:{path}")])?
    };
    let right = if let Some(r) = rev {
        if c.status == "D" { String::new() } else { git(p, &["show", &format!("{r}:{path}")])? }
    } else {
        match std::fs::read_to_string(p.join(path)) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.to_string()),
        }
    };
    if left.contains('\0') || right.contains('\0') {
        return Err("Binary file".into());
    }
    Ok(DiffRequest {
        path: path.into(),
        left: DiffSide { title: old, text: left },
        right: DiffSide { title: rev.unwrap_or("Your version").into(), text: right },
        right_editable: false,
    })
}
enum Answer {
    Changes(Vec<Change>, String),
    Log(Vec<String>, Vec<String>),
    Files(String, Vec<Change>),
    Diff(DiffRequest),
    Committed(String),
}
#[derive(Default)]
struct View {
    log: bool,
    files: Vec<Change>,
    checked: HashSet<String>,
    message: TextField,
    rows: Vec<String>,
    branches: Vec<String>,
    filter: String,
    rev: Option<String>,
    scroll: usize,
    filescroll: usize,
    split: f32,
    rx: Option<mpsc::Receiver<Res<Answer>>>,
    busy: bool,
}
pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    if !matches!(tool, Tool::Commit | Tool::Git) {
        return None;
    }
    Some(Box::new(View {
        log: tool == Tool::Git,
        message: TextField::new("").multiline().placeholder("Commit Message"),
        ..Default::default()
    }))
}
impl View {
    fn request(&mut self, a: &App, f: impl FnOnce(&Path) -> Res<Answer> + Send + 'static) {
        if self.busy {
            return;
        }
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
        if self.log {
            let filter = self.filter.clone();
            self.request(a, move |p| {
                let branches = git(p, &["branch", "--format=%(refname:short)"])?;
                let rows = git(
                    p,
                    &[
                        "log",
                        "-300",
                        "--date=short",
                        "--format=%H%x09%s%d%x09%an%x09%ad",
                        if filter.is_empty() { "--all" } else { &filter },
                        "--",
                    ],
                )?;
                Ok(Answer::Log(
                    rows.lines().map(str::to_owned).collect(),
                    branches.lines().map(str::to_owned).collect(),
                ))
            })
        } else {
            self.request(a, |p| Ok(Answer::Changes(changes(p)?, git(p, &["branch", "--show-current"])?)))
        }
    }
    fn send(&mut self, a: &mut App) {
        if self.busy || self.rx.is_some() {
            return;
        }
        let files: Vec<_> = self.files.iter().filter(|f| self.checked.contains(&f.path)).cloned().collect();
        if files.is_empty() || self.message.text.trim().is_empty() {
            a.flash("Select files and enter a commit message");
            return;
        }
        if a.docs.iter().any(|d| {
            d.doc.dirty()
                && files
                    .iter()
                    .any(|f| a.project.as_ref().is_some_and(|p| Some(&p.join(&f.path)) == d.doc.path.as_ref()))
        }) {
            a.flash("Save selected files first");
            return;
        }
        let msg = self.message.text.clone();
        self.request(a, move |p| commit(p, &msg, &files).map(Answer::Committed));
        self.busy = self.rx.is_some();
    }
}
impl Panel for View {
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
        if self.rx.is_some() {
            "Loading…"
        } else if self.log {
            "Log"
        } else {
            ""
        }
        .into()
    }
    fn poll(&mut self, a: &mut App) {
        let Some(rx) = &self.rx else { return };
        let ans = match rx.try_recv() {
            Ok(x) => x,
            Err(mpsc::TryRecvError::Empty) => return,
            _ => Err("Git worker exited".into()),
        };
        self.rx = None;
        self.busy = false;
        match ans {
            Err(e) => a.flash(e),
            Ok(Answer::Changes(files, branch)) => {
                self.checked.retain(|k| files.iter().any(|c| &c.path == k));
                self.files = files;
                if !branch.trim().is_empty() {
                    a.branch = Some(branch.trim().into())
                }
                a.git_colors.clear();
                if let Some(p) = &a.project {
                    for f in &self.files {
                        a.git_colors.insert(
                            p.join(&f.path),
                            if f.status == "??" {
                                0xe06c75ff
                            } else if f.status.contains('A') {
                                0x68ac70ff
                            } else {
                                0x589df6ff
                            },
                        );
                    }
                }
            }
            Ok(Answer::Log(rows, branches)) => {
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
            Ok(Answer::Committed(msg)) => {
                self.message.set("");
                self.checked.clear();
                a.flash(msg.lines().next().unwrap_or("Committed"));
                self.refresh(a);
                a.with_panel(Tool::Git, |p, a| p.opened(a));
            }
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        let hit = |id| Hit::Panel(t, id);
        let theme = a.theme;
        let mut list = b;
        let focus = a.focus == Focus::Panel(t);
        a.gfx.clip(b);
        if self.log {
            let w = (b.w * 0.19).min(212.);
            let end = b.x + b.w * 0.73;
            self.split = end;
            list = R::new(end, b.y, b.r() - end, b.h);
            for (i, s) in std::iter::once("All Branches")
                .chain(self.branches.iter().map(String::as_str))
                .take((b.h / 24.) as usize)
                .enumerate()
            {
                let r = R::new(b.x, b.y + i as f32 * 24., w, 24.);
                a.ui_tree_row(
                    r,
                    0,
                    false,
                    false,
                    Some(icons::BRANCH),
                    s,
                    "",
                    if i == 0 { self.filter.is_empty() } else { self.filter == s },
                    focus,
                    hit(100 + i as u32),
                )
            }
            for (i, line) in self.rows.iter().enumerate().skip(self.scroll).take((b.h / 24.) as usize) {
                let mut it = line.split('\t');
                let hash = it.next().unwrap_or_default();
                let subject = it.next().unwrap_or_default();
                let author = it.next().unwrap_or_default();
                let date = it.next().unwrap_or_default();
                let r = R::new(b.x + w, b.y + (i - self.scroll) as f32 * 24., end - b.x - w, 24.);
                a.ui_row_bg(r, self.rev.as_deref() == Some(hash), focus, hit(1000 + i as u32));
                a.gfx.text(
                    &format!("  ●  {subject}"),
                    R::new(r.x, r.y, r.w * 0.62, r.h),
                    Font::Ui13,
                    theme.fg_strong,
                    Align::Left,
                );
                a.gfx.text(
                    &format!("{author}   {date}  "),
                    R::new(r.x + r.w * 0.62, r.y, r.w * 0.38, r.h),
                    Font::Code12,
                    theme.fg_muted,
                    Align::Right,
                )
            }
            for x in [end, b.x + w] {
                a.gfx.fill(R::new(x, b.y, 1., b.h), theme.border)
            }
        } else {
            let y = b.b() - 123.;
            list = R::new(b.x, b.y + 26., b.w, (y - b.y - 30.).max(0.));
            a.ui_checkbox(
                b.x + 10.,
                b.y + 3.,
                &format!("Changes  {}", self.files.len()),
                !self.files.is_empty() && self.checked.len() == self.files.len(),
                hit(2),
            );
            a.ui_field(&mut self.message, R::new(b.x + 8., y, b.w - 16., 81.), focus, hit(3));
            a.ui_button(
                R::new(b.x + 8., y + 88., 94., 28.),
                "Commit",
                true,
                self.rx.is_none() && !self.checked.is_empty() && !self.message.text.trim().is_empty(),
                hit(4),
            )
        }
        let visible = (list.h / 24.) as usize;
        self.filescroll = self.filescroll.min(self.files.len().saturating_sub(visible));
        for (i, c) in self.files.iter().enumerate().skip(self.filescroll).take(visible) {
            let y = list.y + (i - self.filescroll) as f32 * 24.;
            let mut x = list.x + 6.;
            if !self.log {
                a.ui_checkbox(x, y + 2., "", self.checked.contains(&c.path), hit(10000 + i as u32));
                x += 24.
            }
            let name = c.path.rsplit('/').next().unwrap_or_default();
            let r = R::new(x, y, list.r() - x, 24.);
            a.ui_row_bg(r, false, focus, hit(10000000 + i as u32));
            a.gfx.icon(icons::for_file(name), theme.dark, x, y + 4., 16.);
            let color = if c.status == "??" || c.status.contains('D') {
                theme.danger
            } else if c.status.contains('A') {
                0x68ac70ff
            } else {
                theme.accent
            };
            a.gfx.text(
                &format!("{}  {}", name, c.path.rsplit_once('/').map(|p| p.0).unwrap_or("")),
                R::new(x + 22., y, r.w - 22., 24.),
                Font::Ui13,
                color,
                Align::Left,
            )
        }
        a.gfx.unclip()
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        if self.busy {
            return;
        }
        match id {
            2 => {
                if self.checked.len() == self.files.len() {
                    self.checked.clear()
                } else {
                    self.checked = self.files.iter().map(|c| c.path.clone()).collect()
                }
            }
            3 => self.message.click(a, a.hit_rect(Hit::Panel(Tool::Commit, 3)), x, y, false, n),
            4 => self.send(a),
            100..=999 => {
                self.filter = if id == 100 { String::new() } else { self.branches[(id - 101) as usize].clone() };
                self.refresh(a)
            }
            1000..=9999 => {
                let Some(line) = self.rows.get((id - 1000) as usize) else { return };
                let hash = line.split('\t').next().unwrap_or_default().to_owned();
                self.request(a, move |p| {
                    let data = git(
                        p,
                        &[
                            "diff-tree",
                            "--root",
                            "--first-parent",
                            "-m",
                            "--no-commit-id",
                            "--no-renames",
                            "--name-status",
                            "-r",
                            "-z",
                            &hash,
                        ],
                    )?;
                    let files = data
                        .split_terminator('\0')
                        .collect::<Vec<_>>()
                        .chunks_exact(2)
                        .map(|s| Change { status: s[0].into(), path: s[1].into() })
                        .collect();
                    Ok(Answer::Files(hash, files))
                })
            }
            10000..=9999999 => {
                if let Some(f) = self.files.get((id - 10000) as usize) {
                    if !self.checked.remove(&f.path) {
                        self.checked.insert(f.path.clone());
                    }
                }
            }
            10000000.. => {
                if (self.log || n >= 2)
                    && let Some(f) = self.files.get((id - 10000000) as usize).cloned()
                {
                    let rev = self.rev.clone();
                    let unsaved = a.project.as_ref().and_then(|p| {
                        let path = p.join(&f.path);
                        a.docs
                            .iter()
                            .find(|d| rev.is_none() && d.doc.dirty() && d.doc.path.as_ref() == Some(&path))
                            .map(|d| d.doc.rope.to_string())
                    });
                    self.request(a, move |p| {
                        let mut result = diff(p, &f, rev.as_deref())?;
                        if let Some(text) = unsaved {
                            result.right.text = text;
                            result.right.title = "Your version (unsaved)".into()
                        }
                        Ok(Answer::Diff(result))
                    })
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, v: u16, m: &Mods) -> bool {
        if VIRTUAL_KEY(v) == VK_F5 {
            self.refresh(a);
            return true;
        }
        if self.log || self.busy {
            return false;
        }
        if VIRTUAL_KEY(v) == VK_RETURN && m.ctrl {
            self.send(a);
            return true;
        }
        self.message.key(v, m, a.hwnd)
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        !self.log && !self.busy && self.message.char(c)
    }
    fn wheel(&mut self, _: &mut App, x: f32, _: f32, l: f32) {
        if self.log && x < self.split {
            self.scroll = ((self.scroll as f32 + l).max(0.) as usize).min(self.rows.len().saturating_sub(1))
        } else {
            self.filescroll = (self.filescroll as f32 + l).max(0.) as usize
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
#[test]
fn selected_commit_preserves_staged_and_unicode() {
    let p = std::env::temp_dir().join(format!("osiris-git-{}", std::process::id()));
    std::fs::create_dir(&p).unwrap();
    git(&p, &["init", "-q"]).unwrap();
    git(&p, &["config", "user.name", "Test"]).unwrap();
    git(&p, &["config", "user.email", "test@example.invalid"]).unwrap();
    git(&p, &["config", "commit.gpgsign", "false"]).unwrap();
    let name = "đổi tên [1].py";
    std::fs::write(p.join(name), "one\n").unwrap();
    std::fs::write(p.join("staged"), "keep").unwrap();
    git(&p, &["add", "staged"]).unwrap();
    let files = changes(&p).unwrap();
    let f = files.iter().find(|f| f.path == name).unwrap();
    commit(&p, "only one", std::slice::from_ref(f)).unwrap();
    assert_eq!(git(&p, &["diff", "--cached", "--name-only"]).unwrap().trim(), "staged");
    std::fs::write(p.join(name), "two\n").unwrap();
    let d = diff(&p, changes(&p).unwrap().iter().find(|c| c.path == name).unwrap(), None).unwrap();
    assert_eq!(d.left.text, "one\n");
    assert_eq!(d.right.text, "two\n");
    std::fs::remove_dir_all(p).unwrap()
}
