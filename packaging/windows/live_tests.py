"""Runs the whole Osiris suite at once: the default shards plus the live debugpy / language-server flows.

    python packaging/windows/live_tests.py <test exe> <python with debugpy+pandas> <dir of ty.exe> <snapshot dir>

Each live test has its own hidden desktop, profile and picture folder.
"""
import os, pathlib, subprocess, sys, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
exe, py, ty, shots = (str(pathlib.Path(p).resolve()) for p in sys.argv[1:5])
hide = 0x08000000
listed = subprocess.run([exe, "--list", "--format=terse", "--ignored"], capture_output=True, text=True, encoding="utf8", creationflags=hide, cwd=ROOT / "app").stdout
ignored = [l[:-6] for l in listed.splitlines() if l.endswith(": test")]
live = [t for t in ignored if t.rsplit("::", 1)[-1] in ("debug_expressions_flow", "assist_flow", "breakpoints_flow", "debug_flow")
        or "OSIRIS_TEST_PYTHON" in t]
extra = [t for t in ignored if ("debug_view" in t or "breakpoints" in t) and t not in live]
t0, procs = time.time(), {}
for t in live + extra:
    name = t.replace("::", "-")
    env = dict(os.environ, OSIRIS_TEST_PYTHON=py, OSIRIS_TEST_TY=ty, OSIRIS_SNAPSHOT_DIR=str(pathlib.Path(shots) / name),
               OSIRIS_QA_HOME=str(ROOT / "target" / f"hidden-live-{name[-24:]}"), RUST_MIN_STACK=str(64 << 20))
    procs[t] = subprocess.Popen([sys.executable, str(ROOT / "app/tools/hidden_tests.py"), exe, "--exact", t, "--ignored"],
                                env=env, stdout=subprocess.PIPE, text=True, encoding="utf8", creationflags=hide)
shard = subprocess.Popen([sys.executable, str(ROOT / "packaging/windows/test_shards.py"), exe, "5"], creationflags=hide,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf8")
bad = 0
for t, p in procs.items():
    out = p.communicate()[0].splitlines()
    print(("ok   " if p.returncode == 0 else "FAIL ") + t, flush=True)
    if p.returncode:
        bad = 1
        if out and os.path.exists(out[0]):
            print(pathlib.Path(out[0]).read_text(encoding="utf8", errors="replace")[-3000:])
out = shard.communicate()[0]
print(out + f"all done in {time.time() - t0:.0f} s")
sys.exit(bad or shard.returncode)
