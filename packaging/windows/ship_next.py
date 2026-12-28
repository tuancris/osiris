"""Ships a finished branch once the running release is done: ship_next.py BRANCH X.Y.Z --since A.B.C

Waits for target/ship.log, merges BRANCH into main, tags, pushes and runs ship.py. Start it like
ship.py, detached (log: target/ship-next.log).
"""
import subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
branch, version, extra = sys.argv[1], sys.argv[2], sys.argv[3:]
log = open(ROOT / "target/ship-next.log", "w", encoding="utf-8", buffering=1)


def run(*cmd):
    print(time.strftime("%H:%M:%S"), *cmd, file=log)
    rc = subprocess.call(cmd, cwd=ROOT, stdout=log, stderr=log, stdin=subprocess.DEVNULL, creationflags=0x08000000)
    if rc:
        print("FAILED", rc, file=log)
        sys.exit(rc)


end = time.time() + 3 * 3600
while True:
    text = (ROOT / "target/ship.log").read_text("utf-8", errors="replace")
    if "SHIP DONE" in text:
        break
    if "SHIP FAILED" in text or time.time() > end:
        print("the running release did not finish", file=log)
        sys.exit(1)
    time.sleep(5)
run("git", "merge", "--no-edit", branch)
run("git", "tag", f"v{version}")
run("git", "push", "-q", "origin", "main", f"v{version}")
run(sys.executable, "packaging/windows/ship.py", version, *extra)
print("NEXT DONE", file=log)
