use super::*;
use crate::icons;
use pl::market::{self, CATEGORIES};
fn chip(a: &mut App, x: f32, y: f32, w: f32, label: &str, on: bool, id: u32) {
    let t = a.theme;
    let r = R::new(x, y, w, 22.);
    if on || a.hover_is(Hit::Dialog(id)) {
        a.gfx.fill_round(r, 5., if on { t.tab_selected } else { t.tree_hover });
    }
    if on {
        a.gfx.stroke_round(r, 5., t.tree_selected, 1.);
    }
    a.gfx.text(label, r, Font::Ui13, t.fg_strong, Align::Center);
    a.hit(r, Hit::Dialog(id));
}
fn logo(a: &App, icon: Option<&ide_extension::package::PluginIcon>, name: &str, x: f32, y: f32, n: f32) {
    if let Some(i) = icon
        && a.gfx.catalog_svg(if a.theme.dark { i.dark.as_ref().unwrap_or(&i.light) } else { &i.light }, x, y, n)
    {
        return;
    }
    let r = R::new(x, y, n, n);
    a.gfx.fill_round(r, 9., a.theme.tree_selected);
    a.gfx.text(&name.chars().take(2).collect::<String>(), r, Font::Ui15, a.theme.fg_strong, Align::Center);
}
fn bar(a: &App, r: R, pos: f32, max: f32) {
    if max <= 0. {
        return;
    }
    let h = (r.h * r.h / (r.h + max)).max(28.).min(r.h);
    a.gfx.fill_round(R::new(r.r() - 8., r.y + (r.h - h) * pos / max, 6., h), 3., a.theme.scrollbar_thumb);
}

use crate::model::plugins::{self as pl, Installed, MarketPlugin, Plugins, Staged, host};
use std::sync::mpsc::{Receiver, channel};

#[derive(Default)]
struct Catalog {
    local: Vec<Installed>,
    market: Vec<MarketPlugin>,
}
enum Job {
    Load(bool),
    Download(String),
    Disk(PathBuf),
    Install(Review),
    Toggle(String, bool),
    Remove(String),
}
struct Review(Staged);
impl Drop for Review {
    fn drop(&mut self) {
        self.0.discard()
    }
}
type Reply = Result<(Catalog, Option<Review>, String), String>;

fn run(job: Job) -> Reply {
    let db = Plugins::new(pl::default_dir().ok_or("No plugin directory")?);
    let mut message = String::new();
    let cache = match job {
        Job::Load(true) => match db.refresh_market(&pl::read_url) {
            Ok(c) => Some(c),
            Err(e) => {
                message = e;
                db.cached_market()
            }
        },
        _ => db.cached_market(),
    };
    let index = cache.as_ref().map(|c| &c.index);
    let mut review = None;
    match job {
        Job::Load(_) => {}
        Job::Download(id) => {
            review = Some(Review(db.download(cache.as_ref().ok_or("Refresh first")?, &id, &pl::read_url)?))
        }
        Job::Disk(path) => review = Some(Review(db.stage_from_disk(&path, index)?)),
        Job::Install(s) => {
            let caps =
                s.0.capabilities().into_iter().filter_map(|(c, optional)| (!optional).then_some(c)).collect::<Vec<_>>();
            db.install(&s.0, &caps)?;
            if let Some(h) = host::host() {
                h.stop(&s.0.manifest.id)
            }
            message = format!("Installed {}", s.0.manifest.name);
        }
        Job::Toggle(id, on) => {
            db.set_enabled(&id, on)?;
            if !on && let Some(h) = host::host() {
                h.stop(&id)
            }
        }
        Job::Remove(id) => {
            if let Some(h) = host::host() {
                h.stop(&id)
            }
            db.uninstall(&id)?;
        }
    }
    let local = db.scan(index);
    let mut market = index.map(|i| pl::market::market_plugins(i, &pl::installed_versions(&local))).unwrap_or_default();
    market.sort_by_key(|p| std::cmp::Reverse(p.entry.downloads.unwrap_or(0)));
    Ok((Catalog { local, market }, review, message))
}

