"""Give existing agent trees the main tree's mtimes and a warm debug target, all at once: warm_trees.py NAME..."""
import os, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
here = Path(__file__).resolve()
main = here.parents[2]
def one(n):
    t = main.parent / "osiris-wt" / n
    for f in subprocess.check_output(["git", "ls-files", "-z"], cwd=main, creationflags=0x08000000).decode("utf8").split("\0"):
        a, b = main / f, t / f
        if f and a.is_file() and b.is_file() and a.stat().st_size == b.stat().st_size and a.read_bytes() == b.read_bytes():
            s = a.stat(); os.utime(b, ns=(s.st_atime_ns, s.st_mtime_ns))
    r = subprocess.run([sys.executable, str(here.parent / "agent_tree.py"), "warm", n], capture_output=True, text=True, creationflags=0x08000000)
    return n, r.returncode, r.stderr[-300:]
with ThreadPoolExecutor(2) as p:
    for r in p.map(one, sys.argv[1:]): print(*r, flush=True)
