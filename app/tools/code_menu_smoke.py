"""Exercise Code commands before opening a document via a private OsirisWorkbench, without desktop input.

From the repo root run python app/tools/code_menu_smoke.py target/release/osiris.exe
"""
import ctypes as c
from ctypes import wintypes
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'app/tools'))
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
        probe.write_text("x=42\n", encoding="utf8")
        before = probe.read_bytes()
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
            def click(x,y):
                pos=round(x*dpi)|(round(y*dpi)<<16)
                send(0x201,1,pos)
                send(0x202,0,pos)
            def type_value(value):
                for ch in value:
                    send(0x102,ord(ch))
            rect=wintypes.RECT()
            assert user.GetClientRect(hwnd,c.byref(rect))
            width,height=rect.right/dpi,rect.bottom/dpi
            dw,dh=min(width-40,980),min(height-60,720)
            x=round((width-dw)/2)
            y=round((height-dh)/2)
            form=x+min(max(dw*.25,200),280)+28
            click(19,20)
            keys(*([37]*8),40)
            assert user.PostMessageW(hwnd,0x100,13,0)
            for _ in range(100):
                dlg=user.FindWindowW("#32770","Open File")
                if dlg:
                    pid=c.c_ulong()
                    user.GetWindowThreadProcessId(c.c_void_p(dlg),c.byref(pid))
                    if pid.value==proc.pid: break
                time.sleep(.1)
            else: raise AssertionError("Code > Parameter Info did not open file picker")
            user.PostMessageW(c.c_void_p(dlg),0x10,0,0)
            time.sleep(.4)
            assert probe.read_bytes()==before
            print("Code > Parameter Info with no document, cancel preserved file",flush=True)
            click(19,20)
            keys(*([37]*8),ord("D"))
            assert user.PostMessageW(hwnd,0x100,13,0)
            for _ in range(100):
                dlg=user.FindWindowW("#32770","Open File")
                if dlg:
                    pid=c.c_ulong()
                    user.GetWindowThreadProcessId(c.c_void_p(dlg),c.byref(pid))
                    if pid.value==proc.pid: break
                time.sleep(.1)
            else: raise AssertionError("Duplicate Line did not open file picker")
            time.sleep(.3)
            edit=[]
            @c.WINFUNCTYPE(c.c_int,c.c_void_p,c.c_ssize_t)
            def visit(w,l):
                buf=c.create_unicode_buffer(256)
                user.GetClassNameW(c.c_void_p(w),buf,256)
                if buf.value=='Edit' and user.IsWindowVisible(c.c_void_p(w)): edit.append(w)
                return 1
            user.EnumChildWindows(c.c_void_p(dlg),visit,0)
            assert len(edit)==1,edit
            assert user.SendMessageW(c.c_void_p(edit[0]),12,0,c.c_wchar_p(str(probe)))
            user.PostMessageW(c.c_void_p(dlg),273,1,0)
            time.sleep(2)
            assert not user.IsWindow(c.c_void_p(dlg)), 123
            click(19,20)
            keys(ord("S"),ord("S"))
            user.PostMessageW(hwnd,0x100,13,0)
            time.sleep(1)
            assert probe.read_text().splitlines()==["x=42","x=42"],probe.read_bytes()
            print("Code > Duplicate Line > Open File > Save All wrote two identical lines",flush=True)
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
