//! The marketplace, ported from the original host (`market.rs`): a static index
//! (publishers and their keys, plugins, revocations) read from a URL or folder,
//! kept on disk (`market-index.json`) and refreshed at most daily or on demand.

use super::svg::{MAX_PLUGIN_ICON, sanitize_svg};
use super::trust;
use ide_extension::package::{Index, IndexEntry, PluginIcon};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// The default marketplace: the index the release workflow publishes.
pub const OFFICIAL_INDEX: &str = "https://github.com/l0ng-ai/openidea/releases/latest/download/plugins-index.json";
/// The publisher of the official plugins.
pub const OFFICIAL_PUBLISHER: &str = "openidea";
/// The last index read, in the plugins directory.
pub const INDEX_FILE: &str = "market-index.json";
pub const MAX_INDEX: usize = 16 << 20;
pub const MAX_PACKAGE: usize = 256 << 20;
const MAX_MOVES: usize = 3;
const MAX_SUGGESTIONS: usize = 8;
/// How old the kept index may get before opening the dialog reads it again.
pub const REFRESH_SECS: u64 = 24 * 60 * 60;

/// The last index read and where from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedIndex {
    pub source_url: Option<String>,
    #[serde(flatten)]
    pub index: Index,
}

/// A marketplace entry with what is installed.
#[derive(Clone, Debug)]
pub struct MarketPlugin {
    pub entry: IndexEntry,
    /// Installed version, if any.
    pub installed: Option<String>,
    /// Whether this IDE can load `entry`.
    pub compatible: bool,
    /// The publisher's display name, as the index lists it.
    pub publisher_name: Option<String>,
}

impl MarketPlugin {
    /// A version this IDE can load, newer than the one installed.
    pub fn is_update(&self) -> bool {
        self.compatible && self.installed.as_deref().is_some_and(|i| compare_versions(&self.entry.version, i).is_gt())
    }

    pub fn publisher(&self) -> &str {
        self.publisher_name.as_deref().unwrap_or(&self.entry.publisher)
    }
}

/// Semantic version order; what doesn't parse compares by its numeric parts.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    match (Version::parse(a.trim_start_matches('v')), Version::parse(b.trim_start_matches('v'))) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        _ => {
            let parts = |s: &str| {
                s.trim_start_matches('v')
                    .split(['.', '-', '+'])
                    .map(|p| p.parse::<u64>().unwrap_or(0))
                    .collect::<Vec<_>>()
            };
            let (pa, pb) = (parts(a), parts(b));
            (0..pa.len().max(pb.len()))
                .map(|i| pa.get(i).unwrap_or(&0).cmp(pb.get(i).unwrap_or(&0)))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        }
    }
}

/// An index's icon as the UI may show it: sanitised again; without a light variant that passes, none.
pub fn safe_icon(icon: PluginIcon) -> Option<PluginIcon> {
    let clean = |svg: String| (svg.len() <= MAX_PLUGIN_ICON).then(|| sanitize_svg(&svg).ok()).flatten();
    Some(PluginIcon { light: clean(icon.light)?, dark: icon.dark.and_then(clean) })
}

/// Paths an index suggests a plugin for: relative, inside the project, and few.
pub fn safe_suggestions(paths: Vec<String>) -> Vec<String> {
    let ok = |p: &String| {
        !p.is_empty()
            && p.len() <= 128
            && !p.starts_with('/')
            && !p.contains(['\\', ':', '\0', '*', '?'])
            && p.split('/').all(|part| !matches!(part, "" | "." | ".."))
    };
    paths.into_iter().filter(ok).take(MAX_SUGGESTIONS).collect()
}

/// Whether an index read from `base` may send the IDE to `href`: one read over the
/// network names nothing on this machine.
pub fn reachable_from(base: &str, href: &str) -> bool {
    !super::remote(base) || super::remote(href)
}

/// `href` relative to the index at `base`: a URL, or a local path.
pub fn resolve(base: &str, href: &str) -> String {
    if href.contains("://") || href.starts_with('/') || Path::new(href).is_absolute() {
        return href.to_owned();
    }
    if base.contains("://") {
        return match base.rfind('/') {
            Some(i) => format!("{}/{href}", &base[..i]),
            None => href.to_owned(),
        };
    }
    match Path::new(base).parent() {
        Some(dir) => dir.join(href).to_string_lossy().into_owned(),
        None => href.to_owned(),
    }
}

