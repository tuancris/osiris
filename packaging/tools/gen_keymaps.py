"""Generates app/src/win/keymap/data.rs from OpenIDEA's keymaps and action registry.

usage: python packaging/tools/gen_keymaps.py <openidea checkout> [out.rs]

* src/platform/keymaps/<preset>.ts: every bundled keymap, item by item (`...spread`,
  `"id": [bindings]`, shared `const` arrays). The Rust side merges them with JavaScript's
  object semantics (a later value replaces an earlier one in its original position), so
  the order the dispatcher sees ("later bindings win") is the same as OpenIDEA's.
* src/**/*.ts(x): `{ id: "...", title: "...", category: "...", icon: "..." }` action
  registrations: titles, categories (Keymap tree groups) and icons of the actions.
* src/platform/keymaps/ideaParity.test.ts: the IDEA parity table, ported as a Rust test.
"""
import json, os, re, sys

ROOT = sys.argv[1]
OUT = sys.argv[2] if len(sys.argv) > 2 else os.path.join(os.path.dirname(__file__), "..", "..", "app", "src", "win", "keymap", "data.rs")
KEYMAPS = os.path.join(ROOT, "src", "platform", "keymaps")

# PRESET_TITLES order (keymap.ts): the order of the Keymap menu and the Keymap page selector.
PRESETS = [
    ("intellij-macos", "macOS", "intellijMacos"),
    ("intellij-classic-macos", "IntelliJ IDEA Classic", "intellijClassicMacos"),
    ("intellij-windows", "Windows", "intellijWindows"),
    ("vscode-macos", "VS Code (macOS)", "vscodeMacos"),
    ("vscode-windows", "VS Code (Windows)", "vscodeWindows"),
    ("eclipse-macos", "Eclipse (macOS)", "eclipseMacos"),
    ("eclipse-windows", "Eclipse", "eclipseWindows"),
    ("netbeans-macos", "NetBeans (macOS)", "netbeansMacos"),
    ("netbeans-windows", "NetBeans", "netbeansWindows"),
    ("visualstudio-macos", "Visual Studio (macOS)", "visualStudioMacos"),
    ("visualstudio-windows", "Visual Studio", "visualStudioWindows"),
    ("resharper-macos", "ReSharper (macOS)", "resharperMacos"),
    ("resharper-windows", "ReSharper", "resharperWindows"),
]
VAR_TO_ID = {v: i for i, _, v in PRESETS}


def strip_comments(src):
    """Removes // and /* */ comments outside string literals."""
    out, i, n = [], 0, len(src)
    while i < n:
        c = src[i]
        if c in "\"'`":
            j = i + 1
            while j < n and src[j] != c:
                j += 2 if src[j] == "\\" else 1
            out.append(src[i:j + 1])
            i = j + 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):
            j = src.find("*/", i + 2)
            i = n if j < 0 else j + 2
        else:
            out.append(c)
            i += 1
    return "".join(out)


def js_string(s):
    return json.loads('"' + s[1:-1].replace('\\"', '"').replace('"', '\\"') + '"') if s[0] == '"' else s[1:-1]


def array_of(text, consts):
    text = text.strip()
    if text in consts:
        return consts[text]
    if not text.startswith("["):
        raise ValueError(f"unsupported value: {text[:60]}")
    return [js_string(m.group(0)) for m in re.finditer(r'"(?:[^"\\]|\\.)*"', text)]


def split_top(body):
    """Splits an object/array body at top-level commas."""
    parts, depth, cur, i = [], 0, [], 0
    while i < len(body):
        c = body[i]
        if c in "\"'`":
            j = i + 1
            while j < len(body) and body[j] != c:
                j += 2 if body[j] == "\\" else 1
            cur.append(body[i:j + 1])
            i = j + 1
            continue
        if c in "[{(":
            depth += 1
        elif c in "]})":
            depth -= 1
        if c == "," and depth == 0:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(c)
        i += 1
    if "".join(cur).strip():
        parts.append("".join(cur))
    return [p.strip() for p in parts if p.strip()]


