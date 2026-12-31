"""Creates (or removes) a work tree with its own warm debug target for one parallel agent.

    python packaging/windows/agent_tree.py add NAME [NAME...]
    python packaging/windows/agent_tree.py add --from TREE NAME [NAME...]    copy the warm target of another tree
    python packaging/windows/agent_tree.py cold NAME [NAME...]   tree only; builds in it wait for `warm NAME`
    python packaging/windows/agent_tree.py build NAME       cargo test -p osiris --no-run, prints errors and the test exe
    python packaging/windows/agent_tree.py check NAME       cargo check --tests, errors only

Library artifacts are copied from the main target, and unchanged files get the main tree's
mtimes, so that only the app itself is compiled. At most SLOTS cargo runs at a time over all
trees: each app compile needs several GB of memory.
"""
import json, msvcrt, os, shutil, subprocess, sys, time
from pathlib import Path

MAIN = Path(r"C:\Users\nguye\Documents\osiris")
TREES = MAIN.parent / "osiris-wt"
SLOTS = 2
HIDE = 0x08000000


def add(name, warm=None, cold=False):
    tree = TREES / name
    subprocess.check_call(["git", "worktree", "add", "-q", "-B", f"par/{name}", str(tree), "main"], cwd=MAIN, creationflags=HIDE)
    for f in subprocess.check_output(["git", "ls-files", "-z"], cwd=MAIN, creationflags=HIDE).decode("utf8").split("\0"):
        a, b = MAIN / f, tree / f
        if f and a.is_file() and b.is_file():
            s = a.stat()
            os.utime(b, ns=(s.st_atime_ns, s.st_mtime_ns))
    if not cold:
        warm_up(name, warm)
    print("ready", tree)


def warm_up(name, warm=None):
    tree = TREES / name
    src, dst, skip = (TREES / warm / "target/debug", tree / "target/debug", []) if warm else (
        MAIN / "target/debug/build", tree / "target/debug/build", ["/XD", str(MAIN / "target/debug/build/osiris")])
    rc = subprocess.call(["robocopy", str(src), str(dst), "/E", "/MT:8", "/DCOPY:T",
                          "/NFL", "/NDL", "/NJH", "/NJS", "/NP", *skip], creationflags=HIDE)
    assert rc < 8, rc
    for f in (".rustc_info.json", "CACHEDIR.TAG"):
        if (MAIN / "target" / f).exists():
            shutil.copy2(MAIN / "target" / f, tree / "target" / f)
    (tree / "target/WARM").touch()


def slot():
    t0 = time.time()
    while True:
        for i in range(SLOTS):
            f = open(TREES / f"slot{i}.lock", "a+")
            try:
                f.seek(0)
                msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
                return f, time.time() - t0
            except OSError:
                f.close()
        time.sleep(0.5)


def cargo(name, *args):
    tree = TREES / name
    if not (tree / "target/WARM").exists():
        # Cleaned up, or `warm` is still to come: build from nothing rather than wait for ever.
        print("no warm target: a cold build, about 10 minutes", flush=True)
        (tree / "target").mkdir(exist_ok=True)
        (tree / "target/WARM").touch()
    held, waited = slot()
    t0 = time.time()
    env = dict(os.environ, CARGO_TARGET_DIR=str(tree / "target"))
    p = subprocess.run(["cargo", *args, "--message-format=json", "-j", "10"], cwd=tree, env=env, capture_output=True, text=True, encoding="utf8", creationflags=HIDE | 0x4000)
    held.close()
    exe, errors = None, 0
    for line in p.stdout.splitlines():
        m = json.loads(line) if line.startswith("{") else {}
        if m.get("reason") == "compiler-message" and m["message"]["level"] == "error" and errors < 40:
            errors += 1
            print(m["message"]["rendered"])
        if m.get("reason") == "compiler-artifact" and m["target"]["name"] == "osiris" and m.get("executable"):
            exe = m["executable"]
    if p.returncode and not errors:
        print(p.stderr[-3000:])
    print(f"exit {p.returncode}, {time.time() - t0:.0f} s (waited {waited:.0f} s)")
    if exe:
        print("test exe:", exe)
    sys.exit(p.returncode)


cmd, names = sys.argv[1], sys.argv[2:]
if cmd == "add":
    TREES.mkdir(exist_ok=True)
    warm = names[1] if names[:1] == ["--from"] else None
    for n in names[2:] if warm else names:
        add(n, warm)
elif cmd == "cold":
    TREES.mkdir(exist_ok=True)
    for n in names:
        add(n, cold=True)
elif cmd == "warm":
    warm_up(names[0])
elif cmd == "build":
    cargo(names[0], "test", "-p", "osiris", "--no-run")
elif cmd == "check":
    cargo(names[0], "check", "-p", "osiris", "--tests")