/// The index at `url`, following `moved`, with downloads made absolute against where it
/// was read from (and those not reachable from there dropped). `read` fetches a URL.
pub fn read_index(url: &str, read: &dyn Fn(&str, usize) -> Result<Vec<u8>, String>) -> Result<Index, String> {
    let mut url = url.to_owned();
    for _ in 0..=MAX_MOVES {
        let bytes = read(&url, MAX_INDEX)?;
        let text = String::from_utf8(bytes).map_err(|_| "the index is not UTF-8".to_owned())?;
        let mut index = Index::parse(&text)?;
        match index.moved.take().filter(|m| !m.trim().is_empty()) {
            Some(next) => {
                let next = resolve(&url, &next);
                if url.starts_with("https://") && !next.starts_with("https://") {
                    return Err(format!("the marketplace moved to {next}, which isn't https"));
                }
                if !reachable_from(&url, &next) {
                    return Err("the marketplace moved to an address that is not on the network".into());
                }
                url = next;
            }
            None => {
                for e in &mut index.plugins {
                    e.download = resolve(&url, &e.download);
                }
                index.plugins.retain(|e| reachable_from(&url, &e.download));
                return Ok(index);
            }
        }
    }
    Err(format!("the marketplace index moved more than {MAX_MOVES} times"))
}

/// The index with the official publisher pinned to the keys this build carries.
pub fn pinned(mut index: Index) -> Index {
    trust::pin_publisher(&mut index, OFFICIAL_PUBLISHER, "OpenIDEA", &trust::built_in_official_keys());
    index
}

pub fn load_cache(dir: &Path) -> Option<CachedIndex> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Source {
        source_url: Option<String>,
    }
    let text = std::fs::read_to_string(dir.join(INDEX_FILE)).ok()?;
    let index = Index::parse(&text).ok()?;
    let source_url = serde_json::from_str::<Source>(&text).ok().and_then(|s| s.source_url);
    Some(CachedIndex { source_url, index: pinned(index) })
}

pub fn save_cache(dir: &Path, cache: &CachedIndex) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_vec(cache).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!("{INDEX_FILE}.tmp"));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, dir.join(INDEX_FILE))
}

/// Seconds since the kept index was written (`None`: there is none).
pub fn cache_age(dir: &Path) -> Option<u64> {
    let m = std::fs::metadata(dir.join(INDEX_FILE)).ok()?.modified().ok()?;
    Some(m.elapsed().map(|d| d.as_secs()).unwrap_or(0))
}

/// The plugins of `index` as the Marketplace tab lists them, with what is installed (id → version).
pub fn market_plugins(index: &Index, installed: &HashMap<String, String>) -> Vec<MarketPlugin> {
    index
        .offered()
        .into_iter()
        .map(|(entry, compatible)| {
            let mut entry = entry.clone();
            entry.icon = entry.icon.and_then(safe_icon);
            entry.suggest = safe_suggestions(std::mem::take(&mut entry.suggest));
            let publisher_name = index.publishers.iter().find(|p| p.id == entry.publisher).map(|p| p.name.clone());
            MarketPlugin { installed: installed.get(&entry.id).cloned(), entry, compatible, publisher_name }
        })
        .collect()
}

/// The entry to download for `id`: the newest version this IDE can load.
pub fn download_entry<'a>(index: &'a Index, id: &str) -> Result<&'a IndexEntry, String> {
    let (entry, compatible) = index
        .offered()
        .into_iter()
        .find(|(e, _)| e.id == id)
        .ok_or_else(|| format!("{id} is not in the marketplace"))?;
    if !compatible {
        return Err(format!("{} {} needs plugin API {}: update Osiris", entry.name, entry.version, entry.engine));
    }
    Ok(entry)
}

/// 1234 → "1.2K".
pub fn format_downloads(n: u64) -> String {
    let f = |v: f64, s: &str| {
        let t = format!("{:.1}", v);
        format!("{}{s}", t.trim_end_matches(".0"))
    };
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => f(n as f64 / 1000.0, "K"),
        _ => f(n as f64 / 1_000_000.0, "M"),
    }
}

