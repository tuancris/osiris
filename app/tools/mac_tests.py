"""Runs the default Osiris tests on macOS in parallel shards, each with its own settings folder.

    python3 app/tools/mac_tests.py <test binary> [shards] [name filter]

Tests of different shards share the pasteboard only through the in-process test clipboard, so
nothing touches the user's own. A shard that hangs is ended after five minutes.
"""
import os, pathlib, re, shutil, subprocess, sys, tempfile, time

APP = pathlib.Path(__file__).resolve().parents[1]
exe = str(pathlib.Path(sys.argv[1]).resolve())
n = int(sys.argv[2]) if len(sys.argv) > 2 else 5
want = sys.argv[3] if len(sys.argv) > 3 else ""


def names(*extra):
    out = subprocess.run([exe, "--list", "--format=terse", *extra], capture_output=True, text=True, cwd=APP).stdout
    return [l[:-6] for l in out.splitlines() if l.endswith(": test")]


ignored = set(names("--ignored"))
todo = [t for t in names() if t not in ignored and want in t]
start, passed, bad = time.time(), 0, []
with tempfile.TemporaryDirectory(prefix="osiris-tests-") as tmp:
    procs = []
    for i in range(n):
        if not todo[i::n]:
            continue
        # /var is a link to /private/var, and git and the file search report real paths.
        home = pathlib.Path(tmp).resolve() / str(i)
        home.mkdir()
        (home / "tmp").mkdir()
        (home / "bin").mkdir()
        # The tests run `python`; macOS and Homebrew only install python3.
        shim = home / "bin/python"
        shim.write_text(f'#!/bin/sh\nexec "{shutil.which("python3")}" "$@"\n')
        shim.chmod(0o755)
        env = dict(os.environ, OSIRIS_DATA_DIR=str(home / "data"), USERPROFILE=str(home), TMPDIR=f"{home}/tmp/", RUST_MIN_STACK=str(64 << 20), PATH=f"{home}/bin:{os.environ['PATH']}")
        log = open(home / "log", "w+")
        procs.append((subprocess.Popen([exe, "--test-threads=2", "--exact", *todo[i::n]], cwd=APP, env=env, stdout=log, stderr=log, stdin=subprocess.DEVNULL), log, i))
    for p, log, i in procs:
        try:
            code = p.wait(max(1, start + 300 - time.time()))
        except subprocess.TimeoutExpired:
            p.kill()
            code = "timeout"
        log.seek(0)
        text = log.read()
        done = set(re.findall(r"^test (\S+) .*?ok$", text, re.M))
        passed += (m := re.search(r"(\d+) passed", text)) and int(m[1]) or len(done)
        if code:
            bad.append(f"--- shard {i}: exit {code}\n" + (text[text.find("failures:"):] if "failures:" in text else text[-3000:]))
print("\n".join(bad))
print(f"{passed} passed of {len(todo)}, {len(ignored)} ignored, {time.time() - start:.0f} s")
sys.exit(passed != len(todo))
