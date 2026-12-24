# Osiris' pytest plugin (loaded through PYTEST_PLUGINS): prints one record per started and finished
# test for the test tree. The Run console takes the records out again.
import json
import os
import pprint
import sys

MARK = "@@osiris:test@@"
LIMIT = 200000

# Child processes (xdist workers, tests that run pytest) must not report a second time.
_mods = [m for m in os.environ.pop("PYTEST_PLUGINS", "").split(",") if m and m != __name__]
if _mods:
    os.environ["PYTEST_PLUGINS"] = ",".join(_mods)
_here = os.path.normcase(os.path.dirname(os.path.abspath(__file__)))
_path = [p for p in os.environ.pop("PYTHONPATH", "").split(os.pathsep) if p and os.path.normcase(p) != _here]
if _path:
    os.environ["PYTHONPATH"] = os.pathsep.join(_path)

# The real stdout: pytest captures descriptor 1 while a test runs.
_fd = os.dup(1)
_state = {}
_compared = {}
_root = ""


def _emit(**rec):
    data = (MARK + json.dumps(rec) + "\n").encode("utf-8", "replace")
    try:
        sys.stdout.flush()
    except Exception:
        pass
    while data:
        data = data[os.write(_fd, data):]


def _split(nodeid):
    at = nodeid.find("::")
    par = nodeid.find("[", at + 2) if at >= 0 else -1
    parts = [p for p in (nodeid if par < 0 else nodeid[:par]).split("::") if p]
    if par >= 0:
        parts.append(nodeid[par:])
    return parts


def _cut(s):
    return s if len(s) <= LIMIT else s[:LIMIT // 2] + "\n... output cut ...\n" + s[-LIMIT // 2:]


def _text(v):
    if isinstance(v, str):
        return v
    try:
        return pprint.pformat(v, width=80)
    except Exception:
        return repr(v)


PAIRS = [("first", "second"), ("seq1", "seq2"), ("list1", "list2"), ("tuple1", "tuple2"), ("set1", "set2"), ("d1", "d2")]
EQUAL = ("assertEqual", "assertMultiLineEqual", "assertSequenceEqual", "assertListEqual", "assertTupleEqual",
         "assertSetEqual", "assertDictEqual", "assertAlmostEqual")


def unittest_pair(tb):
    """The two values of a failed unittest assertEqual, from the frame of the assertion."""
    while tb is not None:
        f = tb.tb_frame
        if f.f_code.co_name in EQUAL:
            for a, b in PAIRS:
                if a in f.f_locals and b in f.f_locals:
                    return f.f_locals[a], f.f_locals[b]
        tb = tb.tb_next
    return None


def pytest_configure(config):
    global _root
    _root = str(getattr(config, "rootpath", None) or config.rootdir)
    _emit(e="root", d=_root)


def pytest_collection_finish(session):
    _emit(e="count", n=len(session.items))


def pytest_collectreport(report):
    if report.failed:
        path = _split(report.nodeid)
        _emit(e="end", p=path, s="failed", err=_cut(report.longreprtext), f=os.path.join(_root, path[0]) if path else None)


def pytest_assertrepr_compare(op, left, right):
    if op == "==":
        _compared["now"] = (_text(right), _text(left))


def pytest_runtest_logstart(nodeid, location):
    file, line, _ = location
    _compared.pop("now", None)
    _state[nodeid] = {"s": "passed", "ms": 0.0, "err": []}
    _emit(e="start", p=_split(nodeid), f=os.path.join(_root, file), l=(line or 0) + 1)


def pytest_exception_interact(node, call, report):
    st = _state.get(getattr(report, "nodeid", None))
    if st is None or "x" in st:
        return
    exc = call.excinfo.value
    pair = None
    if isinstance(exc, AssertionError):
        pair = unittest_pair(exc.__traceback__)
        pair = pair and (_text(pair[0]), _text(pair[1]))
        pair = pair or _compared.pop("now", None)
    if pair:
        st["x"], st["a"] = _cut(pair[0]), _cut(pair[1])


def _where(report, file):
    """The innermost traceback line in the test's own file, else where it crashed."""
    rep = report.longrepr
    hit = None
    for e in getattr(getattr(rep, "reprtraceback", None), "reprentries", []):
        loc = getattr(e, "reprfileloc", None)
        if loc is not None:
            p = os.path.join(_root, str(loc.path)) if os.path.exists(os.path.join(_root, str(loc.path))) else os.path.abspath(str(loc.path))
            if file and os.path.normcase(os.path.abspath(p)) == os.path.normcase(os.path.abspath(file)):
                hit = (p, loc.lineno)
    crash = getattr(rep, "reprcrash", None)
    if hit is None and crash is not None:
        hit = (str(crash.path), crash.lineno)
    return hit


def pytest_runtest_logreport(report):
    st = _state.get(report.nodeid)
    if st is None:
        st = _state[report.nodeid] = {"s": "passed", "ms": 0.0, "err": []}
    if report.when == "call" or report.outcome != "passed":
        st["ms"] += (getattr(report, "duration", 0) or 0) * 1000
    xfail = hasattr(report, "wasxfail")
    if report.failed:
        st["s"] = "failed"
        st["err"].append(report.longreprtext)
        st.setdefault("at", _where(report, os.path.join(_root, report.location[0])))
    elif report.skipped and st["s"] == "passed":
        if xfail:
            st["err"].append("Expected failure: " + (report.wasxfail or "") + "\n" + report.longreprtext)
        else:
            st["s"] = "skipped"
            r = report.longrepr
            st["err"].append(r[2] if isinstance(r, tuple) else str(r))
    if report.when != "teardown":
        return
    out = []
    for title, text in report.sections:
        if text.strip():
            kind = title.rsplit(" ", 1)[0].replace("Captured ", "")
            out.append(["e" if "stderr" in title else "o", text if kind == "stdout" else "---- " + title + " ----\n" + text])
    at = st.get("at")
    rec = dict(e="end", p=_split(report.nodeid), s=st["s"], ms=round(st["ms"], 3), out=[[k, _cut(t)] for k, t in out])
    if st["err"]:
        rec["err"] = _cut("\n".join(st["err"]))
    if at:
        rec["f"], rec["l"] = at
    if "x" in st and st["s"] == "failed":
        rec["x"], rec["a"] = st["x"], st["a"]
    _state.pop(report.nodeid, None)
    _emit(**rec)