/// Marketplace groups while browsing (no query, no category): suggested, featured, all.
pub struct Groups {
    pub suggested: Vec<usize>,
    pub featured: Vec<usize>,
    pub all: Vec<usize>,
}

/// Orders `shown` (indices into `market`): most downloaded first, best match first when
/// searching; suggestions and picks only while browsing.
pub fn group_market(
    market: &[MarketPlugin],
    shown: &[usize],
    query: &str,
    browsing: bool,
    suggested: &HashMap<String, String>,
) -> Groups {
    let q = query.trim().to_lowercase();
    let rank = |m: &MarketPlugin| {
        let n = m.entry.name.to_lowercase();
        if n.starts_with(&q) {
            0
        } else if n.contains(&q) {
            1
        } else {
            2
        }
    };
    let mut all = shown.to_vec();
    all.sort_by(|&a, &b| {
        let (ma, mb) = (&market[a], &market[b]);
        let r = if q.is_empty() { std::cmp::Ordering::Equal } else { rank(ma).cmp(&rank(mb)) };
        r.then(mb.entry.downloads.unwrap_or(0).cmp(&ma.entry.downloads.unwrap_or(0)))
            .then_with(|| ma.entry.name.to_lowercase().cmp(&mb.entry.name.to_lowercase()))
    });
    if !browsing {
        return Groups { suggested: Vec::new(), featured: Vec::new(), all };
    }
    let suggested_ids: Vec<usize> = all
        .iter()
        .copied()
        .filter(|&i| market[i].installed.is_none() && suggested.contains_key(&market[i].entry.id))
        .take(5)
        .collect();
    let featured = all.iter().copied().filter(|&i| market[i].entry.featured).take(6).collect();
    Groups { suggested: suggested_ids, featured, all }
}

/// The letter and tint index of a plugin without an icon (stable per id).
pub fn monogram(id: &str, name: &str) -> (String, usize) {
    let mut h: i32 = 0;
    for c in id.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    let letter = name
        .trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    (letter, (h.unsigned_abs() % 6) as usize)
}

pub const CATEGORIES: &[(&str, &str)] = &[
    ("languages", "Languages"),
    ("themes", "Themes"),
    ("icon-themes", "Icon Themes"),
    ("linters", "Linters & Formatters"),
    ("vcs", "Version Control"),
    ("ai", "AI"),
    ("frameworks", "Frameworks"),
    ("tools", "Tools"),
    ("other", "Other"),
];

/// A plugin's categories this IDE knows; `other` without any.
pub fn categories_of(e: &IndexEntry) -> Vec<&'static str> {
    let known: Vec<&'static str> =
        CATEGORIES.iter().map(|(c, _)| *c).filter(|c| e.categories.iter().any(|x| x == c)).collect();
    if known.is_empty() { vec!["other"] } else { known }
}

