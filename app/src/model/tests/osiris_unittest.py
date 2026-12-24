# Osiris' unittest runner: `python osiris_unittest.py [python -m unittest arguments]` runs unittest's own
# main program and text runner, with a result class that also prints one record per started and finished
# test for the test tree. Standard library only, Python 3.8+.
import inspect
import json
import os
import pprint
import re
import sys
import time
import traceback
import unittest

MARK = "@@osiris:test@@"
LIMIT = 200000
_out = sys.stdout

PAIRS = [("first", "second"), ("seq1", "seq2"), ("list1", "list2"), ("tuple1", "tuple2"), ("set1", "set2"), ("d1", "d2")]
EQUAL = ("assertEqual", "assertMultiLineEqual", "assertSequenceEqual", "assertListEqual", "assertTupleEqual",
         "assertSetEqual", "assertDictEqual", "assertAlmostEqual")


class _Tee:
    """A test's stdout or stderr: written through, and kept for its record."""

    def __init__(self, stream, kept, kind):
        self._stream, self._kept, self._kind = stream, kept, kind

    def write(self, text):
        if self._kept and self._kept[-1][0] == self._kind:
            self._kept[-1][1] += text
        elif text:
            self._kept.append([self._kind, text])
        return self._stream.write(text)

    def __getattr__(self, name):
        return getattr(self._stream, name)


