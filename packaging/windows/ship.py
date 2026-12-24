"""Finishes a Windows release after its build: installer, install on this laptop, GitHub, prune.

    pythonw packaging/windows/ship.py X.Y.Z --since A.B.C      (log: target/ship.log)

Builds first (a no-op when up to date). Start it through Win32_Process.Create so that it
outlives the chat session that started it.
"""
import hashlib, os, shutil, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
version, extra = sys.argv[1], sys.argv[2:]
FLAGS = 0x08000000 | 0x00000040
BUILD = "cargo build --release -p osiris -p osiris-grammars --features osiris/split-grammars".split()
log = open(ROOT / "target/ship.log", "w", encoding="utf-8", buffering=1)


def run(*cmd):
    print(time.strftime("%H:%M:%S"), *cmd, file=log)
    rc = subprocess.call(cmd, cwd=ROOT, stdout=log, stderr=log, stdin=subprocess.DEVNULL, creationflags=FLAGS)
    if rc:
        print("SHIP FAILED", rc, file=log)
        sys.exit(rc)


def sha(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


try:
    run(*BUILD)
    run(r"C:\Program Files\Git\bin\bash.exe", "packaging/windows/installer.sh", version)
    home = Path(os.environ["LOCALAPPDATA"]) / "Programs/Osiris"
    for name in ("osiris_grammars.dll", "osiris.exe"):
        src, dst = ROOT / "target/release" / name, home / name
        if sha(src) == sha(dst):
            continue
        new = home / (name + ".new")
        shutil.copy2(src, new)
        # A running copy cannot be overwritten, only renamed. Its .bak goes once that session ends.
        bak = home / f"{name}.{int(time.time())}.bak"
        dst.rename(bak)
        new.rename(dst)
        assert sha(src) == sha(dst), name
    for bak in home.glob("*.bak"):
        try:
            bak.unlink()
        except OSError:
            pass
    print("INSTALLED", version, file=log)
    run(sys.executable, "packaging/publish.py", version, *extra)
    for old in (ROOT / "target/dist").glob("Osiris-*-setup.exe*"):
        if f"-{version}-" not in old.name:
            old.unlink()
    run("powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "packaging/windows/prune-target.ps1")
    run(sys.executable, "packaging/windows/readme_links.py", version)
    print("SHIP DONE", file=log)
except Exception as e:
    print("SHIP FAILED", repr(e), file=log)
    raise
