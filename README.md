<p align="center">
  <img src="assets/osiris.png" alt="Osiris" height="140">
</p>

<h1 align="center">Osiris</h1>

<h3 align="center">One native IDE for your entire stack. From Python to Rust, from the first breakpoint to a team of AI agents.</h3>

<p align="center">
  100% native · No Electron · No WebView · No JVM · No JavaScript<br>
  Windows: <b>Rust + Win32 + Direct2D</b> &nbsp;·&nbsp; macOS (in development) · <b>Rust + AppKit</b>
</p>

<p align="center">
  <a href="https://github.com/tuancris/osiris/releases/latest"><img alt="Download" src="https://img.shields.io/github/v/release/tuancris/osiris?label=download&color=7c4dff&style=for-the-badge"></a>
  <img alt="Platform" src="https://img.shields.io/badge/Windows-x64-informational?style=for-the-badge">
  <img alt="RAM" src="https://img.shields.io/badge/editor%20RSS-43.5%E2%80%9345.0%20MiB-success?style=for-the-badge">
  <img alt="Startup" src="https://img.shields.io/badge/warm%20project-255%E2%80%93304%20ms-success?style=for-the-badge">
  <img alt="Price" src="https://img.shields.io/badge/price-%240%20forever-success?style=for-the-badge">
</p>

<p align="center">
  <a href="#-the-numbers">Benchmarks</a> ·
  <a href="#-why-osiris-exists">Why</a> ·
  <a href="#-one-ide-instead-of-ten">All-in-one</a> ·
  <a href="#-architecture-why-its-this-fast">Architecture</a> ·
  <a href="#-ai-agent-team-a-control-room-not-a-chat-box">AI Agents</a> ·
  <a href="#-features">Features</a> ·
  <a href="#-install">Install</a> ·
  <a href="#-build-from-source">Build</a>
</p>

---

<p align="center">
  <img src="docs/screenshots/workbench.png" alt="Osiris workbench" width="920">
</p>

**Debug a Python service, change its SQL query, then review a TypeScript fix from an AI agent.** Keep the same project tree, shortcuts and Git panel throughout. Osiris brings a familiar JetBrains-style workflow to a native Windows workbench written in Rust.

