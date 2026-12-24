"""Lists the latest workflow runs with their jobs: runs.py [count]"""
import json, re, subprocess, sys, urllib.request
cred = subprocess.run(["git", "credential", "fill"], input="protocol=https\nhost=github.com\n\n", text=True, capture_output=True, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).stdout
tok = re.search(r"^password=(.+)$", cred, re.M)[1]
def get(u):
    r = urllib.request.Request("https://api.github.com/repos/tuancris/osiris" + u, headers={"Authorization": "Bearer " + tok, "User-Agent": "osiris-release"})
    return json.load(urllib.request.urlopen(r, timeout=60))
for r in get(f"/actions/runs?per_page={sys.argv[1] if len(sys.argv) > 1 else 4}")["workflow_runs"]:
    print(r["id"], r["head_branch"], r["head_sha"][:7], r["status"], r["conclusion"], r["created_at"])
    for j in get(f"/actions/runs/{r['id']}/jobs")["jobs"]:
        step = next((s["name"] for s in j["steps"] if s["status"] == "in_progress"), "")
        print("   ", j["name"], j["labels"], j["status"], j["conclusion"], j["started_at"], step)