def matching(src, start):
    """Index of the bracket closing the one at `start`."""
    depth, i = 0, start
    while i < len(src):
        c = src[i]
        if c in "\"'`":
            j = i + 1
            while j < len(src) and src[j] != c:
                j += 2 if src[j] == "\\" else 1
            i = j + 1
            continue
        if c in "[{(":
            depth += 1
        elif c in "]})":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    raise ValueError("unbalanced")


def parse_preset(path):
    src = strip_comments(open(path, encoding="utf-8").read())
    consts = {}
    for m in re.finditer(r"^const (\w+) = (\[[^\]]*\]);", src, re.M):
        consts[m.group(1)] = array_of(m.group(2), {})
    m = re.search(r"export const (\w+): Record<string, string\[\]> = \{", src)
    body_start = m.end() - 1
    body = src[body_start + 1:matching(src, body_start)]
    items = []
    for part in split_top(body):
        if part.startswith("..."):
            name = part[3:].strip()
            if name == "translated":  # vscode-windows: vscodeMacos with ⌘ read as Ctrl
                assert "withCtrl" in src
                items.append(("spread_ctrl", "vscode-macos"))
            else:
                items.append(("spread", VAR_TO_ID[name]))
            continue
        k, v = part.split(":", 1)
        items.append(("bind", js_string(k.strip()), array_of(v, consts)))
    return items


def rs(s):
    return json.dumps(s, ensure_ascii=False)


# ---------------------------------------------------------------------------------- actions

def top_level_keys(obj):
    """`key: value` pairs at the top level of an object literal body."""
    out = {}
    for part in split_top(obj):
        m = re.match(r"([A-Za-z_]\w*)\s*:\s*(.*)$", part, re.S)
        if m:
            out[m.group(1)] = m.group(2).strip()
        elif re.match(r"^[A-Za-z_]\w*\s*\(", part):  # method shorthand: run() { ... }
            out[part.split("(")[0].strip()] = "fn"
    return out


def literal(v):
    """A plain or tx-tagged string literal, else None."""
    v = v.strip()
    m = re.match(r'^(?:tx\s*\(\s*)?("(?:[^"\\]|\\.)*")\s*\)?$', v)
    if m:
        return js_string(m.group(1))
    m = re.match(r"^(?:tx\s*)?(`[^`]*`)$", v)
    if m:
        return m.group(1)[1:-1]
    return None


def scan_actions(preset_ids):
    actions = {}
    for dirpath, _, files in os.walk(os.path.join(ROOT, "src")):
        for f in files:
            if not f.endswith((".ts", ".tsx")) or ".test." in f or "__tests__" in dirpath:
                continue
            path = os.path.join(dirpath, f)
            src = strip_comments(open(path, encoding="utf-8").read())
            for m in re.finditer(r"[{,]\s*id:\s*(\"[^\"]+\"|`[^`]+`)", src):
                # The enclosing object: back to its `{`.
                depth, i = 0, m.start()
                while i >= 0:
                    c = src[i]
                    if c == "}":
                        depth += 1
                    elif c == "{":
                        if depth == 0:
                            break
                        depth -= 1
                    i -= 1
                if i < 0:
                    continue
                try:
                    end = matching(src, i)
                except ValueError:
                    continue
                keys = top_level_keys(src[i + 1:end])
                if "id" not in keys or "title" not in keys or not ("run" in keys or "category" in keys):
                    continue
                title = literal(keys["title"])
                ident = keys["id"]
                if title is None:
                    continue
                cat = literal(keys.get("category", '""')) or ""
                icon = literal(keys.get("icon", '""')) or ""
                hidden = keys.get("hidden", "false").startswith("true")
                ids = []
                if ident.startswith("`"):
                    tmpl = ident[1:-1]
                    if "${" not in tmpl:
                        ids = [(tmpl, title)]
                    else:
                        rx = re.escape(tmpl)
                        rx = "^" + re.sub(r"\\\$\\\{[^}]*\\\}", "(.+)", rx) + "$"
                        for pid in sorted(preset_ids):
                            mm = re.match(rx, pid)
                            if mm:
                                t = re.sub(r"\$\{[^}]*\}", mm.group(1), title)
                                ids.append((pid, t))
                else:
                    ids = [(js_string(ident), title)]
                for aid, t in ids:
                    if "${" in t:
                        continue
                    prev = actions.get(aid)
                    # The first registration with a category wins (later ones are usually aliases).
                    if prev and (prev[1] or not cat):
                        continue
                    actions[aid] = (t, cat, icon, hidden)
    return actions


