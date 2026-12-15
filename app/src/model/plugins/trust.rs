//! Who published a package, ported from the original host and `ide-extension`'s
//! `package.rs`: an Ed25519 signature over `openidea-plugin/1\n<id>\n<version>\n<digest>`
//! by a key the marketplace index lists for the publisher owning the id prefix, not
//! revoked; key rotations through endorsements (`openidea-key/1\n<publisher>\n<key>`).
//!
//! `ide-extension` signs and checks with Osiris' renamed messages (`osiris-plugin/1`),
//! which no marketplace package carries, so the checks are repeated here with the
//! marketplace's message (and Osiris' own, for packages its tooling signed). Everything
//! else is the original logic: the digest must equal the index entry's, the signature
//! must verify, the key must be the publisher's and not revoked, the publisher must own
//! the id's prefix; revocations disable installed plugins.

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use ide_extension::MANIFEST_FILE;
use ide_extension::package::{Index, IndexEntry, PackageSignature, SIGNATURE_FILE};
use std::path::{Path, PathBuf};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
/// The signed-message prefixes accepted: the marketplace's, then Osiris' own.
const PREFIXES: &[&str] = &["openidea", "osiris"];

/// Top-level files a package carries besides those its declarations reference (not in
/// the digest unless a declaration references them).
pub const LICENSE_FILES: &[&str] =
    &["LICENSE", "LICENSE.md", "LICENSE.txt", "NOTICE", "NOTICE.md", "NOTICE.txt", "COPYING", "README.md"];
/// Written into an installed package: the package hash the grant ledger compares.
pub const HASH_FILE: &str = ".package-hash";

fn verify_ed25519(key: &str, message: &[u8], signature: &str) -> Result<bool, String> {
    let key: [u8; 32] = B64
        .decode(key)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| "signature: malformed public key".to_owned())?;
    let key = VerifyingKey::from_bytes(&key).map_err(|_| "signature: invalid public key".to_owned())?;
    let sig: [u8; 64] =
        B64.decode(signature).ok().and_then(|b| b.try_into().ok()).ok_or_else(|| "signature: malformed".to_owned())?;
    Ok(key.verify_strict(message, &Signature::from_bytes(&sig)).is_ok())
}

/// Whether the signature is valid for `id`, `version` and `digest`.
pub fn check(sig: &PackageSignature, id: &str, version: &str, digest: &str) -> Result<(), String> {
    for p in PREFIXES {
        let message = format!("{p}-plugin/1\n{id}\n{version}\n{digest}");
        if verify_ed25519(&sig.key, message.as_bytes(), &sig.signature)? {
            return Ok(());
        }
    }
    Err("the signature does not match the package (it was changed after signing)".to_owned())
}

/// The trusted publisher of a signed package (`Index::verify`).
pub fn verify(index: &Index, sig: &PackageSignature, id: &str, version: &str, digest: &str) -> Result<String, String> {
    let publisher = index
        .publishers
        .iter()
        .find(|p| p.id == sig.publisher)
        .ok_or_else(|| format!("unknown publisher {:?}", sig.publisher))?;
    let key = publisher
        .keys
        .iter()
        .find(|k| k.key == sig.key)
        .ok_or_else(|| format!("the key is not one of {}'s", publisher.name))?;
    if key.revoked {
        return Err(format!("{}'s signing key was revoked", publisher.name));
    }
    if !id.starts_with(&format!("{}.", publisher.id)) {
        return Err(format!("{} may only publish plugins named {}.*", publisher.name, publisher.id));
    }
    check(sig, id, version, digest)?;
    Ok(publisher.id.clone())
}

fn endorsed(endorser: &str, publisher: &str, key: &str, signature: &str) -> bool {
    PREFIXES
        .iter()
        .any(|p| verify_ed25519(endorser, format!("{p}-key/1\n{publisher}\n{key}").as_bytes(), signature) == Ok(true))
}

/// Whether `to` is `from`, or a key of `publisher` that `from` endorsed (`Index::succeeds`).
pub fn succeeds(index: &Index, publisher: &str, from: &str, to: &str) -> bool {
    let keys = index.publishers.iter().find(|p| p.id == publisher).map_or(&[][..], |p| &p.keys[..]);
    let mut key = to;
    for _ in 0..=keys.len() {
        if key == from {
            return true;
        }
        let Some(e) = keys.iter().find(|k| k.key == key).and_then(|k| k.endorsement.as_ref()) else {
            return false;
        };
        let endorser_valid = keys.iter().any(|k| k.key == e.key && !k.revoked);
        if !endorser_valid || !endorsed(&e.key, publisher, key, &e.signature) {
            return false;
        }
        key = &e.key;
    }
    false
}

