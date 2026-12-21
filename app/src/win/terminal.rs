use super::{
    app::{App, Focus, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    menu::{Action, MenuItem},
    paint::HEADER_H as HEADER,
    panel::Panel,
    tools::Tool,
};
use crate::{icons, model::run::Notify};
use ide_core::TerminalId;
use ide_terminal::{TerminalInfo, TerminalManager, TerminalOptions};
use parking_lot::Mutex;
use std::{
    any::Any,
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, OnceLock, Weak,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[derive(Default)]
struct Screen {
    lines: VecDeque<Vec<char>>,
    continued: VecDeque<bool>,
    colors:VecDeque<Vec<u32>>,
    fg:u32,
    x: usize,
    y: usize,
    cols: usize,
    rows: usize,
    closed: bool,
    reply: String,
    /// Lines dropped from the front so far: search keeps a match's absolute id
    /// (`row + dropped`) so trimming scrollback does not move the highlight.
    dropped: usize,
}
fn rgb(r:usize,g:usize,b:usize)->u32{
    u32::from_be_bytes([r.min(255) as u8,g.min(255) as u8,b.min(255) as u8,255])
}
/// A colour from the dark-theme ANSI palette as drawn on the light theme: the 16 base colours
/// map to a light palette, any other near-white colour is darkened so it stays readable.
fn on_light(c:u32)->u32{
    const LIGHT:[u32;16]=[0x000000ff,0xc91b00ff,0x248a3dff,0x8a6d00ff,0x0451a5ff,0xa626a4ff,0x0e7c86ff,0x555555ff,
    0x6e6e6eff,0xcd3131ff,0x2e9e47ff,0x9a7b00ff,0x2b6cd6ff,0xbc05bcff,0x0598bcff,0x333333ff];
    if let Some(i)=(0..16).find(|&i|ansi(i)==c){return LIGHT[i]}
    let [r,g,b,a]=c.to_be_bytes();
    if (r as u32*3+g as u32*6+b as u32)>2150{u32::from_be_bytes([r/3,g/3,b/3,a])}else{c}
}
/// Colour of an ANSI run in a Run/Debug console, adjusted for light themes like the terminal's.
pub fn ansi_color(c: crate::model::run::AnsiColor, dark: bool) -> u32 {
    let v = match c { crate::model::run::AnsiColor::Index(n) => ansi(n as usize), crate::model::run::AnsiColor::Rgb(v) => v };
    if dark { v } else { on_light(v) }
}
fn ansi(n:usize)->u32{
    const BASE:[u32;16]=[0x202124ff,0xe74856ff,0x43b85bff,0xe5c07bff,0x5294e2ff,0xbc72daff,0x35bfc4ff,0xccccccff,
    0x858585ff,0xff6961ff,0x79d670ff,0xffdf80ff,0x78acffff,0xe896ffff,0x61d6d6ff,0xffffffff];
    match n{
        0..16=>BASE[n],
        16..232=>{let k=n-16;let ch=|x|[0,95,135,175,215,255][x];rgb(ch(k/36),ch(k/6%6),ch(k%6))},
        232..256=>{let x=8+(n-232)*10;rgb(x,x,x)},
        _=>0
    }
}
// Include the partial row at the top instead of moving the baseline by a full cell.
fn viewport(end:usize,bottom:f32,height:f32,lh:f32)->(usize,f32){
    let start=end.saturating_sub((height/lh).ceil() as usize);
    (start,bottom-height.max((end-start) as f32*lh))
}

#[test]
fn stable_baseline(){
    for h in 50..650 {
        let (start,y)=viewport(100,800.,h as f32,21.);
        assert_eq!(y+(100-start) as f32*21.,800.);
        assert!(y<=800.-h as f32 && y>779.-h as f32);
        assert_eq!(viewport(2,800.,h as f32,21.),(0,800.-h as f32));
    }
}

impl Screen {
    fn draw_urls(&self,a:&mut App,r:R,start:usize,end:usize,top:f32,cw:f32,lh:f32){
        let mut first=start;
        while first>0 && self.continued.get(first)==Some(&true){first-=1;}
        while first<end {
            let mut last=first+1;
            while self.continued.get(last)==Some(&true){last+=1;}
            if last==first+1 && !self.lines[first].contains(&':') {
                first=last;
                continue;
            }
            let text:String=self.lines.range(first..last).flatten().collect();
            for (at,url) in super::web_links::urls(&text){
                let mut left=text[..at].chars().count();
                let mut rest=url;
                for row in first..last {
                    let len=self.lines[row].len();
                    if left>=len {left-=len;continue}
                    let cut=rest.char_indices().nth(len-left).map_or(rest.len(),|(i,_)|i);
                    let label=&rest[..cut];
                    if row>=start && row<end {
                        let rect=R::new(r.x+left as f32*cw,top+(row-start) as f32*lh,label.chars().count() as f32*cw,lh);
                        a.web_link(r,rect,label,url);
                    }
                    rest=&rest[cut..];
                    if rest.is_empty(){break}
                    left=0;
                }
            }
            first=last;
        }
    }

    fn base(&self) -> usize {
        self.lines.len().saturating_sub(self.rows)
    }
    fn ensure(&mut self) {
        while self.lines.len() <= self.y {
            self.continued.push_back(false);self.colors.push_back(vec![]);self.lines.push_back(vec![])
        }
        while self.lines.len() > 3000 {
            self.continued.pop_front();self.lines.pop_front();self.colors.pop_front();
            self.dropped = self.dropped.wrapping_add(1);
            self.y = self.y.saturating_sub(1)
        }
    }
}
impl vte::Perform for Screen {
    fn print(&mut self, c: char) {
        let wrap=self.x >= self.cols;
        if wrap {
            self.x = 0;
            self.y += 1
        }
        self.ensure();
        if self.x==0 { self.continued[self.y]=wrap; }
        let line = &mut self.lines[self.y];
        if line.len() <= self.x {
            line.resize(self.x + 1, ' ')
        }
        line[self.x] = c;
        let row=&mut self.colors[self.y];
        if self.fg!=0 || self.x<row.len(){
            if row.len()<=self.x{row.resize(self.x+1,0);}
            row[self.x]=self.fg;
        }
        self.x += 1
    }
    fn execute(&mut self, b: u8) {
        match b {
            13 => self.x = 0,
            10 => {
                self.y += 1;
                self.ensure()
            }
            8 => self.x = self.x.saturating_sub(1),
            9 => self.x = ((self.x / 8 + 1) * 8).min(self.cols),
            _ => {}
        }
    }
    fn csi_dispatch(&mut self, params: &vte::Params, inter: &[u8], ignore: bool, c: char) {
        if ignore || !inter.is_empty() {
            return;
        }
        let mut it = params.iter().map(|p| p.first().copied().unwrap_or(0) as usize);
        let k = it.next().unwrap_or(0);
        let n = k.max(1);
        let base = self.base();
        self.ensure();
        match c {
            'n' if k == 6 => {
                use std::fmt::Write;
                let _ = write!(
                    self.reply,
                    "\x1b[{};{}R",
                    self.y.saturating_sub(base).min(self.rows - 1) + 1,
                    self.x.min(self.cols - 1) + 1
                );
            }
            'c' if k == 0 => self.reply.push_str("\x1b[?1;2c"),
            'H' | 'f' => {
                self.y = base + n.min(self.rows) - 1;
                self.x = it.next().unwrap_or(1).clamp(1, self.cols) - 1
            }
            'A' => self.y = self.y.saturating_sub(n).max(base),
            'B' => self.y = (self.y + n).min(base + self.rows - 1),
            'C' => self.x = (self.x + n).min(self.cols - 1),
            'D' => self.x = self.x.saturating_sub(n),
            'G' => self.x = n.min(self.cols) - 1,
            'm'=>{
                let mut codes=std::iter::once(k).chain(it);
                while let Some(v)=codes.next(){
                    match v{
                        0|39=>self.fg=0,
                        30..=37=>self.fg=ansi(v-30),
                        90..=97=>self.fg=ansi(v-90+8),
                        38|48|58=>{
                            let c=match codes.next(){
                                Some(5)=>codes.next().map(ansi),
                                Some(2)=>match (codes.next(),codes.next(),codes.next()){
                                    (Some(r),Some(g),Some(b))=>Some(rgb(r,g,b)),_=>None
                                },
                                _=>None
                            };
                            if v==38 && let Some(c)=c{self.fg=c;}
                        }
                        _=>{}
                    }
                }
            }
            'K' => match k {
                0 => {self.colors[self.y].truncate(self.x);self.lines[self.y].truncate(self.x)},
                2 => {self.colors[self.y].clear();self.lines[self.y].clear()},
                _ => {}
            },
            'J' if k == 2 || k == 3 => {
                self.dropped = self.dropped.wrapping_add(self.lines.len());
                self.continued.clear();self.lines.clear();self.colors.clear();
                self.x = 0;
                self.y = 0
            }
            'J' if k == 0 => {
                self.continued.truncate(self.y+1);self.colors.truncate(self.y+1);self.colors[self.y].truncate(self.x);self.lines.truncate(self.y + 1);
                self.lines[self.y].truncate(self.x)
            }
            'X' => {
                for ch in self.lines[self.y].iter_mut().skip(self.x).take(n) {
                    *ch = ' '
                }
            }
            _ => {}
        }
    }
}
type Link = Arc<OnceLock<(Weak<TerminalManager>, TerminalId)>>;

/// A running shell. Each session owns its manager, so dropping it kills the shell.
struct Session {
    manager: Arc<TerminalManager>,
    info: TerminalInfo,
    screen: Arc<Mutex<Screen>>,
    scroll: usize,
}

/// What a new tab runs. A prepared spare is only handed out for the same key.
#[derive(Clone, PartialEq, Debug)]
struct Key {
    args:Vec<String>,
    dir: PathBuf,
    shell: Option<String>,
}

const DEFAULT_SIZE: (usize, usize) = (100, 20);

/// Starts the shell. Runs off the UI thread (see [`start`]).
///
/// ConPTY asks for the cursor position (`ESC[6n`) before it lets the shell draw
/// anything. The reply is written from the output thread itself, so the shell
/// never waits for the UI thread to wake up.
fn spawn(key: &Key, (cols, rows): (usize, usize), notify: Notify) -> Result<Session, String> {
    let manager = Arc::new(TerminalManager::new());
    let screen = Arc::new(Mutex::new(Screen { cols, rows, ..Default::default() }));
    let link: Link = Default::default();
    let (dst, end, done, answer) = (screen.clone(), screen.clone(), notify.clone(), link.clone());
    let parser = std::cell::RefCell::new(vte::Parser::new());
    let options = TerminalOptions {
        cwd: key.dir.clone().into(),
        shell: key.shell.clone(),
        args:key.args.clone(),
        env: Default::default(),
        cols: cols as u16,
        rows: rows as u16,
        // Like OpenIDEA: PowerShell gets `-ExecutionPolicy Bypass` (npm.ps1 and other
        // script shims run) and starts without the logo banner.
        shell_integration:key.args.is_empty(),
    };
    let info = manager
        .spawn(
            options,
            ("native".into(), "win".into()),
            Arc::new(|_| {}),
            Box::new(move |s| {
                let reply = {
                    let mut sc = dst.lock();
                    parser.borrow_mut().advance(&mut *sc, s.as_bytes());
                    // Until the id is known the reply stays queued; `spawn` flushes it.
                    if answer.get().is_some() { std::mem::take(&mut sc.reply) } else { String::new() }
                };
                if !reply.is_empty()
                    && let Some((m, id)) = answer.get()
                    && let Some(m) = m.upgrade()
                {
                    let _ = m.write(*id, &reply);
                }
                notify()
            }),
            Some(Arc::new(move |_| {
                end.lock().closed = true;
                done()
            })),
        )
        .map_err(|e| e.to_string())?;
    let _ = link.set((Arc::downgrade(&manager), info.id));
    let queued = std::mem::take(&mut screen.lock().reply);
    if !queued.is_empty() {
        let _ = manager.write(info.id, &queued);
    }
    Ok(Session { manager, info, screen, scroll: 0 })
}

enum State {
    Starting(Receiver<Result<Session, String>>),
    Ready(Session),
    Failed(String),
}

fn start(key: Key, size: (usize, usize), notify: Notify) -> State {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("osiris-term-start".into()).spawn(move || {
        let result = spawn(&key, size, notify.clone());
        if tx.send(result).is_ok() {
            notify()
        }
    });
    match spawned {
        Ok(_) => State::Starting(rx),
        Err(e) => State::Failed(e.to_string()),
    }
}

struct Tab {
    name: String,
    state: State,
    /// Keys typed before the shell was up.
    input: String,
}
impl Tab {
    fn poll(&mut self) {
        let State::Starting(rx) = &self.state else { return };
        self.state = match rx.try_recv() {
            Ok(Ok(s)) => {
                if !self.input.is_empty() {
                    let _ = s.manager.write(s.info.id, &std::mem::take(&mut self.input));
                }
                State::Ready(s)
            }
            Ok(Err(e)) => State::Failed(e),
            Err(TryRecvError::Disconnected) => State::Failed("Terminal startup interrupted".into()),
            Err(TryRecvError::Empty) => return,
        };
    }
    fn alive(&self) -> bool {
        match &self.state {
            State::Starting(_) => true,
            State::Ready(s) => !s.screen.lock().closed,
            State::Failed(_) => false,
        }
    }
    fn starting(&self) -> bool {
        matches!(self.state, State::Starting(_))
    }
}

/// "Local", "Local (2)", … like OpenIDEA's `nextTabName`.
fn next_name(existing: &[&str], base: &str) -> String {
    if !existing.contains(&base) {
        return base.into();
    }
    (2..).map(|i| format!("{base} ({i})")).find(|n| !existing.contains(&n.as_str())).unwrap_or_default()
}

/// A spare shell older than this is dropped while the Terminal is hidden.
const SPARE_TTL: Duration = Duration::from_secs(30);

const A_NEW: u32 = 1;
const H_BODY: u32 = 3;
const H_SESSIONS: u32 = 4;
const A_OPTIONS: u32 = 5;
pub(super) const A_CLOSE: u32 = 6;
const A_CLOSE_ALL: u32 = 7;
const A_CLOSE_OTHERS: u32 = 8;
const H_TAB: u32 = 100;
const H_CLOSE: u32 = 200;
const A_SHELL: u32 = 300;
const A_TAB_CLOSE: u32 = 400;
const A_TAB_OTHERS: u32 = 500;

#[derive(Default)]
pub struct Terminal {
    search:Option<super::ui::TextField>,
    match_row:Option<usize>,
    tabs: Vec<Tab>,
    active: usize,
    /// A shell started ahead of time so New Tab shows a prompt at once.
    spare: Option<(Key, Tab, Instant)>,
    want_spare: bool,
    size: (usize, usize),
    shells: Vec<String>,
    ssh_ids: Vec<String>,
    pub git: bool,
    watch: bool,
}
impl Terminal {
    fn size(&self) -> (usize, usize) {
        if self.size.0 == 0 { DEFAULT_SIZE } else { self.size }
    }
    fn configured_shell() -> Option<String> {
        crate::state::get("terminal.shell").filter(|s| !s.trim().is_empty())
    }
    fn default_key(a: &App) -> Key {
        let root = a.project.clone().unwrap_or_else(|| a.terminal_cwd());
        let opt = crate::state::options();
        let path = opt.terminal.start_directory.trim();
        let dir = if path.is_empty(){root} else {root.join(path)};
        Key { dir, args:vec![], shell: Self::configured_shell() }
    }
    fn prepare(&mut self, a: &App) {
        if self.spare.is_none() {
            let key = Self::default_key(a);
            let tab = Tab { name: String::new(), state: start(key.clone(), self.size(), a.notify()), input: String::new() };
            self.spare = Some((key, tab, Instant::now()));
        }
    }
    /// The pointer is on the Terminal stripe button: start the first shell before the click.
    pub fn prewarm(&mut self, a: &App) {
        if self.tabs.is_empty() {
            self.prepare(a)
        }
    }
    fn take_spare(&mut self, key: &Key) -> Option<State> {
        let (k, mut tab, _) = self.spare.take()?;
        tab.poll();
        (k == *key && tab.alive()).then_some(tab.state)
    }
    pub fn release_spare(&mut self) {
        self.want_spare = false;
        self.spare = None;
    }
    /// Called periodically while the Terminal tool window is hidden.
    pub fn hidden_tick(&mut self) {
        if self.spare.as_ref().is_some_and(|(_, _, at)| at.elapsed() > SPARE_TTL) {
            self.spare = None;
        }
    }
    pub fn ssh_tab(&mut self,a:&mut App,id:String,cwd:Option<String>){
        let Ok(c)=super::ssh::manager().config(&id) else{return};
        if super::ssh::manager().needs_secret(&c){
            super::ssh::prompt_password(a,c,move|a|{
                a.panel::<Terminal,_>(Tool::Terminal,|p,a|p.ssh_tab(a,id,cwd));
            });
            return
        }
        let name=if c.name.is_empty(){c.label()}else{c.name};
        let (cols,rows)=self.size();
        let wake=a.notify();
        let (tx,rx)=std::sync::mpsc::channel();
        super::ssh::runtime().spawn(async move{
            let screen=Arc::new(Mutex::new(Screen{cols,rows,..Default::default()}));
            let end=screen.clone();let done=wake.clone();
            let result=super::ssh::channel(&id,cwd.as_deref(),cols as u16,rows as u16,Arc::new(move||{end.lock().closed=true;done()})).await.and_then(|(title,ch,feed)|{
                let manager=Arc::new(TerminalManager::new());
                let dst=screen.clone();let notify=wake.clone();
                let parser=std::cell::RefCell::new(vte::Parser::new());
                let link:Link=Default::default();let answer=link.clone();
                let info=manager.attach(title,(cols as u16,rows as u16),ch,feed,("native".into(),"win".into()),Arc::new(|_|{}),Box::new(move|s|{
                    let mut sc=dst.lock();parser.borrow_mut().advance(&mut *sc,s.as_bytes());
                    if !sc.reply.is_empty() && let Some((m,id))=answer.get() && let Some(m)=m.upgrade(){let _=m.write(*id,&std::mem::take(&mut sc.reply));}
                    drop(sc);notify()
                }))?;
                let _=link.set((Arc::downgrade(&manager),info.id));
                let queued=std::mem::take(&mut screen.lock().reply);
                if !queued.is_empty(){let _=manager.write(info.id,&queued);}
                Ok(Session{manager,info,screen,scroll:0})
            }).map_err(|e|format!("{e} — Check SSH Configurations › Test Connection"));
            let _=tx.send(result);wake()
        });
        self.search=None;self.match_row=None;self.git=false;
        self.tabs.push(Tab{name,state:State::Starting(rx),input:String::new()});
        self.active=self.tabs.len()-1;
        a.focus=Focus::Panel(Tool::Terminal);
    }
    fn new_tab(&mut self, a: &mut App, shell: Option<String>, name: Option<String>) {
        self.search=None;self.match_row=None;
        let dir = a.ide.term_cwd.take().unwrap_or_else(||Self::default_key(a).dir);
        let key = Key { dir, args:vec![], shell: shell.or_else(Self::configured_shell) };
        self.open_key(a,key,name)
    }
    pub fn container_tab(&mut self,a:&mut App,dir:PathBuf,up:ide_remote::devcontainer::Up){
        let args=vec!["exec".into(),"-it".into(),"--user".into(),up.user,"--workdir".into(),up.folder,up.container,"/bin/sh".into(),"-l".into()];
        self.open_key(a,Key{dir,args,shell:Some("docker".into())},Some("Dev Container".into()))
    }
    fn open_key(&mut self,a:&mut App,key:Key,name:Option<String>){
        self.search=None; self.match_row=None;
        let state = self.take_spare(&key).unwrap_or_else(|| start(key, self.size(), a.notify()));
        let name = name.unwrap_or_else(|| {
            let names: Vec<&str> = self.tabs.iter().map(|t| t.name.as_str()).collect();
            let opt = crate::state::options();
            let name = opt.terminal.tab_name.trim();
            next_name(&names, if name.is_empty() {"Local"} else {name})
        });
        self.tabs.push(Tab { name, state, input: String::new() });
        self.active = self.tabs.len() - 1;
        self.want_spare = true;
        self.git = false;
        a.focus = Focus::Panel(Tool::Terminal);
        self.poll_spare(a);
    }
    /// Keeps one spare shell ready once the first tab has its prompt, so the
    /// spare never slows that tab down.
    fn poll_spare(&mut self, a: &App) {
        if let Some((_, tab, _)) = &mut self.spare {
            tab.poll();
            if !tab.alive() {
                self.spare = None;
            }
        }
        if !self.tabs.iter().any(Tab::alive) && !self.git {
            self.spare = None;
            return;
        }
        let busy = self.tabs.iter().any(|t| {
            t.starting() || matches!(&t.state, State::Ready(s) if s.screen.lock().lines.is_empty())
        });
        if self.want_spare && !busy {
            self.want_spare = false;
            self.prepare(a);
        }
    }
    fn close(&mut self, a: &mut App, keep: impl Fn(usize) -> bool) {
        let mut i = 0;
        self.tabs.retain(|_| {
            i += 1;
            keep(i - 1)
        });
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        if self.tabs.is_empty() {
            self.release_spare();
            if !self.git {
                a.hide_tool(Tool::Terminal);
            }
        }
    }
    fn close_tab(&mut self, a: &mut App, i: usize) {
        if i == self.tabs.len() {
            a.terminal.stop();
            a.terminal.console.lock().title.clear();
            self.git = false;
            if self.tabs.is_empty() {
                a.hide_tool(Tool::Terminal);
            }
        } else {
            self.close(a, |j| j != i)
        }
    }
    fn find(&mut self,back:bool,advance:bool){
        let old=self.match_row.take();
        let Some(field)=&self.search else{return};
        let Some(Tab{state:State::Ready(tab),..})=self.tabs.get_mut(self.active) else{return};
        let screen=tab.screen.lock();
        let n=screen.lines.len();
        let needle:Vec<_>=field.text.chars().collect();
        if needle.is_empty()||n==0{return}
        let old=old.and_then(|id|Some(id.wrapping_sub(screen.dropped)).filter(|&r|r<n));
        let start=if advance{old.unwrap_or(n-1).min(n-1)}else{n-1};
        for offset in 0..n{
            let step=offset+usize::from(advance);
            let i=if back{(start+n-step)%n}else{(start+step)%n};
            if screen.lines[i].windows(needle.len()).any(|s|s==needle){
                self.match_row=Some(i.wrapping_add(screen.dropped));
                tab.scroll=screen.base().saturating_sub(i.saturating_sub(screen.rows/2));
                break
            }
        }
    }
    fn send(&mut self, s: &str) -> bool {
        if self.git {
            return false;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else { return false };
        match &mut tab.state {
            State::Starting(_) => {
                tab.input.push_str(s);
                true
            }
            State::Ready(t) => {
                t.scroll = 0;
                t.manager.write(t.info.id, s).is_ok()
            }
            State::Failed(_) => false,
        }
    }
    pub fn git_output(&mut self) {
        self.git = true;
        self.watch = true
    }
    fn names(&self, a: &App) -> Vec<String> {
        let mut names: Vec<String> = self.tabs.iter().map(|t| t.name.clone()).collect();
        if self.git || !a.terminal.console.lock().title.is_empty() {
            names.push("Git".into())
        }
        names
    }
    fn selected(&self) -> usize {
        if self.git { self.tabs.len() } else { self.active }
    }
    fn options_menu(&self, t: Tool) -> Vec<MenuItem> {
        let any = !self.tabs.is_empty();
        vec![
            MenuItem::new("New Tab", Action::Panel(t, A_NEW)).icon(icons::ADD).key("Ctrl+Shift+T"),
            MenuItem::sep(),
            MenuItem::new("Close Tab", Action::Panel(t, A_CLOSE)).icon(icons::CLOSE).enabled(any || self.git),
            MenuItem::new("Close All Tabs", Action::Panel(t, A_CLOSE_ALL)).enabled(any),
            MenuItem::new("Close Other Tabs", Action::Panel(t, A_CLOSE_OTHERS)).enabled(self.tabs.len() > 1),
            MenuItem::sep(),
            MenuItem::new("Settings", Action::Settings(Some("Terminal".into()))).icon(icons::SETTINGS16),
        ]
    }
    /// One compact header tab, OpenIDEA's `Tabs variant="compact"`: 10px padding, the
    /// selected tab filled and outlined, its close button inside.
    fn header_tab(a: &mut App, t: Tool, x: f32, cy: f32, label: &str, i: usize, selected: bool) -> f32 {
        let th = a.theme;
        let lw = a.gfx.measure(label, Font::Ui13);
        let w = if selected { 10.0 + lw + 4.0 + 16.0 + 2.0 } else { 10.0 + lw + 10.0 };
        let r = R::new(x, cy - 11.0, w, 22.0);
        let h = Hit::Panel(t, H_TAB + i as u32);
        if selected {
            let focused = a.focus == Focus::Panel(t);
            let (bg, border) = match (th.dark, focused) {
                (true, true) => (0x233558ff, 0x2e4d89ff),
                (true, false) => (0x26282cff, 0x40434aff),
                (false, true) => (0xe3ebfeff, 0xa7c5ffff),
                (false, false) => (0xe9eaeeff, 0xd1d3d9ff),
            };
            a.gfx.fill_round(r, 6.0, bg);
            a.gfx.stroke_round(r, 6.0, border, 1.0);
        } else if a.hover_is(h) {
            a.gfx.fill_round(r, 6.0, th.toolbar_hover);
        }
        a.gfx.text(label, R::new(r.x + 10.0, r.y, lw + 2.0, r.h), Font::Ui13, th.fg_strong, Align::Left);
        a.push_hit(r, h);
        if selected {
            let c = R::new(r.x + 10.0 + lw + 4.0, cy - 8.0, 16.0, 16.0);
            let ch = Hit::Panel(t, H_CLOSE + i as u32);
            if a.hover_is(ch) {
                a.gfx.fill_round(c, 3.0, th.toolbar_hover);
            }
            a.gfx.icon(icons::CLOSE, th.dark, c.x + 2.0, c.y + 2.0, 12.0);
            a.push_hit(c, ch);
        }
        w
    }
    fn header_button(a: &mut App, t: Tool, x: f32, cy: f32, ic: icons::Icon, id: u32) -> f32 {
        let r = R::new(x, cy - 11.0, 22.0, 22.0);
        let h = Hit::Panel(t, id);
        a.button_bg(r, h, 4.0);
        a.gfx.icon(ic, a.theme.dark, r.x + 3.0, r.y + 3.0, 16.0);
        a.push_hit(r, h);
        r.w
    }
}
impl Panel for Terminal {
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(A_OPTIONS, icons::MORE_V, "Options")]
    }
    /// OpenIDEA's Terminal header: the title, the session tabs, then New Tab (+)
    /// and New Predefined Session (˅) right after the last tab.
    fn header(&mut self, a: &mut App, t: Tool, r: R) -> bool {
        let cy = r.y + 8.5 + 12.0;
        let title = t.title();
        let tw = a.gfx.measure(title, Font::Ui13Bold);
        a.gfx.text(title, R::new(r.x + 12.0, r.y + 8.5, tw + 2.0, 24.0), Font::Ui13Bold, a.theme.fg_strong, Align::Left);
        let mut x = r.x + 12.0 + tw + 10.0;
        let right = r.r() - 8.0 - 2.0 * 28.0;
        a.gfx.clip(R::new(r.x, r.y, (right - r.x).max(0.0), HEADER));
        let names = self.names(a);
        let selected = self.selected();
        for (i, name) in names.iter().enumerate() {
            x += Self::header_tab(a, t, x, cy, name, i, i == selected) + 2.0;
        }
        x += 2.0;
        x += Self::header_button(a, t, x, cy, icons::ADD, A_NEW) + 2.0;
        Self::header_button(a, t, x, cy, icons::CHEVRON_DOWN, H_SESSIONS);
        a.gfx.unclip();
        true
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let t = Tool::Terminal;
        match id {
            90000.. => if let Some(id)=self.ssh_ids.get((id-90000)as usize).cloned(){self.ssh_tab(a,id,None)},
            A_NEW => self.new_tab(a, None, None),
            A_OPTIONS => {
                let items = self.options_menu(t);
                let r = a.hit_rect(Hit::PanelAction(t, A_OPTIONS));
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            A_CLOSE => {
                let i = self.selected();
                self.close_tab(a, i)
            }
            A_CLOSE_ALL => self.close(a, |_| false),
            A_CLOSE_OTHERS => {
                let keep = self.active;
                self.close(a, |j| j == keep)
            }
            A_TAB_CLOSE..A_TAB_OTHERS => self.close_tab(a, (id - A_TAB_CLOSE) as usize),
            A_TAB_OTHERS..600 => {
                let keep = (id - A_TAB_OTHERS) as usize;
                self.active = keep;
                self.close(a, |j| j == keep)
            }
            A_SHELL..A_TAB_CLOSE => {
                if let Some(shell) = self.shells.get((id - A_SHELL) as usize).cloned() {
                    let name = std::path::Path::new(&shell).file_stem().map(|s| s.to_string_lossy().into_owned());
                    self.new_tab(a, Some(shell), name)
                }
            }
            _ => {}
        }
    }
    fn opened(&mut self, a: &mut App) {
        if a.ide.term_cwd.is_some() || self.tabs.is_empty() {
            self.new_tab(a, None, None)
        } else {
            self.git = false;
            self.want_spare = true;
            self.poll_spare(a);
        }
    }
    fn poll(&mut self, a: &mut App) {
        for tab in &mut self.tabs {
            tab.poll();
        }
        self.poll_spare(a);
        if self.watch && !a.terminal.is_running() {
            self.watch = false;
            for tool in [Tool::Commit, Tool::Git] {
                a.with_panel(tool, |p, a| p.opened(a));
            }
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        a.gfx.clip(b);
        // OpenIDEA's `.output`: 6px top and 8px left padding.
        let mut r = R::new(b.x + 8., b.y + 6., (b.w - 16.).max(1.), (b.h - 8.).max(1.));
        let lh = a.gfx.line_h.max(12.);
        let cw = a.gfx.char_w.max(4.);
        let rows = (r.h / lh).max(1.) as usize;
        let cols = (r.w / cw).max(2.) as usize;
        self.size = (cols, rows);
        if self.git {
            let con = a.terminal.console.clone();
            let c = con.lock();
            a.paint_console(r, &c.lines, None, Some((&c.colors, c.line_id(0))))
        } else if let Some(tab) = self.tabs.get_mut(self.active) {
            match &mut tab.state {
                State::Ready(tab) => {
                    let mut s = tab.screen.lock();
                    if !matches!(a.drag,super::app::Drag::SplitBottom{..}|super::app::Drag::SplitProject{..}|super::app::Drag::SplitRight{..})
                        && !s.lines.is_empty() && (s.cols, s.rows) != (cols, rows) {
                        s.cols = cols;
                        s.rows = rows;
                        drop(s);
                        let _ = tab.manager.resize(tab.info.id, cols as u16, rows as u16);
                        s = tab.screen.lock()
                    }
                    a.push_hit(r, Hit::Panel(t, H_BODY));
                    tab.scroll = tab.scroll.min(s.lines.len().saturating_sub(rows));
                    let end=s.lines.len()-tab.scroll;
                    let (start,top)=viewport(end,r.b(),r.h,lh);
                    let rows=end-start;
                    a.gfx.clip(r);
                    for (i, line) in s.lines.iter().skip(start).take(rows).enumerate() {
                        if self.match_row==Some((start+i).wrapping_add(s.dropped)){
                            a.gfx.fill(R::new(r.x,top+i as f32*lh,r.w,lh),a.theme.tree_selected);
                        }
                        let colors=&s.colors[start+i];
                        let color=|j:usize|colors.get(j).copied().unwrap_or(0);
                        let mut from=0;
                        while from<line.len(){
                            let c=color(from);
                            let mut end=from+1;
                            while end<line.len() && color(end)==c{end+=1}
                            let offset=from as f32*cw;
                            if offset>=r.w{break}
                            a.gfx.text(&line[from..end].iter().collect::<String>(),R::new(r.x+offset,top+i as f32*lh,r.w-offset,lh),Font::Code,if c==0{a.theme.fg_strong}else if a.theme.dark{c}else{on_light(c)},Align::Left);
                            from=end;
                        }
                    }
                    s.draw_urls(a,r,start,end,top,cw,lh);
                    if s.closed {
                        a.gfx.text(
                            "Process finished",
                            R::new(r.x, r.b() - lh, r.w, lh),
                            Font::Ui13,
                            a.theme.fg_muted,
                            Align::Right,
                        )
                    } else if (a.caret_on || !crate::state::options().terminal.cursor_blink) && a.focus == Focus::Panel(t) && s.y >= start && s.y < start + rows {
                        let x = r.x + s.x as f32*cw;
                        let y = top + (s.y-start) as f32*lh;
                        match crate::state::options().terminal.cursor_shape.as_str() {
                            "block" => a.gfx.fill(R::new(x,y,cw,lh),(a.theme.caret & 0xffffff00)|130),
                            "underline" => a.gfx.fill(R::new(x,y+lh-2.,cw,2.),a.theme.caret),
                            _ => a.gfx.fill(R::new(x,y,2.,lh),a.theme.caret)
                        }
                    }
                    a.gfx.unclip();
                }
                State::Failed(e) => {
                    let e = e.clone();
                    a.ui_empty(r, &e, &[])
                }
                State::Starting(_) => {}
            }
        } else {
            a.ui_empty(r, "No active sessions", &[])
        }
        // Find bar floats over the output so ConPTY keeps its size.
        if let Some(field)=&mut self.search{
            let width=(r.w-230.).clamp(90.,340.);
            let bar=R::new(r.r()-(width+225.).min(r.w),b.y+2.,(width+225.).min(r.w),30.);
            a.gfx.fill(bar,a.theme.popup);
            let info=if field.text.is_empty(){""}else if self.match_row.is_some(){"Enter ↓  Shift+Enter ↑"}else{"No matches"};
            a.ui_field(field,R::new(bar.x+4.,bar.y+2.,width,26.),a.focus==Focus::Panel(t),Hit::Panel(t,800001));
            a.ui_label(R::new(bar.x+width+14.,bar.y+2.,175.,26.),info);
            a.ui_button(R::new(bar.r()-30.,bar.y+2.,28.,26.),"×",false,true,Hit::Panel(t,800002));
        }
        a.gfx.unclip()
    }
    fn click(&mut self, a: &mut App, id: u32, _: f32, _: f32, _: u32) {
        let t = Tool::Terminal;
        match id {
            800002=>{self.search=None;self.match_row=None;}
            800001=>{}
            // Clicking the session gives typing back to the shell.
            H_BODY if self.search.is_some()=>{self.search=None;self.match_row=None;}
            A_NEW => self.new_tab(a, None, None),
            H_SESSIONS => {
                self.shells = ide_terminal::available_shells();
                let mut items: Vec<MenuItem> = self
                    .shells
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let name = std::path::Path::new(s).file_stem().map(|n| n.to_string_lossy().into_owned());
                        MenuItem::new(name.unwrap_or_else(|| s.clone()), Action::Panel(t, A_SHELL + i as u32))
                            .icon(icons::TERMINAL)
                    })
                    .collect();
                items.push(MenuItem::sep());
                self.ssh_ids.clear();
                let mut hosts=Vec::new();
                for c in super::ssh::manager().configs(){
                    let label=if c.name.is_empty(){c.label()}else{format!("{} ({})",c.name,c.label())};
                    hosts.push(MenuItem::new(label,Action::Panel(t,90000+self.ssh_ids.len()as u32)));
                    self.ssh_ids.push(c.id);
                }
                hosts.push(MenuItem::new("SSH Configurations…",Action::Settings(Some("SSH Configurations".into()))));
                items.push(MenuItem::sub("SSH Session…",hosts));
                items.push(MenuItem::new("Browse SSH Host…",Action::Tool(Tool::RemoteHost)));
                items.push(MenuItem::new("Settings", Action::Settings(Some("Terminal".into()))).icon(icons::SETTINGS16));
                let r = a.hit_rect(Hit::Panel(t, H_SESSIONS));
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            H_TAB..H_CLOSE => {
                let i = (id - H_TAB) as usize;
                self.search=None;self.match_row=None;
                self.git = i == self.tabs.len();
                if i < self.tabs.len() {
                    self.active = i
                }
                a.focus = Focus::Panel(t);
            }
            H_CLOSE..A_SHELL => self.close_tab(a, (id - H_CLOSE) as usize),
            _ => {}
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        let t = Tool::Terminal;
        if let H_TAB..H_CLOSE = id {
            let i = id - H_TAB;
            let items = vec![
                MenuItem::new("Close Tab", Action::Panel(t, A_TAB_CLOSE + i)).icon(icons::CLOSE),
                MenuItem::new("Close All Tabs", Action::Panel(t, A_CLOSE_ALL)),
                MenuItem::new("Close Other Tabs", Action::Panel(t, A_TAB_OTHERS + i))
                    .enabled(self.tabs.len() > 1 && (i as usize) < self.tabs.len()),
            ];
            a.open_menu(items, x, y);
        }
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        if let Some(Tab { state: State::Ready(s), .. }) = self.tabs.get_mut(self.active) {
            s.scroll = (s.scroll as f32 - l).max(0.) as usize
        }
    }
    fn key(&mut self, a: &mut App, v: u16, m: &Mods) -> bool {
        if self.git {
            return false;
        }
        if m.ctrl && v==VK_F.0{
            self.search=Some(super::ui::TextField::new("").placeholder("Find in terminal"));
            self.match_row=None;return true
        }
        if let Some(field)=&mut self.search{
            match VIRTUAL_KEY(v){
                VK_ESCAPE=>{self.search=None;self.match_row=None;}
                VK_RETURN|VK_F3=>self.find(m.shift,true),
                _=>{if field.key(v,m,a.hwnd){self.find(true,false);}else{return false}}
            }
            return true
        }
        let data = match VIRTUAL_KEY(v) {
            VK_T if m.ctrl && m.shift => {
                self.new_tab(a, None, None);
                return true;
            }
            VK_ESCAPE if !crate::state::options().terminal.escape_to_editor => "\x1b",
            VK_C if m.ctrl => "\x03",
            #[cfg(target_os = "macos")]
            VK_R if m.ctrl => "\x12",
            VK_D if m.ctrl => "\x04",
            VK_L if m.ctrl => "\x0c",
            VK_V if m.ctrl => {
                return super::sys::clipboard_get(a.hwnd)
                    .is_some_and(|s| self.send(&s.replace("\r\n", "\r").replace('\n', "\r")));
            }
            VK_RETURN => "\r",
            VK_BACK => "\x7f",
            VK_TAB => "\t",
            VK_UP => "\x1b[A",
            VK_DOWN => "\x1b[B",
            VK_RIGHT => "\x1b[C",
            VK_LEFT => "\x1b[D",
            VK_HOME => "\x1b[H",
            VK_END => "\x1b[F",
            VK_DELETE => "\x1b[3~",
            _ => return false,
        };
        self.send(data)
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        if let Some(field)=&mut self.search{field.char(c);self.find(true,false);return true}
        self.send(&c.to_string())
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &Session) -> String {
        s.screen.lock().lines.iter().map(|l| l.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
    }
    fn wait(s: &Session, needle: &str, since: Instant) -> Duration {
        loop {
            if text(s).contains(needle) {
                return since.elapsed();
            }
            assert!(since.elapsed() < Duration::from_secs(15), "no {needle:?} in:\n{}", text(s));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn key(shell: &str) -> Key {
        Key { args:vec![], dir: std::env::temp_dir(), shell: Some(shell.into()) }
    }

    #[test]
    fn shell_persists() {
        let t = spawn(&key(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }), DEFAULT_SIZE, Arc::new(|| {})).unwrap();
        t.manager.write(t.info.id, if cfg!(windows) { "set OSIRIS_QA=works\r" } else { "OSIRIS_QA=works\r" }).unwrap();
        t.manager.write(t.info.id, if cfg!(windows) { "echo result-%OSIRIS_QA%\r" } else { "echo result-$OSIRIS_QA\r" }).unwrap();
        wait(&t, "result-works", Instant::now());
    }

    /// The cursor-position reply goes out from the output thread: nobody polls
    /// the session here, yet PowerShell reaches its prompt and runs a command.
    #[cfg(windows)]
    #[test]
    fn powershell_ready_without_ui_thread() {
        let since = Instant::now();
        let t = spawn(&key("powershell.exe"), DEFAULT_SIZE, Arc::new(|| {})).unwrap();
        let prompt = wait(&t, "PS ", since);
        t.manager.write(t.info.id, "Write-Output ('osiris-' + (40+2))\r").unwrap();
        let ran = wait(&t, "osiris-42", since);
        eprintln!("powershell prompt {prompt:?}, first command {ran:?}");
        assert!(!text(&t).contains("Copyright"), "banner shown:\n{}", text(&t));
        assert!(prompt < Duration::from_secs(3), "prompt took {prompt:?}");
    }

    #[test]
    fn ansi_repaint(){
        let mut s=Screen{cols:80,rows:20,..Default::default()};
        let mut p=vte::Parser::new();
        p.advance(&mut s,b"\x1b[32m*\x1b[0mx\x1b[38;5;196mR\x1b[38;2;1;2;3mT");
        assert_eq!(s.colors[0],vec![ansi(2),0,0xff0000ff,0x010203ff]);
        p.advance(&mut s,b"\r\x1b[0mX\x1b[K");
        assert_eq!(s.colors[0],vec![0]);
    }
    #[test]
    fn wrapped_git_link() {
        let mut screen = Screen { cols: 13, rows: 3, ..Default::default() };
        let mut parser = vte::Parser::new();
        parser.advance(&mut screen,b"To https://github.com/org/repo.git\r\nnext");
        assert_eq!(screen.continued, [false,true,true,false]);
        let text:String=screen.lines.range(..3).flatten().collect();
        assert_eq!(crate::win::web_links::urls(&text).next(),Some((3,"https://github.com/org/repo.git")));
        parser.advance(&mut screen,b"\x1b[2Jnew");
        assert_eq!(screen.continued,[false]);
    }

    #[test]
    fn conpty_handshake() {
        let mut screen = Screen { cols: 100, rows: 20, ..Default::default() };
        let mut parser = vte::Parser::new();
        parser.advance(&mut screen, b"\x1b[1t\x1b[6");
        parser.advance(&mut screen, b"n\x1b[c\x1b[3;5H\x1b[6n");
        assert_eq!(screen.reply, "\x1b[1;1R\x1b[?1;2c\x1b[3;5R");
    }

    #[test]
    fn input_while_starting() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut term = Terminal::default();
        term.tabs.push(Tab { name: "Local".into(), state: State::Starting(rx), input: String::new() });
        assert!(term.send(if cfg!(windows) { "set /a 1324+4321\r" } else { "echo $((1324+4321))\r" }));
        tx.send(spawn(&key(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }), DEFAULT_SIZE, Arc::new(|| {}))).unwrap();
        term.tabs[0].poll();
        let State::Ready(s) = &term.tabs[0].state else { panic!("not ready") };
        wait(s, "5645", Instant::now());
    }

    #[test]
    fn spare_is_reused_only_for_the_same_shell_and_dir() {
        let k = key(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
        let mut term = Terminal::default();
        let spare = |k: &Key| Tab { name: String::new(), state: start(k.clone(), DEFAULT_SIZE, Arc::new(|| {})), input: String::new() };
        term.spare = Some((k.clone(), spare(&k), Instant::now()));
        // Still starting is fine: it is further along than a new shell.
        assert!(term.take_spare(&k).is_some());
        assert!(term.spare.is_none());
        term.spare = Some((k.clone(), spare(&k), Instant::now()));
        assert!(term.take_spare(&Key { dir: k.dir.join("other"), ..k.clone() }).is_none());
        term.spare = Some((k.clone(), spare(&k), Instant::now()));
        assert!(term.take_spare(&key("powershell.exe")).is_none());
        let mut dead = spare(&k);
        while dead.starting() {
            dead.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        if let State::Ready(s) = &dead.state {
            s.screen.lock().closed = true;
        }
        term.spare = Some((k.clone(), dead, Instant::now()));
        assert!(term.take_spare(&k).is_none());
    }

    /// A tab taken from a warm spare already shows its prompt.
    #[cfg(windows)]
    #[test]
    fn new_tab_from_spare_is_instant() {
        let k = key("powershell.exe");
        let mut term = Terminal::default();
        let mut tab = Tab { name: String::new(), state: start(k.clone(), DEFAULT_SIZE, Arc::new(|| {})), input: String::new() };
        let since = Instant::now();
        loop {
            tab.poll();
            if let State::Ready(s) = &tab.state
                && text(s).contains("PS ")
            {
                break;
            }
            assert!(since.elapsed() < Duration::from_secs(15));
            std::thread::sleep(Duration::from_millis(5));
        }
        term.spare = Some((k.clone(), tab, Instant::now()));
        let click = Instant::now();
        let State::Ready(s) = term.take_spare(&k).unwrap() else { panic!("not ready") };
        assert!(text(&s).contains("PS "));
        assert!(click.elapsed() < Duration::from_millis(50), "{:?}", click.elapsed());
    }

    #[test]
    fn tab_names_follow_openidea() {
        assert_eq!(next_name(&[], "Local"), "Local");
        assert_eq!(next_name(&["Local"], "Local"), "Local (2)");
        assert_eq!(next_name(&["Local", "Local (2)"], "Local"), "Local (3)");
        assert_eq!(next_name(&["Local (2)"], "Local"), "Local");
    }
}
#[cfg(all(test, windows))]
#[test]
fn terminal_drag_and_url_hits() {
    use super::{*, app::Drag};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Terminal test"),
            WS_POPUP, 0,0,1000,800,None,None,None,None).unwrap();
        let mut a=App::new(hwnd,gfx::Gfx::new(hwnd,96.).unwrap(),true);
        a.width=1000.;
        a.height=800.;
        a.gfx.resize(1000,800);
        let mut term=Terminal::default();
        let key=Key { args:vec![], dir:std::env::temp_dir(),shell:Some("cmd.exe".into()) };
        let session=spawn(&key,(80,20),Arc::new(||{})).unwrap();
        let screen=session.screen.clone();
        let url="https://github.com/org/project/pull/new/dev";
        let now=Instant::now();
        while screen.lock().lines.is_empty() {
            assert!(now.elapsed()<Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(200));
        term.tabs.push(Tab{name:"Local".into(),state:State::Ready(session),input:String::new()});
        {
            let mut s=screen.lock();
            let mut parser=vte::Parser::new();
            parser.advance(&mut *s,format!("\x1b[2J{}To {url}\r\n> ","history\r\n".repeat(50)).as_bytes());
        }
        a.drag=Drag::SplitBottom{y0:0.,h0:0.};
        let mut baseline=None;
        for height in (200..380).step_by(3) {
            a.hits.clear();
            a.web_links.clear();
            assert!(a.gfx.begin());
            term.paint(&mut a,Tool::Terminal,R::new(0.,750.-height as f32,960.,height as f32));
            a.gfx.end();
            assert_eq!(screen.lock().rows,20);
            assert_eq!(a.web_links,[url]);
            let rect=a.hit_rect(Hit::WebLink(0));
            assert_eq!(a.hit_at(rect.x+2.,rect.y+2.),Some(Hit::WebLink(0)));
            assert_eq!(*baseline.get_or_insert(rect.y),rect.y);
        }
        let rect=a.hit_rect(Hit::WebLink(0));
        a.drag=Drag::None;
        a.on_mouse_down(rect.x+2.,rect.y+2.);
        assert!(a.pressed_url.is_some());
        a.on_mouse_move(rect.x+20.,rect.y+2.);
        assert!(a.pressed_url.is_none());
        a.on_mouse_up(rect.x+2.,rect.y+2.);
        assert!(a.gfx.begin());
        term.paint(&mut a,Tool::Terminal,R::new(0.,550.,960.,200.));
        a.gfx.end();
        assert_ne!(screen.lock().rows,20);
        drop(a);
        let _=DestroyWindow(hwnd);
    }
}
