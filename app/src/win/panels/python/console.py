# Osiris Python Console driver. Reads one JSON request per stdin line ({"code": ...}),
# runs it in IPython when installed, else in a plain namespace, and after each run writes
# a record-separator line (\x1e + JSON) with the console's variables.
import json
import os
import reprlib
import signal
import sys
import textwrap
import types

RS = "\x1e"
try:
    signal.signal(signal.SIGTERM, lambda *_: os._exit(128 + signal.SIGTERM))
except Exception:
    pass
_out = sys.stdout
_repr = reprlib.Repr()
_repr.maxstring = _repr.maxother = 200
_hidden = set()
_auto = {}


def _send(message):
    sys.stdout.flush()
    sys.stderr.flush()
    _out.write(RS + json.dumps(message) + "\n")
    _out.flush()


def _size(value):
    try:
        if isinstance(value, (str, bytes, list, tuple, dict, set, frozenset)):
            return len(value)
        shape = getattr(value, "shape", None)
        if shape is not None and not callable(shape):
            return "x".join(str(s) for s in shape)
    except Exception:
        pass
    return None


def _variables(namespace):
    rows = []
    for name, value in list(namespace.items()):
        if name.startswith("_") or name in _hidden or isinstance(value, types.ModuleType):
            continue
        if name in _auto and _auto[name] is value:
            continue
        if name in ("In", "Out", "exit", "quit", "get_ipython"):
            continue
        try:
            text = _repr.repr(value)
        except Exception as error:  # a broken __repr__ must not break the console
            text = "<repr failed: %s>" % type(error).__name__
        row = {"name": name, "type": type(value).__name__, "value": text}
        size = _size(value)
        if size is not None:
            row["size"] = str(size)
        rows.append(row)
    rows.sort(key=lambda row: row["name"])
    return rows


try:
    if os.environ.get("OSIRIS_NO_IPYTHON"):
        raise ImportError
    from IPython.core.interactiveshell import InteractiveShell
    import IPython

    _shell = InteractiveShell.instance(colors="NoColor")
    namespace = _shell.user_ns
    _hidden = set(_shell.user_ns_hidden)
    flavour = "IPython " + IPython.__version__
    _shell.ask_exit = lambda: setattr(_shell, "exit_now", True)

    def run(code):
        _shell.run_cell(code, store_history=True)
        return _shell.exit_now

except ImportError:
    import ast
    import code as _code

    _main = types.ModuleType("__main__")
    sys.modules["__main__"] = _main
    namespace = _main.__dict__
    _console = _code.InteractiveInterpreter(namespace)
    flavour = None

    def run(code):
        # Like the >>> prompt: a trailing expression prints its value.
        try:
            tree = ast.parse(code, "<console>")
        except (SyntaxError, ValueError, OverflowError):
            _console.showsyntaxerror("<console>")
            return
        last = tree.body[-1:] if tree.body and isinstance(tree.body[-1], ast.Expr) else []
        body = tree.body[: len(tree.body) - len(last)]
        try:
            exec(compile(ast.Module(body=body, type_ignores=[]), "<console>", "exec"), namespace)
            if last:
                exec(compile(ast.Interactive(body=last), "<console>", "single"), namespace)
        except SystemExit:
            raise
        except BaseException:
            _console.showtraceback()


ready = {"version": sys.version.split()[0], "ipython": flavour, "executable": sys.executable}
# A Django project (PyCharm's Django Console).
if os.environ.get("OSIRIS_DJANGO_DIR"):
    if os.environ["OSIRIS_DJANGO_DIR"] not in sys.path:
        sys.path.insert(0, os.environ["OSIRIS_DJANGO_DIR"])
    if not os.environ.get("DJANGO_SETTINGS_MODULE") and os.environ.get("OSIRIS_DJANGO_SETTINGS"):
        os.environ["DJANGO_SETTINGS_MODULE"] = os.environ["OSIRIS_DJANGO_SETTINGS"]
if os.environ.get("OSIRIS_DJANGO_DIR") and os.environ.get("DJANGO_SETTINGS_MODULE"):
    try:
        import django

        django.setup()
        ready["django"] = django.get_version()
        try:
            from django.core.management.commands.shell import Command

            _auto = Command().get_namespace()
        except Exception:
            pass
        namespace.update(_auto)
    except Exception:
        import traceback

        traceback.print_exc()
_send({"ready": ready})
while True:
    line = sys.stdin.readline()
    if not line:
        break
    try:
        request = json.loads(line)
    except ValueError:
        request = None
    if not isinstance(request, dict) or not isinstance(request.get("code"), str):
        continue  # input typed while code ran that nothing read
    try:
        if run(textwrap.dedent(request["code"])):
            break
    except SystemExit:
        raise
    except BaseException:
        import traceback

        traceback.print_exc()
    try:
        plots = sys.modules.get("osiris_plots")
        if plots is not None:
            plots.flush()
    except Exception:
        pass
    _send({"done": {"variables": _variables(namespace)}})
