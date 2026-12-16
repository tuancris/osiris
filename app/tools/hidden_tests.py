"""Run an Osiris test binary on a private Windows desktop.

From the repo root:
    python app/tools/hidden_tests.py target/qa26bin/osiris-verify.exe search_
The harness changes cwd to app. Set OSIRIS_QA_HOME to reuse a prepared
test environment. Runtime and adapter variables are otherwise inherited.
Desktop isolation prevents focus changes, it is not a security sandbox.
"""
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import subprocess
import sys
import uuid

APP = Path(__file__).resolve().parents[1]
P = c.c_void_p


class StartupInfo(c.Structure):
    _fields_ = [
        ("size", w.DWORD), ("reserved", P), ("desktop", w.LPWSTR),
        ("title", P), ("geometry", w.DWORD * 7), ("flags", w.DWORD),
        ("show", w.WORD), ("count", w.WORD), ("reserved2", P),
        ("stdio", P * 3),
    ]


class ProcessInfo(c.Structure):
    _fields_ = [("process", P), ("thread", P), ("pid", w.DWORD), ("tid", w.DWORD)]


def verify_desktop():
    user = c.windll.user32
    user.GetThreadDesktop.restype = P
    handle = user.GetThreadDesktop(c.windll.kernel32.GetCurrentThreadId())
    actual = c.create_unicode_buffer(256)
    needed = w.DWORD()
    if not handle or not user.GetUserObjectInformationW(
            P(handle), 2, actual, c.sizeof(actual), c.byref(needed)):
        raise c.WinError()
    if actual.value != os.environ["OSIRIS_QA_DESKTOP"] or not actual.value.startswith("OsirisQA-"):
        raise RuntimeError("Refusing to run outside the private test desktop")


def run_tests():
    verify_desktop()
    binary = Path(sys.argv[1]).resolve(strict=True)
    home = Path(os.environ.get("OSIRIS_QA_HOME", APP.parent / "target" / "hidden-tests")).resolve()
    for key, folder in [("APPDATA", "appdata"), ("LOCALAPPDATA", "local"),
                        ("OSIRIS_DATA", "data"), ("TEMP", "tmp"), ("TMP", "tmp")]:
        dest = home / folder
        if folder == "tmp" and "OSIRIS_QA_TEMP" in os.environ:
            dest = Path(os.environ["OSIRIS_QA_TEMP"]).resolve()
        dest.mkdir(parents=True, exist_ok=True)
        os.environ[key] = str(dest)
    os.environ.setdefault("RUST_MIN_STACK", str(8 * 1024 * 1024))
    args = sys.argv[2:]
    if not any(a.startswith("--test-threads") for a in args):
        args.append("--test-threads=1")
    with Path(os.environ["OSIRIS_TEST_LOG"]).open("wb") as output:
        result = subprocess.run([binary, *args], cwd=APP, stdin=subprocess.DEVNULL,
                                stdout=output, stderr=subprocess.STDOUT,
                                creationflags=subprocess.CREATE_NO_WINDOW | subprocess.BELOW_NORMAL_PRIORITY_CLASS)
    return result.returncode


def launch():
    log = APP.parent / "target" / ("hidden-" + uuid.uuid4().hex + ".log")
    log.parent.mkdir(exist_ok=True)
    os.environ["OSIRIS_TEST_LOG"] = str(log)
    name = "OsirisQA-" + uuid.uuid4().hex
    user = c.windll.user32
    kernel = c.windll.kernel32
    os.environ["OSIRIS_QA_DESKTOP"] = name
    user.CreateDesktopW.restype = P
    desktop = user.CreateDesktopW(name, None, None, 0, 0x1ff, None)
    if not desktop:
        raise c.WinError()
    try:
        # Use an intermediate interpreter so output redirection needs no cmd.exe.
        command = [sys.executable, str(Path(__file__).resolve()), "--worker", *sys.argv[1:]]
        line = c.create_unicode_buffer(subprocess.list2cmdline(command))
        startup = StartupInfo(c.sizeof(StartupInfo), None, name)
        startup.flags = 1  # STARTF_USESHOWWINDOW with SW_HIDE
        info = ProcessInfo()
        flags = subprocess.CREATE_NO_WINDOW | subprocess.BELOW_NORMAL_PRIORITY_CLASS
        if not kernel.CreateProcessW(sys.executable, line, None, None, False, flags,
                                     None, None, c.byref(startup), c.byref(info)):
            raise c.WinError()
        try:
            if kernel.WaitForSingleObject(P(info.process), -1) != 0:
                raise c.WinError()
            status = w.DWORD()
            if not kernel.GetExitCodeProcess(P(info.process), c.byref(status)):
                raise c.WinError()
        finally:
            kernel.CloseHandle(P(info.thread))
            kernel.CloseHandle(P(info.process))
        print(log)
        if not log.exists():
            raise RuntimeError("Test worker exited without a result")
        print(log.read_text(encoding="utf8", errors="replace").strip().splitlines()[-1:])
        return status.value
    finally:
        user.CloseDesktop(P(desktop))


if __name__ == "__main__":
    if sys.platform != "win32" or len(sys.argv) < 2:
        sys.exit(__doc__)
    if sys.argv[1] == "--worker":
        del sys.argv[1]
        sys.exit(run_tests())
    sys.exit(launch())
