"""Points the README's Windows download at a published version and pushes it: readme_links.py X.Y.Z [--after-ship] [--dry-run]

--after-ship waits for "SHIP DONE" in target/ship.log first. The macOS link is left alone.
"""
import re, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
version = sys.argv[1]
if "--after-ship" in sys.argv:
    log, end = ROOT / "target/ship.log", time.time() + 4 * 3600
    while "SHIP DONE" not in (text := log.read_text("utf-8", errors="replace")):
        if "SHIP FAILED" in text or time.time() > end:
            sys.exit("not shipped")
        time.sleep(10)


def git(*args):
    subprocess.run(["git", *args], cwd=ROOT, check=True, creationflags=0x08000000, stdin=subprocess.DEVNULL)


path = ROOT / "README.md"
old = path.read_bytes().decode("utf-8")
new = "".join(re.sub(r"\d+\.\d+\.\d+", version, l) if "-windows-x64-setup.exe" in l and "releases/download" in l else l
              for l in old.splitlines(keepends=True))
if "--dry-run" in sys.argv:
    sys.exit(print(*(l for l in new.splitlines() if l not in old.splitlines()), sep="\n"))
if new != old:
    path.write_bytes(new.encode("utf-8"))
    git("commit", "-q", "-m", f"Point README Windows download to {version}\n\nCo-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>", "--", "README.md")
git("push", "-q", "origin", "main")
