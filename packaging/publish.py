"""Publish an Osiris release: Windows only, or with --mac once its macOS workflow run has finished.

usage: publish.py X.Y.Z [--since A.B.C] [--mac] [--dispatch] [--wait] [--run ID[,ID]]
  --since     release notes also cover the unpublished versions after A.B.C
  --dispatch  start macos.yml for the tag on ARM and Intel runners and exit
  --wait      poll until a macOS run of the tag's commit succeeds
  --run       use these runs of the tag instead (first success wins), e.g. from another runner type
Needs target/dist/Osiris-X.Y.Z-windows-x64-setup.exe(.sha256).
"""
import hashlib, io, json, re, subprocess, sys, time, urllib.error, urllib.request, zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = "https://api.github.com/repos/tuancris/osiris"
NOWIN = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def git(*args, text=None):
    return subprocess.run(["git", *args], cwd=ROOT, input=text, text=True, encoding="utf-8",
                          capture_output=True, check=True, creationflags=NOWIN).stdout


cred = git("credential", "fill", text="protocol=https\nhost=github.com\n\n")
TOKEN = re.search(r"^password=(.+)$", cred, re.M)[1]


class NoAuthRedirect(urllib.request.HTTPRedirectHandler):
    """Artifact downloads redirect to blob storage, which must not see the token."""
    def redirect_request(self, *a):
        r = super().redirect_request(*a)
        if r:
            r.remove_header("Authorization")
        return r


OPENER = urllib.request.build_opener(NoAuthRedirect)


def call(url, method="GET", data=None, ctype="application/json", raw=False):
    if data is not None and not isinstance(data, bytes):
        data = json.dumps(data).encode()
    req = urllib.request.Request(url if url.startswith("http") else REPO + url, data, method=method, headers={
        "Authorization": f"Bearer {TOKEN}", "Accept": "application/vnd.github+json",
        "Content-Type": ctype, "User-Agent": "osiris-release"})
    for attempt in range(5):
        try:
            with OPENER.open(req, timeout=600) as r:
                body = r.read()
            return body if raw else json.loads(body or b"null")
        except urllib.error.HTTPError as e:
            if e.code < 500 or method != "GET":
                sys.exit(f"{method} {url}: {e.code} {e.read()[:400]}")
        except OSError:
            if method != "GET" or attempt == 4:
                raise
        time.sleep(20)
    sys.exit(f"{url}: gave up")


version = sys.argv[1]
tag = "v" + version
if "--dispatch" in sys.argv:
    wf = (ROOT / ".github/workflows/macos.yml").read_text("utf-8")
    name = re.search(r"workflow_dispatch:\s*\n\s*inputs:\s*\n\s*(\w+):", wf)
    # GitHub is at times out of ARM runners: both kinds build, the first to finish is published.
    for runner in ("macos-15", "macos-15-intel"):
        call("/actions/workflows/macos.yml/dispatches", "POST",
             {"ref": "main", "inputs": {name[1]: tag, "runner": runner}})
    sys.exit(print("dispatched", tag))

MAC = "--mac" in sys.argv
since = sys.argv[sys.argv.index("--since") + 1] if "--since" in sys.argv else None
files = {}


def mac_files():
    commit = git("rev-list", "-n1", tag).strip()
    ids = sys.argv[sys.argv.index("--run") + 1].split(",") if "--run" in sys.argv else []
    while True:
        if ids:
            runs = [call(f"/actions/runs/{i}") for i in ids]
        else:
            runs = [r for r in call("/actions/runs?per_page=20")["workflow_runs"]
                    if r["head_sha"] == commit and "macos" in r["path"]]
        good = [r for r in runs if r["conclusion"] == "success"]
        if good or (runs and all(r["status"] == "completed" for r in runs)):
            break
        if "--wait" not in sys.argv:
            sys.exit("macOS run not finished")
        time.sleep(60)
    if not good:
        sys.exit(f"macOS run {runs[0]['conclusion']}: {runs[0]['html_url']}")
    for r in runs:
        if r["status"] != "completed":
            call(f"/actions/runs/{r['id']}/cancel", "POST")
    runs = good

    for a in call(f"/actions/runs/{runs[0]['id']}/artifacts")["artifacts"]:
        if a["name"].startswith("slice-"):
            continue
        z = zipfile.ZipFile(io.BytesIO(call(a["archive_download_url"], raw=True)))
        for n in z.namelist():
            if n.endswith((".dmg", ".dmg.sha256")):
                files[n.split("/")[-1]] = z.read(n)


if MAC:
    mac_files()
for p in (ROOT / "target/dist").glob(f"Osiris-{version}-windows-x64-setup.exe*"):
    files[p.name] = p.read_bytes()
want = {f"Osiris-{version}-{s}{x}" for s in ["windows-x64-setup.exe"] + ["macos-universal.dmg"] * MAC for x in ("", ".sha256")}
if set(files) != want:
    sys.exit(f"files differ: {sorted(files)}")
for n in want:
    if not n.endswith(".sha256") and hashlib.sha256(files[n]).hexdigest() not in files[n + ".sha256"].decode().lower():
        sys.exit(f"checksum mismatch: {n}")

notes = (ROOT / "WHATS_NEW.md").read_text("utf-8")
sections = re.findall(r"^## (\d+\.\d+\.\d+)[^\n]*\n(.*?)(?=^## \d|\Z)", notes, re.M | re.S)
num = lambda v: tuple(map(int, v.split(".")))
body = [(v, t.strip()) for v, t in sections if v == version or (since and num(since) < num(v) < num(version))]
if not body or body[0][0] != version:
    sys.exit("no WHATS_NEW section")
body = "\n\n".join(t if v == version else f"## Also new since {since} ({v})\n\n{t}" for v, t in body)
if "--dry-run" in sys.argv:
    sys.exit(print(sorted(files), body, sep="\n"))
rel = next((r for r in call("/releases?per_page=20") if r["tag_name"] == tag), None)
if rel and not rel["draft"]:
    sys.exit("already public")
rel = rel or call("/releases", "POST", {"tag_name": tag, "name": f"Osiris {version}", "body": body, "draft": True})
for a in rel["assets"]:
    call(f"/releases/assets/{a['id']}", "DELETE")
for n, b in files.items():
    call(rel["upload_url"].split("{")[0] + "?name=" + n, "POST", b, "application/octet-stream")
got = {a["name"]: a for a in call(f"/releases/{rel['id']}")["assets"]}
for n, b in files.items():
    if got[n]["size"] != len(b) or got[n].get("digest") not in (None, "sha256:" + hashlib.sha256(b).hexdigest()):
        sys.exit(f"upload mismatch: {n}")
out = call(f"/releases/{rel['id']}", "PATCH", {"draft": False, "make_latest": "true"})
print("published", out["html_url"], "latest =", call("/releases/latest")["tag_name"])