pub fn category_label(c: &str) -> &'static str {
    CATEGORIES.iter().find(|(k, _)| *k == c).map(|(_, l)| *l).unwrap_or("Other")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index_json(plugins: &str) -> String {
        format!(
            r#"{{"format":1,"publishers":[{{"id":"acme","name":"Acme Inc","keys":[]}}],"plugins":[{plugins}],"revoked":[{{"id":"acme.bad","versions":[],"reason":"malware"}}]}}"#
        )
    }

    fn entry(id: &str, version: &str, engine: &str, downloads: u64) -> String {
        format!(
            r#"{{"id":"{id}","name":"{id}","version":"{version}","publisher":"acme","download":"p/{id}-{version}.oiplugin","digest":"d","engine":"{engine}","downloads":{downloads},"icon":{{"light":"<svg width=\"16\"><script>x</script></svg>"}}}}"#
        )
    }

    #[test]
    fn index_parsing_and_offers() {
        let text = index_json(
            &[
                entry("acme.a", "1.0.0", "^1.0", 10),
                entry("acme.a", "1.2.0", "^1.0", 10),
                entry("acme.a", "2.0.0", "^9.0", 10),
                entry("acme.future", "1.0.0", "^9.0", 5),
                entry("acme.bad", "1.0.0", "^1.0", 1),
                entry("Bad Id", "1.0.0", "^1.0", 1),
            ]
            .join(","),
        );
        let index = read_index("https://x.dev/market/index.json", &|_, _| Ok(text.clone().into_bytes())).unwrap();
        let installed = HashMap::from([("acme.a".to_owned(), "1.0.0".to_owned())]);
        let market = market_plugins(&index, &installed);
        let ids: Vec<_> =
            market.iter().map(|m| (m.entry.id.as_str(), m.entry.version.as_str(), m.compatible)).collect();
        // The newest loadable version; an incompatible plugin is still listed; revoked and invalid ones are not.
        assert_eq!(ids, [("acme.a", "1.2.0", true), ("acme.future", "1.0.0", false)]);
        assert_eq!(market[0].entry.download, "https://x.dev/market/p/acme.a-1.2.0.oiplugin");
        assert!(market[0].is_update() && !market[1].is_update());
        assert_eq!(market[0].publisher(), "Acme Inc");
        assert!(market[0].entry.icon.is_none(), "an icon with a script is dropped");
        assert!(download_entry(&index, "acme.future").unwrap_err().contains("update Osiris"));
        assert!(read_index("x", &|_, _| Ok(b"{}".to_vec())).is_err(), "no format");
    }

    #[test]
    fn moved_indexes_are_followed_only_over_https() {
        let read = |url: &str, _: usize| -> Result<Vec<u8>, String> {
            Ok(match url {
                "https://a.dev/index.json" => br#"{"format":1,"moved":"https://b.dev/index.json"}"#.to_vec(),
                "https://b.dev/index.json" => index_json(&entry("acme.a", "1.0.0", "^1.0", 1)).into_bytes(),
                "https://c.dev/index.json" => br#"{"format":1,"moved":"http://d.dev/index.json"}"#.to_vec(),
                _ => return Err("404".into()),
            })
        };
        assert_eq!(
            read_index("https://a.dev/index.json", &read).unwrap().plugins[0].download,
            "https://b.dev/p/acme.a-1.0.0.oiplugin"
        );
        assert!(read_index("https://c.dev/index.json", &read).unwrap_err().contains("isn't https"));
    }

    #[test]
    fn versions_compare_semantically() {
        use std::cmp::Ordering::*;
        assert_eq!(compare_versions("1.10.0", "1.9.0"), Greater);
        assert_eq!(compare_versions("1.0.0", "1.0.0"), Equal);
        assert_eq!(compare_versions("1.0.0-beta", "1.0.0"), Less);
        assert_eq!(compare_versions("2", "1.9.9"), Greater);
        let m = |installed: Option<&str>, compatible| {
            MarketPlugin {
            entry: serde_json::from_value(serde_json::json!({"id":"a.b","name":"B","version":"1.2.0","publisher":"a","download":"x","digest":"d"})).unwrap(),
            installed: installed.map(str::to_owned),
            compatible,
            publisher_name: None,
        }
        };
        assert!(m(Some("1.1.9"), true).is_update());
        assert!(!m(Some("1.2.0"), true).is_update());
        assert!(!m(Some("1.3.0"), true).is_update());
        assert!(!m(Some("1.1.0"), false).is_update(), "not offered when it can't load");
        assert!(!m(None, true).is_update());
    }

    #[test]
    fn helpers() {
        assert_eq!(resolve("https://x.dev/market/index.json", "p/a.oiplugin"), "https://x.dev/market/p/a.oiplugin");
        assert!(!reachable_from("https://x.dev/i.json", r"C:\Users\me\.ssh\id"));
        assert!(!reachable_from("https://x.dev/i.json", "file:///etc/passwd"));
        assert_eq!(safe_suggestions(vec!["pom.xml".into(), "../x".into(), "/etc".into(), "a//b".into()]), ["pom.xml"]);
        assert_eq!(format_downloads(999), "999");
        assert_eq!(format_downloads(1234), "1.2K");
        assert_eq!(format_downloads(5000), "5K");
        assert_eq!(format_downloads(2_500_000), "2.5M");
        assert_eq!(monogram("acme.x", "  hello").0, "H");
    }
}
