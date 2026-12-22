"""Capture Osiris scenes and pair them with OpenIDEA reference shots.

    python app/tools/parity.py SCENES OUT_DIR [--ref REF_DIR] [--project DIR] [--exe TEST_EXE]
Writes OUT_DIR/<scene>.png, and OUT_DIR/pair-<scene>.png (reference left, Osiris right)
when REF_DIR/<scene>.png exists. Pass --crop X,Y,W,H to crop the pairs.
"""
import argparse, os, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ap = argparse.ArgumentParser()
ap.add_argument("scenes"); ap.add_argument("out")
ap.add_argument("--ref", default="C:/oiref/shots"); ap.add_argument("--project", default="C:/oiref/fixture/acme-api")
ap.add_argument("--timeout", type=int, default=90); ap.add_argument("--exe"); ap.add_argument("--crop")
a = ap.parse_args()
exe = a.exe or max((ROOT / "target/debug/build/osiris").glob("*/out/osiris-*.exe"), key=lambda f: f.stat().st_mtime)
out = Path(a.out).resolve(); out.mkdir(parents=True, exist_ok=True)
home = out / "home"
env = dict(os.environ, OSIRIS_SCENES=str(Path(a.scenes).resolve()), OSIRIS_SNAPSHOT_DIR=str(out),
           OSIRIS_PARITY_PROJECT=a.project, OSIRIS_QA_HOME=str(home))
p = subprocess.Popen([sys.executable, str(ROOT / "app/tools/hidden_tests.py"), str(exe), "parity_gallery", "--ignored", "--nocapture"],
                     env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
try:
    stdout, _ = p.communicate(timeout=a.timeout)
except subprocess.TimeoutExpired:  # a native modal dialog blocks the scene after the last PNG
    subprocess.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], capture_output=True)
    last = max(out.glob("*.png"), key=lambda f: f.stat().st_mtime, default=None)
    print("TIMEOUT: blocked in the scene after", last)
    stdout = ""
log = Path(stdout.splitlines()[0]) if stdout else None
if log and log.exists():
    print(log.read_text(encoding="utf8", errors="replace")[-6000:]); log.unlink()
else:
    print(stdout)
try:
    from PIL import Image
except ImportError:
    sys.exit(p.returncode)
for line in open(a.scenes, encoding="utf8"):
    n = line.split("|")[0].strip().lstrip("+")
    o, ref = out / f"{n}.png", Path(a.ref) / f"{n}.png"
    if not n or n.startswith("#") or not o.exists() or not ref.exists():
        continue
    x, y = Image.open(ref).convert("RGB"), Image.open(o).convert("RGB")
    if a.crop:
        l, t, w, h = map(int, a.crop.split(","))
        x, y = x.crop((l, t, l + w, t + h)), y.crop((l, t, l + w, t + h))
    s = Image.new("RGB", (x.width + y.width + 6, max(x.height, y.height)), (255, 0, 80))
    s.paste(x, (0, 0)); s.paste(y, (x.width + 6, 0)); s.save(out / f"pair-{n}.png")
sys.exit(p.returncode)
