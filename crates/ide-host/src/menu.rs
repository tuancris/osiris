//! The application menu as data: the spec table ([`spec`]) every window's menu is built from,
//! and its model ([`model`]) for a menu bar drawn by the frontend. The desktop app renders the
//! spec with the native menu API; `osiris-server --web` serves the model to the browser.

use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::path::Path;

/// Prefix of Open Recent item ids; the rest of the id is the project path.
pub const RECENT_PREFIX: &str = "recent:";
/// Item id of the local-projects section header in Open Recent.
pub const RECENT_LOCAL_ID: &str = "recent.local";
/// Prefix of remote host section header ids in Open Recent.
pub const RECENT_SECTION_PREFIX: &str = "recent.section:";
/// Prefix of items the frontend lists ([`MenuConfig::dynamic`]): `dyn:<action>` or `dyn:<action>|<arg>`.
pub const DYNAMIC_PREFIX: &str = "dyn:";
/// Action run for an Open Recent entry (argument: the project path).
pub const OPEN_RECENT_ACTION: &str = "file.openRecentProject";


/// Whether `id` names a non-interactive Open Recent placeholder or section header.
pub fn is_recent_placeholder(id: &str) -> bool {
    id == "recent.none" || id == RECENT_LOCAL_ID || id.starts_with(RECENT_SECTION_PREFIX)
}

include!("menu_spec.rs");

/// What a clicked menu item asks the frontend to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MenuRoute {
    pub action: String,
    pub arg: Option<String>,
}

/// Maps a clicked item id to the action to run. `None` for ids that are not
/// IDE items (native roles, placeholders).
pub fn route(spec: &[Entry], id: &str) -> Option<MenuRoute> {
    if let Some(path) = id.strip_prefix(RECENT_PREFIX) {
        return Some(MenuRoute { action: OPEN_RECENT_ACTION.into(), arg: Some(path.into()) });
    }
    if let Some(rest) = id.strip_prefix(DYNAMIC_PREFIX) {
        let (action, arg) = match rest.split_once('|') {
            Some((action, arg)) => (action, Some(arg.to_owned())),
            None => (rest, None),
        };
        return (!action.is_empty()).then(|| MenuRoute { action: action.into(), arg });
    }
    action_ids(spec).into_iter().any(|a| a == id).then(|| MenuRoute { action: id.into(), arg: None })
}

/// `entries` without the action `id` (and a separator it leaves doubled or trailing).
pub fn without_action(entries: Vec<Entry>, id: &str) -> Vec<Entry> {
    without(entries, &|e| e == id)
}

/// `entries` without the submenus and actions [`MenuConfig::hidden`] lists.
pub fn without_hidden(entries: Vec<Entry>, config: &MenuConfig) -> Vec<Entry> {
    if config.hidden.is_empty() {
        return entries;
    }
    without(entries, &|id| config.hidden.iter().any(|h| h == id))
}

/// `entries` without the actions and submenus whose id `drop` matches, and the separators
/// left dangling.
fn without(entries: Vec<Entry>, drop: &dyn Fn(&str) -> bool) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
    for e in entries {
        match e {
            Entry::Action { id: a, .. } if drop(a) => {}
            Entry::Submenu { id: sid, .. } if drop(sid) => {}
            Entry::Submenu { id: sid, label, children } => {
                out.push(Entry::Submenu { id: sid, label, children: without(children, drop) })
            }
            Entry::Separator if matches!(out.last(), None | Some(Entry::Separator)) => {}
            e => out.push(e),
        }
    }
    if matches!(out.last(), Some(Entry::Separator)) {
        out.pop();
    }
    out
}

