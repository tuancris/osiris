"""Windows only. Requires psutil and six trusted checkouts under the supplied directory."""
import csv
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import uuid

import psutil
from launch_timing import (P, ENUM, StartupInfo, ProcessInfo, c, kernel, user, w)


FILES = {
    "spring-petclinic": "src/main/java/org/springframework/samples/petclinic/owner/OwnerController.java",
    "laravel": "routes/web.php",
    "gin": "gin.go",
    "express": "lib/application.js",
    "flask": "src/flask/app.py",
    "ripgrep": "crates/core/main.rs",
}


def project_visible(desktop, pid, project, tab):
    title = c.create_unicode_buffer(1024)

    def check(hwnd, _):
        owner = w.DWORD()
        user.GetWindowThreadProcessId(P(hwnd), c.byref(owner))
        if owner.value == pid and user.IsWindowVisible(P(hwnd)):
            user.GetWindowTextW(P(hwnd), title, len(title))
            if (title.value.startswith(project + " ") and title.value.endswith("Osiris")
                    and tab in title.value):
                return False
            title.value = ""
        return True

    user.EnumDesktopWindows(P(desktop), ENUM(check), None)
    return bool(title.value)


def measure(exe, project, desktop, name, editor):
    with tempfile.TemporaryDirectory() as tmp:
        env = os.environ.copy()
        for key in ("APPDATA", "LOCALAPPDATA", "OSIRIS_DATA"):
            env[key] = str(Path(tmp) / key)
            os.mkdir(env[key])
        block = c.create_unicode_buffer("".join(f"{k}={v}\0" for k, v in sorted(env.items())) + "\0")
        source = project / FILES[project.name]
        tab = source.name if editor else ""
        args = [exe, source, project] if editor else [exe, project]
        cmd = c.create_unicode_buffer(subprocess.list2cmdline(args))
        si = StartupInfo(size=c.sizeof(StartupInfo), desktop=name)
        pi = ProcessInfo()
        start = time.perf_counter()
        if not kernel.CreateProcessW(str(exe), cmd, None, None, False, 0x08000400,
                                     block, str(exe.parent), c.byref(si), c.byref(pi)):
            raise c.WinError()
        try:
            while not project_visible(desktop, pi.pid, project.name, tab):
                if time.perf_counter() - start > 30:
                    raise TimeoutError(project)
                time.sleep(.005)
            ms = (time.perf_counter() - start) * 1000
            time.sleep(3)
            if not project_visible(desktop, pi.pid, project.name, tab):
                raise RuntimeError(project)
            mem = psutil.Process(pi.pid).memory_info()
            return round(ms), round(mem.rss / 2**20, 1), round(mem.private / 2**20, 1)
        finally:
            kernel.TerminateProcess(P(pi.process), 0)
            kernel.WaitForSingleObject(P(pi.process), 5000)
            kernel.CloseHandle(P(pi.process))
            kernel.CloseHandle(P(pi.thread))


def main():
    exe, root = (Path(p).resolve() for p in sys.argv[1:3])
    projects = list(FILES)
    editor = "--editor" in sys.argv[3:]
    name = "OsirisBench-" + uuid.uuid4().hex
    desktop = user.CreateDesktopW(name, None, None, 0, 0x1FF, None)
    if not desktop:
        raise c.WinError()
    try:
        out = csv.writer(sys.stdout, lineterminator="\n")
        out.writerow(["round", "project", "commit", "tracked", "window_ms", "rss_mib", "private_mib"])
        for i in range(6):
            for project in projects[i:] + projects[:i]:
                path = root / project
                def git(*args):
                    return subprocess.check_output(["git", "-C", str(path), *args])
                rev = git("rev-parse", "HEAD").decode().strip()
                count = git("ls-files", "-z").count(b"\0")
                out.writerow([i, project, rev, count, *measure(exe, path, desktop, name, editor)])
                sys.stdout.flush()
    finally:
        user.CloseDesktop(P(desktop))


if __name__ == "__main__":
    main()
