"""Cross-check native test output with OpenIDEA's menu declaration and action sources.
Run after hidden_tests.py <test binary> title_menu_navigation --nocapture.
"""
import sys
import re
from pathlib import Path
from collections import defaultdict

root = Path(__file__).resolve().parents[2]
upstream = Path(sys.argv[1]).resolve()
log = Path(sys.argv[2]).read_text(encoding="utf8")
summary = re.search(r"Menu commands available in sample project: (\d+/\d+)", log)
assert summary and "test result: ok" in log
missing = [line.removeprefix("UNBOUND Menu > ") for line in log.splitlines() if line.startswith("UNBOUND Menu > ")]
def entries(file):
    text = file.read_text(encoding="utf8")
    return {"help.showLog":"Show Log in Explorer"} | {k:v.replace(chr(92)*2,chr(92)) for k,v in re.findall(r'(?:act|hinted|toggle)\(\s*"([\w.]+)",\s*"([^"]+)"', text)}

local = entries(root / "crates/ide-host/src/menu_spec.rs")
reference = entries(upstream / "crates/ide-host/src/menu.rs")
by_label = defaultdict(set)
for key, label in {**reference, **local}.items():
    by_label[label].add(key)
sources = defaultdict(list)
for p in (upstream / "src").rglob("*.ts*"):
    rel = p.relative_to(upstream).as_posix()
    if p.suffix not in (".ts",".tsx") or any(s in rel for s in ("test","/keymaps/","/locales/","/ui/")):
        continue
    for i,line in enumerate(p.read_text(encoding="utf8").splitlines(),1):
        for key in re.findall(r'"([\w.]+)"',line):
            if key in reference:
                rank = 0 if re.search(r'\bid:\s*"',line) else 1
                sources[key].append((rank,rel,i))
def where(keys):
    refs = sorted(v for k in keys for v in sources[k])
    if not refs:
        return "No literal source match"
    rank, rel, line = refs[0]
    return ("ID" if not rank else "Reference") + " in " + rel + "#" + str(line)

out=["# Windows menu gaps", "", f"The sample project has {summary[1]} bound leaves. Entries include repeats and dynamic panels. A binding alone does not verify behavior. Unbound entries include commands requiring another context. Source matches identify files for review and do not prove upstream behavior.", "", "| Menu path | Candidate ID | OpenIDEA source |", "|---|---|---|"]
for path in missing:
    keys = by_label[path.split(" > ")[-1]]
    out.append(f"| {path} | {', '.join(sorted(keys))} | {where(keys)} |")
out.extend(["","## Upstream declarations absent from the shared spec",""])
if not reference.keys()-local.keys():
    out.append("No additional literal declarations found.")
for k in sorted(reference.keys()-local.keys()):
    out.append(f"- {k} ({reference[k]}) — {where([k])}")
(root / "MENU-GAPS.md").write_text("\n".join(out)+"\n",encoding="utf8")
print(summary[1], len(missing), "unbound entries")
