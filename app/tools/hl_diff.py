"""Compare Osiris token colours with OpenIDEA's (hl.json rendered in a browser, osiris-hl.json from `dump_colours`)."""
import json, re, sys
base = sys.argv[1] if len(sys.argv) > 1 else "C:/oiref"
only = sys.argv[2:]
ref = json.load(open(base + "/hl.json", encoding="utf8")); mine = json.load(open(base + "/osiris-hl.json", encoding="utf8"))
FG = "bcbec4"
hexc = lambda c: FG if c == "rgb(255, 255, 255)" else "%02x%02x%02x" % tuple(int(x) for x in re.findall(r"\d+", c)[:3])
total = bad = 0
for f, v in ref.items():
    if only and f.split(".")[1] not in only: continue
    cols = {}
    for l, a, b, c, k in mine.get(f, []):
        for x in range(a, b): cols[l, x] = (c, k)
    n = m = 0; rows = {}
    for l, spans in enumerate(v["lines"]):
        x = 0
        for text, color, *_ in spans:
            want = hexc(color); run = ""
            for ch in text:
                got, kind = cols.get((l, x), (FG, "-"))
                if ch.strip():
                    n += 1
                    if got != want: m += 1; run += ch
                x += 1
            if run: rows.setdefault((want, got, kind), []).append(run)
    total += n; bad += m
    print(f"{f}: {100 - 100 * m / max(n, 1):.1f}% match")
    if only or m:
        for (w, g, k), t in sorted(rows.items(), key=lambda r: -len(r[1])): print(f"   want {w} got {g} {k}: {len(t)}x", " ".join(dict.fromkeys(t))[:110])
print(f"TOTAL {100 - 100 * bad / total:.1f}%")
