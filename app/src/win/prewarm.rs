//! Keeps the first click fast after Windows Defender updates its definitions.
//!
//! Defender caches "this file is clean" per binary, but drops that cache whenever new
//! definitions arrive (every ~2 hours). The next launch of the 80 MB `osiris.exe` is then
//! held for seconds while it is re-scanned, which looked like "Osiris starts slowly once in a
//! while, then fast if reopened right away". A per-user scheduled task, triggered by the
//! definition-update event (Defender log, event 2000) and at logon, runs the hidden
//! `osiris --prewarm`, so the re-scan happens in the background instead of on the user's click.
//! No admin rights: the task runs as the user, with a user-scoped logon trigger.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const TASK: &str = "Osiris Prewarm";
const NO_WINDOW: u32 = 0x0800_0000;
/// Bump when the task definition changes so installed copies re-register it.
const REVISION: u32 = 1;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn task_xml(exe: &Path, user: &str) -> String {
    let exe = xml_escape(&exe.to_string_lossy());
    let user = xml_escape(user);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Lets Windows Defender re-scan Osiris right after a definition update, so the next launch is instant.</Description></RegistrationInfo>
  <Triggers>
    <EventTrigger>
      <Enabled>true</Enabled>
      <Delay>PT30S</Delay>
      <Subscription>&lt;QueryList&gt;&lt;Query Id="0" Path="Microsoft-Windows-Windows Defender/Operational"&gt;&lt;Select Path="Microsoft-Windows-Windows Defender/Operational"&gt;*[System[(EventID=2000)]]&lt;/Select&gt;&lt;/Query&gt;&lt;/QueryList&gt;</Subscription>
    </EventTrigger>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT1M</Delay></LogonTrigger>
  </Triggers>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>true</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT2M</ExecutionTimeLimit>
    <Priority>8</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{exe}"</Command><Arguments>--prewarm</Arguments></Exec></Actions>
</Task>
"#
    )
}

/// Only the installed copy registers the task; dev and test builds never do.
fn installed_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("Osiris");
    let norm = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    (norm(exe.parent()?) == norm(&local)).then_some(exe)
}

fn user() -> Option<String> {
    let name = std::env::var("USERNAME").ok()?;
    Some(match std::env::var("USERDOMAIN") {
        Ok(d) if !d.is_empty() => format!("{d}\\{name}"),
        _ => name,
    })
}

/// Creates or replaces the task. `Err` carries schtasks' message.
pub fn register(exe: &Path) -> Result<(), String> {
    let user = user().ok_or("no user name")?;
    let xml = task_xml(exe, &user);
    let file = std::env::temp_dir().join(format!("osiris-prewarm-{}.xml", std::process::id()));
    // schtasks only accepts the UTF-16 the declaration promises.
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let out = Command::new("schtasks").args(["/Create", "/TN", TASK, "/XML"]).arg(&file).arg("/F").creation_flags(NO_WINDOW).output();
    let _ = std::fs::remove_file(&file);
    let out = out.map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Called once the window is up: registers the task off the UI thread when the installed
/// copy hasn't done so for this path and revision yet.
pub fn ensure() {
    let Some(exe) = installed_exe() else { return };
    let marker = format!("{REVISION}|{}", exe.display());
    if crate::state::get("prewarm.task").as_deref() == Some(marker.as_str()) {
        return;
    }
    std::thread::spawn(move || {
        if register(&exe).is_ok() {
            crate::state::set("prewarm.task", &marker);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_xml_escapes_and_targets_the_exe() {
        let x = task_xml(Path::new(r"C:\Users\A&B\Programs\Osiris\osiris.exe"), r"PC\a&b");
        assert!(x.contains(r#"<Command>"C:\Users\A&amp;B\Programs\Osiris\osiris.exe"</Command>"#));
        assert!(x.contains(r"<UserId>PC\a&amp;b</UserId>"));
        assert!(x.contains("EventID=2000"));
        assert!(x.contains("<Arguments>--prewarm</Arguments>"));
    }

    #[test]
    fn test_builds_never_register() {
        assert!(installed_exe().is_none());
    }
}
