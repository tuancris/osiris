"""Exercise New, Save All, templates, macro replay and SSH settings via a private OsirisWorkbench, without desktop input.

From the repo root run python app/tools/title_menu_smoke.py target/release/osiris.exe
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
        probe.write_text("x=42\n", encoding="utf8")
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
            keys(39,ord("F"),13)
            text("menu_đẹp.py")
            created=project/"menu_đẹp.py"
            assert created.is_file(),list(project.iterdir())
            print("File > New > File created a Unicode name",flush=True)
            type_value("x=42")
            click(19,20)
            keys(ord("S"),ord("S"),13)
            assert created.read_bytes().strip()==b"x=42",created.read_bytes()
            print("File > Save All wrote editor buffer",flush=True)
            def macro(*steps):
                click(19,20)
                keys(*([37]*11),ord("M"),39,*steps,13)
                time.sleep(.2)
            macro()
            type_value("q")
            macro(40)
            if os.environ.get("OSIRIS_QA_BLANK_MACRO"):
                keys(13)
            else:
                text('qamacro')
                assert any(b"qamacro" in f.read_bytes() for f in root.rglob("state.ini"))
            macro(40,40)
            click(19,20)
            keys(ord("S"),ord("S"),13)
            assert created.read_bytes().strip()==b"x=42qq",created.read_bytes()
            print("Edit > Macros recorded and replayed text",flush=True)
            click(19,20)
            keys(ord("S"),ord("S"),ord("S"),13,13)
            time.sleep(.35)
            template=root/"APPDATA"/"Osiris"/"fileTemplates"/created.name
            assert template.read_bytes()==created.read_bytes()
            print("File > Save File as Template preserves text",flush=True)
            def config():
                click(20,20)
                keys(37,37,37,ord('S'),ord('S'),13)
                time.sleep(.35)
            config()
            click(form+15,y+97)
            type_value("Odoo QA")
            keys(9)
            type_value("127.0.0.1")
            keys(9)
            type_value("2222")
            keys(9)
            type_value("dev")
            click(form+168,y+341)
            keys(40,13)
            click(form+164,y+375)
            type_value("mock-private-password")
            keys(13)
            time.sleep(.45)
            settings=root/"APPDATA"/"Osiris"/"settings.toml"
            assert settings.exists(),(width,height,list(root.rglob("settings.toml")))
            saved=settings.read_text(encoding="utf8")
            for value in ["Odoo QA","127.0.0.1","2222","dev","password"]:
                assert value in saved,(value,saved[:600])
            assert "mock-private-password" not in saved
            print("Tools / SSH Configurations saved host, port, name, user and auth, no plaintext password",flush=True)
            config()
            click(form+48,y+97)
            keys(27)
            time.sleep(.2)
            assert settings.read_text(encoding="utf8")==saved
            config()
            click(form+48,y+97)
            keys(13)
            time.sleep(.2)
            assert 'Odoo QA' not in settings.read_text(encoding="utf8")
            print("Cancel preserved the configuration and OK removed it",flush=True)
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
