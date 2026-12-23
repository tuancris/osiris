"""Compares language servers on one project: startup, completion latency, results and RAM.

    python packaging/windows/lsp_bench.py [--extra <import dir>] <project> <file.py> <server exe> [args...]

Read-only on the project. Prints one line per probe; stops after about a minute.
"""
import json, pathlib, subprocess, sys, threading, time, queue, re

extra = []
if sys.argv[1] == "--extra":
    extra = [sys.argv[2]]
    del sys.argv[1:3]
root, file, *cmd = sys.argv[1:]
root, file = pathlib.Path(root), pathlib.Path(file)
p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=root, creationflags=0x08000000)
inbox, nid = queue.Queue(), 0

def reader():
    while True:
        n = 0
        while (line := p.stdout.readline().strip()):
            if line.lower().startswith(b"content-length"):
                n = int(line.split(b":")[1])
        if not n:
            return
        inbox.put(json.loads(p.stdout.read(n)))

threading.Thread(target=reader, daemon=True).start()

def send(m):
    b = json.dumps({"jsonrpc": "2.0", **m}).encode()
    p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(b) + b)
    p.stdin.flush()

def ask(method, params, timeout=40):
    global nid
    nid += 1
    t = time.perf_counter()
    send({"id": nid, "method": method, "params": params})
    while True:
        m = inbox.get(timeout=max(0.1, timeout - (time.perf_counter() - t)))
        if "method" in m and "id" in m:
            r = [None] * len(m["params"].get("items", [])) if m["method"] == "workspace/configuration" else None
            if r is not None:
                r = [{"analysis": {"diagnosticMode": "openFilesOnly", "autoSearchPaths": True, "typeCheckingMode": "standard", "extraPaths": extra}, "configuration": {"environment": {"extra-paths": extra, "python": str(root / ".venv")}}, "extraPaths": extra} for _ in r]
            send({"id": m["id"], "result": r})
        elif m.get("id") == nid:
            return m.get("result"), (time.perf_counter() - t) * 1000

def tree(pid):
    out = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Process | % { \"$($_.ProcessId) $($_.ParentProcessId) $($_.WorkingSetSize) $($_.PrivatePageCount)\" }"], capture_output=True, text=True, creationflags=0x08000000).stdout
    rows = [tuple(map(int, l.split())) for l in out.splitlines() if len(l.split()) == 4]
    ids = {pid}
    for _ in range(5):
        ids |= {r[0] for r in rows if r[1] in ids}
    return sum(r[2] for r in rows if r[0] in ids) / 2**20, sum(r[3] for r in rows if r[0] in ids) / 2**20

uri = file.as_uri()
_, ms = ask("initialize", {"processId": None, "rootUri": root.as_uri(), "initializationOptions": {"configuration": {"environment": {"extra-paths": extra, "python": str(root / ".venv")}}, "pyrefly": {"extraPaths": extra}}, "workspaceFolders": [{"uri": root.as_uri(), "name": root.name}],
    "capabilities": {"workspace": {"configuration": True}, "textDocument": {"completion": {"completionItem": {"snippetSupport": True, "labelDetailsSupport": True, "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]}}}, "hover": {"contentFormat": ["markdown"]}}}})
print(f"initialize {ms:.0f} ms")
send({"method": "initialized", "params": {}})
text = file.read_text("utf-8")
probe = text.rstrip("\n") + "\n\n    def _osiris_probe(self):\n        record = self.env\n"
lines = lambda s: s.count("\n")
send({"method": "textDocument/didOpen", "params": {"textDocument": {"uri": uri, "languageId": "python", "version": 1, "text": probe}}})
version = 1
def complete(tail, name):
    global version
    version += 1
    t = probe + tail
    send({"method": "textDocument/didChange", "params": {"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": t}]}})
    try:
        r, ms = ask("textDocument/completion", {"textDocument": {"uri": uri}, "position": {"line": lines(t), "character": len(t.rsplit("\n", 1)[1])}, "context": {"triggerKind": 1}})
    except queue.Empty:
        return print(f"{name}: no answer")
    items = r if isinstance(r, list) else (r or {}).get("items", [])
    sample = [i["label"] for i in items if not i["label"].startswith("_")][:6]
    auto = [i for i in items if i.get("additionalTextEdits") or "import" in json.dumps(i.get("labelDetails") or i.get("detail") or "").lower()]
    print(f"{name}: {ms:.0f} ms, {len(items)} items, auto-import {len(auto)}, {sample}")
complete("        self.", "self. (first)")
complete("        self.env.", "self.env.")
complete("        fields.", "fields.")
complete("        defaultdi", "auto-import defaultdi")
complete("        defaultdi", "auto-import again")
complete("        self.", "self. (warm)")
ws, priv = tree(p.pid)
print(f"RAM working set {ws:.0f} MB, private {priv:.0f} MB")
time.sleep(8)
ws, priv = tree(p.pid)
print(f"RAM after 8 s: working set {ws:.0f} MB, private {priv:.0f} MB")
subprocess.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], capture_output=True, creationflags=0x08000000)
