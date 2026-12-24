"""Runs the default Osiris tests in parallel shards, each on its own hidden desktop and profile.

    python packaging/windows/test_shards.py <test exe> [shards]

Tests touching the clipboard share one shard, since all desktops share one clipboard.
"""
import os, pathlib, re, subprocess, sys, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
exe, n = str(pathlib.Path(sys.argv[1]).resolve()), int(sys.argv[2]) if len(sys.argv) > 2 else 4
hide = 0x08000000


def names(*extra):
    out = subprocess.run([exe, "--list", "--format=terse", *extra], capture_output=True, text=True, encoding="utf8", creationflags=hide, cwd=ROOT / "app").stdout
    return [l[:-6] for l in out.splitlines() if l.endswith(": test")]


ignored = set(names("--ignored"))
todo = [t for t in names() if t not in ignored]
clip = [t for t in todo if re.search("clip|paste|copy|cut", t)]
rest = [t for t in todo if t not in set(clip)]
shards = [rest[i::n] for i in range(n)]
shards[0] += clip
t0, procs = time.time(), []
for i, s in enumerate(shards):
    env = dict(os.environ, OSIRIS_QA_HOME=str(ROOT / "target" / f"hidden-tests-{i}"), RUST_MIN_STACK=str(64 << 20))
    procs.append(subprocess.Popen([sys.executable, str(ROOT / "app/tools/hidden_tests.py"), exe, "--exact", *s], env=env, stdout=subprocess.PIPE, text=True, encoding="utf8", creationflags=hide))
passed = failed = 0
for p in procs:
    log = pathlib.Path(p.communicate()[0].splitlines()[0])
    text = log.read_text(encoding="utf8", errors="replace")
    m = re.search(r"(\d+) passed; (\d+) failed", text)
    if m:
        passed, failed = passed + int(m[1]), failed + int(m[2])
    if p.returncode or not m:
        print(f"exit {p.returncode}: {log}\n" + text[text.find("failures:"):][:5000] if m else text[-3000:])
    else:
        try:
            log.unlink()
        except OSError:
            pass  # A child of a test still holds it.
print(f"{passed} passed, {failed} failed of {len(todo)}, {len(ignored)} ignored, {time.time() - t0:.0f} s")
sys.exit(passed != len(todo))
