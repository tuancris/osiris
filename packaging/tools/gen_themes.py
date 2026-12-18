"""Resolves OpenIDEA's src/styles/tokens.css into Osiris Theme constants.

usage: python gen_themes.py <openidea>/src/styles/tokens.css
Prints Rust `Theme` constants for every built-in theme, so app/src/theme.rs can be
regenerated (or diffed) whenever the design tokens change."""
import re, sys

css = open(sys.argv[1], encoding="utf-8").read()
css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
blocks = []
for m in re.finditer(r"([^{}]+)\{([^{}]*)\}", css):
    sel = " ".join(m.group(1).split())
    if sel.startswith("@") or "font-face" in sel:
        continue
    decls = {}
    for d in m.group(2).split(";"):
        if ":" in d and d.strip().startswith("--"):
            k, v = d.split(":", 1)
            decls[k.strip()] = " ".join(v.split())
    blocks.append(([s.strip() for s in sel.split(",")], decls))

def matches(sel, attrs):
    if not sel.startswith(":root"):
        return False
    rest = sel[len(":root"):]
    if ":not(" in rest:
        return False
    for a in re.findall(r"\[([^\]]+)\]", rest):
        if "=" in a:
            k, v = a.split("=", 1)
            if attrs.get(k) != v.strip('"'):
                return False
        elif a not in attrs:
            return False
    return re.sub(r"\[[^\]]+\]", "", rest) == ""

def env_for(attrs):
    env = {}
    for sels, decls in blocks:
        if any(matches(s, attrs) for s in sels):
            env.update(decls)
    return env

def hexrgba(s):
    s = s.strip()
    if s.startswith("#"):
        h = s[1:]
        if len(h) == 3: h = "".join(c * 2 for c in h) + "ff"
        elif len(h) == 6: h += "ff"
        elif len(h) == 4: h = "".join(c * 2 for c in h)
        return int(h, 16)
    m = re.match(r"rgba?\(([^)]*)\)", s)
    if m:
        p = [x.strip() for x in re.split(r"[ ,/]+", m.group(1)) if x.strip()]
        r, g, b = (int(float(x)) for x in p[:3])
        a = p[3] if len(p) > 3 else "1"
        a = float(a[:-1]) / 100 if a.endswith("%") else float(a)
        return (r << 24) | (g << 16) | (b << 8) | round(a * 255)
    if s == "transparent":
        return 0
    return None

def split_args(s):
    out, depth, cur = [], 0, ""
    for c in s:
        if c == "(": depth += 1
        if c == ")": depth -= 1
        if c == "," and depth == 0:
            out.append(cur); cur = ""
        else:
            cur += c
    out.append(cur)
    return [x.strip() for x in out]

def resolve(v, env, depth=0):
    if depth > 30:
        return None
    v = v.strip()
    m = re.fullmatch(r"var\((--[\w-]+)(?:\s*,\s*(.*))?\)", v)
    if m:
        if m.group(1) in env:
            return resolve(env[m.group(1)], env, depth + 1)
        return resolve(m.group(2), env, depth + 1) if m.group(2) else None
    m = re.fullmatch(r"color-mix\(in srgb,(.*)\)", v)
    if m:
        a, b = split_args(m.group(1))[:2]
        def part(x):
            mm = re.fullmatch(r"(.*?)\s+([\d.]+)%", x)
            return (mm.group(1), float(mm.group(2)) / 100) if mm else (x, None)
        (ca, pa), (cb, pb) = part(a), part(b)
        if pa is None and pb is None: pa = 0.5
        if pa is None: pa = 1 - pb
        ca, cb = resolve(ca, env, depth + 1), resolve(cb, env, depth + 1)
        if ca is None or cb is None: return None
        ch = lambda c, s: (c >> s) & 0xff
        aa, ab = ch(ca, 0) / 255, ch(cb, 0) / 255
        alpha = aa * pa + ab * (1 - pa)
        if alpha == 0: return 0
        out = 0
        for s in (24, 16, 8):
            x = (ch(ca, s) * aa * pa + ch(cb, s) * ab * (1 - pa)) / alpha
            out |= round(x) << s
        return out | round(alpha * 255)
    return hexrgba(v)