/// Whether a package signed `new` may replace one signed `installed` without asking
/// (`package::signer_continues`).
pub fn signer_continues(
    index: Option<&Index>,
    installed: Option<&PackageSignature>,
    new: Option<&PackageSignature>,
) -> bool {
    match (installed, new) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(old), Some(new)) => {
            old.publisher == new.publisher
                && (old.key == new.key || index.is_some_and(|i| succeeds(i, &new.publisher, &old.key, &new.key)))
        }
    }
}

/// The official publisher's keys this build pins (`OSIRIS_OFFICIAL_PLUGIN_KEYS`, base64,
/// comma-separated); development builds have none and the index decides.
pub fn built_in_official_keys() -> Vec<String> {
    let keys = option_env!("OSIRIS_OFFICIAL_PLUGIN_KEYS").unwrap_or_default();
    keys.split(',').map(str::trim).filter(|k| !k.is_empty()).map(str::to_owned).collect()
}

/// `Index::pin_publisher` with the marketplace's endorsement message.
pub fn pin_publisher(index: &mut Index, publisher: &str, name: &str, roots: &[String]) {
    use ide_extension::package::{KeyEntry, Publisher};
    if roots.is_empty() {
        return;
    }
    let i = match index.publishers.iter().position(|p| p.id == publisher) {
        Some(i) => i,
        None => {
            index.publishers.push(Publisher { id: publisher.into(), name: name.into(), keys: Vec::new() });
            index.publishers.len() - 1
        }
    };
    for root in roots {
        if !index.publishers[i].keys.iter().any(|k| &k.key == root) {
            index.publishers[i].keys.push(KeyEntry::new(root.clone()));
        }
    }
    let keys = index.publishers[i].keys.clone();
    let trusted = keys
        .into_iter()
        .filter(|k| roots.iter().any(|r| succeeds(index, publisher, r, &k.key)))
        .map(|k| if roots.contains(&k.key) { KeyEntry { endorsement: None, ..k } } else { k })
        .collect();
    index.publishers[i].keys = trusted;
}

