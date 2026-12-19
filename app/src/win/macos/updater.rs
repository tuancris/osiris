//! Stage the verified disk image off the UI thread. Keep the old bundle until open succeeds.
use super::{Asset, fetch_into};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
};

const SCRIPT: &str = include_str!("../../../../packaging/macos/update.sh");
static STAGE: parking_lot::Mutex<Option<tempfile::TempDir>> = parking_lot::const_mutex(None);

fn bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe.ancestors().nth(3).ok_or("No application bundle")?;
    if app.file_name() != Some("Osiris.app".as_ref()) || !exe.ends_with("Contents/MacOS/osiris") {
        return Err("Run Osiris.app from Applications to install updates".into());
    }
    Ok(app.to_owned())
}

pub(super) fn download(
    asset: &Asset,
    version: &str,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> Result<PathBuf, String> {
    let expected = asset.sha256.as_ref().ok_or("Missing GitHub SHA-256 digest")?;
    let app = bundle()?;
    let stage = tempfile::Builder::new()
        .prefix(".osiris-update-")
        .tempdir_in(app.parent().unwrap())
        .map_err(|e| format!("Cannot stage update beside Osiris.app ({e}). Install the DMG manually."))?;
    let mut image = tempfile::Builder::new().suffix(".dmg").tempfile().map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut size = 0;
    let status = fetch_into(&asset.url, "application/octet-stream", &mut |chunk, total| {
        size += chunk.len() as u64;
        if !progress(size, total) {
            return Err("cancelled".into());
        }
        image.write_all(chunk).map_err(|e| e.to_string())?;
        digest.update(chunk);
        Ok(())
    })?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    if asset.size != 0 && size != asset.size {
        return Err("Incomplete disk image".into());
    }
    if format!("{:x}", digest.finalize()) != *expected {
        return Err("Disk image SHA-256 mismatch".into());
    }
    let mut trailer = [0; 4];
    image.seek(SeekFrom::End(-512)).and_then(|_| image.read_exact(&mut trailer)).map_err(|e| e.to_string())?;
    if trailer != *b"koly" {
        return Err("Invalid disk image".into());
    }
    prepare(&app, image.path(), version, stage.path())?;
    if !progress(size, Some(size)) {
        return Err("cancelled".into());
    }
    let path = stage.path().to_owned();
    *STAGE.lock() = Some(stage);
    Ok(path)
}

fn prepare(app: &Path, image: &Path, version: &str, stage: &Path) -> Result<(), String> {
    let output = Command::new("/bin/sh")
        .args(["-c", SCRIPT, "osiris", "prepare"])
        .arg(app)
        .arg(image)
        .arg(version)
        .arg(stage)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!("Cannot validate Osiris {version}. {}", String::from_utf8_lossy(&output.stderr)));
    }
    Ok(())
}

pub(super) fn replace(path: &Path) -> Result<(), String> {
    let mut slot = STAGE.lock();
    let stage = slot.as_ref().filter(|s| s.path() == path).ok_or("Update expired")?;
    Command::new("/bin/sh")
        .args(["-c", SCRIPT, "osiris", "replace"])
        .arg(bundle()?)
        .arg(stage.path())
        .arg(std::process::id().to_string())
        .spawn()
        .map_err(|e| e.to_string())?;
    let _ = slot.take().unwrap().keep();
    Ok(())
}

pub(super) fn discard() {
    STAGE.lock().take();
}
