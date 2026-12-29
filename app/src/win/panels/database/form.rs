use super::super::super::gfx::{Align, Font};
use super::*;
use source::{DbColor::*, DbSshAuth, DbSslMode::*, DbTxMode};
const COLORS: [Option<source::DbColor>; 7] =
    [None, Some(Red), Some(Orange), Some(Yellow), Some(Green), Some(Blue), Some(Violet)];
const SSL: [source::DbSslMode; 5] = [Disable, Prefer, Require, VerifyCa, VerifyFull];
const AUTH: [DbSshAuth; 3] = [DbSshAuth::OpenSsh, DbSshAuth::Password, DbSshAuth::KeyPair];
const COLOR_NAMES: [&str; 7] = ["No color", "Red", "Orange", "Yellow", "Green", "Blue", "Violet"];
const TLS: [&str; 5] = ["Disable", "Prefer", "Require", "Verify CA", "Verify Full"];
const METHODS: [&str; 3] = ["OpenSSH config and authentication agent", "Password", "Key pair"];
#[derive(Default)]
pub(super) struct Form {
    tab: usize,
    comment: bool,
    pub scroll: f32,
    max: f32,
    order: Vec<usize>,
    drivers: Vec<ide_db::DbJdbcDriver>,
    driver_name: String,
    root: Option<PathBuf>,
    duck: usize,
    secret: bool,
    raw_url: String,
}
use source::DbSnowflakeAuth as Sf;
const SF_AUTH: [Sf; 5] = [Sf::KeyPair, Sf::Browser, Sf::Password, Sf::Token, Sf::OAuth];
const SF_NAMES: [&str; 5] =
    ["Key pair", "Single sign-on (web browser)", "Password", "Programmatic access token", "OAuth token"];