/// Every action id reachable from the spec (with duplicates).
pub fn action_ids(spec: &[Entry]) -> Vec<&'static str> {
    fn walk(entries: &[Entry], out: &mut Vec<&'static str>) {
        for e in entries {
            match e {
                Entry::Submenu { children, .. } => walk(children, out),
                Entry::Action { id, .. } => out.push(id),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(spec, &mut out);
    out
}

/// Localised labels and keymap accelerators, pushed by the frontend.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MenuConfig {
    pub locale: String,
    /// `menu.<id>` → label (ids of submenus, actions and `native.*` roles).
    pub labels: HashMap<String, String>,
    /// Action id → native accelerator of its first keymap binding, e.g. `Shift+Meta+O`.
    /// Absent when that binding has no native form (chord, double modifier).
    pub accelerators: HashMap<String, String>,
    /// [`Entry::Dynamic`] slot → its items, already localised.
    #[serde(default)]
    pub dynamic: HashMap<String, Vec<DynamicItem>>,
    /// Ids of the toggle actions currently on.
    #[serde(default)]
    pub checked: Vec<String>,
    /// Ids of submenus and actions left out of the menu (the Git menu while Git integration is off).
    #[serde(default)]
    pub hidden: Vec<String>,
}

/// An item of a frontend-listed menu slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DynamicItem {
    pub action: String,
    pub arg: Option<String>,
    pub label: String,
    /// Drawn with a check mark in this state; `None` for a plain item.
    #[serde(default)]
    pub checked: Option<bool>,
}

impl DynamicItem {
    /// Native menu item id, decoded again by [`route`].
    pub fn item_id(&self) -> String {
        match &self.arg {
            Some(arg) => format!("{DYNAMIC_PREFIX}{}|{arg}", self.action),
            None => format!("{DYNAMIC_PREFIX}{}", self.action),
        }
    }

    pub fn model(&self) -> MenuNode {
        MenuNode::Action {
            id: self.action.clone(),
            label: self.label.clone(),
            hint: None,
            arg: self.arg.clone(),
            checked: self.checked,
        }
    }
}

pub struct LayoutMenu<'a> {
    pub id: String,
    pub name: &'a str,
    pub current: bool,
    pub items: Vec<Option<DynamicItem>>,
}

impl MenuConfig {
    pub fn label(&self, id: &str, default: &str) -> String {
        self.labels.get(&format!("menu.{id}")).cloned().unwrap_or_else(|| default.to_owned())
    }

    pub fn dynamic_items(&self, slot: &str) -> &[DynamicItem] {
        self.dynamic.get(slot).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn layout_menus(&self) -> Vec<LayoutMenu<'_>> {
        self.dynamic_items(DYNAMIC_LAYOUTS)
            .iter()
            .filter_map(|layout| {
                let name = layout.arg.as_deref()?;
                let current = layout.checked.unwrap_or_default();
                let command = |action: &str, label_key, fallback| {
                    Some(DynamicItem {
                        action: action.into(),
                        arg: Some(name.into()),
                        label: self.label(label_key, fallback),
                        checked: None,
                    })
                };
                let mut items = if current {
                    vec![
                        command("layout.restore", "layout.restoreNamed", "Restore"),
                        command("layout.saveCurrent", "layout.saveNamed", "Save Changes"),
                    ]
                } else {
                    vec![command("layout.restore", "layout.applyNamed", "Apply")]
                };
                items.extend([
                    command("layout.rename", "layout.renameNamed", "Rename…"),
                    None,
                    command("layout.delete", "layout.deleteNamed", "Delete…"),
                ]);
                Some(LayoutMenu { id: format!("layout:{name}"), name, current, items })
            })
            .collect()
    }

    /// The keymap accelerator shown on the item of action `id`.
    pub fn accelerator(&self, id: &str) -> Option<&str> {
        self.accelerators.get(id).map(String::as_str).filter(|a| !a.is_empty())
    }

    /// A dynamic item's accelerator: the action's, unless the item carries an argument.
    pub fn dynamic_accelerator(&self, item: &DynamicItem) -> Option<&str> {
        item.arg.is_none().then(|| self.accelerator(&item.action)).flatten()
    }

    /// Item text: the label, with the spec's hint after a tab (Windows/Linux edit items).
    pub fn item_text(&self, id: &str, default: &str, hint: Option<&str>) -> String {
        let label = self.label(id, default);
        match hint {
            Some(hint) => format!("{label}\t{hint}"),
            None => label,
        }
    }
}