def _cut(s):
    return s if len(s) <= LIMIT else s[:LIMIT // 2] + "\n... output cut ...\n" + s[-LIMIT // 2:]


def _text(v):
    if isinstance(v, str):
        return v
    try:
        return pprint.pformat(v, width=80)
    except Exception:
        return repr(v)


def _emit(**rec):
    sys.stderr.flush()
    _out.write(MARK + json.dumps(rec) + "\n")
    _out.flush()


def _path(test):
    if isinstance(test, unittest.case._SubTest):
        return _path(test.test_case) + [test._subDescription()]
    name = type(test).__name__
    if name in ("_FailedTest", "ModuleImportFailure"):
        return [test._testMethodName]
    if name == "_ErrorHolder":
        m = re.match(r"^(\w+) \((.+)\)$", test.description)
        target = m.group(2) if m else test.description
        if m and m.group(1) in ("setUpClass", "tearDownClass"):
            module, _, cls = target.rpartition(".")
            return [module, cls] if module else [target]
        return [target]
    cls = type(test)
    return [cls.__module__, cls.__qualname__, getattr(test, "_testMethodName", str(test))]


def _source(test):
    if isinstance(test, unittest.case._SubTest):
        test = test.test_case
    if type(test).__name__ in ("_ErrorHolder", "_FailedTest", "ModuleImportFailure"):
        return None, None
    method = getattr(test, getattr(test, "_testMethodName", ""), None)
    code = getattr(inspect.unwrap(getattr(method, "__func__", method)), "__code__", None)
    return (code.co_filename, code.co_firstlineno) if code is not None else (None, None)


def _failure(err, file):
    here = os.getcwd()
    frames = [(f.filename, f.lineno) for f in traceback.extract_tb(err[2])]
    frames += [(m.group(1), int(m.group(2))) for m in re.finditer(r'File "([^"]+)", line (\d+)', str(err[1]))]
    inside = None
    for name, line in frames:
        path = os.path.abspath(name)
        if file and os.path.normcase(path) == os.path.normcase(os.path.abspath(file)):
            inside = (name, line)
        elif not file and path.startswith(here + os.sep) and "site-packages" not in path:
            inside = (name, line)
    return inside


def _pair(err):
    tb = err[2]
    while tb is not None:
        f = tb.tb_frame
        if f.f_code.co_name in EQUAL:
            for a, b in PAIRS:
                if a in f.f_locals and b in f.f_locals:
                    return _cut(_text(f.f_locals[a])), _cut(_text(f.f_locals[b]))
        tb = tb.tb_next
    return None


class _Result(unittest.TextTestResult):
    def startTest(self, test):
        self._started = time.perf_counter()
        self._kept, self._notes = [], []
        self._status, self._at, self._cmp = "passed", None, None
        file, line = _source(test)
        _emit(e="start", p=_path(test), f=file and os.path.abspath(file), l=line)
        self._streams = sys.stdout, sys.stderr
        sys.stdout = _Tee(sys.stdout, self._kept, "o")
        sys.stderr = _Tee(sys.stderr, self._kept, "e")
        super().startTest(test)

    def stopTest(self, test):
        super().stopTest(test)
        if hasattr(self, "_streams"):
            sys.stdout, sys.stderr = self._streams
            del self._streams
        ms = (time.perf_counter() - self._started) * 1000
        self._record(test, self._status, self._kept, self._notes, self._at, ms, self._cmp)

    def _record(self, test, status, out, notes, at=None, ms=None, cmp=None):
        file, line = at or _source(test)
        rec = dict(e="end", p=_path(test), s=status, out=[[k, _cut(t)] for k, t in out])
        if ms is not None:
            rec["ms"] = round(ms, 3)
        if file:
            rec["f"], rec["l"] = os.path.abspath(file), line
        if notes:
            rec["err"] = _cut("\n".join(notes))
        if cmp:
            rec["x"], rec["a"] = cmp
        _emit(**rec)

    def _trace(self, test, err):
        return self._exc_info_to_string(err, test).rstrip("\n")

    def _failed(self, test, err):
        if not hasattr(self, "_streams"):
            self._record(test, "failed", [], [self._trace(test, err)], _failure(err, None))
            return
        self._status = "failed"
        self._notes.append(self._trace(test, err))
        self._at = self._at or _failure(err, _source(test)[0])
        self._cmp = self._cmp or _pair(err)

    def addError(self, test, err):
        super().addError(test, err)
        self._failed(test, err)

    def addFailure(self, test, err):
        super().addFailure(test, err)
        self._failed(test, err)

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        if not hasattr(self, "_streams"):
            self._record(test, "skipped", [], ["Skipped: " + reason])
            return
        self._status = "skipped"
        self._notes.append("Skipped: " + reason)

    def addExpectedFailure(self, test, err):
        super().addExpectedFailure(test, err)
        self._notes.append("Expected failure:\n" + self._trace(test, err))

    def addUnexpectedSuccess(self, test):
        super().addUnexpectedSuccess(test)
        self._status = "failed"
        self._notes.append("Unexpected success: the test is marked @expectedFailure but passed")

    def addSubTest(self, test, subtest, err):
        super().addSubTest(test, subtest, err)
        if err is None:
            self._record(subtest, "passed", [], [])
            return
        at = _failure(err, _source(test)[0])
        self._status = "failed"
        self._at = self._at or at
        self._record(subtest, "failed", [], [self._trace(test, err)], at, None, _pair(err))


class _Loader(unittest.TestLoader):
    """Remembers discovery's top level directory: a rerun of single tests needs it on the path, too."""

    top = None

    def discover(self, start_dir, pattern="test*.py", top_level_dir=None):
        if top_level_dir or os.path.isdir(start_dir):
            self.top = os.path.abspath(top_level_dir or start_dir)
        return super().discover(start_dir, pattern, top_level_dir)


_loader = _Loader()


class _Runner(unittest.TextTestRunner):
    resultclass = _Result

    def __init__(self, *args, **kwargs):
        kwargs["buffer"] = False
        super().__init__(*args, **kwargs)

    def run(self, test):
        _emit(e="root", d=os.getcwd(), top=_loader.top)
        _emit(e="count", n=test.countTestCases())
        return super().run(test)


def _top_level(args):
    """`discover -s <dir>` inside a package: import its modules from above the outermost package."""
    if not args or args[0] != "discover" or "-t" in args or "--top-level-directory" in args:
        return args
    start = None
    for i, a in enumerate(args):
        if a in ("-s", "--start-directory") and i + 1 < len(args):
            start = args[i + 1]
    if not start or not os.path.isfile(os.path.join(start, "__init__.py")):
        return args
    top = os.path.abspath(start)
    while os.path.isfile(os.path.join(top, "__init__.py")):
        top = os.path.dirname(top)
    return args + ["-t", top]


if __name__ == "__main__":
    here = os.path.normcase(os.path.dirname(os.path.abspath(__file__)))
    sys.path[:] = [p for p in sys.path if os.path.normcase(os.path.abspath(p or ".")) != here]
    # As `python -m unittest` has it: the working directory first.
    sys.path.insert(0, os.getcwd())
    top = os.environ.pop("OSIRIS_TEST_TOP", None)
    if top and top not in sys.path:
        sys.path.insert(0, top)
    _loader.top = top
    sys.argv[0] = "python -m unittest"
    unittest.main(module=None, argv=[sys.argv[0]] + _top_level(sys.argv[1:]), testRunner=_Runner, testLoader=_loader)
