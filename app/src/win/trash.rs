//! Delete to the Recycle Bin (the Trash on macOS) and put back what was just deleted.

use std::io;
use std::path::{Path, PathBuf};

/// A deleted item: where it was and, when known, where its data went.
#[derive(Clone, Debug)]
pub struct Trashed {
    pub path: PathBuf,
    at: Option<PathBuf>,
}

/// Tests never touch the user's Recycle Bin: deleted files go to a temporary folder.
#[cfg(any(test, not(windows)))]
fn move_away(p: &Path, dir: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let to = (0..).map(|i| dir.join(if i == 0 { name.clone() } else { format!("{name} {i}") })).find(|t| t.symlink_metadata().is_err()).unwrap();
    std::fs::rename(p, &to)?;
    Ok(to)
}

/// Whether files on this drive go to a Recycle Bin (network folders and USB sticks have none).
pub fn available(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(c)) = p.components().next() else { return false };
        let (Prefix::Disk(d) | Prefix::VerbatimDisk(d)) = c.kind() else { return false };
        const DRIVE_FIXED: u32 = 3;
        let root = windows::core::HSTRING::from(format!("{}:\\", d as char));
        unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(&root) == DRIVE_FIXED }
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        true
    }
}

pub fn delete(p: &Path) -> io::Result<Trashed> {
    #[cfg(test)]
    return move_away(p, &std::env::temp_dir().join("osiris-test-trash").join(uuid::Uuid::new_v4().to_string())).map(|at| Trashed { path: p.into(), at: Some(at) });
    #[cfg(all(not(test), not(windows)))]
    return move_away(p, &PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".Trash")).map(|at| Trashed { path: p.into(), at: Some(at) });
    #[cfg(all(not(test), windows))]
    return recycle(p);
}

/// To the Recycle Bin, or for good on a drive that has none.
pub fn remove(p: &Path) -> io::Result<Option<Trashed>> {
    if available(p) { delete(p).map(Some) } else { erase(p).map(|_| None) }
}

/// Deletes for good, where there is no Recycle Bin.
pub fn erase(p: &Path) -> io::Result<()> {
    if p.symlink_metadata()?.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }
}

#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
fn recycle(p: &Path) -> io::Result<Trashed> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW};
    // The shell takes no verbatim paths; the list ends with an empty name.
    let shown = p.to_string_lossy();
    let plain = std::ffi::OsString::from(shown.strip_prefix(r"\\?\").unwrap_or(&shown).replace('/', "\\"));
    let from: Vec<u16> = plain.encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted.as_bool() || p.symlink_metadata().is_ok() {
        return Err(match code {
            0x20 | 0x21 => io::Error::other("The file is open in another program"),
            5 | 0x78 => io::Error::other("Access is denied"),
            0 => io::Error::other("The file was not deleted"),
            c => io::Error::other(format!("The Recycle Bin refused it (error {c:#x})")),
        });
    }
    Ok(Trashed { path: PathBuf::from(plain), at: None })
}

/// The original path in a `$I…` record of the Recycle Bin, with the time of deletion.
#[cfg(windows)]
fn record(b: &[u8]) -> Option<(u64, String)> {
    let u64_at = |i: usize| Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?));
    let name = match u64_at(0)? {
        1 => b.get(24..)?,
        2 => b.get(28..)?,
        _ => return None,
    };
    let wide: Vec<u16> = name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some((u64_at(16)?, String::from_utf16_lossy(&wide)))
}

/// The newest entry for `path` in its drive's Recycle Bin: (data, record).
#[cfg(windows)]
fn find(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let drive: String = path.to_string_lossy().chars().take(2).collect();
    let want = path.to_string_lossy().to_lowercase();
    let mut best: Option<(u64, PathBuf, PathBuf)> = None;
    // One folder per user; only the user's own can be read.
    for user in std::fs::read_dir(format!("{drive}\\$Recycle.Bin")).ok()?.flatten() {
        let Ok(rd) = std::fs::read_dir(user.path()) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else { continue };
            let Some((at, original)) = std::fs::read(e.path()).ok().as_deref().and_then(record) else { continue };
            let data = user.path().join(format!("$R{rest}"));
            if original.to_lowercase() == want && best.as_ref().is_none_or(|b| b.0 < at) && data.symlink_metadata().is_ok() {
                best = Some((at, data, e.path()));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

/// Puts a deleted item back where it was. Never replaces what is there now.
pub fn restore(t: &Trashed) -> io::Result<()> {
    if t.path.symlink_metadata().is_ok() {
        return Err(io::Error::other("Something with this name exists again"));
    }
    if let Some(d) = t.path.parent() { std::fs::create_dir_all(d)? }
    if let Some(at) = &t.at { return std::fs::rename(at, &t.path) }
    #[cfg(windows)]
    {
        let (data, info) = find(&t.path).ok_or_else(|| io::Error::other("Not in the Recycle Bin any more"))?;
        std::fs::rename(data, &t.path)?;
        let _ = std::fs::remove_file(info);
        Ok(())
    }
    #[cfg(not(windows))]
    Err(io::Error::other("Not in the Trash any more"))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn recycle_bin_records() {
        let mut b = 2u64.to_le_bytes().to_vec();
        b.extend(5u64.to_le_bytes());
        b.extend(77u64.to_le_bytes());
        b.extend(7u32.to_le_bytes());
        for c in "C:\\é.p\0".encode_utf16() { b.extend(c.to_le_bytes()) }
        assert_eq!(record(&b), Some((77, "C:\\é.p".into())));
        assert_eq!(record(b"short"), None);
    }

    /// Uses the real Recycle Bin and takes everything out again.
    #[test]
    #[ignore = "touches the Recycle Bin"]
    fn recycle_and_restore() {
        let d = tempfile::tempdir().unwrap();
        // The bin records long names, not 8.3 aliases.
        let root = PathBuf::from(d.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
        let (file, dir) = (root.join("tệp tin.txt"), root.join("thư mục"));
        std::fs::write(&file, "nội dung").unwrap();
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        assert!(available(&file));
        for p in [&file, &dir] {
            let t = recycle(p).unwrap();
            assert!(!p.exists());
            restore(&t).unwrap();
            assert!(restore(&t).is_err(), "never replaces");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "nội dung");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a");
    }
}
