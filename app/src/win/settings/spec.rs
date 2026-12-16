//! Declarative Settings pages, ported from OpenIDEA's `features/settings/pages/*` specs.
//! Keys are the dotted `settings.toml` keys (`editor.fontSize`) read and written through
//! `ide_workspace::SettingsStore`, so the values reach the same backend code OpenIDEA uses.

/// One control on a page.
pub enum Opt {
    /// A checkbox; `children` are indented and disabled while it is unchecked.
    Toggle { key: &'static str, label: &'static str, hint: &'static str, children: &'static [Opt] },
    /// A number field clamped to `min..=max`.
    Number { key: &'static str, label: &'static str, hint: &'static str, min: f64, max: f64, integer: bool, unit: &'static str },
    /// A combo box: (value, label). The value is stored as a JSON string unless the current
    /// value is a number or a boolean, then it is parsed as one.
    Select { key: &'static str, label: &'static str, hint: &'static str, options: &'static [(&'static str, &'static str)] },
    /// A one-line text field.
    Text { key: &'static str, label: &'static str, hint: &'static str, placeholder: &'static str },
    /// A list of strings edited as one `; `-separated text field.
    List { key: &'static str, label: &'static str, hint: &'static str, placeholder: &'static str },
    /// A text field with a Browse button.
    Path { key: &'static str, label: &'static str, hint: &'static str, placeholder: &'static str, folder: bool },
    /// A line of explanatory text.
    Note { text: &'static str },
}

pub struct Section {
    /// Empty: no titled separator.
    pub title: &'static str,
    pub opts: &'static [Opt],
}

pub struct Page {
    /// OpenIDEA's page id; a dotted id nests under the page with the id's prefix.
    pub id: &'static str,
    pub title: &'static str,
    /// Folder in the tree when the id has no registered prefix ("" = top level).
    pub group: &'static str,
    pub order: i32,
    pub keywords: &'static [&'static str],
    /// Offers the Global / This project switch.
    pub project_scope: bool,
    /// With a project open the page starts on "This project".
    pub default_project: bool,
    /// (key, label, hint): a checkbox above the sections that enables the whole page.
    pub master: Option<(&'static str, &'static str, &'static str)>,
    pub sections: &'static [Section],
    /// A page drawn by native Osiris code (see `NativePage`), "" for none. Its `sections`
    /// are drawn below the native part.
    pub native: &'static str,
}

impl Opt {
    pub fn key(&self) -> Option<&'static str> {
        match self {
            Opt::Toggle { key, .. } | Opt::Number { key, .. } | Opt::Select { key, .. } | Opt::Text { key, .. } | Opt::List { key, .. } | Opt::Path { key, .. } => Some(key),
            Opt::Note { .. } => None,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Opt::Toggle { label, .. } | Opt::Number { label, .. } | Opt::Select { label, .. } | Opt::Text { label, .. } | Opt::List { label, .. } | Opt::Path { label, .. } => label,
            Opt::Note { text } => text,
        }
    }
    pub fn hint(&self) -> &'static str {
        match self {
            Opt::Toggle { hint, .. } | Opt::Number { hint, .. } | Opt::Select { hint, .. } | Opt::Text { hint, .. } | Opt::List { hint, .. } | Opt::Path { hint, .. } => hint,
            Opt::Note { .. } => "",
        }
    }
    pub fn children(&self) -> &'static [Opt] {
        match self {
            Opt::Toggle { children, .. } => children,
            _ => &[],
        }
    }
}

/// Every page, in no particular order (the tree sorts by group / order / title).
pub fn pages() -> impl Iterator<Item = &'static Page> {
    super::spec_behavior::PAGES.iter().chain(super::spec_editor::PAGES).chain(super::spec_tools::PAGES)
}
