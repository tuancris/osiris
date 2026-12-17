"""Exercise New and Replace via a private OsirisWorkbench, without desktop input.

From the repo root run python app/tools/project_menu_smoke.py target/release/osiris.exe
"""
import ctypes as c
from ctypes import wintypes
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import hidden_tests


def worker(exe):
    hidden_tests.verify_desktop()
    user = c.windll.user32
    user.FindWindowW.restype = c.c_void_p
    user.SetThreadDpiAwarenessContext(c.c_void_p(-4))
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for name in ("APPDATA", "LOCALAPPDATA", "OSIRIS_DATA", "OSIRIS_AGENT_DATA"):
            folder = root / name
            folder.mkdir()
            os.environ[name] = str(folder)
        project = root / "workspace"
        alpha = project / "alpha"
        beta = project / "beta"
        for folder in (alpha, beta):
            folder.mkdir(parents=True)
            (folder / "sample.xml").write_bytes(b"\xef\xbb\xbf<old/>\r\n")
        probe = project / "zz_sample.py"
        probe.write_text("print(42)\n", encoding="utf8")
        proc = subprocess.Popen([exe, project], cwd=project, creationflags=subprocess.CREATE_NO_WINDOW)
        hwnd = None
        try:
            for _ in range(300):
                handle = user.FindWindowW("OsirisWorkbench", None)
                pid = c.c_ulong()
                if handle:
                    user.GetWindowThreadProcessId(c.c_void_p(handle), c.byref(pid))
                    if pid.value == proc.pid:
                        hwnd = c.c_void_p(handle)
                        break
                time.sleep(.1)
            if not hwnd:
                raise RuntimeError("No test window on private desktop")

            def send(msg, w=0, l=0):
                pid = c.c_ulong()
                user.GetWindowThreadProcessId(hwnd, c.byref(pid))
                if pid.value != proc.pid or proc.poll() is not None:
                    raise RuntimeError("Lost test window")
                if not user.SendMessageTimeoutW(hwnd, msg, w, l, 2, 5000, None):
                    raise RuntimeError("Test window stopped responding")
                time.sleep(.05)

            def keys(*codes):
                for code in codes:
                    send(0x100, code)

            def text(value):
                for char in value:
                    send(0x102, ord(char))
                keys(13)

            time.sleep(.9)
            dpi = user.GetDpiForWindow(hwnd) / 96
            alpha_row = round(138*dpi) | (round(121*dpi) << 16)
            send(0x204, 0, alpha_row)
            keys(ord("N"), 39, 40, 13)
            text("thư_mục")
            assert (alpha / "thư_mục").is_dir(), list(project.rglob("*"))
            print("New > Directory created Unicode folder in alpha", flush=True)
            send(0x204, 0, alpha_row)
            keys(ord("R"), 13)
            text("old")
            text("mới")
            time.sleep(1)
            assert (alpha / "sample.xml").read_bytes() == b"\xef\xbb\xbf<old/>\r\n"
            keys(27)
            assert (beta / "sample.xml").read_bytes() == b"\xef\xbb\xbf<old/>\r\n"
            print("Dismissed preview without disk edits", flush=True)
            send(0x204, 0, alpha_row)
            keys(ord("R"), 13)
            text("old")
            text("mới")
            time.sleep(1)
            rect = wintypes.RECT()
            assert user.GetClientRect(hwnd, c.byref(rect))
            width, height = rect.right / dpi, rect.bottom / dpi
            x = (width + min(width - 40, 1150)) / 2 - 65
            y = (height - min(height - 60, 740)) / 2 + 57
            apply_button = round(x*dpi) | (round(y*dpi) << 16)
            send(0x201, 1, apply_button)
            send(0x202, 0, apply_button)
            expected = "\ufeff<mới/>\r\n".encode("utf8")
            actual = (alpha / "sample.xml").read_bytes()
            assert actual == expected, actual
            assert (beta / "sample.xml").read_bytes() == b"\xef\xbb\xbf<old/>\r\n"
            print("Applied to alpha only, preserving UTF-8 BOM and CRLF", flush=True)
            keys(27)
            send(0x201, 1, alpha_row)
            send(0x202, 0, alpha_row)
            keys(35, 13)  # End, Enter on the root file
            time.sleep(.35)
            tab = round(324*dpi) | (round(60*dpi) << 16)
            send(0x204, 0, tab)
            keys(ord("R"), 13)
            text("đã_đổi")
            renamed = project / "đã_đổi.py"
            assert renamed.read_text(encoding="utf8") == "print(42)\n", list(project.iterdir())
            assert not probe.exists()
            print("Tab menu renamed the selected file and preserved its contents", flush=True)
            send(0x10)
        finally:
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.terminate()
                proc.wait(timeout=5)


if __name__ == "__main__":
    if sys.argv[1] == "--private":
        worker(Path(sys.argv[2]).resolve(strict=True))
    else:
        sys.exit(subprocess.call([sys.executable, hidden_tests.__file__, sys.executable,
                                  str(Path(__file__).resolve()), "--private",
                                  str(Path(sys.argv[1]).resolve(strict=True))]))