/// A recent Remote Development project (SSH, WSL, Dev Container), kept by the frontend: Open
/// Recent lists it among the local projects, as Manage Projects does.
#[derive(Debug, Clone, PartialEq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRecent {
    /// `ssh://host/path`, `wsl://Ubuntu/path`…: what `file.openRecentProject` gets back.
    pub location: String,
    pub name: String,
    /// Where it lives, as shown after the name (`me@host:/srv/app`).
    pub detail: String,
    pub opened_at_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentSection {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentItem {
    pub path: String,
    pub label: String,
    pub section: Option<RecentSection>,
}

fn parse_remote_recent(r: &RemoteRecent) -> (RecentSection, String) {
    const SCHEMES: [(&str, &str, &str); 3] =
        [("ssh://", "ssh", "SSH"), ("wsl://", "wsl", "WSL"), ("devcontainer://", "devContainer", "Dev Container")];
    for (prefix, kind, kind_label) in SCHEMES {
        if let Some(rest) = r.location.strip_prefix(prefix)
            && let Some(slash) = rest.find('/')
            && slash > 0
        {
            let remote_path = &rest[slash..];
            let (host, shown_path) = match r.detail.strip_suffix(remote_path).and_then(|h| h.strip_suffix(':')) {
                Some(host) if !host.is_empty() => (host, remote_path),
                _ => r.detail.split_once(':').unwrap_or((&rest[..slash], remote_path)),
            };
            return (
                RecentSection {
                    id: format!("{RECENT_SECTION_PREFIX}{kind}:{host}"),
                    label: format!("{kind_label} · {host}"),
                },
                format!("{}  —  {shown_path}", r.name),
            );
        }
    }
    let (host, shown_path) = r.detail.split_once(':').unwrap_or((r.detail.as_str(), r.detail.as_str()));
    (
        RecentSection { id: format!("{RECENT_SECTION_PREFIX}remote:{host}"), label: host.to_owned() },
        format!("{}  —  {shown_path}", r.name),
    )
}

/// The local and remote recent projects, grouped by host in MRU order when remote projects exist.
pub fn recent_items(
    recent: &[ide_workspace::RecentProject],
    remote: &[RemoteRecent],
    home: Option<&Path>,
) -> Vec<RecentItem> {
    enum Candidate<'a> {
        Local { path: String, label: String },
        Remote(&'a RemoteRecent),
    }

    let local = recent.iter().map(|p| {
        let shown = match home.and_then(|h| p.path.strip_prefix(h).ok()) {
            Some(rest) => format!("~/{}", rest.display()),
            None => p.path.display().to_string(),
        };
        (
            p.opened_at_ms,
            Candidate::Local {
                path: p.path.to_string_lossy().into_owned(), label: format!("{}  —  {shown}", p.name)
            },
        )
    });
    let remote_candidates = remote.iter().map(|r| (r.opened_at_ms, Candidate::Remote(r)));
    let mut items: Vec<(f64, Candidate<'_>)> = local.chain(remote_candidates).collect();
    // Stable: the local list's own order holds among equal times.
    items.sort_by(|a, b| b.0.total_cmp(&a.0));
    items.truncate(MAX_RECENT);

    let has_remote = items.iter().any(|(_, c)| matches!(c, Candidate::Remote(_)));
    if !has_remote {
        return items
            .into_iter()
            .filter_map(|(_, c)| match c {
                Candidate::Local { path, label } => Some(RecentItem { path, label, section: None }),
                Candidate::Remote(_) => None,
            })
            .collect();
    }

    let mut groups: Vec<(String, Vec<RecentItem>)> = Vec::new();
    for (_, candidate) in items {
        let (section, path, label) = match candidate {
            Candidate::Local { path, label } => {
                (RecentSection { id: RECENT_LOCAL_ID.into(), label: "Local".into() }, path, label)
            }
            Candidate::Remote(r) => {
                let (section, label) = parse_remote_recent(r);
                (section, r.location.clone(), label)
            }
        };
        let item = RecentItem { path, label, section: Some(section.clone()) };
        if let Some((_, members)) = groups.iter_mut().find(|(id, _)| *id == section.id) {
            members.push(item);
        } else {
            groups.push((section.id, vec![item]));
        }
    }
    groups.into_iter().flat_map(|(_, members)| members).collect()
}

/// A menu entry for a menu bar drawn by the frontend (Windows title bar).
/// Labels are the English defaults; the frontend localises them like the native menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum MenuNode {
    Submenu {
        id: String,
        label: String,
        /// Saved layout selection, unset for ordinary submenus.
        #[serde(skip_serializing_if = "Option::is_none")]
        current: Option<bool>,
        children: Vec<MenuNode>,
    },
    /// Runs `id` with `arg`. Items with an `arg` (Open Recent) carry their final label.
    /// `checked` is the state of a frontend-listed toggle (Status Bar Widgets). Spec toggles
    /// leave it unset: the frontend menu reads their state from the action (`toggled`), the
    /// source [`MenuConfig::checked`] is built from for the native menu.
    Action {
        id: String,
        label: String,
        hint: Option<String>,
        arg: Option<String>,
        checked: Option<bool>,
    },
    /// A disabled placeholder such as "No Recent Projects".
    Placeholder {
        id: String,
        label: String,
    },
    Separator,
}

/// The spec as [`MenuNode`]s; native role items (macOS only) are left out.
pub fn model(spec: &[Entry], recent: &[RecentItem], config: &MenuConfig) -> Vec<MenuNode> {
    let mut out = Vec::new();
    for e in spec {
        match e {
            Entry::Submenu { id, label, children } => out.push(MenuNode::Submenu {
                id: (*id).into(),
                label: (*label).into(),
                current: None,
                children: model(children, recent, config),
            }),
            Entry::Dynamic(DYNAMIC_LAYOUTS) => {
                let layouts = config.layout_menus();
                if !layouts.is_empty() {
                    out.push(MenuNode::Separator);
                }
                out.extend(layouts.into_iter().map(|layout| {
                    MenuNode::Submenu {
                        id: layout.id,
                        label: layout.name.into(),
                        current: Some(layout.current),
                        children: layout
                            .items
                            .into_iter()
                            .map(|item| item.map_or(MenuNode::Separator, |item| item.model()))
                            .collect(),
                    }
                }));
            }
            Entry::Dynamic(slot) if let Some((id, label)) = dynamic_submenu(slot) => {
                let items = config.dynamic_items(slot);
                if !items.is_empty() {
                    out.push(MenuNode::Submenu {
                        id: id.into(),
                        label: label.into(),
                        current: None,
                        children: items.iter().map(DynamicItem::model).collect(),
                    });
                    out.push(MenuNode::Separator);
                }
            }
            Entry::Dynamic(slot) => out.extend(config.dynamic_items(slot).iter().map(DynamicItem::model)),
            Entry::Action { id, label, hint, .. } => out.push(MenuNode::Action {
                id: (*id).into(),
                label: (*label).into(),
                hint: hint.map(Into::into),
                arg: None,
                checked: None,
            }),
            Entry::Native(_) => {}
            Entry::Separator => out.push(MenuNode::Separator),
            Entry::RecentProjects if recent.is_empty() => {
                out.push(MenuNode::Placeholder { id: "recent.none".into(), label: "No Recent Projects".into() })
            }
            Entry::RecentProjects => {
                let mut current_section: Option<&str> = None;
                for r in recent {
                    if let Some(sec) = &r.section
                        && current_section != Some(sec.id.as_str())
                    {
                        if current_section.is_some() {
                            out.push(MenuNode::Separator);
                        }
                        out.push(MenuNode::Placeholder {
                            id: sec.id.clone(),
                            label: config.label(&sec.id, &sec.label),
                        });
                        current_section = Some(sec.id.as_str());
                    }
                    out.push(MenuNode::Action {
                        id: OPEN_RECENT_ACTION.into(),
                        label: r.label.clone(),
                        hint: None,
                        arg: Some(r.path.clone()),
                        checked: None,
                    });
                }
            }
        }
    }
    out
}