def parity_rows():
    src = open(os.path.join(KEYMAPS, "ideaParity.test.ts"), encoding="utf-8").read()
    src = strip_comments(src)
    rows = []
    for m in re.finditer(r'^\s*\["([^"]+)", (\[[^\]]*\]), (\[[^\]]*\])\],?\s*$', src, re.M):
        rows.append((m.group(1), array_of(m.group(2), {}), array_of(m.group(3), {})))
    order = re.findall(r'order\(km, "([^"]+)", "([^"]+)"\)', src)
    return rows, order


def main():
    presets = {pid: parse_preset(os.path.join(KEYMAPS, pid + ".ts")) for pid, _, _ in PRESETS}
    preset_ids = {it[1] for items in presets.values() for it in items if it[0] == "bind"}
    actions = scan_actions(preset_ids)
    rows, order = parity_rows()
    w = []
    w.append("//! @generated by `python packaging/tools/gen_keymaps.py <openidea>` from OpenIDEA's\n")
    w.append("//! `src/platform/keymaps/*.ts` and action registrations. Do not edit by hand.\n")
    w.append("#![allow(clippy::all)]\n\n")
    w.append("/// One item of a preset's object literal, in source order.\n")
    w.append("pub enum Item {\n    /// `...otherPreset`\n    Spread(&'static str),\n")
    w.append("    /// `...translated`: the preset with ⌘ read as Ctrl (VS Code for Windows).\n    SpreadCtrl(&'static str),\n")
    w.append("    /// `\"action.id\": [bindings]`\n    Bind(&'static str, &'static [&'static str]),\n}\n\n")
    w.append("/// (id, title shown in menus, items) in OpenIDEA's `PRESET_TITLES` order.\n")
    w.append("pub static PRESETS: &[(&str, &str, &[Item])] = &[\n")
    for pid, title, _ in PRESETS:
        w.append(f"    ({rs(pid)}, {rs(title)}, &[\n")
        for it in presets[pid]:
            if it[0] == "spread":
                w.append(f"        Item::Spread({rs(it[1])}),\n")
            elif it[0] == "spread_ctrl":
                w.append(f"        Item::SpreadCtrl({rs(it[1])}),\n")
            else:
                keys = ", ".join(rs(k) for k in it[2])
                w.append(f"        Item::Bind({rs(it[1])}, &[{keys}]),\n")
        w.append("    ]),\n")
    w.append("];\n\n")
    w.append("/// (id, title, category, icon, hidden) of OpenIDEA's registered actions.\n")
    w.append("pub static ACTIONS: &[(&str, &str, &str, &str, bool)] = &[\n")
    for aid in sorted(actions):
        t, cat, icon, hidden = actions[aid]
        w.append(f"    ({rs(aid)}, {rs(t)}, {rs(cat)}, {rs(icon)}, {'true' if hidden else 'false'}),\n")
    w.append("];\n\n")
    w.append("/// `ideaParity.test.ts`: (id, IDEA macOS keys, IDEA Windows keys).\n#[cfg(test)]\n")
    w.append("pub static IDEA_PARITY: &[(&str, &[&str], &[&str])] = &[\n")
    for aid, mac, win in rows:
        w.append(f"    ({rs(aid)}, &[{', '.join(rs(k) for k in mac)}], &[{', '.join(rs(k) for k in win)}]),\n")
    w.append("];\n\n")
    w.append("/// `ideaParity.test.ts`: scoped actions come later and win shared keys.\n#[cfg(test)]\n")
    w.append("pub static IDEA_ORDER: &[(&str, &str)] = &[\n")
    for a, b in order:
        w.append(f"    ({rs(a)}, {rs(b)}),\n")
    w.append("];\n")
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        f.write("".join(w))
    print(f"{OUT}: {len(PRESETS)} presets, {len(actions)} actions, {len(rows)} parity rows, {len(order)} order checks")


main()