#[derive(Default)]
pub(super) struct Page {
    pub(super) focused: bool,
    selected: Option<usize>,
    visible: Vec<usize>,
    category: usize,
    split: f32,
    detail: f32,
    limit: f32,
    notes: bool,
    collapsed: bool,
    link: Option<String>,
    tab: u32,
    search: TextField,
    field: R,
    offset: usize,
    max: usize,
    catalog: Catalog,
    pending: Option<Receiver<Reply>>,
    review: Option<Review>,
    message: String,
    actions: Vec<Job>,
    commands: Vec<(usize, String)>,
    themes: Vec<(usize, String)>,
    confirm: Option<String>,
    loaded: bool,
}
impl Page {
    fn start(&mut self, a: &App, job: Job) {
        let (tx, rx) = channel();
        let wake = a.notify();
        self.message = "Loading...".into();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(run(job));
            wake();
        });
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.pending {
            let r = match rx.try_recv() {
                Ok(r) => r,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("Plugin worker stopped".into()),
            };
            self.pending = None;
            match r {
                Ok((c, s, m)) => {
                    self.selected = None;
                    self.detail = 0.;
                    self.catalog = c;
                    self.review = s;
                    self.message = m
                }
                Err(e) => self.message = e,
            }
        }
    }
    pub(super) fn paint(&mut self, a: &mut App, b: R) -> bool {
        if !self.loaded && self.tab == 0 {
            self.loaded = true;
            self.search = TextField::default().placeholder("Search plugins");
            self.search.search_icon = true;
            let fresh = pl::default_dir()
                .and_then(|d| pl::market::cache_age(&d))
                .is_some_and(|age| age < pl::market::REFRESH_SECS);
            self.start(a, Job::Load(!fresh))
        }
        self.poll();
        let t = a.theme;
        let x = b.x + 16.;
        let w = b.w - 32.;
        let busy = self.pending.is_some();
        a.gfx.text("Plugins", R::new(x, b.y - 4., 56., 28.), Font::Ui13Bold, t.fg_strong, Align::Left);
        chip(a, x + 58., b.y, 96., "Marketplace", self.tab == 0, 600);
        chip(a, x + 158., b.y, 70., "Installed", self.tab == 1, 601);
        let gear = R::new(x + 234., b.y, 24., 22.);
        a.gfx.icon(icons::SETTINGS16, t.dark, gear.x + 4., gear.y + 3., 16.);
        a.hit(gear, Hit::Dialog(611));
        if self.tab == 2 {
            chip(a, x + 266., b.y, 76., "Bundled", true, 602);
        }
        a.gfx.fill(R::new(b.x, b.y + 26., b.w, 1.), t.border);
        if self.tab == 2 {
            return false;
        }
        self.actions.clear();
        self.commands.clear();
        self.themes.clear();
        let bottom = b.b() - 30.;
        if self.review.is_some() {
            a.gfx.text(&self.message, R::new(x, bottom, w, 24.), Font::Ui12, t.fg_muted, Align::Left);
        }
        if let Some(Review(s)) = &self.review {
            let name = format!("{}   {}   ({})", s.manifest.name, s.manifest.version, s.manifest.id);
            a.ui_label(R::new(x, b.y + 48., w, 28.), &name);
            let publisher = if s.signer_changed {
                "Warning: signing key changed"
            } else if s.unsigned {
                "Unsigned package"
            } else {
                s.publisher.as_deref().unwrap_or("Unverified publisher")
            };
            a.ui_label(R::new(x, b.y + 80., w, 28.), publisher);
            a.ui_label(R::new(x, b.y + 112., w, 28.), "Required permissions (optional permissions are withheld)");
            let caps = s.capabilities().into_iter().filter(|(_, opt)| !*opt).collect::<Vec<_>>();
            let rows = ((bottom - b.y - 190.) / 24.).max(0.) as usize;
            self.max = caps.len().saturating_sub(rows);
            self.offset = self.offset.min(self.max);
            for (i, (c, _)) in caps.iter().skip(self.offset).take(rows).enumerate() {
                a.ui_label(R::new(x, b.y + 144. + 24. * i as f32, w, 24.), &format!("{c:?}"));
            }
            a.ui_button(
                R::new(x, bottom - 36., 170., 28.),
                "Accept and Install",
                true,
                self.offset == self.max,
                Hit::Dialog(605),
            );
            a.ui_button(R::new(x + 180., bottom - 36., 96., 28.), "Discard", false, true, Hit::Dialog(606));
            return true;
        }
        let left = (b.w * 0.45).min(340.);
        let split = b.x + left;
        self.split = split;
        let top = b.y + 35.;
        a.gfx.fill(R::new(split, b.y + 27., 1., b.h - 27.), t.border);
        let cw = (left * 0.44).min(150.);
        self.field = R::new(b.x + 8., top, left - cw - 22., 28.);
        a.ui_field(&mut self.search, self.field, self.focused, Hit::Dialog(610));
        a.ui_combo(
            R::new(split - cw - 8., top, cw, 28.),
            if self.category == 0 { "All Categories" } else { CATEGORIES[self.category - 1].1 },
            Hit::Dialog(612),
        );
        a.gfx.fill(R::new(b.x, top + 36., left, 1.), t.border);
        let q = self.search.text.trim().to_lowercase();
        let local = self.tab == 1;
        let cat = self.category.checked_sub(1).map(|i| CATEGORIES[i].0);
        self.visible.clear();
        for i in 0..if local { self.catalog.local.len() } else { self.catalog.market.len() } {
            let (name, id, who) = if local {
                let p = &self.catalog.local[i];
                if cat.is_some_and(|c| !p.manifest.declared_categories.iter().any(|v| v == c)) {
                    continue;
                }
                (&p.manifest.name, p.id(), p.publisher.as_deref().unwrap_or(""))
            } else {
                let p = &self.catalog.market[i];
                if cat.is_some_and(|c| !market::categories_of(&p.entry).contains(&c)) {
                    continue;
                }
                (&p.entry.name, p.entry.id.as_str(), p.publisher())
            };
            if q.is_empty() || [name.as_str(), id, who].iter().any(|v| v.to_lowercase().contains(&q)) {
                self.visible.push(i)
            }
        }
        if !self.selected.is_some_and(|i| self.visible.contains(&i)) {
            self.selected = self.visible.first().copied();
            self.detail = 0.;
        }
        let header = R::new(b.x, top + 37., left, 32.);
        let title = if busy {
            "Loading…".into()
        } else {
            format!("{}  {}", if local { "Installed" } else { "All Plugins" }, self.visible.len())
        };
        a.ui_tree_row(header, 0, true, !self.collapsed, None, &title, "", false, false, Hit::Dialog(615));
        let list = R::new(b.x, header.b(), left, (b.b() - header.b()).max(0.));
        let count = (list.h / 63.).ceil() as usize;
        self.max = self.visible.len().saturating_sub((list.h / 63.).floor().max(1.) as usize);
        self.offset = self.offset.min(self.max);
        if !self.collapsed {
            a.gfx.clip(list);
            for (n, &i) in self.visible.iter().skip(self.offset).take(count).enumerate() {
                let y = list.y + n as f32 * 63.;
                let sel = self.selected == Some(i);
                let row = R::new(b.x, y, left - 10., 63f32.min(list.b() - y));
                let hit = Hit::Dialog(3000 + n as u32);
                if sel || a.hover_is(hit) {
                    a.gfx.fill_round(row, 4., if sel { t.tree_selected } else { t.tree_hover });
                }
                a.hit(row, hit);
                let (name, ic, sub, label, job, on) = if local {
                    let p = &self.catalog.local[i];
                    (
                        &p.manifest.name,
                        p.icon.as_ref(),
                        p.manifest.version.clone(),
                        if p.enabled { "Disable" } else { "Enable" },
                        Job::Toggle(p.id().into(), !p.enabled),
                        true,
                    )
                } else {
                    let p = &self.catalog.market[i];
                    let e = &p.entry;
                    (
                        &e.name,
                        e.icon.as_ref(),
                        format!("{}   {}", market::format_downloads(e.downloads.unwrap_or(0)), e.publisher),
                        if !p.compatible {
                            "Incompatible"
                        } else if p.is_update() {
                            "Update"
                        } else if p.installed.is_some() {
                            "Installed"
                        } else {
                            "Install"
                        },
                        Job::Download(e.id.clone()),
                        p.compatible && (p.installed.is_none() || p.is_update()),
                    )
                };
                logo(a, ic, name, b.x + 12., y + 10., 40.);
                let bw = a.gfx.measure(label, Font::Ui13).ceil() + 20.;
                a.gfx.text(
                    name,
                    R::new(b.x + 64., y + 9., left - bw - 90., 23.),
                    Font::Ui13Bold,
                    t.fg_strong,
                    Align::Left,
                );
                if !local {
                    a.gfx.icon(icons::DOWNLOAD, t.dark, b.x + 64., y + 35., 12.);
                }
                a.gfx.text(
                    &sub,
                    R::new(b.x + if local { 64. } else { 79. }, y + 30., left - 104., 22.),
                    Font::Ui12,
                    t.fg_muted,
                    Align::Left,
                );
                if y + 34. <= list.b() {
                    a.ui_button(
                        R::new(split - bw - 22., y + 10., bw, 24.),
                        label,
                        sel && on,
                        on && !busy,
                        Hit::Dialog(700 + self.actions.len() as u32),
                    );
                    self.actions.push(job);
                }
            }
            a.gfx.unclip();
            bar(a, list, self.offset as f32 * 63., self.max as f32 * 63.);
        }
        let right = R::new(split + 1., b.y + 27., b.r() - split - 1., b.h - 27.);
        let x = right.x + 16.;
        let w = right.w - 42.;
        let Some(i) = self.selected else {
            a.gfx.paragraph(
                if !self.message.is_empty() {
                    &self.message
                } else if local {
                    "No installed plugins"
                } else {
                    "No matching plugins"
                },
                right.inset(16., 18.),
                Font::Ui13,
                t.fg_muted,
            );
            return true;
        };
        a.gfx.clip(right);
        let first = a.hits.len();
        let mut y = right.y + 16. - self.detail;
        let (name, id, version, desc, notes, authors, home, signer, ic, categories, caps, downloads) = if local {
            let p = &self.catalog.local[i];
            let m = &p.manifest;
            (
                &m.name,
                p.id(),
                &m.version,
                p.error.as_ref().unwrap_or(&p.description),
                p.notes.as_deref(),
                &m.authors,
                &m.homepage,
                p.publisher.as_deref().unwrap_or("Unverified"),
                p.icon.as_ref(),
                m.declared_categories.iter().map(String::as_str).collect::<Vec<_>>(),
                p.capabilities.iter().map(|(c, _, _)| format!("{c:?}")).collect::<Vec<_>>(),
                String::new(),
            )
        } else {
            let p = &self.catalog.market[i];
            let e = &p.entry;
            (
                &e.name,
                e.id.as_str(),
                &e.version,
                &e.description,
                e.notes.as_deref(),
                &e.authors,
                &e.homepage,
                e.publisher.as_str(),
                e.icon.as_ref(),
                market::categories_of(e),
                e.capabilities.clone(),
                market::format_downloads(e.downloads.unwrap_or(0)),
            )
        };
        logo(a, ic, name, x, y, 48.);
        a.gfx.text(name, R::new(x + 60., y - 2., w - 150., 25.), Font::Ui18Bold, t.fg_strong, Align::Left);
        let (label, job, on) = if local {
            (if self.confirm.as_deref() == Some(id) { "Confirm" } else { "Uninstall" }, Job::Remove(id.into()), true)
        } else {
            let p = &self.catalog.market[i];
            (
                if !p.compatible {
                    "Unavailable"
                } else if p.is_update() {
                    "Update"
                } else if p.installed.is_some() {
                    "Installed"
                } else {
                    "Install"
                },
                Job::Download(id.into()),
                p.compatible && (p.installed.is_none() || p.is_update()),
            )
        };
        a.ui_button(
            R::new(x + w - 72., y, 72., 28.),
            label,
            !local && on,
            on && !busy,
            Hit::Dialog(700 + self.actions.len() as u32),
        );
        self.actions.push(job);
        let author = authors.first().map(String::as_str).unwrap_or(signer);
        let (who, mail) = author.split_once('<').unwrap_or((author, ""));
        if !local {
            a.gfx.icon(icons::DOWNLOAD, t.dark, x + 60., y + 29., 12.);
        }
        let meta = format!("{downloads}   ◇ {version}   ");
        let dx = x + 75. + a.gfx.measure(&meta, Font::Ui12);
        a.gfx.text(&meta, R::new(x + 75., y + 24., w - 75., 21.), Font::Ui12, t.fg_muted, Align::Left);
        a.gfx.text(who, R::new(dx, y + 24., (x + w - dx).max(0.), 21.), Font::Ui12, t.accent, Align::Left);
        let mut cx = x + 60.;
        for c in categories {
            let tag = market::category_label(c);
            let tw = a.gfx.measure(tag, Font::Ui11) + 10.;
            if cx + tw > x + w {
                break;
            }
            let r = R::new(cx, y + 48., tw, 15.);
            a.gfx.fill_round(r, 7., t.toolbar_hover);
            a.gfx.text(tag, r, Font::Ui11, t.fg, Align::Center);
            cx += tw + 7.;
        }
        y += 77.;
        chip(a, x, y, 78., "Overview", !self.notes, 613);
        chip(a, x + 82., y, 90., "What's New", self.notes, 614);
        y += 35.;
        if !self.message.is_empty() && !busy {
            y += a.gfx.paragraph(&self.message, R::new(x, y, w, 0.), Font::Ui13, t.fg_secondary) + 10.;
        }
        y += a.gfx.paragraph(
            &if self.notes { notes.unwrap_or("No release notes available") } else { desc }.replace('`', ""),
            R::new(x, y, w, 0.),
            Font::Ui13,
            t.fg_strong,
        ) + 12.;
        self.link = None;
        if !self.notes {
            for (key, val) in [
                ("ID:", id),
                ("Homepage:", home.as_deref().unwrap_or("")),
                ("Mail:", mail.trim_end_matches('>')),
                ("Signed by:", signer),
            ] {
                if val.is_empty() {
                    continue;
                }
                let url = key == "Homepage:" && val.starts_with("https://");
                a.gfx.text(key, R::new(x, y, 84., 20.), Font::Ui13, t.fg_muted, Align::Left);
                let h = a.gfx.paragraph(
                    val,
                    R::new(x + 87., y, w - 87., 0.),
                    Font::Code12,
                    if url { t.accent } else { t.fg_secondary },
                );
                if url {
                    self.link = Some(val.into());
                    a.hit(R::new(x + 87., y, w - 87., h), Hit::Dialog(616));
                }
                y += h;
            }
            if local {
                let p = &self.catalog.local[i];
                if p.runnable() {
                    for c in pl::commands_of(&p.manifest).into_iter().take(50) {
                        a.ui_button(
                            R::new(x, y, w, 25.),
                            &format!("Run {}", c.title),
                            false,
                            !busy,
                            Hit::Dialog(900 + self.commands.len() as u32),
                        );
                        self.commands.push((i, c.id));
                        y += 30.;
                    }
                    for (key, title, _) in pl::themes_of(&p.manifest, &p.dir).into_iter().take(50) {
                        a.ui_button(
                            R::new(x, y, w, 25.),
                            &format!("Apply {title}"),
                            false,
                            !busy,
                            Hit::Dialog(950 + self.themes.len() as u32),
                        );
                        self.themes.push((i, key));
                        y += 30.;
                    }
                }
            }
            if !caps.is_empty() {
                y += 16.;
                a.ui_label(R::new(x, y, w, 24.), "Permissions");
                y += 24.;
                for c in caps {
                    a.gfx.stroke_round(R::new(x, y, w, 28.), 2., t.border, 1.);
                    a.gfx.text(&c, R::new(x + 10., y, w - 12., 28.), Font::Code12, t.fg_secondary, Align::Left);
                    y += 28.;
                }
            }
        }
        for (r, _) in &mut a.hits[first..] {
            let end = r.b().min(right.b());
            r.y = r.y.max(right.y);
            r.h = (end - r.y).max(0.);
        }
        a.gfx.unclip();
        self.limit = (y + self.detail + 16. - right.b()).max(0.);
        bar(a, right, self.detail, self.limit);
        true
    }
    pub(super) fn menu(&mut self, a: &mut App, id: u32) {
        match id {
            2000..=2002 => {
                self.click(a, [603, 604, 602][(id - 2000) as usize], 0., 0., 1);
            }
            2010..=2019 => {
                self.category = (id - 2010) as usize;
                self.offset = 0;
                self.detail = 0.;
                self.collapsed = false;
            }
            _ => {}
        }
    }
    pub(super) fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) -> bool {
        if self.pending.is_some() {
            return id != OK && id != CANCEL;
        }
        match id {
            611 => a.open_menu(
                ["Install from Disk…", "Refresh", "Bundled"]
                    .iter()
                    .enumerate()
                    .map(|(i, n)| MenuItem::new(*n, Action::Dialog(2000 + i as u32)))
                    .collect(),
                x,
                y + 12.,
            ),
            612 => a.open_menu(
                std::iter::once("All Categories")
                    .chain(CATEGORIES.iter().map(|c| c.1))
                    .enumerate()
                    .map(|(i, n)| MenuItem::new(n, Action::Dialog(2010 + i as u32)).checked(i == self.category))
                    .collect(),
                self.field.r() + 6.,
                self.field.b(),
            ),
            613 | 614 => {
                self.notes = id == 614;
                self.detail = 0.;
            }
            615 => self.collapsed = !self.collapsed,
            616 => {
                if let Some(url) = &self.link {
                    crate::win::update::open_url(url)
                }
            }
            3000..4000 => {
                self.selected = self.visible.get(self.offset + (id - 3000) as usize).copied();
                self.detail = 0.;
                self.notes = false;
                self.confirm = None;
            }
            600..=602 => {
                self.selected = None;
                self.category = 0;
                self.detail = 0.;
                self.notes = false;
                self.collapsed = false;
                self.review = None;
                self.tab = id - 600;
                self.offset = 0;
                self.search.set("");
                self.confirm = None;
                if self.tab == 0 && !self.loaded {
                    self.loaded = true;
                    self.start(a, Job::Load(true))
                } else if self.tab == 1 {
                    self.start(a, Job::Load(false))
                }
            }
            603 => {
                if let Some(p) = crate::win::sys::pick(a.hwnd, false) {
                    self.tab = 1;
                    self.start(a, Job::Disk(p))
                }
            }
            604 => {
                self.tab = 0;
                self.start(a, Job::Load(true))
            }
            605 => {
                if let Some(r) = self.review.take() {
                    self.tab = 1;
                    self.search.set("");
                    self.offset = 0;
                    self.start(a, Job::Install(r))
                }
            }
            606 => self.review = None,
            610 => self.search.click(a, self.field, x, y, mods().shift, clicks),
            700..900 => {
                let n = (id - 700) as usize;
                if n < self.actions.len() {
                    let job = self.actions.swap_remove(n);
                    if let Job::Remove(name) = &job
                        && self.confirm.as_ref() != Some(name)
                    {
                        self.confirm = Some(name.clone());
                        return true;
                    }
                    self.confirm = None;
                    self.offset = 0;
                    self.start(a, job)
                }
            }
            900..950 => {
                if let Some((i, cmd)) = self.commands.get((id - 900) as usize)
                    && let Some(h) = host::host()
                {
                    let mut inv = ide_plugin::Invocation {
                        workspace_root: a.project.clone(),
                        client: Some("osiris".into()),
                        ..Default::default()
                    };
                    let doc = a.doc().and_then(|d| {
                        let path = d.doc.path.clone()?;
                        inv.editor = Some(ide_plugin::EditorContext {
                            path: path.clone(),
                            language: d.lang_name.to_lowercase(),
                            selections: {
                                let pos = |n| {
                                    let (line, col) = d.doc.line_col(n);
                                    ide_core::Pos {
                                        line: line as u32,
                                        col: pl::char_to_col16(&d.doc.line_text(line), col),
                                    }
                                };
                                let (lo, hi) = d.doc.selection();
                                vec![ide_core::Range::new(pos(lo), pos(hi))]
                            },
                            visible_lines: None,
                        });
                        Some(host::DocSnapshot { path, version: d.doc.version, text: d.doc.rope.to_string() })
                    });
                    h.set_notify(a.notify());
                    self.message = h
                        .run_command(&self.catalog.local[*i], cmd, inv, doc)
                        .err()
                        .unwrap_or_else(|| "Command submitted".into());
                }
            }
            950..1000 => {
                if let Some((i, key)) = self.themes.get((id - 950) as usize) {
                    let p = &self.catalog.local[*i];
                    match pl::theme::load(&p.dir, &p.manifest, key) {
                        Ok(t) => {
                            a.theme = t;
                            crate::win::set_dark_frame(a.hwnd, t.dark);
                            self.message = "Theme applied for this session".into()
                        }
                        Err(e) => self.message = e,
                    }
                }
            }
            _ => return false,
        }
        true
    }
    fn editing(&self) -> bool {
        self.tab != 2 && self.review.is_none() && self.pending.is_none()
    }
    pub(super) fn key(&mut self, a: &App, vk: u16, m: &Mods) -> bool {
        self.editing() && self.search.key(vk, m, a.hwnd)
    }
    pub(super) fn input(&mut self, ch: char) -> bool {
        if !self.editing() {
            return false;
        }
        self.offset = 0;
        self.search.char(ch)
    }
    pub(super) fn scroll(&mut self, x: f32, lines: f32) {
        if self.review.is_none() && x >= self.split {
            self.detail = (self.detail - lines * 22.).clamp(0., self.limit);
            return;
        }
        self.offset = ((self.offset as f32 - lines).round() as usize).min(self.max)
    }
}

