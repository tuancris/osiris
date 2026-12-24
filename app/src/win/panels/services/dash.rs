//! Details as titled sections (properties, tables, resource charts), made off the UI thread from
//! what docker prints and painted row by row.

use super::*;
use ide_docker::{DockerContainerStatsSample as Sample, DockerImageLayer, DockerProcessList};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Url(String),
    /// A row of the tree, by key.
    Select(String),
    File(PathBuf),
    Copy(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    pub link: Option<Link>,
    pub tone: Option<Tone>,
}

impl Cell {
    pub fn link(text: &str, l: Link) -> Self {
        Self { text: text.into(), link: Some(l), tone: None }
    }
    pub fn tone(text: impl Into<String>, t: Tone) -> Self {
        Self { text: text.into(), link: None, tone: Some(t) }
    }
}

impl<S: Into<String>> From<S> for Cell {
    fn from(s: S) -> Self {
        Self { text: s.into(), ..Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// Label and value; clicking a value copies it unless it links somewhere.
    Props(Vec<(&'static str, Cell)>),
    Table(Vec<String>, Vec<Vec<Cell>>),
    /// Live charts of the container's resource use.
    Charts,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub body: Body,
}

impl Section {
    pub fn props(title: &str, rows: Vec<(&'static str, Cell)>) -> Self {
        Self { title: title.into(), body: Body::Props(rows.into_iter().filter(|r| !r.1.text.is_empty()).collect()) }
    }
    pub fn table(title: &str, head: &[&str], rows: Vec<Vec<Cell>>) -> Self {
        Self { title: title.into(), body: Body::Table(head.iter().map(|s| s.to_string()).collect(), rows) }
    }
}

/// `2024-05-01T10:20:30.12Z` as `2024-05-01 10:20:30 UTC`.
pub fn date(s: &str) -> String {
    if s.len() < 19 || !s.is_char_boundary(19) || s.starts_with("0001-") || s.as_bytes()[10] != b'T' {
        return if s.starts_with("0001-") { String::new() } else { s.to_owned() };
    }
    format!("{} {}{}", &s[..10], &s[11..19], if s.ends_with('Z') { " UTC" } else { "" })
}

fn s(v: &Value, path: &str) -> String {
    match v.pointer(path) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn map(v: &Value, path: &str) -> Vec<Vec<Cell>> {
    v.pointer(path).and_then(Value::as_object).into_iter().flatten().map(|(k, v)| {
        let v = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        vec![k.as_str().into(), v.into()]
    }).collect()
}

/// The Dashboard of an object from its `docker inspect` output.
pub fn inspect(conn: &str, kind: DockerObject, v: &Value, users: &[(String, String)]) -> Vec<Section> {
    let id = s(v, "/Id");
    let short = |id: &str| ide_docker::short_id(id).to_owned();
    let copy_id = |id: &str| Cell::link(&short(id), Link::Copy(id.to_owned()));
    let mut out = vec![];
    match kind {
        DockerObject::Container => {
            let command = std::iter::once(s(v, "/Path")).chain(v.pointer("/Args").and_then(Value::as_array).into_iter().flatten().map(|a| a.as_str().unwrap_or("").to_owned())).collect::<Vec<_>>().join(" ");
            let mut status = s(v, "/State/Status");
            let health = s(v, "/State/Health/Status");
            if !health.is_empty() { status += &format!(" ({health})") }
            let code = s(v, "/State/ExitCode");
            if status == "exited" { status += &format!(" (exit {code})") }
            if s(v, "/State/OOMKilled") == "true" { status += ", out of memory" }
            let mut restart = s(v, "/HostConfig/RestartPolicy/Name");
            if restart == "no" { restart.clear() }
            let project = s(v, "/Config/Labels/com.docker.compose.project");
            let cap = |v: &str, unit: f64| v.parse::<f64>().ok().filter(|n| *n > 0.0).map(|n| n / unit);
            out.push(Section::props("Container Overview", vec![
                ("Name", s(v, "/Name").trim_start_matches('/').into()),
                ("Container ID", copy_id(&id)),
                ("Status", Cell::tone(status.clone(), if health == "unhealthy" { Tone::Bad } else if status.starts_with("running") { Tone::Good } else if status.starts_with("paused") { Tone::Warn } else if status.starts_with("exited") && code != "0" { Tone::Bad } else { Tone::Muted })),
                ("Image", Cell::link(&s(v, "/Config/Image"), Link::Select(format!("docker/{conn}/image/{}", s(v, "/Image"))))),
                ("Created", date(&s(v, "/Created")).into()),
                ("Started", date(&s(v, "/State/StartedAt")).into()),
                ("Finished", if s(v, "/State/Running") == "true" { "".into() } else { date(&s(v, "/State/FinishedAt")).into() }),
                ("Command", command.trim().into()),
                ("Working directory", s(v, "/Config/WorkingDir").into()),
                ("User", s(v, "/Config/User").into()),
                ("Restart policy", restart.into()),
                ("CPU limit", cap(&s(v, "/HostConfig/NanoCpus"), 1e9).map(|n| format!("{n} CPUs")).unwrap_or_default().into()),
                ("Memory limit", cap(&s(v, "/HostConfig/Memory"), 1.0).map(bytes).unwrap_or_default().into()),
                ("Compose", if project.is_empty() { "".into() } else { Cell::link(&project, Link::Select(format!("docker/{conn}/compose/{project}"))) }),
            ]));
            if s(v, "/State/Running") == "true" {
                out.push(Section { title: "Resource Usage".into(), body: Body::Charts });
            }
            let mut ports = vec![];
            for (port, binds) in v.pointer("/NetworkSettings/Ports").and_then(Value::as_object).into_iter().flatten() {
                let binds = binds.as_array().filter(|b| !b.is_empty());
                for b in binds.into_iter().flatten() {
                    let (ip, host) = (s(b, "/HostIp"), s(b, "/HostPort"));
                    let at = if ip.contains(':') { format!("[{ip}]:{host}") } else { format!("{ip}:{host}") };
                    let link = port.ends_with("/tcp").then(|| Link::Url(format!("http://localhost:{host}")));
                    ports.push(vec![port.as_str().into(), Cell { text: at, link, tone: None }]);
                }
                if binds.is_none() { ports.push(vec![port.as_str().into(), "not published".into()]) }
            }
            out.push(Section::table("Port Bindings", &["Container port", "Host address"], ports));
            let mounts = v.pointer("/Mounts").and_then(Value::as_array).into_iter().flatten().map(|m| {
                let (kind, name) = (s(m, "/Type"), s(m, "/Name"));
                let source = if kind == "volume" && !name.is_empty() { Cell::link(&name, Link::Select(format!("docker/{conn}/volume/{name}"))) } else { s(m, "/Source").into() };
                vec![kind.into(), source, s(m, "/Destination").into(), if s(m, "/RW") == "false" { "read-only" } else { "read-write" }.into()]
            }).collect();
            out.push(Section::table("Volume & Bind Mounts", &["Type", "Source", "Destination", "Mode"], mounts));
            let nets = v.pointer("/NetworkSettings/Networks").and_then(Value::as_object).into_iter().flatten().map(|(n, x)| {
                vec![Cell::link(n, Link::Select(format!("docker/{conn}/network/{}", s(x, "/NetworkID")))), s(x, "/IPAddress").into(), s(x, "/Gateway").into()]
            }).collect();
            out.push(Section::table("Networks", &["Network", "IP address", "Gateway"], nets));
            let env = v.pointer("/Config/Env").and_then(Value::as_array).into_iter().flatten().filter_map(|e| e.as_str()).map(|e| {
                let (k, v) = e.split_once('=').unwrap_or((e, ""));
                vec![k.into(), v.into()]
            }).collect();
            out.push(Section::table("Environment Variables", &["Name", "Value"], env));
            out.push(Section::table("Labels", &["Name", "Value"], map(v, "/Config/Labels")));
        }
        DockerObject::Image => {
            let tags = v.pointer("/RepoTags").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.as_str()).collect::<Vec<_>>().join(", ");
            let list = |p: &str| v.pointer(p).and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.as_str()).collect::<Vec<_>>().join(" ");
            let ports = v.pointer("/Config/ExposedPorts").and_then(Value::as_object).into_iter().flatten().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ");
            out.push(Section::props("Image Overview", vec![
                ("Tags", tags.into()),
                ("Image ID", copy_id(&id)),
                ("Created", date(&s(v, "/Created")).into()),
                ("Size", s(v, "/Size").parse().map(bytes).unwrap_or_default().into()),
                ("Platform", [s(v, "/Os"), s(v, "/Architecture")].join("/").trim_matches('/').into()),
                ("Entrypoint", list("/Config/Entrypoint").into()),
                ("Command", list("/Config/Cmd").into()),
                ("Working directory", s(v, "/Config/WorkingDir").into()),
                ("User", s(v, "/Config/User").into()),
                ("Exposed ports", ports.into()),
            ]));
            out.push(used("Containers Using Image", conn, users));
            let env = v.pointer("/Config/Env").and_then(Value::as_array).into_iter().flatten().filter_map(|e| e.as_str()?.split_once('=')).map(|(k, v)| vec![k.into(), v.into()]).collect();
            out.push(Section::table("Environment Variables", &["Name", "Value"], env));
            out.push(Section::table("Labels", &["Name", "Value"], map(v, "/Config/Labels")));
        }
        DockerObject::Volume => {
            let at = s(v, "/Mountpoint");
            out.push(Section::props("Volume Overview", vec![
                ("Name", Cell::link(&s(v, "/Name"), Link::Copy(s(v, "/Name")))),
                ("Driver", s(v, "/Driver").into()),
                ("Scope", s(v, "/Scope").into()),
                ("Created", date(&s(v, "/CreatedAt")).into()),
                ("Mountpoint", Cell::link(&at, Link::Copy(at.clone()))),
            ]));
            out.push(used("Containers Using Volume", conn, users));
            out.push(Section::table("Labels", &["Name", "Value"], map(v, "/Labels")));
        }
        DockerObject::Network => {
            let ipam = v.pointer("/IPAM/Config").and_then(Value::as_array).into_iter().flatten().map(|c| {
                let g = s(c, "/Gateway");
                if g.is_empty() { s(c, "/Subnet") } else { format!("{} \u{b7} gw {g}", s(c, "/Subnet")) }
            }).collect::<Vec<_>>().join(", ");
            out.push(Section::props("Network Overview", vec![
                ("Name", s(v, "/Name").into()),
                ("Network ID", copy_id(&id)),
                ("Driver", s(v, "/Driver").into()),
                ("Scope", s(v, "/Scope").into()),
                ("Created", date(&s(v, "/Created")).into()),
                ("Subnet / Gateway", ipam.into()),
                ("Compose", s(v, "/Labels/com.docker.compose.project").into()),
            ]));
            let rows = v.pointer("/Containers").and_then(Value::as_object).into_iter().flatten().map(|(id, c)| vec![Cell::link(&s(c, "/Name"), Link::Select(format!("docker/{conn}/container/{id}"))), s(c, "/IPv4Address").into()]).collect();
            out.push(Section::table("Connected Containers", &["Container", "IP address"], rows));
            out.push(Section::table("Labels", &["Name", "Value"], map(v, "/Labels")));
        }
    }
    out.retain(|s| !(matches!(&s.body, Body::Table(_, r) if r.is_empty()) && matches!(s.title.as_str(), "Labels" | "Environment Variables")));
    out
}

fn used(title: &str, conn: &str, users: &[(String, String)]) -> Section {
    Section::table(title, &["Container"], users.iter().map(|(id, n)| vec![Cell::link(n, Link::Select(format!("docker/{conn}/container/{id}")))]).collect())
}

pub fn processes(p: DockerProcessList) -> Vec<Section> {
    vec![Section { title: "Processes".into(), body: Body::Table(p.titles, p.processes.into_iter().map(|r| r.into_iter().map(Cell::from).collect()).collect()) }]
}

pub fn layers(l: Vec<DockerImageLayer>) -> Vec<Section> {
    let rows = l.into_iter().enumerate().map(|(i, l)| {
        // `/bin/sh -c #(nop)  CMD [...]` is the instruction, anything else a RUN.
        let by = l.created_by.trim();
        let by = by.strip_prefix("/bin/sh -c").map(str::trim).unwrap_or(by);
        let (op, args) = match by.strip_prefix("#(nop)").map(str::trim).unwrap_or(by).split_once(' ') {
            Some((o, a)) if o.len() > 1 && o.chars().all(|c| c.is_ascii_uppercase()) => (o.to_owned(), a.trim().to_owned()),
            _ => ("RUN".into(), by.to_owned()),
        };
        vec![(i + 1).to_string().into(), op.into(), args.replace(['\n', '\t'], " ").into(), l.size.into(), Cell::tone(l.created_since, Tone::Muted)]
    }).collect();
    vec![Section::table("Image Layers", &["#", "Instruction", "Command", "Size", "Created"], rows)]
}

/// Docker's decimal units, as its own output.
pub fn bytes(n: f64) -> String {
    const U: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut n = n;
    let mut i = 0;
    while n >= 1000.0 && i < 4 {
        n /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{n:.0} B") } else { format!("{n:.1} {}", U[i]) }
}

const LINE: f32 = 22.0;

impl Services {
    pub(super) fn paint_sections(&mut self, a: &mut App, r: R, sections: &[Section], stats: &[Sample]) {
        let t = a.theme;
        self.area = r;
        self.detail_scroll = self.detail_scroll.min((self.detail_h - r.h).max(0.0));
        a.gfx.clip(r);
        let top = r.y + 8.0 - self.detail_scroll;
        let mut y = top;
        let (x, w) = (r.x + 16.0, (r.w - 36.0).max(40.0));
        let shown = |y: f32, h: f32| y + h > r.y && y < r.b();
        for s in sections {
            if shown(y, 26.0) {
                a.gfx.text(&s.title, R::new(x, y, w, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
            }
            y += 26.0;
            match &s.body {
                Body::Props(rows) => for (l, v) in rows {
                    if shown(y, LINE) {
                        a.gfx.text(l, R::new(x, y, 128.0, LINE), Font::Ui13, t.fg_muted, Align::Left);
                        self.cell(a, r, v, R::new(x + 134.0, y, (w - 134.0).max(0.0), LINE), t.fg_strong);
                    }
                    y += LINE;
                },
                Body::Table(_, rows) if rows.is_empty() => {
                    if shown(y, LINE) { a.gfx.text("None", R::new(x, y, w, LINE), Font::Ui13, t.fg_muted, Align::Left) }
                    y += LINE;
                }
                Body::Table(head, rows) => {
                    // Natural widths, the widest columns giving way when they do not fit.
                    let mut cols: Vec<f32> = head.iter().map(|h| a.gfx.measure(h, Font::Ui12) + 20.0).collect();
                    for row in rows.iter().take(200) {
                        for (c, v) in cols.iter_mut().zip(row) {
                            let short: String = v.text.chars().take(200).collect();
                            *c = c.max(a.gfx.measure(&short, Font::Ui13) + 20.0);
                        }
                    }
                    loop {
                        let total: f32 = cols.iter().sum();
                        let max = cols.iter().copied().fold(0.0, f32::max);
                        if total <= w || max <= 60.0 { break }
                        let next = cols.iter().copied().filter(|c| *c < max - 0.5).fold(60.0, f32::max);
                        let n = cols.iter().filter(|c| **c >= max - 0.5).count() as f32;
                        let to = next.max(max - (total - w) / n);
                        for c in &mut cols { if *c >= max - 0.5 { *c = to } }
                        if (max - to).abs() < 0.5 { break }
                    }
                    if shown(y, LINE) {
                        let mut cx = x;
                        for (h, c) in head.iter().zip(&cols) {
                            a.gfx.text(h, R::new(cx, y, c - 8.0, LINE), Font::Ui12, t.fg_muted, Align::Left);
                            cx += c;
                        }
                        a.gfx.fill(R::new(x, y + LINE - 1.0, w, 1.0), t.border);
                    }
                    y += LINE;
                    let from = (((r.y - y) / LINE).floor().max(0.0) as usize).min(rows.len());
                    let to = (((r.b() - y) / LINE).ceil().max(0.0) as usize).min(rows.len());
                    for (i, row) in rows.iter().enumerate().take(to).skip(from) {
                        let mut cx = x;
                        for (v, c) in row.iter().zip(&cols) {
                            self.cell(a, r, v, R::new(cx, y + i as f32 * LINE, c - 8.0, LINE), t.fg_strong);
                            cx += c;
                        }
                    }
                    y += rows.len() as f32 * LINE;
                }
                Body::Charts => {
                    let two = w > 420.0;
                    let cw = if two { (w - 16.0) / 2.0 } else { w };
                    for (i, c) in charts(stats).iter().enumerate() {
                        let cr = R::new(x + if two && i % 2 == 1 { cw + 16.0 } else { 0.0 }, y, cw, 74.0);
                        if shown(y, 74.0) { chart(a, cr, c) }
                        if !two || i % 2 == 1 { y += 84.0 }
                    }
                }
            }
            y += 14.0;
        }
        self.detail_h = y - top + 8.0;
        a.gfx.unclip();
        a.ui_vscroll(r, self.detail_h, self.detail_scroll, None);
    }

    fn cell(&mut self, a: &mut App, clip: R, v: &Cell, r: R, color: u32) {
        let t = a.theme;
        let Some(l) = &v.link else {
            a.gfx.text(&v.text, r, Font::Ui13, v.tone.map_or(color, |c| c.color(&t)), Align::Left);
            return;
        };
        let hit = Hit::Panel(T, LINK + self.links.len() as u32);
        let copy = matches!(l, Link::Copy(_));
        let w = (a.gfx.measure(&v.text, Font::Ui13) + 1.0).min(r.w);
        let hr = R::new(r.x, r.y.max(clip.y), w, (r.b().min(clip.b()) - r.y.max(clip.y)).max(0.0));
        a.gfx.text(&v.text, r, Font::Ui13, if copy { color } else { t.link }, Align::Left);
        if a.hover_is(hit) {
            a.gfx.fill(R::new(r.x, r.b() - 4.0, w, 1.0), if copy { t.fg_muted } else { t.link });
        }
        if LINK + (self.links.len() as u32) < FILE {
            a.push_hit(hr, hit);
            self.links.push(l.clone());
        }
    }
}

struct Chart {
    title: &'static str,
    value: String,
    /// One or two lines over time and the top of the scale.
    lines: Vec<Vec<f64>>,
    max: f64,
}

/// CPU and memory as they are, network and disk as rates between samples.
fn charts(s: &[Sample]) -> Vec<Chart> {
    let rate = |f: &dyn Fn(&Sample) -> u64| -> Vec<f64> {
        s.windows(2).map(|w| {
            let dt = w[1].timestamp_ms.saturating_sub(w[0].timestamp_ms).max(1) as f64 / 1000.0;
            f(&w[1]).saturating_sub(f(&w[0])) as f64 / dt
        }).collect()
    };
    let io = |title, a: Vec<f64>, b: Vec<f64>, na, nb| {
        let max = a.iter().chain(&b).copied().fold(1000.0, f64::max);
        let v = |x: &Vec<f64>| x.last().map_or("\u{2014}".into(), |n| format!("{}/s", bytes(*n)));
        Chart { title, value: format!("{na} {}   {nb} {}", v(&a), v(&b)), lines: vec![a, b], max }
    };
    let last = s.last();
    let cpu: Vec<f64> = s.iter().map(|x| x.cpu_percent).collect();
    let mem: Vec<f64> = s.iter().map(|x| x.mem_used_bytes as f64).collect();
    let top = |v: &[f64], least: f64| v.iter().copied().fold(least, f64::max) * 1.1;
    vec![
        Chart { title: "CPU", value: last.map_or("Loading\u{2026}".into(), |l| format!("{:.1}%", l.cpu_percent)), max: top(&cpu, 5.0), lines: vec![cpu] },
        Chart { title: "Memory", value: last.map_or("Loading\u{2026}".into(), |l| format!("{} / {}", bytes(l.mem_used_bytes as f64), bytes(l.mem_limit_bytes as f64))), max: top(&mem, 1.0), lines: vec![mem] },
        io("Network", rate(&|x| x.net_rx_bytes), rate(&|x| x.net_tx_bytes), "in", "out"),
        io("Disk", rate(&|x| x.disk_read_bytes), rate(&|x| x.disk_write_bytes), "read", "write"),
    ]
}

fn chart(a: &mut App, r: R, c: &Chart) {
    let t = a.theme;
    a.gfx.stroke_round(r, 4.0, t.border, 1.0);
    a.gfx.text(c.title, R::new(r.x + 10.0, r.y + 2.0, 70.0, 22.0), Font::Ui12, t.fg_muted, Align::Left);
    a.gfx.text(&c.value, R::new(r.x + 70.0, r.y + 2.0, (r.w - 80.0).max(0.0), 22.0), Font::Ui12, t.fg_strong, Align::Right);
    let p = R::new(r.x + 8.0, r.y + 28.0, r.w - 16.0, r.h - 36.0);
    a.gfx.fill(R::new(p.x, p.b(), p.w, 1.0), t.border);
    const N: usize = 60;
    for (k, v) in c.lines.iter().enumerate() {
        let v = &v[v.len().saturating_sub(N)..];
        let color = if k == 0 { t.accent } else { t.warning };
        let at = |i: usize| (p.r() - (v.len() - 1 - i) as f32 * p.w / (N - 1) as f32, p.b() - (v[i] / c.max) as f32 * p.h);
        for i in 1..v.len() {
            let ((x, y), (x2, y2)) = (at(i - 1), at(i));
            a.gfx.segment(x, y, x2, y2, color);
        }
    }
}