[Download for Windows x64](https://github.com/tuancris/osiris/releases/latest) · [Release notes](WHATS_NEW.md) · [Report an issue](https://github.com/tuancris/osiris/issues)

## ⚡ The numbers

**Six languages, 72 launches, one Windows 11 laptop.** With a source file open, Osiris v0.2.1 used **43.5–45.0 MiB** of working memory across the six project medians. The median time to a visible project window with the requested file in its title ranged from **255 to 304 ms**.

### How quickly does the project open?

Each row compares opening the repository folder with opening the same project directly at a source file. Follow the project links to inspect the exact revisions we tested.

| Language | Project | Tracked files | Folder only | Open directly at | With file |
|---|---|---:|---:|---|---:|
| Java | [Spring Boot · PetClinic](https://github.com/spring-projects/spring-petclinic/tree/3be767b4d6ebde5e331302c546d31a3e6884737c) | 134 | 241 ms | `OwnerController.java` | **255 ms** |
| PHP | [Laravel app skeleton](https://github.com/laravel/laravel/tree/238e7861b16b8ee97a20488fc239e4c614e2793e) | 66 | 241 ms | `routes/web.php` | **285 ms** |
| Go | [Gin](https://github.com/gin-gonic/gin/tree/fb80bbdcf8d22f4e2fdc49adaae49ea2b58509f7) | 130 | 241 ms | `gin.go` | **268 ms** |
| JavaScript | [Express](https://github.com/expressjs/express/tree/43fca52d28a422c8be48fd489cbd4f2d6152bab6) | 216 | 238 ms | `lib/application.js` | **284 ms** |
| Python | [Flask](https://github.com/pallets/flask/tree/49943b5a94413a530761350f04e896f76e8d620e) | 236 | 240 ms | `src/flask/app.py` | **304 ms** |
| Rust | [ripgrep](https://github.com/BurntSushi/ripgrep/tree/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f) | 231 | 240 ms | `crates/core/main.rs` | **286 ms** |

**First launch matters.** The first PetClinic folder launch took **6.77 seconds**. We kept that observation in the raw data. The tables show medians from five subsequent launches per project and scenario. Windows caches stayed intact throughout.

### How much memory does the editor use?

We sampled `osiris.exe` three seconds after the window appeared. Working set measures resident memory. Private commit measures memory committed exclusively to Osiris. These metrics overlap.

| Language | Project | Folder working set | Editor working set | Editor private commit |
|---|---|---:|---:|---:|
| Java | Spring Boot · PetClinic | 39.6 MiB | **43.9 MiB** | 26.5 MiB |
| PHP | Laravel app skeleton | 39.5 MiB | **44.4 MiB** | 26.4 MiB |
| Go | Gin | 39.5 MiB | **43.6 MiB** | 26.5 MiB |
| JavaScript | Express | 39.2 MiB | **43.5 MiB** | 26.1 MiB |
| Python | Flask | 39.5 MiB | **44.0 MiB** | 26.5 MiB |
| Rust | ripgrep | 39.6 MiB | **45.0 MiB** | 26.7 MiB |

**Test environment** · Windows 11 Pro, AMD Ryzen 5 5500U, 23.4 GiB usable RAM. Each launch used a fresh profile on a private desktop. We opened source checkouts without building or running the applications. Indexing may continue after the window appears. The figures exclude child processes such as language servers, compilers and application runtimes.

[Reproduce the benchmark](docs/benchmarks/README.md) · [Folder measurements](docs/benchmarks/folder.csv) · [Editor measurements](docs/benchmarks/editor.csv) · [Python harness](packaging/windows/project_bench.py)

### Odoo 17 in daily development

These earlier Task Manager estimates came from separate Windows sessions with different project states, plugins and indexing activity. They give a sense of the footprint developers observed. Only Osiris was measured in the six-project benchmark above.

| IDE | Main process | Additional UI processes counted | Observed IDE footprint |
|---|---:|---:|---:|
| Osiris | 26–30 MB | None | **26–30 MB** |
| Rust IDE with WebView2 | ~150 MB | ~230 MB | ~380 MB |
| PyCharm | ~2,000 MB | Included in JVM | ~2,000 MB |

In one session, Odoo ran in a separate Python process using about **267 MB**. Together, Osiris and Python used roughly **293–297 MB**, excluding PostgreSQL, language servers and AI agents.

## 💡 Why Osiris exists

JetBrains IDEs are the best editing experience ever built. They are also getting **more expensive, again.**

On **30 November 2026** JetBrains
[announced](https://blog.jetbrains.com/blog/2026/11/30/jetbrains-subscription-prices-will-increase-on-february-1-2027/)
that subscription prices will change on **1 February 2027**. That announcement gave us a reason to build an IDE we could use across projects and share freely with other developers.

- 🆓 **Free forever.** Open source, Apache-2.0. No account, no license server, no subscription, no telemetry.
- 🧠 **Feels like JetBrains.** IntelliJ keymap, Islands Light/Dark, tool windows, Double Shift,
  Alt+Enter, run configurations, the Commit tool window. Your muscle memory works on day one.
- 🚀 **Native from the first frame.** Direct2D draws the Windows workbench, with no browser process needed for the UI.
- 🌐 **One IDE for everything.** Python, Java, Kotlin, JS/TS, Go, Rust, C/C++, PHP, SQL, … one app, one keymap.
- 🤖 **Built for the agent era.** Run a whole team of AI coding agents in parallel and manage them from one board.

## 🧩 One IDE instead of ten

The table maps familiar workflows to the source files you can bring into Osiris. Language support varies. Advanced navigation, refactoring and debugging depend on the toolchain and adapters installed for each language.

| Familiar IDE | Languages and workflows |
|---|---|
| **PyCharm** | Python, Django, Flask, **Odoo** |
| **IntelliJ IDEA** | Java, Kotlin, Groovy, Scala |
| **WebStorm** | JavaScript, TypeScript, React, Vue, Svelte, Astro |
| **GoLand** | Go, go.mod, templates |
| **RustRover** | Rust, Cargo |
| **CLion** | C, C++, CMake, Zig, Odin |
| **PhpStorm** | PHP, Blade, Twig |
| **RubyMine** | Ruby, ERB |
| **Rider** | C#, F#, Razor |
| **DataGrip** | SQL, database browser, SSH tunnels |

**105 language definitions**, with tree-sitter highlighting for supported grammars and code intelligence through the
Language Server Protocol and debugging through the Debug Adapter Protocol. Dockerfile, Terraform, YAML,
TOML, Markdown, GraphQL, Proto, Nix, LaTeX, Typst, shaders… all built in.

Switch from a Python addon to a Rust service to a React front end **without switching IDEs** — or paying
for three of them.

## 🏗 Architecture: why it's this fast

A Rust backend can still carry the cost of a browser-based UI. Osiris draws its Windows workbench directly with Direct2D and DirectWrite.

```
   Typical modern IDE                            Osiris
   ──────────────────                            ──────
   Your code                                     Your code
      │                                             │
   React / TypeScript UI                         Rust UI code
      │                                             │
   DOM + CSS layout + JavaScript VM + GC         Direct2D / DirectWrite  (Windows)
      │                                          AppKit / Core Text      (macOS)
   Chromium / WebView2 (5–15 processes)             │
      │                                            GPU
     GPU
```

| | JVM IDEs (IntelliJ, PyCharm) | WebView / Electron IDEs | **Osiris** |
|---|---|---|---|
| UI toolkit | Swing on the JVM | HTML/CSS/JS in Chromium or WebView2 | **Win32 + Direct2D / AppKit, drawn directly** |
| Garbage collector | Yes (JVM) | Yes (V8) | **None** |
| Extra UI processes | — | 5–15 browser processes | **None — one process** |
| Language | Java / Kotlin | TypeScript + native core | **Rust, end to end** |

How we get there:

- **One native process.** Tree rows, tabs, the editor, popups, settings — all drawn by Osiris with
  Direct2D/DirectWrite (ClearType, per-monitor DPI, Snap Layouts) or AppKit on macOS.
- **Rust everywhere.** Editor buffer, tree-sitter highlighting, project model, LSP and DAP clients, Git,
  terminal, SSH/SFTP, database drivers and the agent runtime are all Rust crates.
- **Pay only for what you use.** Big grammars live in `osiris_grammars.dll` and load the first time you
  open that language. Language servers, debuggers and agents are separate processes that start on demand
  and stop when you close them.
- **No TLS stack in the binary.** Networking goes through the OS (WinHTTP), not a bundled OpenSSL.
- **No per-frame allocation.** Brushes, text layouts and glyph runs are cached between frames.
- **Fonts included.** Inter and JetBrains Mono are embedded, so the UI looks identical on every machine.

## 🤖 AI Agent Team: a control room, not a chat box

AI in Osiris is not a chat panel in the corner. It is **mission control for a team of coding agents.**

Osiris drives the agent CLIs you already use — **Claude Code, Codex, Gemini CLI, GitHub Copilot, Cursor,
OpenCode, Qwen, Kimi, Grok** and any agent speaking the **Agent Client Protocol (ACP)** — and runs as many
of them as you want, at the same time:

<p align="center">
  <img src="docs/screenshots/agent-tasks.png" alt="Agent Tasks board" width="900">
</p>

| Capability | What it does |
|---|---|
| 🧵 **Parallel tasks** | Start as many tasks as you like. Each runs in its **own Git worktree and branch**, so agents never step on each other — or on the code you are editing. |
| 📋 **Agent Tasks board** | A live kanban of every task: **Needs you** (waiting for approval, failed, out of quota), **Working**, **Done**. Context usage and token count on every card. Stop, archive, fork, review, merge or open a PR in one click. |
| 🔀 **One-click Merge / Pull Request** | Review the combined diff of a task, merge its branch (aborts cleanly on conflict), or push and open a pull request. |
| 🐝 **Swarm** | A coordinator agent splits a goal across member agents that talk on a shared message board. Read the board, `@mention` any member, remove members, move members to other machines. |
| 🔁 **Handoff** | Agent out of quota? Continue the **same conversation** with another agent — Claude → Codex → Gemini — in the same working directory. |
| ⚖️ **Compare Models** | Send one prompt to two agents or models, each in its own worktree, keep the better result. |
| ⏰ **Automations** | Schedule agents with cron and time zones ("every weekday at 8:00, review open PRs"). Shareable `.automation.md` files. |
| 🖥 **Remote machines** | Run swarm members on stronger servers over SSH and pull their commits back. |
| 🛡 **Permissions** | Every command or file edit an agent wants to make can require your approval. |
| 🔔 **Notifications** | When an agent needs you while you're in another window, Windows notifies you and the taskbar flashes. |
| 🔌 **MCP** | Add, import and test MCP servers for your agents. |

<p align="center">
  <img src="docs/screenshots/swarm-board.png" alt="Swarm Board" width="900">
</p>

Agent CLIs run in separate processes. Budget additional memory and model usage for each active agent.

## ✨ Features

### Editor
- Syntax highlighting for **105 languages** (tree-sitter), folding, outline, bracket matching, rendered doc comments, soft wrap.
- **LSP code intelligence**: completion and smart completion, parameter info (Ctrl+P), quick documentation, hover,
  quick definition, go to definition / type / implementation, find usages, rename across files, quick fixes (Alt+Enter).
- **Refactoring**: Extract Variable/Method/Constant/Field/Parameter, Inline, Change Signature, Safe Delete, Move, Copy.
- **Code generation** (Alt+Insert), Rearrange Code, Reformat (Ruff, Black, rustfmt, gofmt, clang-format, Prettier…), Optimize Imports.
- Multi-caret and column selection, Extend/Shrink Selection, move statement/line, duplicate, comment.
- Live templates, surround with, **macros**, clipboard history, bookmarks with mnemonics, **Vim emulation**.
- Split editors, editor groups, pinned tabs, reopen closed tab, preview tab.
- **Local History** for files and folders, Compare with Clipboard, side-by-side diff.
- Keeps BOM and CRLF exactly as found. Saves on focus loss, like IntelliJ.

### Navigation & search
- **Search Everywhere** (Double Shift), Go to File / Class / Symbol / Action, Recent Files (Ctrl+E), Recent Locations,
  Back/Forward, Find/Replace in Files with preview, **Structural Search & Replace**.

### Run & Debug
- Run/Debug configurations laid out like PyCharm: **Python script or module**, interpreter picker with automatic
  `.venv` detection, parameters, environment, working directory. Also Cargo, Node, Go, Java, shell, Docker and WSL.
- **Odoo-ready**: `odoo-bin -c odoo.conf` works out of the box.
- Run console with ANSI colors, clickable tracebacks (↑/↓ jumps between frames), stdin (`pdb`, `odoo shell`,
  `input()`), mouse selection and copy, closable run tabs.
- **Debugger** (DAP; debugpy for Python): line, temporary, conditional, method and data breakpoints, step over/into/out,
  smart step into, run to cursor, frames, variables, watches, **inline values in the editor**, hover to inspect,
  **attach to process**.

### Git
- **Commit tool window**: changes, partial staging, amend, commit and push, stash, shelf, rollback.
- Branches popup, log, blame, file and selection history (follows renames), diff, merge, rebase, conflicts,
  worktrees, tags, patches, remotes, GitHub pull requests. Subversion too.
- Detects **nested repositories** inside a workspace (e.g. several addon repos under one Odoo folder) and shows the
  branch of the file you are editing.

### Project tree
- Multi-select with Shift/Ctrl and a full context menu: New (file, directory, Python, XML, JSON, HTML…), Cut/Copy/Paste,
  Copy Path/Reference, Find/Replace in folder, Rename/Move/Safe Delete, Compare, Sources/Test/Resources/Excluded roots,
  file colors, bookmarks, Git, Open In.

### Remote
- **SSH Configurations** (password, key pair or OpenSSH agent; secrets never written to config files) with host-key verification.
- **SSH terminal** sessions from the Terminal ⌄ menu, **Remote Host** SFTP browser (open, edit, upload, download,
  rename, delete, open a shell in a folder) with conflict detection before overwriting.
- **Deployment**: map local folders to a server, upload/download/compare, upload on save.
- **Remote Development** over SSH and dev containers.

<p align="center">
  <img src="docs/screenshots/ssh-settings.png" alt="SSH Configurations" width="900">
</p>

### Tools
- Integrated **terminal** (PowerShell, cmd, Git Bash, WSL, SSH).
- **Database** client with SSH tunnelling, HTTP client, Docker, profiler.
- **Settings** with ~650 options on 147 pages, global or per project (`.osiris/settings.toml`); import from JetBrains IDEs.
- Themes: Islands Light, Islands Dark, High Contrast, Solarized Light/Dark. IntelliJ keymap.
- Plugins (WebAssembly component model, sandboxed).
- **Automatic updates** from GitHub Releases: one click, Osiris restarts itself and shows a **What's New** tab.

## Windows 0.2.0 scope

Structural search and replacement operate on the active file. The SSH browser works with remote files over SFTP. A full remote IDE backend is still in development. Window groups keep independent processes and support menu-based switching. Python attach expects a running debugpy endpoint. Some adapter-specific actions require support from the debugger. Agent CLIs, API access and external services may have their own costs.

## 📦 Install

### Windows
1. Download **`Osiris-<version>-windows-x64-setup.exe`** from the
   [latest release](https://github.com/tuancris/osiris/releases/latest).
2. Run it. No administrator rights needed — Osiris installs per user.
3. That's it. Osiris checks for new versions automatically, updates with one click, restarts itself and shows
   what's new.

### macOS
The native **AppKit** build (Rust + AppKit, Apple Silicon and Intel) is in active development and ships in an
upcoming release. The macOS build is experimental and has not been verified for this release.

## 🔨 Build from source

Requirements: latest stable **Rust**. On Windows also the **Windows SDK** and, for the installer, **NSIS**.
On macOS, the **Xcode command line tools**.

```bash
# Windows: compact exe; large grammars live in osiris_grammars.dll and load on demand
cargo build --release -p osiris -p osiris-grammars --features osiris/split-grammars

# macOS (and single-file builds): every grammar embedded
cargo build --release -p osiris
```

Output: `target/release/osiris.exe` (+ `osiris_grammars.dll`) on Windows, `target/release/osiris` on macOS.

```bash
osiris                 # reopen the last project
osiris C:\code\odoo    # open a folder
osiris main.py         # open a file
```

## ⌨️ Shortcuts (IntelliJ keymap)

| Shortcut | Action |
|---|---|
| Double Shift | Search Everywhere |
| Ctrl+Shift+N / Ctrl+E | Go to File / Recent Files |
| Ctrl+Shift+A | Find Action |
| Alt+Enter | Show Context Actions |
| Alt+Insert | Generate… |
| Ctrl+B / Ctrl+Alt+B | Go to Declaration / Implementation |
| Shift+F6 / Alt+Delete | Rename / Safe Delete |
| Ctrl+Alt+L | Reformat Code |
| Shift+F10 / Shift+F9 / Ctrl+F2 | Run / Debug / Stop |
| F8 / F7 / Shift+F8 / Alt+F9 | Step Over / Into / Out / Run to Cursor |
| Ctrl+K / Ctrl+Shift+K | Commit / Push |
| Alt+1 / Alt+4 / Alt+F12 | Project / Run / Terminal |
| Ctrl+D / Ctrl+Y / Ctrl+/ | Duplicate / Delete line / Comment |
| Ctrl+W / Ctrl+Shift+W | Extend / Shrink Selection |
| Ctrl+Alt+S | Settings |

## 🗂 Source layout

```
app/            The Osiris application
  src/model/    Platform-independent core: editor, project tree, highlighting, processes
  src/win/      Win32 + Direct2D user interface
  src/mac.rs    AppKit user interface
crates/         Rust engine: languages, LSP, DAP, Git, terminal, SSH, database, agents, plugins…
languages/      Language definitions (TOML)
java/           Java bridges (javac, JUnit, JDBC, Kotlin, JVM inspect)
plugins/, sdk/  WebAssembly plugin SDK and plugins
packaging/      Installer and release scripts
```

## 🤝 Contributing

Issues and pull requests are welcome. One rule above all: **every change must keep Osiris fast and light.**
No new runtime, no browser engine, no allocations in the paint loop.

## 📄 License

Apache License 2.0 — see [`LICENSE`](LICENSE). Third-party notices are in [`NOTICE`](NOTICE) and
[`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

Osiris is not affiliated with, endorsed or sponsored by JetBrains s.r.o. IntelliJ IDEA, PyCharm, WebStorm,
GoLand, RustRover, CLion, PhpStorm, RubyMine, Rider and DataGrip are trademarks of JetBrains s.r.o.