pub(crate) fn events(a: &mut App) {
    use host::Event::*;
    if !host::initialized() {
        return;
    }
    let Some(h) = host::host() else { return };
    for ev in h.take_events() {
        match ev {
            Notice { title, body, .. } => a.notice(title, body, 0, vec![]),
            Failed { plugin, error } => a.notice(plugin, error, 2, vec![]),
            Done { command, result, .. } => match result {
                Ok(s) => a.notice(command, s.unwrap_or_else(|| "Completed".into()), 0, vec![]),
                Err(e) => a.notice(command, e, 2, vec![]),
            },
            Clipboard(s) => crate::win::sys::clipboard_set(a.hwnd, &s),
            Edits { path, version, edits } => {
                if let Some(d) = a.docs.get_mut(a.active)
                    && d.doc.path.as_ref() == Some(&path)
                    && d.doc.version == version
                {
                    let s = host::apply_to_text(&d.doc.rope.to_string(), &edits);
                    d.doc.replace_ranges(&[(0, d.doc.rope.len_chars(), s)]);
                    a.after_edit();
                } else {
                    a.notice("Plugin", "Document changed. Edits skipped.", 1, vec![])
                }
            }
            OpenUrl(url) => a.notice("Plugin link", url, 0, vec![]),
            OpenLocation { path, .. } => a.open_file(&path),
            Status { .. } => {}
        }
    }
}

