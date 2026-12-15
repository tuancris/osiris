//! Running marketplace plugins built for OpenIDEA.
//!
//! Osiris' plugin crates are OpenIDEA's with the names changed: manifests say
//! `engines.osiris` and components link against `osiris:plugin/*@1.x`. The
//! marketplace's packages say `engines.openidea` and import
//! `openidea:plugin/*@1.x`. Both are translated here, in memory, when a
//! package is read; the files on disk stay byte for byte what was signed, so
//! their digest can be checked again at any time.

use ide_extension::{MANIFEST_FILE, Manifest};
use std::path::Path;

const FROM: &[u8] = b"openidea:plugin/";
const TO: &[u8] = b"osiris:plugin/";

/// `plugin.toml` text with OpenIDEA's names replaced by Osiris' (`engines.openidea`,
/// the 0.1 `openidea-api`), parsed and validated.
pub fn parse_manifest(src: &str) -> Result<Manifest, String> {
    let mut table: toml::Table = toml::from_str(src).map_err(|e| e.to_string())?;
    if let Some(toml::Value::Table(engines)) = table.get_mut("engines")
        && let Some(v) = engines.remove("openidea")
    {
        engines.entry("osiris").or_insert(v);
    }
    if let Some(v) = table.remove("openidea-api") {
        table.entry("osiris-api").or_insert(v);
    }
    let text = toml::to_string(&table).map_err(|e| e.to_string())?;
    Manifest::parse(&text)
}

/// The manifest of the package in `dir`.
pub fn load_manifest(dir: &Path) -> Result<Manifest, String> {
    let path = dir.join(MANIFEST_FILE);
    let src = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_manifest(&src).map_err(|e| format!("{}: {e}", path.display()))
}

fn read_leb(b: &[u8], at: &mut usize) -> Option<u32> {
    let mut v: u64 = 0;
    for shift in (0..35).step_by(7) {
        let byte = *b.get(*at)?;
        *at += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return u32::try_from(v).ok();
        }
    }
    None
}

fn write_leb(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Renames the plugin API package in a section of top-level imports or exports:
/// each name `<len><from>iface@version` (a one-byte length after the name's
/// discriminant byte) becomes `<len'><to>iface@version`.
fn rename_names(section: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(section.len());
    let mut i = 0;
    while i < section.len() {
        let at_name = i >= 2
            && section[i..].starts_with(from)
            && matches!(section[i - 2], 0x00 | 0x01)
            && (section[i - 1] as usize) < 0x80
            && {
                let len = section[i - 1] as usize;
                len > from.len()
                    && i + len <= section.len()
                    && section[i + from.len()..i + len]
                        .iter()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'@' | b'+'))
                    && section[i + from.len()..i + len].contains(&b'@')
            };
        if at_name {
            let len = section[i - 1] as usize;
            let new_len = len - from.len() + to.len();
            if new_len < 0x80 {
                out.pop();
                out.push(new_len as u8);
                out.extend_from_slice(to);
                out.extend_from_slice(&section[i + from.len()..i + len]);
                i += len;
                continue;
            }
        }
        out.push(section[i]);
        i += 1;
    }
    out
}

/// The component with its plugin API imports and exports renamed from `from` to `to`
/// (`openidea:plugin/` → `osiris:plugin/`). Only top-level import (10) and export (11)
/// sections are touched: names inside the component are its own wiring. Anything else
/// is copied as it is; wasmtime validates the result.
pub fn rename_component(bytes: &[u8], from: &[u8], to: &[u8]) -> Result<Vec<u8>, String> {
    // `\0asm`, then version 0x0d and layer 1 for a component.
    if bytes.len() < 8 || &bytes[..4] != b"\0asm" {
        return Err("not a WebAssembly file".into());
    }
    if bytes[6..8] != [1, 0] {
        return Err("not a WebAssembly component".into());
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&bytes[..8]);
    let mut at = 8;
    while at < bytes.len() {
        let id = bytes[at];
        at += 1;
        let size = read_leb(bytes, &mut at).ok_or("truncated section")? as usize;
        let body = bytes.get(at..at + size).ok_or("truncated section")?;
        at += size;
        out.push(id);
        if matches!(id, 10 | 11) {
            let renamed = rename_names(body, from, to);
            write_leb(&mut out, renamed.len() as u32);
            out.extend_from_slice(&renamed);
        } else {
            write_leb(&mut out, size as u32);
            out.extend_from_slice(body);
        }
    }
    Ok(out)
}

/// A marketplace component as Osiris' runtime links it.
pub fn osiris_component(bytes: &[u8]) -> Result<Vec<u8>, String> {
    rename_component(bytes, FROM, TO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openidea_manifests_parse() {
        let m = parse_manifest(
            "id = \"acme.x\"\nname = \"X\"\nversion = \"1.2.3\"\nengines.openidea = \"^1.2\"\n\
             [[contributes.commands]]\nid = \"go\"\ntitle = \"Go\"\n",
        )
        .unwrap();
        assert_eq!((m.id.as_str(), m.version.as_str(), m.engine.as_str()), ("acme.x", "1.2.3", "^1.2"));
        assert_eq!(m.declarations("commands").len(), 1);
        // Osiris' own spelling still works.
        assert!(parse_manifest("id = \"a.b\"\nname = \"B\"\nversion = \"1.0.0\"\nengines.osiris = \"^1.0\"\n").is_ok());
        assert!(parse_manifest("id = \"a.b\"\nname = \"B\"\nversion = \"1.0.0\"\n").is_err());
    }

    #[test]
    fn component_names_round_trip() {
        let fixture =
            concat!(env!("CARGO_MANIFEST_DIR"), "/../crates/ide-plugin/tests/fixtures/clipboard/dist/plugin.wasm");
        let osiris = std::fs::read(fixture).unwrap();
        let count = |b: &[u8], s: &[u8]| b.windows(s.len()).filter(|w| *w == s).count();
        let openidea = rename_component(&osiris, TO, FROM).unwrap();
        assert!(count(&openidea, FROM) > 0, "top-level names were renamed");
        assert_ne!(openidea.len(), osiris.len());
        assert_eq!(osiris_component(&openidea).unwrap(), osiris);
        assert!(osiris_component(b"\0asm\x01\0\0\0").is_err(), "a core module is not a component");
    }
}