pub fn read_signature(dir: &Path) -> Option<PackageSignature> {
    let text = std::fs::read_to_string(dir.join(SIGNATURE_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Every file under `dir`, relative, sorted.
fn walk(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for e in std::fs::read_dir(dir.join(&rel))? {
            let e = e?;
            let ty = e.file_type()?;
            let path = rel.join(e.file_name());
            if ty.is_dir() {
                stack.push(path);
            } else if ty.is_file() {
                out.push(path);
            } else {
                return Err(std::io::Error::other(format!("{}: links are not allowed in packages", path.display())));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The digests the package in `dir` may have been signed over, with their files.
///
/// The digest covers the manifest, the component and the files its declarations
/// reference, but not the licence/readme files the packer adds beside them. Which
/// declarations reference which files is the full IDE's extension registry's call, so
/// instead of guessing, every other file counts, and each subset of the licence files
/// present is tried too (one of them may be a referenced `description-file`). A match
/// still has to equal the signed (or listed) digest, so nothing outside it can change.
pub fn digest_candidates(dir: &Path) -> std::io::Result<Vec<(String, Vec<PathBuf>)>> {
    let all = walk(dir)?;
    let skip = |p: &PathBuf| {
        let s = p.to_string_lossy();
        s == SIGNATURE_FILE || s == MANIFEST_FILE || s == HASH_FILE
    };
    let (licences, base): (Vec<PathBuf>, Vec<PathBuf>) =
        all.into_iter().filter(|p| !skip(p)).partition(|p| LICENSE_FILES.iter().any(|l| Path::new(l) == p));
    let mut out = Vec::new();
    for mask in 0u32..(1 << licences.len().min(8)) {
        let mut files = base.clone();
        files.extend(licences.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, p)| p.clone()));
        out.push((ide_extension::package::package_digest(dir, &files)?, files));
    }
    Ok(out)
}

/// The publisher whose valid, trusted signature the package in `dir` carries (`verified_publisher`).
pub fn verified_publisher(dir: &Path, index: &Index) -> Option<String> {
    let sig = read_signature(dir)?;
    let manifest = super::compat::load_manifest(dir).ok()?;
    digest_candidates(dir)
        .ok()?
        .into_iter()
        .find_map(|(digest, _)| verify(index, &sig, &manifest.id, &manifest.version, &digest).ok())
}

/// A signature that is present but doesn't verify (tampered, foreign prefix, revoked or
/// unknown key): installing is refused (`signature_problem`).
pub fn signature_problem(dir: &Path, index: Option<&Index>) -> Option<String> {
    let sig = read_signature(dir)?;
    let manifest = super::compat::load_manifest(dir).ok()?;
    let candidates = digest_candidates(dir).ok()?;
    let Some((digest, _)) = candidates.iter().find(|(d, _)| check(&sig, &manifest.id, &manifest.version, d).is_ok())
    else {
        return Some("the signature does not match the package (it was changed after signing)".into());
    };
    verify(index?, &sig, &manifest.id, &manifest.version, digest).err()
}

/// Whether the unpacked package in `dir` is the one `entry` names: same id, version and
/// digest, and signed by a publisher the index trusts (`verify_market_package`). Returns
/// the publisher and the files the digest covers.
pub fn verify_market_package(dir: &Path, entry: &IndexEntry, index: &Index) -> Result<(String, Vec<PathBuf>), String> {
    let manifest = super::compat::load_manifest(dir)?;
    let candidates = digest_candidates(dir).map_err(|e| e.to_string())?;
    let matched = candidates.into_iter().find(|(d, _)| d == &entry.digest);
    let Some((digest, files)) = matched
        .filter(|_| (manifest.id.as_str(), manifest.version.as_str()) == (entry.id.as_str(), entry.version.as_str()))
    else {
        return Err("the download does not match the marketplace's entry".into());
    };
    let sig = read_signature(dir).ok_or("the marketplace package is not signed by a trusted publisher")?;
    let publisher = verify(index, &sig, &manifest.id, &manifest.version, &digest)
        .map_err(|e| format!("the marketplace package is not signed by a trusted publisher ({e})"))?;
    Ok((publisher, files))
}

/// Why an installed plugin must not run: the index revokes its version, or its
/// publisher's signing key (`revoked_reason`).
pub fn revoked_reason(index: &Index, id: &str, version: &str, dir: &Path) -> Option<String> {
    if let Some(r) = index.revocation(id, version) {
        return Some(r.reason.clone());
    }
    let sig = read_signature(dir)?;
    index.key_revoked(&sig.key).then(|| "its publisher's signing key was revoked".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ide_extension::package::{KeyEntry, Publisher, PublisherKey, Revocation};

    fn signed_by(key: &PublisherKey, publisher: &str, id: &str, version: &str, digest: &str) -> PackageSignature {
        // The marketplace's message (what `openidea-plugin pack` signs).
        use ed25519_dalek::{Signer, SigningKey};
        let seed: [u8; 32] = B64.decode(key.seed_base64()).unwrap().try_into().unwrap();
        let sk = SigningKey::from_bytes(&seed);
        let sig = sk.sign(format!("openidea-plugin/1\n{id}\n{version}\n{digest}").as_bytes());
        PackageSignature {
            publisher: publisher.into(),
            key: key.public_base64(),
            signature: B64.encode(sig.to_bytes()),
        }
    }

    fn index_with(publisher: &str, key: &PublisherKey) -> Index {
        Index {
            format: 1,
            publishers: vec![Publisher {
                id: publisher.into(),
                name: "Acme".into(),
                keys: vec![KeyEntry::new(key.public_base64())],
            }],
            ..Index::default()
        }
    }

    #[test]
    fn signatures_verify_against_the_index() {
        let key = PublisherKey::from_seed([7; 32]);
        let index = index_with("acme", &key);
        let sig = signed_by(&key, "acme", "acme.tools", "1.0.0", "d1");
        assert_eq!(verify(&index, &sig, "acme.tools", "1.0.0", "d1").unwrap(), "acme");
        // Another digest, version or id: the signature does not cover it.
        assert!(verify(&index, &sig, "acme.tools", "1.0.0", "d2").is_err());
        assert!(verify(&index, &sig, "acme.tools", "1.0.1", "d1").is_err());
        // The publisher owns only its prefix.
        let other = signed_by(&key, "acme", "evil.tools", "1.0.0", "d1");
        assert!(verify(&index, &other, "evil.tools", "1.0.0", "d1").unwrap_err().contains("may only publish"));
        // An unknown key, and a revoked one.
        let stranger = PublisherKey::from_seed([9; 32]);
        assert!(
            verify(&index, &signed_by(&stranger, "acme", "acme.tools", "1.0.0", "d1"), "acme.tools", "1.0.0", "d1")
                .is_err()
        );
        let mut revoked = index.clone();
        revoked.publishers[0].keys[0].revoked = true;
        assert!(verify(&revoked, &sig, "acme.tools", "1.0.0", "d1").unwrap_err().contains("revoked"));
        // Osiris' own message (ide-extension's signer) is accepted too.
        let own = key.sign("acme", "acme.tools", "1.0.0", "d1");
        assert!(verify(&index, &own, "acme.tools", "1.0.0", "d1").is_ok());
    }

    #[test]
    fn endorsed_rotations_continue_silently() {
        let old = PublisherKey::from_seed([1; 32]);
        let new = PublisherKey::from_seed([2; 32]);
        let mut index = index_with("acme", &old);
        index.publishers[0].keys.push(KeyEntry {
            endorsement: Some(old.endorse("acme", &new.public_base64())),
            ..KeyEntry::new(new.public_base64())
        });
        let a = signed_by(&old, "acme", "acme.x", "1.0.0", "d");
        let b = signed_by(&new, "acme", "acme.x", "1.1.0", "d");
        assert!(signer_continues(Some(&index), Some(&a), Some(&b)), "ide-extension's endorsement message");
        let stranger = signed_by(&PublisherKey::from_seed([3; 32]), "acme", "acme.x", "1.1.0", "d");
        assert!(!signer_continues(Some(&index), Some(&a), Some(&stranger)));
        assert!(!signer_continues(Some(&index), Some(&a), None));
        assert!(signer_continues(None, None, Some(&stranger)));
    }

    #[test]
    fn digests_match_packages_and_revocations_apply() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join("web")).unwrap();
        std::fs::write(
            src.join(MANIFEST_FILE),
            "id = \"acme.tools\"\nname = \"Tools\"\nversion = \"1.0.0\"\nengines.openidea = \"^1.0\"\n",
        )
        .unwrap();
        std::fs::write(src.join("web/a.js"), "x").unwrap();
        std::fs::write(src.join("LICENSE"), "MIT").unwrap();
        let files = vec![PathBuf::from("web/a.js")];
        let digest = ide_extension::package::package_digest(&src, &files).unwrap();
        let key = PublisherKey::from_seed([5; 32]);
        let sig = signed_by(&key, "acme", "acme.tools", "1.0.0", &digest);
        std::fs::write(src.join(SIGNATURE_FILE), serde_json::to_string(&sig).unwrap()).unwrap();
        let mut index = index_with("acme", &key);
        let entry: IndexEntry = serde_json::from_value(serde_json::json!({
            "id": "acme.tools", "name": "Tools", "version": "1.0.0", "publisher": "acme",
            "download": "a.oiplugin", "digest": digest, "engine": "^1.0"
        }))
        .unwrap();
        let (publisher, covered) = verify_market_package(&src, &entry, &index).unwrap();
        assert_eq!((publisher.as_str(), covered), ("acme", files.clone()), "the licence is not in the digest");
        assert_eq!(verified_publisher(&src, &index).as_deref(), Some("acme"));
        assert_eq!(signature_problem(&src, Some(&index)), None);
        // Tampering with a covered file breaks both the digest and the signature.
        std::fs::write(src.join("web/a.js"), "y").unwrap();
        assert!(verify_market_package(&src, &entry, &index).is_err());
        assert!(signature_problem(&src, Some(&index)).is_some());
        assert_eq!(verified_publisher(&src, &index), None);
        std::fs::write(src.join("web/a.js"), "x").unwrap();
        // An extra file is not part of what was signed.
        std::fs::write(src.join("evil.js"), "z").unwrap();
        assert!(verify_market_package(&src, &entry, &index).is_err());
        std::fs::remove_file(src.join("evil.js")).unwrap();
        // Revocations.
        assert_eq!(revoked_reason(&index, "acme.tools", "1.0.0", &src), None);
        index.revoked.push(Revocation {
            id: "acme.tools".into(),
            versions: vec!["1.0.0".into()],
            reason: "malware".into(),
        });
        assert_eq!(revoked_reason(&index, "acme.tools", "1.0.0", &src).as_deref(), Some("malware"));
        index.revoked.clear();
        index.publishers[0].keys[0].revoked = true;
        assert!(revoked_reason(&index, "acme.tools", "1.0.0", &src).unwrap().contains("revoked"));
    }
}
