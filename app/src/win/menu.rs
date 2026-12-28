//! Islands-style popup menus (main menu, ⚙ menu, ⋯ tool windows, context
//! menus), painted like every other widget so they match the workbench.
//! Submenus open on hover; the keyboard works as in IDEA (arrows, Enter, Esc).

use super::app::{App, Hit};
use super::gfx::{Align, Font, R};
use super::tools::Tool;
use crate::icons::{self, Icon};
use std::path::PathBuf;

/// What a menu item does. Kept as data so menus can be built anywhere and run
/// later from the window procedure (some actions open system dialogs).
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    ChooseSource(&'static str),
    Insert(String),
    Macro(bool,String),
    Location(PathBuf,usize),
    NavPoint(PathBuf,usize),
    Deploy(&'static str,String),
    SinglePath(&'static str,PathBuf),
    CopyText(String),
    Thread(i64),
    None,
    /// A command of the main menu (ids in `win/mod.rs`).
    Menu(usize),
    /// Show (or focus) a tool window.
    Tool(Tool),
    RemoveStripe(Tool),
    /// Move, maximize or hide a tool window from its options menu.
    ToolView(Tool, super::tool_chrome::View),
    /// Open Settings, optionally on a page (by title).
    Settings(Option<String>),
    ProjectStructure,
    Plugins,
    RunAnything,
    CheckUpdates,
    /// Installs the language server of a language, or never asks again.
    InstallServer(&'static str, bool),
    StopLsp(&'static str),
    /// Theme by name (see `Theme::by_name`).
    Theme(String),
    Preset(usize),
    /// View › Appearance modes: "zen", "distraction", "fullscreen", "presentation".
    ViewMode(String),
    /// Main toolbar visibility flags.
    Toolbar(String),
    OpenRecent(PathBuf),
    /// Routed to the tool window's `Panel::action`.
    Panel(Tool, u32),
    /// Routed to the open dialog's `Dialog::action`.
    Dialog(u32),
    /// A named workbench command (see `actions.rs`).
    Cmd(&'static str),
    /// A named command on a file or folder (Project view context menu).
    PathCmd(&'static str, PathBuf),
    /// `git <args>` streamed into the terminal.
    Git(Vec<String>),
    /// The n-th entry of the last Alt+Enter list.
    CodeAction(usize),
    /// Debugger Watches: add an expression, or remove the n-th watch.
    AddWatch(String),
    /// Puts an expression in the Debug window's evaluate field.
    DebugEval(String),
    RemoveWatch(usize),
    /// Gutter ▶: the test declared on this line of the active file.
    RunTest(usize),
    /// The menu of the Git annotations (`vcs/blame.rs`).
    Blame(u32),
    /// The menu of a Code Vision hint.
    Vision(u32),
    /// The menu of an inlay hint.
    Inlay(u32),
    /// Indentation of the active file: spaces, or 0 for tabs.
    SetIndent(u8),
    RestartLsp(&'static str),
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub shortcut: String,
    pub icon: Option<Icon>,
    pub action: Action,
    pub enabled: bool,
    pub checked: bool,
    pub children: Vec<MenuItem>,
    pub separator: bool,
}

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Icon")
    }
}

impl MenuItem {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self { label: label.into(), shortcut: String::new(), icon: None, action, enabled: true, checked: false, children: Vec::new(), separator: false }
    }
    pub fn sep() -> Self {
        Self { separator: true, ..Self::new("", Action::None) }
    }
    pub fn sub(label: impl Into<String>, children: Vec<MenuItem>) -> Self {
        Self { children, ..Self::new(label, Action::None) }
    }
    pub fn key(mut self, s: &str) -> Self {
        self.shortcut = super::settings::shortcut_label(s);
        self
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn checked(mut self, c: bool) -> Self {
        self.checked = c;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    fn selectable(&self) -> bool {
        !self.separator && self.enabled
    }
}

pub struct Menu {
    pub items: Vec<MenuItem>,
    pub x: f32,
    pub y: f32,
    pub sel: Option<usize>,
    pub child: Option<Box<Menu>>,
    /// Laid out on the last paint.
    pub rect: R,
    pub min_w: f32,
    pub database: bool,
    pub title: Option<usize>,
    pub compact: bool,
    projects: Option<Vec<MenuItem>>,
    query:String,
    offset: f32,
    row_h: f32,
}

const ROW: f32 = 26.0;
const SEP: f32 = 9.0;
const PAD: f32 = 6.0;

impl Menu {
    pub fn new(items: Vec<MenuItem>, x: f32, y: f32) -> Self {
        let projects=matches!(items.first().map(|it|&it.action),Some(Action::Cmd("file.newProject"))).then(||items.clone());
        Self { projects,query:String::new(),items, x, y, sel: None, child: None, rect: R::default(), min_w: 0.0, database:false, title:None, compact:false, offset:0., row_h:ROW }
    }

    fn contains_menu(&self,x:f32,y:f32)->bool{
        self.rect.contains(x,y)||self.child.as_ref().is_some_and(|m|m.contains_menu(x,y))
    }
    pub fn scroll(&mut self,x:f32,y:f32,lines:f32) {
        if let Some(child)=self.child.as_mut() && child.contains_menu(x,y) {child.scroll(x,y,lines);return}
        if self.compact && self.rect.contains(x,y) {
            self.offset=(self.offset+lines*self.row_h).clamp(0.,(self.height()-self.rect.h).max(0.));
            self.child=None;
            self.sel=None;
        }
    }
    fn search_height(&self)->f32{if self.projects.is_some(){34.}else{0.}}
    pub fn project_search(&mut self,ch:Option<char>)->bool{
        let Some(source)=self.projects.as_ref() else{return false};
        if let Some(c)=ch{self.query.push(c);}else{self.query.pop();}
        let q=self.query.to_lowercase();
        self.items=source.iter().filter(|it| q.is_empty() || (it.enabled && !it.separator &&
            (it.label.to_lowercase().contains(&q)||it.shortcut.to_lowercase().contains(&q)))).cloned().collect();
        self.sel=self.items.iter().position(MenuItem::selectable);
        if self.items.is_empty(){self.items.push(MenuItem::new("No matching projects",Action::None).enabled(false));}
        self.child=None;
        self.offset=0.;
        true
    }

    fn padding(&self) -> f32 { if self.database { 7. } else { PAD } }

    fn row_y(&self, i: usize) -> f32 {
        let mut y = self.rect.y + self.padding() + self.search_height() - self.offset;
        for it in &self.items[..i] {
            y += if it.separator { SEP } else { self.row_h };
        }
        y
    }

    fn height(&self) -> f32 {
        self.search_height()+self.padding() * 2.0 + self.items.iter().map(|i| if i.separator { SEP } else { self.row_h }).sum::<f32>()
    }

    /// The deepest open menu.
    pub fn deepest(&mut self) -> &mut Menu {
        if self.child.is_some() {
            return self.child.as_mut().unwrap().deepest();
        }
        self
    }

    fn at_depth(&mut self, depth: usize) -> Option<&mut Menu> {
        if depth == 0 {
            return Some(self);
        }
        self.child.as_mut()?.at_depth(depth - 1)
    }

    fn open_child(&mut self, i: usize) {
        let Some(it) = self.items.get(i) else { return };
        if it.children.is_empty() || !it.enabled {
            self.child = None;
            return;
        }
        if self.child.as_ref().is_some_and(|c| c.y == self.row_y(i) - if self.database {12.} else {PAD}) {
            return;
        }
        let mut c = Menu::new(it.children.clone(), self.rect.r() - 2.0, self.row_y(i) - if self.database {12.} else {PAD});
        c.database=self.database; c.compact=self.compact;
        if c.database { c.step(true); }
        self.child = Some(Box::new(c));
    }

    fn step(&mut self, down: bool) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let mut i = self.sel.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if self.items[i].selectable() {
                self.sel = Some(i);
                return;
            }
        }
    }
}

impl App {
    pub fn open_menu(&mut self, items: Vec<MenuItem>, x: f32, y: f32) {
        self.ide.comp = None;
        self.menu = Some(Menu::new(items, x, y));
    }

    /// Opens a menu under a widget rectangle, like IDEA's dropdowns.
    pub fn open_menu_below(&mut self, items: Vec<MenuItem>, r: R) {
        self.open_menu(items, r.x, r.b() + 2.0);
        if let Some(m) = self.menu.as_mut() {
            m.min_w = r.w;
        }
    }

    pub fn paint_menus(&mut self) {
        let Some(mut m) = self.menu.take() else { return };
        self.paint_menu(&mut m, 0, 0.);
        self.menu = Some(m);
    }

    fn paint_menu(&mut self, m: &mut Menu, depth: u8, parent_w:f32) {
        let t = self.theme;
        let font = if m.database { Font::Ui14 } else { Font::Ui13 };
        let has_icons = m.items.iter().any(|i| i.icon.is_some() || i.checked);
        let icon_w = if m.database {20.} else if has_icons { 24.0 } else { 0.0 };
        let mut label_w: f32 = 0.0;
        let mut key_w: f32 = 0.0;
        let mut compact_width=100f32;
        for it in &m.items {
            let label=self.gfx.measure(&it.label,font);
            label_w=label_w.max(label);
            let suffix=if !it.shortcut.is_empty(){
                let key=self.gfx.measure(&it.shortcut,font);
                key_w=key_w.max(key);
                key+24.
            }else if !it.children.is_empty(){25.}else{0.};
            compact_width=compact_width.max(label+suffix);
        }
        let has_sub = m.items.iter().any(|i| !i.children.is_empty());
        let w = (PAD + 10.0 + icon_w + label_w + if key_w > 0.0 { 32.0 + key_w } else { 0.0 } + if has_sub { 28.0 } else { 16.0 } + PAD).max(m.min_w).max(160.0);
        let w=if m.projects.is_some(){
            let rows=m.items.iter().filter(|it|!it.separator).count() as f32;
            m.row_h=((self.height-60.-(m.items.len() as f32-rows)*SEP)/rows.max(1.)).floor().clamp(15.,30.);
            w.clamp(410.,620.).min((self.width-8.).max(100.))
        }else if m.compact {
            m.row_h=24.;
            m.min_w.max(compact_width+if has_icons{49.}else{30.}).min((self.width-8.).max(100.))
        }else if m.database {
            let rows=m.items.iter().filter(|i|!i.separator).count() as f32;
            let available=self.height-8.-m.padding()*2.-(m.items.len() as f32-rows)*SEP;
            m.row_h=(available/rows.max(1.)).floor().clamp(16.,24.);
            (label_w+49.).max(if depth==0{198.}else{216.})
        }else{
            let rows=m.items.iter().filter(|i|!i.separator).count() as f32;
            let available=self.height-8.-m.padding()*2.-(m.items.len() as f32-rows)*SEP;
            m.row_h=(available/rows.max(1.)).floor().clamp(15.,ROW);
            w
        };
        let h = if m.compact {m.height().min((self.height-44.).max(36.))} else {m.height()};
        m.offset=m.offset.min((m.height()-h).max(0.));
        let mut x = m.x;
        let mut y = m.y;
        if x + w > self.width - 4.0 {
            // Submenus flip to the parent's left side; roots slide in.
            x = if depth > 0 { (m.x - w - (parent_w - 4.0)).max(4.0) } else { (self.width - 4.0 - w).max(4.0) };
        }
        if y + h > self.height - 4.0 {
            y = (self.height - 4.0 - h).max(4.0);
        }
        m.rect = R::new(x, y, w, h);
        let r = m.rect;
        for i in 1..=4 {
            let s = i as f32 * 2.0;
            self.gfx.fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 2.0, r.w + s, r.h + s), 10.0 + s / 2.0, 0x00000010);
        }
        self.gfx.fill_round(r, 8.0, t.popup);
        self.gfx.stroke_round(r, 8.0, t.border_popup, 1.0);
        self.hits.push((r, Hit::MenuArea(depth)));
        let mut yy = r.y + m.padding()-m.offset;
        if m.projects.is_some(){
            let search=R::new(r.x+10.,yy,r.w-20.,28.);
            self.gfx.stroke_round(search,5.,t.border_popup,1.);
            let empty=m.query.is_empty();
            self.gfx.text(if empty{"Search projects or actions"}else{&m.query},R::new(search.x+8.,yy,search.w-16.,28.),Font::Ui13,if empty{t.fg_muted}else{t.fg_strong},Align::Left);
            yy+=m.search_height();
        }
        if m.compact && m.height()>h {
            self.gfx.fill_round(R::new(r.r()-5.,r.y+m.offset*h/m.height(),3.,h*h/m.height()),1.,t.fg_muted);
        }
        for (i, it) in m.items.iter().enumerate() {
            if m.compact {
                let step=if it.separator{SEP}else{m.row_h};
                if yy<r.y || yy+step>r.y+h {yy+=step;continue}
            }
            if it.separator {
                self.gfx.fill(R::new(r.x + PAD + 8.0, yy + SEP / 2.0, r.w - 2.0 * PAD - 16.0, 1.0), t.border_popup);
                yy += SEP;
                continue;
            }
            let row = R::new(r.x + PAD, yy, r.w - 2.0 * PAD, m.row_h);
            if m.sel == Some(i) && it.enabled {
                self.gfx.fill_round(row, 4.0, t.tree_selected);
            }
            let fg = if it.enabled { t.fg_strong } else { t.fg_faint };
            let mut tx = row.x + if m.compact{4.}else if m.database{8.}else{10.};
            if has_icons {
                if matches!(it.action,Action::OpenRecent(_)) && !it.shortcut.is_empty(){
                    let badge=R::new(tx,row.y+(m.row_h-18.)/2.,18.,18.);
                    self.gfx.fill_round(badge,5.,if it.checked{0x99610fff}else{0x4468aaff});
                    self.gfx.text(&it.label.chars().take(1).collect::<String>().to_uppercase(),badge,Font::Ui12,0xffffffff,Align::Center);
                }else if let Some(ic) = it.icon.filter(|_| !it.checked && m.projects.is_some() || crate::state::options().appearance.menu_icons) {
                    let size = if m.database { 14. } else { 16. };
                    self.gfx.icon(ic, t.dark, tx, row.y + (m.row_h-size)/2., size);
                } else if it.checked {
                    self.gfx.icon(icons::CHECKED, t.dark, tx, row.y + (m.row_h-16.)/2., 16.0);
                }
                tx += icon_w;
            }
            if m.projects.is_some() && matches!(it.action,Action::OpenRecent(_)){
                let name=(self.gfx.measure(&it.label,Font::Ui13Bold)+12.).min(row.w*0.45);
                self.gfx.text(&it.label,R::new(tx,row.y,name,m.row_h),Font::Ui13Bold,fg,Align::Left);
                self.gfx.text(&it.shortcut,R::new(tx+name,row.y,(row.r()-tx-name-8.).max(1.),m.row_h),Font::Ui12,t.fg_muted,Align::Left);
                self.hits.push((row,Hit::MenuItem(depth,i as u16)));
                yy+=m.row_h;
                continue;
            }
            let reserve=if m.compact && !it.shortcut.is_empty(){self.gfx.measure(&it.shortcut,font)+16.}else if m.compact && !it.children.is_empty(){24.}else{8.};
            self.gfx.text(&it.label, R::new(tx, row.y, (row.r()-tx-reserve).max(1.), m.row_h), if matches!(it.action,Action::OpenRecent(_)){Font::Ui13Bold}else{font}, fg, Align::Left);
            if !it.shortcut.is_empty() {
                let key_w=if m.compact{reserve-16.}else{key_w};
                let sr = R::new(row.r() - key_w - if m.compact { 8. } else if has_sub {24.} else {12.}, row.y, key_w + 2.0, m.row_h);
                self.gfx.text(&it.shortcut, sr, font, t.fg_muted, Align::Right);
            }
            if !it.children.is_empty() {
                self.gfx.icon(icons::CHEVRON_RIGHT, t.dark, row.r() - 22.0, row.y + (m.row_h-16.)/2., 16.0);
            }
            self.hits.push((row, Hit::MenuItem(depth, i as u16)));
            yy += m.row_h;
        }
        if let Some(c) = m.child.as_mut() {
            c.x = r.r() - if m.database {5.}else{2.};
            self.paint_menu(c, depth + 1,r.w);
        }
    }

    /// Pointer over a menu row: select it and open its submenu.
    pub fn menu_hover(&mut self, depth: u8, i: usize) -> bool {
        let Some(root) = self.menu.as_mut() else { return false };
        let Some(m) = root.at_depth(depth as usize) else { return false };
        if i>=m.items.len(){return false}
        if m.sel == Some(i) && (m.items[i].children.is_empty() || m.child.is_some()) {
            return false;
        }
        m.sel = m.items.get(i).filter(|it| it.selectable()).map(|_| i);
        m.open_child(i);
        true
    }

    /// Click on a row. Returns the action to run once the menu is closed.
    pub fn menu_click(&mut self, depth: u8, i: usize) -> Option<Action> {
        let root = self.menu.as_mut()?;
        let m = root.at_depth(depth as usize)?;
        let it = m.items.get(i)?.clone();
        if !it.selectable() {
            return None;
        }
        if !it.children.is_empty() {
            m.sel = Some(i);
            m.open_child(i);
            if let Some(c) = m.child.as_mut() {
                if c.sel.is_none() { c.step(true); }
            }
            return None;
        }
        self.menu = None;
        Some(it.action)
    }

    /// Keyboard while a menu is open. Returns an action to run, if any.
    pub fn menu_key(&mut self, vk: u16) -> Option<Action> {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let key = VIRTUAL_KEY(vk);
        let root = self.menu.as_mut()?;
        if key==VK_BACK && root.project_search(None){return None}
        // Depth of the deepest menu, to close it with Left / Esc.
        let mut depth = 0;
        {
            let mut m: &Menu = root;
            while let Some(c) = m.child.as_deref() {
                m = c;
                depth += 1;
            }
        }
        if depth==0 && let Some(i)=root.title && (key==VK_LEFT || (key==VK_RIGHT && root.sel.is_none_or(|j|root.items[j].children.is_empty()))) {
            self.open_title(if key==VK_LEFT{i.wrapping_sub(1)}else{i+1});
            return None;
        }
        match key {
            VK_DOWN | VK_UP => {
                let d=root.deepest();
                d.step(key==VK_DOWN);
                if let Some(i)=d.sel && d.compact && d.rect.h>0. {
                    let y=d.row_y(i)-d.rect.y;
                    d.offset=(d.offset+y-y.clamp(4.,(d.rect.h-28.).max(4.))).max(0.);
                }
            },
            VK_RIGHT => {
                let d = root.deepest();
                if let Some(i) = d.sel {
                    d.open_child(i);
                    if let Some(c) = d.child.as_mut() {
                        if c.sel.is_none() { c.step(true); }
                    }
                }
            }
            VK_LEFT | VK_ESCAPE => {
                if depth == 0 {
                    if key == VK_ESCAPE {
                        self.menu = None;
                    }
                } else if let Some(p) = root.at_depth(depth - 1) {
                    p.child = None;
                }
            }
            VK_RETURN | VK_SPACE => {
                let d = root.deepest();
                if let Some(i) = d.sel {
                    let it = d.items[i].clone();
                    if !it.children.is_empty() {
                        d.open_child(i);
                        if let Some(c) = d.child.as_mut() {
                            if c.sel.is_none() { c.step(true); }
                        }
                    } else {
                        self.menu = None;
                        return Some(it.action);
                    }
                }
            }
            _ => {
                // Mnemonic-free type-ahead: first item starting with the letter.
                let ch = char::from_u32(vk as u32).filter(|c| c.is_ascii_alphanumeric())?;
                let d = root.deepest();
                let lc = ch.to_ascii_lowercase();
                let start = d.sel.map(|s| s + 1).unwrap_or(0);
                let n = d.items.len();
                for k in 0..n {
                    let i = (start + k) % n;
                    if d.items[i].selectable() && d.items[i].label.to_lowercase().starts_with(lc) {
                        d.sel = Some(i);
                        if d.compact && d.rect.h>0. {
                            let y=d.row_y(i)-d.rect.y;
                            d.offset=(d.offset+y-y.clamp(4.,(d.rect.h-28.).max(4.))).max(0.);
                        }
                        break;
                    }
                }
            }
        }
        None
    }
}