FIELDS = [
    ("input_bg", "--bg-field"), ("button_bg", "--bg-control"), ("frame", "--bg-frame"), ("island", "--bg-island"),
    ("elev", "--bg-elev"), ("popup", "--bg-popup"), ("border", "--border"), ("border_popup", "--border-popup"),
    ("fg", "--fg"), ("fg_strong", "--fg-strong"), ("fg_secondary", "--fg-secondary"), ("fg_muted", "--fg-muted"),
    ("fg_faint", "--fg-faint"), ("accent", "--accent"), ("tree_selected", "--bg-tree-selected"),
    ("tree_selected_inactive", "--bg-tree-selected-inactive"), ("tree_hover", "--bg-tree-hover"),
    ("toolbar_hover", "--bg-toolbar-hover"), ("toolbar_pressed", "--bg-toolbar-pressed"),
    ("stripe_selected", "--bg-stripe-selected"), ("tab_selected", "--bg-tab-selected"),
    ("tab_selected_inactive", "--bg-tab-selected-inactive"), ("tab_border_inactive", "--border-tab-selected-inactive"),
    ("tab_hover", "--bg-tab-hover"),
    ("scrollbar_thumb", "--scrollbar-thumb"), ("scrollbar_thumb_hover", "--scrollbar-thumb-hover"),
    ("fg_editor", "--fg-editor"), ("caret", "--caret"), ("line_number", "--fg-line-number"),
    ("line_number_current", "--fg-line-number-current"), ("current_line", "--bg-current-line"),
    ("selection", "--bg-editor-selection"), ("selection_inactive", "--bg-editor-selection-inactive"),
    ("search_result", "--bg-text-search-result"), ("matched_brace", "--bg-matched-brace"),
    ("indent_guide", "--border-indent-guide"), ("danger", "--danger"), ("warning", "--warning"),
    ("success", "--success"), ("link", "--link"), ("vcs_modified", "--vcs-modified"), ("tooltip", "--bg-tooltip"),
]
SYN = ["--syn-keyword", "--syn-string", "--syn-escape", "--syn-escape", "--syn-regexp", "--syn-constant",
       "--syn-number", "--syn-constant", "--syn-comment", "--syn-doc-comment", "--syn-function",
       "--syn-function-call", "--syn-builtin", "--syn-type", "--syn-namespace", "--syn-variable", "--syn-self",
       "--syn-property", "--syn-decorator", "--syn-attribute", "--syn-variable", "--syn-tag", "--syn-punct",
       "--syn-punct", "--syn-param", "--syn-shell-command"]
SYN_NAMES = ["Keyword", "String", "StringSpecial", "Escape", "Regexp", "Atom", "Number", "Constant", "Comment",
             "DocComment", "Function", "FunctionCall", "Builtin", "Type", "Namespace", "Variable", "SelfVariable",
             "Property", "Attribute", "Macro", "Label", "Tag", "Operator", "Punctuation", "Parameter", "Command"]

THEMES = [
    ("DARK", True, {}),
    ("LIGHT", False, {"data-theme": "light"}),
    ("HIGH_CONTRAST", True, {"data-theme": "dark-hc"}),
    ("SOLARIZED_LIGHT", False, {"data-theme": "light", "data-color-theme": "solarized-light"}),
    ("SOLARIZED_DARK", True, {"data-theme": "dark", "data-color-theme": "solarized-dark"}),
]

only = sys.argv[2:] or [t[0] for t in THEMES]
for name, dark, attrs in THEMES:
    if name not in only:
        continue
    env = env_for(attrs)
    print(f"    pub const {name}: Theme = Theme {{\n        dark: {str(dark).lower()},")
    for field, var in FIELDS:
        c = resolve(f"var({var})", env)
        if c is None:
            sys.exit(f"{name}: cannot resolve {var} = {env.get(var)}")
        print(f"        {field}: 0x{c:08x},")
    print("        close_hover: 0xc42b1cff,\n        syn: [")
    for var, n in zip(SYN, SYN_NAMES):
        c = resolve(f"var({var})", env)
        if c is None:
            sys.exit(f"{name}: cannot resolve {var}")
        print(f"            0x{c:08x}, // {n}")
    print("        ],\n    };\n")