fn visible(d: D, n: usize) -> bool {
    match n {
        2 => !matches!(d, D::Sqlite | D::Snowflake | D::Jdbc),
        3 => d != D::Sqlite,
        _ => true,
    }
}
fn server_databases(d: D) -> bool {
    matches!(d, D::Postgres | D::SqlServer | D::Snowflake)
}
fn encode(input: &str, query: bool) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.*".contains(&byte) || (!query && b"!~'()".contains(&byte)) {
            out.push(byte as char)
        } else if query && byte == 32 {
            out.push('+')
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
fn url(s: &DataSource, f: &[TextField]) -> String {
    let (id, port) = vendors::identity(s);
    let h = f[1].text.trim();
    let p = if f[2].text.trim().is_empty() {
        port.map(|p| p.to_string()).unwrap_or_default()
    } else {
        f[2].text.trim().to_string()
    };
    if s.driver == D::Snowflake {
        let h = h.split_once("://").map_or(h, |(_, v)| v).split(['/', '?', '#']).next().unwrap_or("");
        let account = if h.is_empty() {
            "<account>.snowflakecomputing.com".into()
        } else if h.to_lowercase().contains(".snowflakecomputing.") {
            h.into()
        } else {
            format!("{}.snowflakecomputing.com", h.replace('_', "-"))
        };
        let port = if p == "443" { String::new() } else { format!(":{p}") };
        let query = [("db", 5), ("schema", 11), ("warehouse", 6), ("role", 7)]
            .into_iter()
            .filter_map(|(k, i)| {
                let v = f[i].text.trim();
                (!v.is_empty()).then(|| format!("{k}={}", encode(v, true)))
            })
            .collect::<Vec<_>>()
            .join("&");
        return format!("jdbc:snowflake://{account}{port}/{}{query}", if query.is_empty() { "" } else { "?" });
    }
    let scheme = match s.driver {
        D::Postgres if id == "redshift" => "jdbc:redshift",
        D::Postgres => "jdbc:postgresql",
        D::Mysql => match id {
            "mariadb" => "jdbc:mariadb",
            "oceanbase" => "jdbc:oceanbase",
            "singlestore" => "jdbc:singlestore",
            "starrocks" => "jdbc:starrocks",
            _ => "jdbc:mysql",
        },
        D::SqlServer => "jdbc:sqlserver",
        D::Oracle => "jdbc:oracle",
        D::Clickhouse if matches!(s.ssl, Disable | Prefer) => "http",
        D::Clickhouse => "https",
        _ => return String::new(),
    };
    let host = if h.is_empty() {
        "localhost".into()
    } else if h.contains(':') && !h.starts_with('[') {
        format!("[{h}]")
    } else {
        h.into()
    };
    let db = encode(f[5].text.trim(), false);
    format!("{scheme}://{host}:{p}{}{db}", if db.is_empty() { "" } else { "/" })
}
fn name(s: &DataSource, f: &[TextField]) -> String {
    if s.driver == D::Sqlite || s.vendor == "duckdb" {
        if s.duck_lake.is_some() {
            return "DuckLake".into();
        }
        return std::path::Path::new(&f[5].text)
            .file_name()
            .map_or_else(|| vendors::label(s).into(), |v| v.to_string_lossy().into());
    }
    if s.driver == D::Jdbc {
        return vendors::label(s).into();
    }
    format!(
        "{}@{}",
        [5, 3].iter().map(|&i| f[i].text.trim()).find(|s| !s.is_empty()).unwrap_or("db"),
        if f[1].text.trim().is_empty() { "localhost" } else { f[1].text.trim() }
    )
}
fn parse_port(s: &str) -> Result<u16, String> {
    s.trim().parse().ok().filter(|&p| p > 0).ok_or("Invalid port (1–65535)".into())
}
impl Form {
    pub(super) fn managing(&self) -> bool {
        self.tab == 5
    }
    pub fn init(s: &DataSource, mode: u32, f: &mut Vec<TextField>) -> Self {
        if f.len() == 1 {
            return Self::default();
        }
        if mode != 1 {
            f[0].set("")
        } else {
            f[4].placeholder = "<unchanged>".into()
        }
        let sf = s.snowflake();
        let o = &s.options;
        let i = &s.introspection;
        let ssh = s.ssh.clone().unwrap_or_default();
        let address = s.url.clone();
        f.extend(
            [
                sf.warehouse,
                sf.role,
                sf.private_key_file,
                address,
                s.comment.clone(),
                o.default_schema.clone(),
                o.time_zone.clone(),
                o.startup_script.clone(),
                o.keep_alive_secs.map(|n| n.to_string()).unwrap_or_default(),
                o.auto_disconnect_secs.map(|n| n.to_string()).unwrap_or_default(),
                s.ssl_ca_file.clone(),
                s.ssl_cert_file.clone(),
                s.ssl_key_file.clone(),
                i.schemas.join(", "),
                i.databases.join(", "),
                i.object_filter.clone(),
                ssh.host,
                ssh.user,
                String::new(),
                ssh.port.unwrap_or(22).to_string(),
                ssh.key_file,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ]
            .map(TextField::new),
        );
        f[24].password = true;
        f[13].multiline = true;
        for p in &s.properties {
            f.extend([TextField::new(&p.name), TextField::new(&p.value)])
        }
        if !s.url_only && s.driver != D::Jdbc {
            let u = url(s, f);
            f[9].set(u)
        }
        if s.driver == D::Sqlite {
            f[5].placeholder = "path/to/database.db (absolute or project-relative)".into()
        }
        if s.driver == D::Oracle {
            f[5].placeholder = "Service name, e.g. ORCLPDB1".into();
            f[11].placeholder = "HR (ALTER SESSION SET CURRENT_SCHEMA)".into()
        }
        if s.driver == D::Postgres {
            f[11].placeholder = "public (search_path, e.g. app, public)".into()
        }
        if s.driver == D::Snowflake {
            f[1].placeholder = "myorg-myaccount or xy12345.eu-central-1".into();
            f[6].placeholder = "The user's default warehouse when empty".into();
            f[7].placeholder = "The user's default role when empty".into();
            f[8].placeholder = "~/.ssh/rsa_key.p8".into();
        }
        f[2].placeholder = vendors::identity(s).1.map(|v| v.to_string()).unwrap_or_default();
        let mut form =
            Self { comment: !s.comment.is_empty(), driver_name: s.jdbc_driver.clone(), ..Default::default() };
        if s.vendor == "duckdb" {
            f[5].placeholder = "path/to/database.duckdb".into();
            if let Some(l) = &s.duck_lake {
                form.duck = 2;
                form.secret = l.kind == source::DbDuckLakeKind::Secret;
                f[6].set(&l.value);
                f[7].set(l.data_path.clone().unwrap_or_default());
            } else if s.url_only {
                form.duck = 3;
                form.raw_url = s.url.clone()
            } else if s.file.is_none() && s.url == "jdbc:duckdb:" && mode == 1 {
                form.duck = 1
            } else if let Some(v) = s.url.strip_prefix("jdbc:duckdb:") {
                if s.file.is_none() {
                    f[5].set(v)
                }
            }
        }
        f[0].placeholder = name(s, f);
        form
    }
    fn duck_url(&self, f: &[TextField]) -> Result<String, String> {
        if self.duck == 3 {
            let u = f[9].text.trim();
            if !u.starts_with("jdbc:duckdb:") {
                return Err("Enter a DuckDB JDBC URL".into());
            }
            return Ok(u.into());
        }
        if self.duck != 0 {
            return Ok("jdbc:duckdb:".into());
        }
        let path = f[5].text.trim();
        if path.is_empty() || path.contains([';', '\r', '\n']) {
            return Err("Enter a database file path without semicolons.".into());
        }
        let file = self.root.clone().unwrap_or_default().join(path);
        if !file.is_absolute() {
            return Err("Enter an absolute database path or a path relative to the open project.".into());
        }
        Ok(format!("jdbc:duckdb:{}", file.to_string_lossy().replace('\\', "/")))
    }
    pub(super) fn setup(&mut self, s: &mut DataSource, db: &DbManager, root: Option<PathBuf>) {
        self.root = root;
        if s.driver != D::Jdbc {
            return;
        }
        self.drivers = db.jdbc_drivers().unwrap_or_default();
        let mut options = self.drivers.iter().filter(|d| d.vendor.as_deref() == Some("duckdb"));
        if s.vendor == "duckdb"
            && s.jdbc_driver.is_empty()
            && let Some(d) = options.next()
            && options.next().is_none()
        {
            s.jdbc_driver = d.id.clone()
        }
        if let Some(profile) = self.drivers.iter().find(|d| d.id == s.jdbc_driver) {
            self.driver_name = profile.name.clone()
        }
    }
    pub fn source(&self, original: &DataSource, f: &[TextField]) -> Result<DataSource, String> {
        let mut s = original.clone();
        let t = |n: usize| f[n].text.trim().to_owned();
        s.name = t(0);
        if s.name.is_empty() {
            s.name = name(&s, f)
        }
        s.comment = t(10);
        if s.driver == D::Sqlite {
            if t(5).is_empty() {
                return Err("Choose a database file".into());
            }
            s.file = Some(ide_core::IpcPath(t(5).into()));
            s.url_only = false;
        } else {
            s.user = t(3);
            if s.driver == D::Jdbc || s.url_only {
                s.url = t(9);
                if s.driver == D::Jdbc {
                    s.url_only = true;
                    s.ssh = None;
                    s.options.transaction = DbTxMode::Auto;
                    if s.vendor == "duckdb" {
                        s.url = self.duck_url(f)?;
                        s.url_only = self.duck == 3;
                        s.file = (self.duck == 0).then(|| ide_core::IpcPath(s.url["jdbc:duckdb:".len()..].into()));
                        s.duck_lake = None;
                        s.user.clear();
                        s.save_password = false;
                        if self.duck == 2 {
                            s.read_only = true;
                            s.duck_lake = Some(source::DbDuckLake {
                                kind: if self.secret {
                                    source::DbDuckLakeKind::Secret
                                } else {
                                    source::DbDuckLakeKind::File
                                },
                                value: t(6),
                                data_path: (!t(7).is_empty()).then(|| t(7)),
                            });
                        } else if s.read_only
                            && matches!(s.url.split(';').next(), Some("jdbc:duckdb:" | "jdbc:duckdb::memory:"))
                        {
                            return Err("Turn off Read-only for an in-memory DuckDB database.".into());
                        }
                        if t(0).is_empty() {
                            s.name = match self.duck {
                                0 => name(&s, f),
                                2 => "DuckLake".into(),
                                _ => "DuckDB".into(),
                            }
                        }
                    } else if t(0).is_empty() && s.vendor.is_empty() && !self.driver_name.is_empty() {
                        s.name = self.driver_name.clone()
                    }
                    if !s.url.starts_with("jdbc:")
                        || !s.url[5..].contains(':')
                        || s.url.contains(['\r', '\n', '<', '>'])
                        || ["{host", "{port", "{database", "{file"].iter().any(|k| s.url.contains(k))
                    {
                        return Err("Enter a complete JDBC URL".into());
                    }
                }
                if s.driver == D::Jdbc && s.jdbc_driver.is_empty() {
                    return Err("Select a JDBC driver profile".into());
                }
                s.resolved().map_err(engine::msg)?;
                if s.url_password().is_some() {
                    return Err("Remove the password from the URL and use the Password field".into());
                }
            } else {
                if t(9) != url(&s, f) {
                    let mut parsed = s.clone();
                    parsed.url_only = true;
                    parsed.url = t(9);
                    let parsed = parsed.resolved().map_err(engine::msg)?;
                    if parsed.host != t(1)
                        || parsed.database != t(5)
                        || parsed.port.or(s.driver.default_port()) != Some(parse_port(&t(2))?)
                    {
                        return Err("Review the database URL".into());
                    }
                }
                s.url.clear();
                s.host = t(1);
                s.port = if t(2).is_empty() { vendors::identity(&s).1 } else { Some(parse_port(&t(2))?) };
                s.database = t(5);
                if s.host.is_empty() {
                    return Err("Enter a host".into());
                }
            }
            if s.driver == D::Snowflake {
                let v = s.snowflake.get_or_insert_default();
                v.warehouse = t(6);
                v.role = t(7);
                v.private_key_file = t(8);
                if s.user.is_empty() {
                    return Err("Enter a Snowflake user".into());
                }
                if v.auth == Sf::KeyPair && t(8).is_empty() {
                    return Err("Choose a private key".into());
                }
                if v.auth == Sf::Browser {
                    s.save_password = false
                }
            }
        }
        let o = &mut s.options;
        o.default_schema = t(11);
        o.time_zone = t(12);
        o.startup_script = f[13].text.clone();
        for (n, dest) in [(14, &mut o.keep_alive_secs), (15, &mut o.auto_disconnect_secs)] {
            *dest = if t(n).is_empty() {
                None
            } else {
                Some(t(n).parse::<u32>().ok().filter(|&v| v > 0).ok_or("Enter a positive number of seconds")?)
            }
        }
        s.ssl_ca_file = t(16);
        s.ssl_cert_file = t(17);
        s.ssl_key_file = t(18);
        if let Some(v) = s.ssh.as_mut().filter(|v| v.enabled) {
            v.host = t(22);
            v.user = t(23);
            v.port = Some(parse_port(&t(25))?);
            v.key_file = t(26);
            if v.host.is_empty() && v.config.is_empty() {
                return Err("Enter SSH host".into());
            }
        }
        let list = |n| t(n).split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
        let i = &mut s.introspection;
        i.schemas = list(19);
        i.databases = list(20);
        i.object_filter = t(21);
        s.properties.clear();
        for pair in f[31..].chunks_exact(2) {
            let k = pair[0].text.trim();
            if k.is_empty() && pair[1].text.is_empty() {
                continue;
            }
            if k.is_empty() || matches!(k.to_lowercase().as_str(), "password" | "passwd" | "pwd") {
                return Err("Enter a property name. Use Password for credentials.".into());
            }
            s.properties.push(source::DbProperty { name: k.into(), value: pair[1].text.clone() });
        }
        if s.driver == D::Sqlite {
            s.options.keep_alive_secs = None
        }
        if s.driver == D::Clickhouse {
            s.options.transaction = DbTxMode::Auto
        }
        s.resolved().map_err(engine::msg)?;
        Ok(s)
    }
}
impl Editor {
    pub(super) fn changed(&mut self) {
        if self.fields.len() == 1 {
            return;
        }
        self.status.clear();
        let f = &mut self.fields;
        if self.s.vendor == "duckdb" && self.form.duck == 3 && self.focus == 9 {
            self.form.raw_url = f[9].text.clone()
        }
        if self.focus == 9 && self.s.driver != D::Jdbc && f[9].text != url(&self.s, f) {
            let mut draft = self.s.clone();
            draft.url_only = true;
            draft.url = f[9].text.clone();
            if let Ok(s) = draft.resolved() {
                f[1].set(s.host);
                f[2].set(s.port.or(vendors::identity(&self.s).1).unwrap_or_default().to_string());
                f[5].set(s.database);
                if !s.user.is_empty() {
                    f[3].set(s.user)
                }
                if let Some(p) = draft.url_password() {
                    f[4].set(p)
                }
                self.s.ssl = s.ssl;
                if !s.ssl_ca_file.is_empty() {
                    f[16].set(s.ssl_ca_file)
                }
                if !s.ssl_cert_file.is_empty() {
                    f[17].set(s.ssl_cert_file)
                }
                if !s.ssl_key_file.is_empty() {
                    f[18].set(s.ssl_key_file)
                }
                if let Some(sf) = s.snowflake {
                    f[6].set(sf.warehouse);
                    f[7].set(sf.role)
                }
                if !s.options.default_schema.is_empty() {
                    f[11].set(s.options.default_schema)
                }
                if draft.url_password().is_some() && !self.s.url_only {
                    let clean = url(&self.s, f);
                    f[9].set(clean);
                }
            } else {
                self.status = "Invalid database URL".into()
            }
        } else if (matches!(self.focus, 1 | 2 | 5)
            || (self.s.driver == D::Snowflake && matches!(self.focus, 6 | 7 | 11)))
            && !self.s.url_only
            && self.s.driver != D::Jdbc
        {
            let u = url(&self.s, f);
            f[9].set(u)
        }
        f[0].placeholder = name(&self.s, f)
    }
    pub(super) fn next_field(&mut self, rev: bool) {
        let v = &self.form.order;
        if v.is_empty() {
            return;
        }
        let i = v.iter().position(|&n| n == self.focus).unwrap_or(0);
        self.focus = v[(i + if rev { v.len() - 1 } else { 1 }) % v.len()];
    }
    fn tab(&mut self, n: usize) {
        self.form.tab = n;
        self.form.max = 0.;
        self.form.scroll = 0.;
        self.focus = 0;
    }
    pub(super) fn form_action(&mut self, a: &mut App, id: u32) {
        self.status.clear();
        match id {
            500..=521 => {
                let mut s = vendors::preset(id - 500).unwrap();
                if self.s.driver == s.driver && vendors::label(&self.s) == vendors::label(&s) {
                    return;
                }
                s.id = self.s.id.clone();
                s.global = self.s.global;
                s.color = self.s.color;
                s.comment = self.fields[10].text.clone();
                let mut next = Editor::new(a, s, self.mode);
                next.fields[0].set(&self.fields[0].text);
                *self = next;
            }
            530..=536 => self.s.color = COLORS[(id - 530) as usize],
            540..=544 => {
                let old = self.s.ssl;
                self.s.ssl = SSL[(id - 540) as usize];
                if self.s.driver == D::Clickhouse && !self.s.url_only {
                    if self.fields[2].text.is_empty()
                        || self.fields[2].text == if matches!(old, Disable | Prefer) { "8123" } else { "8443" }
                    {
                        self.fields[2].set(if self.s.ssl == Disable { "8123" } else { "8443" })
                    }
                    self.focus = 2;
                    self.changed()
                }
            }
            580..=584 => {
                let auth = SF_AUTH[(id - 580) as usize];
                if self.s.snowflake().auth != auth {
                    self.s.snowflake.get_or_insert_default().auth = auth;
                    self.fields[4].set("");
                    self.focus = 3;
                }
            }
            585..=586 => {
                self.form.secret = id == 586;
                self.fields[6].set("");
                self.focus = 6
            }

            550..=551 => self.s.options.transaction = if id == 550 { DbTxMode::Auto } else { DbTxMode::Manual },
            560..=562 => self.s.ssh.get_or_insert_default().auth = AUTH[(id - 560) as usize],
            600.. => {
                if let Some(v) = self.form.drivers.get((id - 600) as usize) {
                    if self.s.driver != D::Jdbc {
                        self.s.vendor = vendors::identity(&self.s).0.into();
                        self.s.ssh = None;
                        self.s.external_tunnel = None;
                        self.s.snowflake = None;
                        self.s.options = Default::default();
                        for i in [11, 12, 13, 16, 17, 18, 24] {
                            self.fields[i].set("")
                        }
                    }
                    self.s.driver = D::Jdbc;
                    self.s.jdbc_driver = v.id.clone();
                    self.form.driver_name = v.name.clone();
                    if self.s.vendor != "duckdb" && (self.fields[9].text.is_empty() || self.s.url.is_empty()) {
                        self.fields[9].set(&v.url_template);
                    }
                    self.fields[4].set("");
                    self.tab(0)
                }
            }
            _ => {}
        }
    }
    pub(super) fn form_click(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if !matches!(id, 20..=24) {
            self.status.clear()
        }
        let menu = |items: &[&str], base: u32| {
            items.iter().enumerate().map(|(i, l)| MenuItem::new(*l, Action::Dialog(base + i as u32))).collect()
        };
        match id {
            20..=24 => self.tab((id - 20) as usize),
            25 => {
                self.form.comment = true;
                self.focus = 10
            }
            26 => self.s.global = !self.s.global,
            27 => a.open_menu(menu(&COLOR_NAMES, 530), x, y),
            28 => a.open_menu(vendors::choices(), x, y),
            29 | 30 => {
                self.form.drivers = match self.db.jdbc_drivers() {
                    Ok(v) => v,
                    Err(e) => {
                        self.status = engine::msg(e);
                        return;
                    }
                };
                if id == 30 {
                    self.tab(5);
                    self.focus = 27;
                    return;
                }
                let mut v = vec![];
                let vendor = vendors::identity(&self.s).0;
                if !matches!(vendor, "jdbc" | "duckdb") {
                    let action = vendors::choices()
                        .into_iter()
                        .find(|m| m.label == vendors::label(&self.s))
                        .map(|m| m.action)
                        .unwrap_or(Action::None);
                    v.push(MenuItem::new("Built-in", action))
                }
                v.extend(
                    self.form
                        .drivers
                        .iter()
                        .enumerate()
                        .filter(|(_, d)| vendor == "jdbc" || d.vendor.as_deref() == Some(vendor))
                        .map(|(i, d)| MenuItem::new(&d.name, Action::Dialog(600 + i as u32))),
                );
                if v.is_empty() { self.tab(5) } else { a.open_menu(v, x, y) }
            }
            31 | 32 => {
                self.s.url_only = id == 32;
                self.focus = 9;
                self.changed()
            }
            33 => a.open_menu(menu(&["Auto", "Manual"], 550), x, y),
            34 => self.s.options.single_database = !self.s.options.single_database,
            35 => {
                let mut items: Vec<MenuItem> = menu(&TLS, 540);
                if self.s.driver == D::Clickhouse {
                    items.remove(1);
                }
                a.open_menu(items, x, y)
            }
            46 => a.open_menu(menu(&SF_NAMES, 580), x, y),
            47..=50 => {
                let u = self.form.duck_url(&self.fields).unwrap_or_default();
                self.form.duck = (id - 47) as usize;
                self.focus = 0;
                if id == 50 {
                    self.fields[9].set(if self.form.raw_url.is_empty() { u } else { self.form.raw_url.clone() })
                }
            }
            51 => a.open_menu(menu(&["Catalog file", "Named secret"], 585), x, y),
            36 => {
                let v = self.s.ssh.get_or_insert_default();
                v.enabled = !v.enabled
            }
            37 => a.open_menu(menu(&METHODS, 560), x, y),
            38 => {
                let v = self.s.ssh.get_or_insert_default();
                v.save_secret = !v.save_secret
            }
            39 => self.s.introspection.all_schemas = !self.s.introspection.all_schemas,
            40 => self.s.introspection.all_databases = !self.s.introspection.all_databases,
            41 => self.s.introspection.show_system = !self.s.introspection.show_system,
            42 => self.s.introspection.show_templates = !self.s.introspection.show_templates,
            43 => {
                self.focus = self.fields.len();
                self.fields.extend([TextField::default(), TextField::default()]);
                self.rects.resize(self.fields.len(), R::default());
                self.form.scroll += 36.
            }
            44 => self.tab(0),
            45 => {
                let v = ide_db::DbJdbcDriver {
                    id: fresh_id(),
                    name: self.fields[27].text.clone(),
                    jars: vec![self.fields[28].text.clone()],
                    class_name: self.fields[29].text.clone(),
                    url_template: self.fields[30].text.clone(),
                    vendor: match vendors::identity(&self.s).0 {
                        "jdbc" => None,
                        id => Some(id.into()),
                    },
                };
                match self.db.save_jdbc_driver(v.clone()) {
                    Ok(()) => {
                        self.form.drivers.push(v);
                        self.form_action(a, 599 + self.form.drivers.len() as u32)
                    }
                    Err(e) => self.status = engine::msg(e),
                }
            }
            54 => {
                if let Some(p) = super::super::super::sys::new_duckdb(a.hwnd) {
                    self.fields[5].set(p.display().to_string());
                    self.focus = 5;
                    self.changed()
                }
            }
            52 | 53 => {
                let i = (id - 52) as usize + 14;
                let on = self.fields[i].text.is_empty();
                self.fields[i].set(if !on {
                    ""
                } else if i == 14 {
                    "60"
                } else {
                    "300"
                });
                self.focus = i
            }
            60..=90 => {
                if let Some(p) = super::super::super::sys::pick(a.hwnd, id == 67) {
                    self.focus = (id - 60) as usize;
                    self.fields[self.focus].set(p.display().to_string());
                    self.changed()
                }
            }
            200.. => {
                let i = 31 + (id - 200) as usize * 2;
                if i + 1 < self.fields.len() {
                    self.fields.drain(i..i + 2);
                    self.focus = 0;
                }
            }
            _ => {}
        }
    }

    pub(super) fn draw_form(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let h = Hit::Dialog;
        let left = b.x + 17.;
        let right = b.r() - 17.;
        let x = left + 150.;
        let w = right - x;
        let mut y = b.y + 11.;
        let tab = self.form.tab;
        self.form.order.clear();
        macro_rules! label {
            ($l:expr) => {
                a.gfx.text($l, R::new(left, y, 148., 28.), Font::Ui14, t.fg_secondary, Align::Left)
            };
        }
        macro_rules! field {
            ($i:expr,$r:expr) => {{
                let i: usize = $i;
                let r = $r;
                self.fields[i].large = true;
                self.rects[i] = r;
                self.form.order.push(i);
                a.ui_field(&mut self.fields[i], r, self.focus == i, h(100 + i as u32));
            }};
        }
        macro_rules! row {
            ($i:expr,$l:expr) => {{
                label!($l);
                field!($i, R::new(x, y, w, 28.));
                y += 36.;
            }};
        }
        macro_rules! file {
            ($i:expr,$l:expr) => {{
                label!($l);
                field!($i, R::new(x, y, w - 34., 28.));
                a.ui_icon_button(right - 27., y + 2., icons::FOLDER, h(60 + $i), true);
                y += 36.;
            }};
        }
        macro_rules! combo {
            ($l:expr,$s:expr,$id:expr) => {{
                label!($l);
                a.ui_combo(R::new(x, y, w, 28.), $s, h($id));
                y += 36.;
            }};
        }
        macro_rules! check {
            ($l:expr,$v:expr,$id:expr) => {{
                a.ui_checkbox(x, y + 2., $l, $v, h($id));
                y += 36.;
            }};
        }
        label!("Name:");
        field!(0, R::new(x, y, (w - 264.).max(64.), 28.));
        a.ui_label(R::new(right - 256., y, 45., 28.), "Color:");
        a.ui_combo(
            R::new(right - 210., y, 140., 28.),
            COLOR_NAMES[COLORS.iter().position(|v| *v == self.s.color).unwrap_or(0)],
            h(27),
        );
        a.ui_checkbox(right - 62., y + 1., "Global", self.s.global, h(26));
        y += 32.;
        if self.form.comment {
            field!(10, R::new(x, y, w, 28.));
            y += 8.
        } else {
            let r = R::new(x, y, 112., 26.);
            a.gfx.text("Add comment", r, Font::Ui14, if t.dark { 0x75aaffff } else { t.accent }, Align::Left);
            a.push_hit(r, h(25));
        }
        y += 37.;
        let mut tx = b.x + 11.;
        for (n, (l, width)) in
            [("General", 68.), ("Options", 68.), ("SSH/SSL", 79.), ("Schemas", 79.), ("Advanced", 87.)]
                .into_iter()
                .enumerate()
        {
            if !visible(self.s.driver, n) {
                continue;
            }
            let r = R::new(tx, y, width, 22.);
            let hit = h(20 + n as u32);
            if tab == n || a.hover_is(hit) {
                a.gfx.fill_round(r, 4., if tab == n { t.tree_selected } else { t.toolbar_hover });
            }
            a.gfx.text(l, r, Font::Ui14, t.fg_strong, Align::Center);
            a.push_hit(r, hit);
            tx += width + 2.;
        }
        y += 24.;
        a.gfx.fill(R::new(b.x, y, b.w, 1.), t.border);
        y += 13.;
        let top = y;
        let bottom = b.b() - if self.status.is_empty() { 49. } else { 82. };
        let area = R::new(b.x, top - 2., b.w, (bottom - top + 2.).max(1.));
        self.form.scroll = self.form.scroll.min(self.form.max);
        y -= self.form.scroll;
        let start = a.hits.len();
        a.gfx.clip(area);
        let d = self.s.driver;
        match tab {
            0 => {
                label!("Data source type:");
                a.ui_combo(R::new(x, y, w, 28.), &format!("      {}", vendors::label(&self.s)), h(28));
                a.gfx.icon(ic::vendor(d, &self.s.vendor), t.dark, x + 8., y + 6., 16.);
                y += 36.;
                label!("Driver:");
                a.ui_combo(
                    R::new(x, y, w - 148., 28.),
                    if d != D::Jdbc {
                        "Built-in"
                    } else if self.form.driver_name.is_empty() {
                        "Choose a JDBC driver profile"
                    } else {
                        &self.form.driver_name
                    },
                    h(29),
                );
                a.ui_button(R::new(right - 140., y, 140., 28.), "Manage Drivers…", false, true, h(30));
                y += 36.;
                if d == D::Jdbc && self.s.vendor == "duckdb" {
                    if self.s.jdbc_driver.is_empty() {
                        a.ui_label(R::new(x, y, w, 24.), "Add a DuckDB JDBC driver in Manage Drivers…");
                        y += 30.;
                    }
                    label!("Connection type:");
                    let mut sx = x;
                    for (i, l) in ["File", "In memory", "DuckLake", "JDBC URL"].iter().enumerate() {
                        let r = R::new(sx, y, if i == 0 { 56. } else { 96. }, 28.);
                        let hit = h(47 + i as u32);
                        if self.form.duck == i {
                            a.gfx.fill_round(r, 3., t.tree_selected)
                        } else if a.hover_is(hit) {
                            a.gfx.fill_round(r, 3., t.toolbar_hover)
                        }
                        a.gfx.stroke_round(r, 3., t.border_popup, 1.);
                        a.gfx.text(l, r, Font::Ui14, t.fg_strong, Align::Center);
                        a.push_hit(r, hit);
                        sx = r.r();
                    }
                    y += 36.;
                    match self.form.duck {
                        0 => {
                            label!("File:");
                            field!(5, R::new(x, y, w - 196., 28.));
                            a.ui_button(R::new(right - 188., y, 90., 28.), "Browse…", false, true, h(65));
                            a.ui_button(R::new(right - 90., y, 90., 28.), "New File…", false, !self.s.read_only, h(54));
                            y += 36.;
                        }
                        2 => {
                            combo!("Catalog type:", if self.form.secret { "Named secret" } else { "Catalog file" }, 51);
                            if self.form.secret {
                                row!(6, "Secret name:")
                            } else {
                                file!(6, "Catalog file:")
                            }
                            file!(7, "Data directory:");
                            a.ui_label(R::new(x, y, w, 24.), "Existing DuckLake catalogs open read-only.");
                            y += 30.;
                        }
                        3 => row!(9, "URL:"),
                        _ => {}
                    }
                    if self.form.duck < 2 {
                        label!("URL:");
                        let preview = self.form.duck_url(&self.fields);
                        a.gfx.stroke_round(R::new(x, y, w, 28.), 3., t.border_popup, 1.);
                        a.ui_label(R::new(x + 8., y, w - 16., 28.), &preview.unwrap_or_default());
                        y += 36.;
                        a.ui_label(
                            R::new(x, y, w, 24.),
                            if self.form.duck == 1 {
                                "Data is discarded when the connection closes."
                            } else {
                                "Enter an absolute database path or a path relative to the open project."
                            },
                        );
                        y += 30.;
                    }
                } else if d == D::Sqlite {
                    file!(5, "File:")
                } else {
                    if d != D::Jdbc {
                        label!("Connection type:");
                        for (n, l) in ["default", "URL only"].iter().enumerate() {
                            let r = R::new(x + 70. * n as f32, y, if n == 0 { 70. } else { 83. }, 28.);
                            let hit = h(31 + n as u32);
                            if self.s.url_only == (n == 1) {
                                a.gfx.fill_round(r, 3., t.tree_selected)
                            } else if a.hover_is(hit) {
                                a.gfx.fill_round(r, 3., t.toolbar_hover)
                            }
                            a.gfx.stroke_round(r, 3., t.border_popup, 1.);
                            a.gfx.text(l, r, Font::Ui14, t.fg_strong, Align::Center);
                            a.push_hit(r, hit);
                        }
                        y += 36.;
                        if !self.s.url_only {
                            label!(if d == D::Snowflake { "Account:" } else { "Host:" });
                            field!(1, R::new(x, y, w - 125., 28.));
                            a.ui_label(R::new(right - 117., y, 37., 28.), "Port:");
                            field!(2, R::new(right - 80., y, 80., 28.));
                            y += 36.;
                        }
                    }
                    self.fields[3].placeholder =
                        if self.s.url_only && d != D::Jdbc { "from the URL".into() } else { String::new() };
                    row!(3, "User:");
                    let auth = if d == D::Snowflake { self.s.snowflake().auth } else { Sf::Password };
                    if d == D::Snowflake {
                        combo!("Authentication:", SF_NAMES[SF_AUTH.iter().position(|v| *v == auth).unwrap_or(0)], 46);
                        if auth == Sf::KeyPair {
                            file!(8, "Private key:")
                        }
                        if self.mode != 1 {
                            self.fields[4].placeholder =
                                if auth == Sf::KeyPair { "Only for an encrypted key".into() } else { String::new() }
                        }
                    }
                    if auth == Sf::Browser {
                        a.ui_label(
                            R::new(x, y, w, 28.),
                            "Opens your web browser to sign in with your identity provider when connecting.",
                        );
                        y += 36.;
                    } else {
                        label!(match auth {
                            Sf::KeyPair => "Passphrase:",
                            Sf::Token | Sf::OAuth => "Token:",
                            _ => "Password:",
                        });
                        field!(4, R::new(x, y, w - 126., 28.));
                        a.ui_checkbox(right - 118., y + 2., "Save password", self.s.save_password, h(15));
                        y += 36.;
                    }
                    if !self.s.url_only && d != D::Jdbc {
                        row!(5, "Database:");
                        if d == D::Snowflake {
                            row!(11, "Schema:");
                            row!(6, "Warehouse:");
                            row!(7, "Role:");
                        }
                    }
                    row!(9, "URL:");
                    let hint = if d == D::Jdbc {
                        "The URL and Advanced properties are saved. Enter passwords in the Password field."
                    } else if self.s.url_only {
                        "Connects with the URL alone: host, port, database, SSL and parameters come from it."
                    } else {
                        "Editing the URL fills in the settings above."
                    };
                    a.gfx.text(hint, R::new(x, y - 4., w, 24.), Font::Ui13, t.fg_muted, Align::Left);
                    y += 24.;
                }
            }
            1 => {
                if self.s.vendor == "duckdb" && self.form.duck == 2 {
                    a.ui_label(R::new(x, y, w, 28.), "DuckLake catalogs open read-only.");
                    y += 36.;
                } else {
                    check!("Read-only", self.s.read_only, 13);
                }
                if d == D::Clickhouse {
                    label!("Transaction control:");
                    a.ui_label(R::new(x, y, w, 28.), "Auto");
                    y += 36.;
                } else if d != D::Jdbc {
                    combo!(
                        "Transaction control:",
                        if self.s.options.transaction == DbTxMode::Auto { "Auto" } else { "Manual" },
                        33
                    );
                }
                if d == D::Postgres {
                    row!(11, "Default schema:")
                } else if d == D::Oracle {
                    row!(11, "Current schema:")
                }
                if !matches!(d, D::Jdbc | D::Sqlite) {
                    row!(12, "Time zone:")
                }
                for (i, l) in [(14, "Run keep-alive query each"), (15, "Auto-disconnect after")] {
                    if i == 14 && d == D::Sqlite {
                        continue;
                    }
                    a.ui_checkbox(x, y + 2., l, !self.fields[i].text.is_empty(), h(52 + i as u32 - 14));
                    field!(i, R::new(x + 216., y, 84., 28.));
                    a.ui_label(R::new(x + 308., y, 70., 28.), "seconds");
                    y += 36.;
                }
                if server_databases(d) {
                    check!(
                        "Single database mode (show only the configured database)",
                        self.s.options.single_database,
                        34
                    )
                }
                if d != D::Jdbc {
                    label!("Startup script:");
                    field!(13, R::new(x, y, w, 68.));
                    y += 76.;
                }
            }
            2 => {
                let ssh = self.s.ssh.clone().unwrap_or_default();
                check!("Use SSH tunnel", ssh.enabled, 36);
                if ssh.enabled {
                    row!(22, "SSH host:");
                    row!(25, "Port:");
                    row!(23, "User:");
                    combo!("Authentication:", METHODS[AUTH.iter().position(|v| *v == ssh.auth).unwrap_or(0)], 37);
                    if ssh.auth == DbSshAuth::KeyPair {
                        file!(26, "Private key:")
                    }
                    if ssh.auth != DbSshAuth::OpenSsh {
                        row!(24, "Password:");
                        check!("Save password", ssh.save_secret, 38)
                    }
                    a.ui_button(R::new(x, y, 156., 28.), "Test SSH Tunnel", false, self.token.is_empty(), h(19));
                    y += 36.;
                }
                combo!("SSL mode:", TLS[SSL.iter().position(|v| *v == self.s.ssl).unwrap_or(1)], 35);
                file!(16, "CA file:");
                file!(17, "Client certificate file:");
                file!(18, "Client key file:");
            }
            3 => {
                let i = &self.s.introspection;
                if server_databases(d) {
                    check!("All databases", i.all_databases, 40);
                    if !i.all_databases {
                        row!(20, "Databases:")
                    }
                }
                check!(if d == D::Mysql { "All schemas (databases)" } else { "All schemas" }, i.all_schemas, 39);
                if !i.all_schemas {
                    row!(19, "Schemas:")
                }
                row!(21, "Object filter:");
                check!("Show internal system schemas", i.show_system, 41);
                if d == D::Postgres {
                    check!("Show template databases", i.show_templates, 42)
                }
            }
            4 => {
                let half = (right - left - 44.) / 2.;
                for (i, l) in ["Name", "Value"].iter().enumerate() {
                    a.ui_label(R::new(left + i as f32 * (half + 8.), y, half, 28.), l)
                }
                y += 32.;
                for i in (31..self.fields.len()).step_by(2) {
                    self.fields[i].placeholder = "<user defined>".into();
                    self.fields[i + 1].placeholder = "<value>".into();
                    field!(i, R::new(left, y, half, 28.));
                    field!(i + 1, R::new(left + half + 8., y, half, 28.));
                    a.ui_icon_button(right - 28., y + 2., icons::REMOVE, h(200 + (i - 31) as u32 / 2), true);
                    y += 36.;
                }
                a.ui_button(R::new(left, y, 130., 28.), "+  Add Property", false, true, h(43));
                y += 36.;
                let hint = match d {
                    D::Sqlite => "Applied as pragmas when opening the file (PRAGMA name = value).",
                    D::SqlServer => "Connection settings for SQL Server.",
                    D::Postgres => {
                        "Sent as run-time parameters when connecting, e.g. statement_timeout or search_path."
                    }
                    D::Mysql => "Set as session variables after connecting (SET SESSION name = value).",
                    D::Snowflake => "Session parameters set when signing in, e.g. QUERY_TAG.",
                    D::Clickhouse => "Query settings are sent with each request. Timeouts are in seconds.",
                    D::Oracle => "Session parameters set after connecting (ALTER SESSION SET name = value).",
                    D::Jdbc => {
                        "Passed to the JDBC driver as connection properties. Use User and Password for credentials."
                    }
                };
                a.ui_label(R::new(left, y, right - left, 28.), hint);
                y += 32.;
            }
            _ => {
                a.ui_label(R::new(left, y, 300., 28.), "New JDBC driver profile");
                y += 36.;
                row!(27, "Name:");
                file!(28, "JAR file:");
                row!(29, "Driver class:");
                row!(30, "URL template:");
                a.ui_button(R::new(x, y, 150., 28.), "Save and select", true, true, h(45));
                a.ui_button(R::new(x + 160., y, 90., 28.), "Back", false, true, h(44));
                y += 36.;
            }
        }
        a.gfx.unclip();
        for (r, _) in &mut a.hits[start..] {
            let end = r.b().min(bottom);
            r.y = r.y.max(area.y);
            r.h = (end - r.y).max(0.)
        }
        self.form.max = (y + self.form.scroll - bottom).max(0.);
        a.ui_vscroll(area, area.h + self.form.max, self.form.scroll, None);
        if !self.status.is_empty() {
            let (t, y, w) = (a.theme, b.b() - 82., right - left);
            let mut lines = self.status.lines();
            let first = lines.next().unwrap_or_default();
            let rest = lines.collect::<Vec<_>>().join(" ");
            let (icon, color) = match () {
                _ if self.status == self.good => (Some(icons::CHECKMARK), t.success),
                _ if !self.token.is_empty() => (None, t.fg_muted),
                _ => (Some(icons::ERROR), t.danger),
            };
            let x = left + icon.map_or(0., |i| {
                a.gfx.icon(i, t.dark, left, y + 1., 16.);
                21.
            });
            if rest.is_empty() {
                a.gfx.paragraph(first, R::new(x, y, right - x, 34.), Font::Ui13, color);
            } else {
                a.gfx.text(first, R::new(x, y, right - x, 18.), Font::Ui13, color, Align::Left);
                a.gfx.text(&rest, R::new(x, y + 17., w - (x - left), 16.), Font::Ui12, t.fg_muted, Align::Left);
            }
        }
        let idle = self.token.is_empty()
            && tab != 5
            && match d {
                D::Sqlite => !self.fields[5].text.trim().is_empty(),
                D::Jdbc => {
                    !self.s.jdbc_driver.is_empty()
                        && if self.s.vendor == "duckdb" {
                            self.form.duck_url(&self.fields).is_ok()
                                && (self.form.duck != 2 || !self.fields[6].text.trim().is_empty())
                        } else {
                            self.fields[9].text.starts_with("jdbc:")
                        }
                }
                _ => {
                    !(if self.s.url_only { self.fields[9].text.trim() } else { self.fields[1].text.trim() }).is_empty()
                        && (d != D::Snowflake
                            || (!self.fields[3].text.trim().is_empty()
                                && (self.s.snowflake().auth != Sf::KeyPair || !self.fields[8].text.trim().is_empty())))
                }
            };
        a.ui_button(R::new(left, b.b() - 41., 132., 28.), "Test Connection", false, idle, h(8));
        a.ui_button(R::new(right - 159., b.b() - 41., 72., 28.), "OK", true, idle, h(9));
        a.ui_button(R::new(right - 75., b.b() - 41., 75., 28.), "Cancel", false, true, h(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(s: &DataSource, mode: u32) -> (Form, Vec<TextField>) {
        let mut f = vec![
            TextField::new(&s.name),
            TextField::new(&s.host),
            TextField::new(s.port.map(|p| p.to_string()).unwrap_or_default()),
            TextField::new(&s.user),
            TextField::default(),
            TextField::new(s.file.as_ref().map_or_else(|| s.database.clone(), |v| v.0.display().to_string())),
        ];
        (Form::init(s, mode, &mut f), f)
    }
    #[test]
    fn every_preset_create_edit_and_reopen() {
        let expected = [
            "jdbc:mysql://localhost:3306",
            "jdbc:redshift://localhost:5439",
            "http://localhost:8123/default",
            "jdbc:postgresql://localhost:26257",
            "",
            "jdbc:duckdb:",
            "jdbc:postgresql://localhost:5432",
            "jdbc:mariadb://localhost:3306",
            "jdbc:sqlserver://localhost:1433",
            "jdbc:mysql://localhost:3306",
            "jdbc:postgresql://localhost:5432",
            "jdbc:oceanbase://localhost:2881",
            "jdbc:oracle://localhost:1521",
            "jdbc:postgresql://localhost:5432/postgres",
            "jdbc:singlestore://localhost:3306",
            "jdbc:snowflake://<account>.snowflakecomputing.com/",
            "",
            "jdbc:starrocks://localhost:9030",
            "jdbc:postgresql://localhost:5432",
            "jdbc:mysql://localhost:4000",
            "jdbc:postgresql://localhost:5432",
            "jdbc:postgresql://localhost:5433",
        ];
        for (idx, preview) in expected.iter().enumerate() {
            let mut s = vendors::preset(idx as u32).unwrap();
            let (form, mut f) = open(&s, 20 + idx as u32);
            assert_eq!(f[9].text, *preview, "{}", vendors::label(&s));
            assert_eq!(
                (0..5).filter(|&n| visible(s.driver, n)).count(),
                match idx {
                    16 => 3,
                    4 | 5 | 15 => 4,
                    _ => 5,
                }
            );
            match idx {
                4 | 5 => {
                    s.jdbc_driver = "test".into();
                    if idx == 5 { f[5].set(if cfg!(windows) { r"C:\qa\sample.duckdb" } else { "/tmp/qa/sample.duckdb" }) } else { f[9].set("jdbc:demo:local") }
                }
                15 => {
                    f[1].set("org_account");
                    f[3].set("tester");
                    f[6].set("Demo WH");
                    f[7].set("role");
                    f[8].set("key.p8");
                    f[11].set("public");
                    let u = url(&s, &f);
                    assert_eq!(
                        u,
                        "jdbc:snowflake://org-account.snowflakecomputing.com/?schema=public&warehouse=Demo+WH&role=role"
                    );
                    f[9].set(u)
                }
                16 => f[5].set(if cfg!(windows) { r"C:\qa\sample.sqlite" } else { "/tmp/qa/sample.sqlite" }),
                _ => {
                    f[5].set("my db");
                    let u = url(&s, &f);
                    f[9].set(u)
                }
            }
            f[10].set("sample");
            let saved = form.source(&s, &f).unwrap();
            let restored: DataSource = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            let (edit, fields) = open(&restored, 1);
            let edited = edit.source(&restored, &fields).unwrap();
            assert_eq!(vendors::label(&edited), vendors::label(&s));
            assert_eq!(
                serde_json::to_value(&edited).unwrap(),
                serde_json::to_value(&saved).unwrap(),
                "{}",
                vendors::label(&s)
            );
        }
    }
    #[test]
    fn duckdb_modes_and_snowflake_auth() {
        let mut s = vendors::preset(5).unwrap();
        s.jdbc_driver = "duck".into();
        let (mut form, mut f) = open(&s, 25);
        f[5].set("invalid;path");
        assert!(form.source(&s, &f).is_err());
        f[5].set(if cfg!(windows) { r"C:\qa\sample.duckdb" } else { "/tmp/qa/sample.duckdb" });
        f[6].set(if cfg!(windows) { r"C:\qa\catalog.ducklake" } else { "/tmp/qa/catalog.ducklake" });
        f[9].set("jdbc:duckdb:custom");
        for i in 0..4 {
            form.duck = i;
            let saved = form.source(&s, &f).unwrap();
            assert_eq!(open(&saved, 1).0.duck, i);
            assert_eq!(saved.read_only, i == 2);
        }
        let mut s = vendors::preset(15).unwrap();
        let (form, mut f) = open(&s, 35);
        f[1].set("test");
        f[3].set("user");
        let u = url(&s, &f);
        f[9].set(u);
        for auth in SF_AUTH {
            s.snowflake.as_mut().unwrap().auth = auth;
            assert_eq!(form.source(&s, &f).is_ok(), auth != Sf::KeyPair)
        }
    }
    fn draft() -> (DataSource, Form, Vec<TextField>) {
        let s = (0..22).map(|i| vendors::preset(i).unwrap()).find(|s| vendors::label(s) == "PostgreSQL").unwrap();
        let mut f = ["", "localhost", "5432", "", "", "postgres"].map(TextField::new).to_vec();
        let form = Form::init(&s, 20, &mut f);
        (s, form, f)
    }
    #[test]
    fn postgres_form_roundtrip() {
        let (mut s, form, mut f) = draft();
        assert_eq!(f[0].placeholder, "postgres@localhost");
        assert_eq!(f[9].text, "jdbc:postgresql://localhost:5432/postgres");
        assert_eq!(form.source(&s, &f).unwrap().name, "postgres@localhost");
        f[5].set("db #1");
        assert_eq!(url(&s, &f), "jdbc:postgresql://localhost:5432/db%20%231");
        f[5].set("postgres");
        f[2].set("65536");
        assert!(form.source(&s, &f).is_err());
        f[2].set("5433");
        let updated = url(&s, &f);
        f[9].set(updated);
        f[10].set("Việt");
        f[11].set("public");
        f[14].set("60");
        f[19].set("public, app");
        f[16].set("ca.pem");
        f.extend([TextField::new("application_name"), TextField::new("osiris")]);
        s.color = Some(Green);
        s.ssl = VerifyFull;
        let edited = form.source(&s, &f).unwrap();
        assert_eq!(edited.comment, "Việt");
        assert_eq!(edited.options.keep_alive_secs, Some(60));
        assert_eq!(edited.introspection.schemas, ["public", "app"]);
        assert_eq!(edited.ssl_ca_file, "ca.pem");
        assert_eq!(edited.properties[0].value, "osiris");
        assert_eq!(s.comment, "");
        assert_eq!(s.port, Some(5432));
        s.url_only = true;
        f[9].set("jdbc:mysql://db:3306/data");
        assert!(form.source(&s, &f).is_err());
        f[9].set("postgresql://test:secret@db:5432/data");
        assert!(form.source(&s, &f).is_err());
        f[9].set("jdbc:postgresql://db:5433/data");
        let r = form.source(&s, &f).unwrap().resolved().unwrap();
        assert_eq!(r.host, "db");
        assert_eq!(r.database, "data");
    }
    #[test]
    #[ignore = "requires isolated PostgreSQL server with SCRAM"]
    fn postgres_live_connection() {
        for label in ["PostgreSQL","Amazon Redshift","CockroachDB","Greenplum","Neon","Supabase","TimescaleDB","YugabyteDB"] {
            live_server(label,"PG","postgres","public");
        }
    }
    #[test]
    #[ignore = "requires isolated MariaDB with formtest and database probe"]
    fn maria_live_connection() {
        for label in ["MariaDB","Amazon Aurora MySQL","OceanBase (MySQL mode)","SingleStore","StarRocks","TiDB"] {
            live_server(label, "MARIA", "probe", "probe");
        }
    }
    #[test]
    #[ignore = "requires isolated Oracle MySQL with formtest and database probe"]
    fn mysql_live_connection() {
        live_server("MySQL","MYSQL","probe","probe");
    }
    fn live_server(label: &str, key: &str, database: &str, schema: &str) {
        eprintln!("Testing {label} via {key}");
        let mut s = (0..22).map(|i| vendors::preset(i).unwrap()).find(|s| vendors::label(s) == label).unwrap();
        let mut f = ["", "localhost", "", "", "", database].map(TextField::new).to_vec();
        let form = Form::init(&s, 20, &mut f);
        f[5].set(database);
        s.ssl = Disable;
        let pw = std::env::var(format!("OSIRIS_TEST_{key}_PASSWORD")).unwrap();
        f[1].set("127.0.0.1");
        f[2].set(std::env::var(format!("OSIRIS_TEST_{key}_PORT")).unwrap());
        f[3].set("formtest");
        let updated = url(&s, &f);
        f[9].set(updated);
        f[10].set("Kiểm thử");
        let s = form.source(&s, &f).unwrap();
        let dir = std::env::temp_dir().join(fresh_id());
        std::fs::create_dir_all(&dir).unwrap();
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let manager = || {
                DbManager::new(
                    dir.clone(),
                    dir.join("pw"),
                    dir.join("history"),
                    Arc::new(ide_ssh::SshManager::new(dir.join("ssh"))),
                )
            };
            let db = manager();
            assert!(db.test(&s, Some("wrong".into()), None).await.is_err());
            db.test(&s, Some(pw.clone()), None).await.unwrap();
            assert!(db.sources().unwrap().is_empty());
            db.save_sources(vec![s.clone()]).await.unwrap();
            let db = manager();
            let saved = db.sources().unwrap().remove(0);
            assert_eq!(saved.comment, s.comment);
            assert_eq!(saved.name, s.name);
            db.set_password(&s.id, Some(pw), false).await.unwrap();
            let cancel = ide_core::CancellationToken::new();
            assert_eq!(db.execute(&s.id, "SELECT 42", 500, &cancel).await.unwrap().rows[0][0].as_deref(), Some("42"));
            assert!(db.schemas(&s.id).await.unwrap().contains(&schema.into()));
            // Opt in only on disposable fixtures. Compatibility presets share a server.
            if std::env::var("OSIRIS_TEST_DB_WRITES").as_deref() == Ok("1")
                && matches!(label, "PostgreSQL" | "MySQL" | "MariaDB")
            {
                let table = format!("osiris_edit_{}", std::process::id());
                let sql = format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, note VARCHAR(100))");
                db.execute(&s.id, &sql, 500, &cancel).await.unwrap();
                let page = || db.table_page(&s.id, schema, &table, None, &[], 0, 10, &cancel);
                let empty = page().await.unwrap();
                let edits = |page: ide_db::TablePage, change: &dyn Fn(&mut data::Page)| {
                    let mut p = data::Page::table(page, 0);
                    change(&mut p);
                    p.row_edits().unwrap()
                };
                let insert = edits(empty, &|p| {
                    let row = p.add_row();
                    p.set(row, 0, Some("42".into()));
                    p.set(row, 1, None);
                });
                db.apply_edits(&s.id, schema, &table, &insert).await.unwrap();
                let before = page().await.unwrap();
                let stale_delete = edits(before.clone(), &|p| p.delete_rows(&[0]));
                let update = edits(before, &|p| p.set(0, 1, Some("O'Brien".into())));
                db.apply_edits(&s.id, schema, &table, &update).await.unwrap();
                for stale in [update, stale_delete] {
                    assert!(db.apply_edits(&s.id, schema, &table, &stale).await.is_err());
                }
                let after = page().await.unwrap();
                assert_eq!(after.result.rows[0][1].as_deref(), Some("O'Brien"));
                let delete = edits(after, &|p| p.delete_rows(&[0]));
                db.apply_edits(&s.id, schema, &table, &delete).await.unwrap();
                assert!(page().await.unwrap().result.rows.is_empty());
                db.execute(&s.id, &format!("DROP TABLE {table}"), 500, &cancel).await.unwrap();
                eprintln!("{label} insert/update/stale update/stale delete/delete passed");
            }
            db.disconnect_source(&s.id).await;
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
