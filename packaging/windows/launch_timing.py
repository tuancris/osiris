"""Time how long osiris.exe takes to show its window, on a private hidden desktop.

    python packaging/windows/launch_timing.py <exe> [runs] [hold-seconds]

Uses a throwaway APPDATA/LOCALAPPDATA so no real project is reopened, and never touches
the user's desktop. Prints milliseconds from CreateProcess to a visible OsirisWorkbench.
"""
import ctypes as c
from ctypes import wintypes as w
import os
import sys
import tempfile
import time
import uuid

P = c.c_void_p
user = c.windll.user32
kernel = c.windll.kernel32
user.CreateDesktopW.restype = P
user.FindWindowW.restype = P


class StartupInfo(c.Structure):
    _fields_ = [("size", w.DWORD), ("reserved", P), ("desktop", w.LPWSTR), ("title", P),
                ("geometry", w.DWORD * 7), ("flags", w.DWORD), ("show", w.WORD),
                ("count", w.WORD), ("reserved2", P), ("stdio", P * 3)]


class ProcessInfo(c.Structure):
    _fields_ = [("process", P), ("thread", P), ("pid", w.DWORD), ("tid", w.DWORD)]


ENUM = c.WINFUNCTYPE(w.BOOL, P, P)


def find_window(desktop, pid):
    found = []
    cls = c.create_unicode_buffer(64)

    def cb(h, _):
        owner = w.DWORD()
        user.GetWindowThreadProcessId(P(h), c.byref(owner))
        if owner.value == pid:
            user.GetClassNameW(P(h), cls, 64)
            if cls.value == "OsirisWorkbench" and user.IsWindowVisible(P(h)):
                found.append(h)
                return False
        return True

    user.EnumDesktopWindows(P(desktop), ENUM(cb), None)
    return bool(found)


def main():
    exe = os.path.abspath(sys.argv[1])
    runs = int(sys.argv[2]) if len(sys.argv) > 2 else 2
    hold = float(sys.argv[3]) if len(sys.argv) > 3 else 0.0  # seconds to keep the window open
    name = "OsirisQA-" + uuid.uuid4().hex
    desktop = user.CreateDesktopW(name, None, None, 0, 0x1FF, None)
    if not desktop:
        raise c.WinError()
    home = tempfile.mkdtemp(prefix="osiris-launch-")
    env = dict(os.environ)
    keep_local = os.environ.get("LAUNCH_KEEP_LOCALAPPDATA") == "1"  # lets the installed copy recognise itself
    for k, sub in [("APPDATA", "a"), ("LOCALAPPDATA", "l"), ("OSIRIS_DATA", "d")]:
        if keep_local and k == "LOCALAPPDATA":
            continue
        os.makedirs(os.path.join(home, sub), exist_ok=True)
        env[k] = os.path.join(home, sub)
    block = "".join(f"{k}={v}\0" for k, v in env.items()) + "\0"
    try:
        for i in range(runs):
            si = StartupInfo(size=c.sizeof(StartupInfo), desktop=name)
            pi = ProcessInfo()
            t0 = time.perf_counter()
            ok = kernel.CreateProcessW(exe, None, None, None, False, 0x08000400,  # NO_WINDOW|UNICODE_ENV
                                       c.create_unicode_buffer(block), None, c.byref(si), c.byref(pi))
            if not ok:
                raise c.WinError()
            ms = None
            while time.perf_counter() - t0 < 30:
                if find_window(desktop, pi.pid):
                    ms = (time.perf_counter() - t0) * 1000
                    break
                time.sleep(0.005)
            print(f"run {i + 1}: {'timeout' if ms is None else f'{ms:.0f} ms'}", flush=True)
            time.sleep(hold)
            kernel.TerminateProcess(P(pi.process), 0)
            kernel.WaitForSingleObject(P(pi.process), 5000)
            kernel.CloseHandle(P(pi.process))
            kernel.CloseHandle(P(pi.thread))
            time.sleep(0.5)
    finally:
        user.CloseDesktop(P(desktop))


if __name__ == "__main__":
    main()