#[test]
fn plugin_settings_navigation() {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            windows::core::w!("STATIC"),
            windows::core::w!("Plugin settings"),
            WS_POPUP,
            0,
            0,
            1440,
            900,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let mut a = App::new(h, crate::win::gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        let mut d = SettingsDialog::new(Some("Plugins".into()), None);
        let page = &mut d.plugins.market;
        page.loaded = true;
        for i in 0..30 {
            page.catalog.market.push(MarketPlugin{entry:serde_json::from_value(serde_json::json!({
                "name":format!("Test {i}"),"id":format!("dev.p{i}"),"version":"1.0.0","download":"p","digest":"d","publisher":"dev","engine":"*",
                "categories":[if i==1{"themes"}else{"tools"}],"description":"Long text ".repeat(220)
            })).unwrap(),compatible:true,publisher_name:None,installed:None});
        }
        let draw = |d: &mut SettingsDialog, a: &mut App| {
            a.hits.clear();
            assert!(a.gfx.begin());
            d.paint(a, R::new(10., 50., 980., 676.));
            a.gfx.end();
        };
        draw(&mut d, &mut a);
        assert_eq!(d.plugins.market.selected, Some(0));
        assert!(a.hit_rect(Hit::Dialog(3001)).w > 0.);
        d.click(&mut a, 3001, 0., 0., 1);
        draw(&mut d, &mut a);
        assert_eq!(d.plugins.market.selected, Some(1));
        d.wheel(&mut a, 800., 300., -3.);
        assert!(d.plugins.market.detail > 0.);
        assert_eq!(d.plugins.market.offset, 0);
        d.wheel(&mut a, 300., 300., -2.);
        assert_eq!(d.plugins.market.offset, 2);
        d.click(&mut a, 614, 0., 0., 1);
        assert!(d.plugins.market.notes);
        d.action(&mut a, 2012);
        draw(&mut d, &mut a);
        assert_eq!(d.plugins.market.visible, vec![1]);
        d.action(&mut a, 2010);
        d.click(&mut a, 610, 250., 95., 1);
        for ch in "Test 29".chars() {
            d.char(&mut a, ch);
        }
        draw(&mut d, &mut a);
        assert_eq!(d.plugins.market.visible, vec![29]);
        d.click(&mut a, 611, 0., 0., 1);
        assert_eq!(a.menu.as_ref().unwrap().items.len(), 3);
        drop(a);
        let _ = DestroyWindow(h);
    }
}
