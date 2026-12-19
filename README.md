<p align="center"><img src="assets/osiris.png" alt="" width="96"></p>
<h1 align="center">Osiris</h1>
<p align="center"><strong>A native Rust IDE for the whole trip from HTTP request to SQL query.</strong></p>

<p align="center">
  <a href="https://github.com/tuancris/osiris/releases/download/v0.2.2/Osiris-0.2.2-macos-universal.dmg"><img alt="Download macOS Universal 0.2.2" src="https://img.shields.io/badge/macOS_Universal-0.2.2-7956E8?style=for-the-badge&amp;logo=apple"></a>
  <a href="https://github.com/tuancris/osiris/releases/download/v0.2.1/Osiris-0.2.1-windows-x64-setup.exe"><img alt="Download Windows x64 0.2.1" src="https://img.shields.io/badge/Windows_x64-0.2.1-087AC1?style=for-the-badge"></a>
  <a href="LICENSE"><img alt="Apache 2.0" src="https://img.shields.io/badge/Apache-2.0-25845E?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="#quick-start">Install</a> · <a href="#inside-the-ide">Features</a> · <a href="#coding-agents">Agents</a> · <a href="#benchmarks">Benchmarks</a> · <a href="#shortcuts">Shortcuts</a> · <a href="#build-from-source">Build</a>
</p>

![Spring controller in the Osiris macOS editor with project navigation and a breakpoint](docs/screenshots/mac-editor.png)

Run a Spring Boot service, pause a request inside a controller and check the matching rows in PostgreSQL. Keep the frontend open in another tab and review the full change in Git before shipping it.

Osiris renders the workbench with **AppKit and Core Graphics on macOS** and **Win32 and Direct2D on Windows**. The editor runs without Electron or a WebView. You choose which language servers, containers and coding agents to start.

## Quick start

| Platform | Download | Install |
|---|---|---|
| macOS 11+ · Apple Silicon & Intel | [Universal DMG 0.2.2](https://github.com/tuancris/osiris/releases/tag/v0.2.2) | Open the disk image and drag Osiris into Applications. |
| Windows x64 | [Setup 0.2.1](https://github.com/tuancris/osiris/releases/tag/v0.2.1) | Run the per-user installer. No administrator rights required. |

**macOS release note** — The first Universal build is ad-hoc signed and lacks Apple notarization. Gatekeeper may block launch. Check the SHA-256 against the release page before opening the download.

Open a repository, select a run configuration and press **⌃R** on Mac or **Shift+F10** on Windows. Install the runtime, compiler and debug adapter your project needs. Use **Help → Check for Updates** and **Help → What's New** to see available releases and changes. The platforms ship independently.

## Inside the IDE

### Follow a request through Spring Boot

1. Open a Maven project and select the application entry point. Set the JDK, working directory and environment variables in **Run Configurations**.
2. Click the gutter beside a controller method and start **Debug**. Send a request to the local server.
3. Use **F8** to step over a call. Inspect the request parameters, stack frames, local variables and watches.
4. Open **Database** to check the result in SQL. Inspect the Git diff and commit the fix.

In a macOS integration test, both **Spring Boot** and **Laravel** paused on a real HTTP request, stepped through the handler and returned HTTP 200 after resuming.

![Osiris run and debug configuration editor on macOS](docs/screenshots/mac-run.png)

| Working on | What you can do |
|---|---|
| Java & Kotlin | Navigate a JVM project, build with Maven or Gradle and attach to a JVM for debugging. |
| TypeScript & JavaScript | Trace a Node.js handler, jump from a stack trace to the source and run Vitest. |
| Python & PHP | Select a virtual environment for Django, debug with debugpy or attach Xdebug to Laravel. |
| Go, Rust, C & C++ | Run a Go service or Cargo project and inspect native code with Delve or LLDB. |
| Swift & C# | Select a Swift Package executable on Mac or run an ASP.NET service with the .NET SDK. |
| SQL & Docker | Browse schemas, execute queries and inspect container logs, processes, CPU and memory. |

### Keep the tools close to the code

- **Editor** — Syntax highlighting, multiple carets, folding, structural search and replace, and project-wide replacement previews. Double-tap Shift to search across the workspace.
- **Git** — Review individual changes, browse history and work with nested repositories.
- **Database** — Connect to PostgreSQL, MySQL, MariaDB, SQL Server, Oracle, ClickHouse, SQLite, DuckDB and H2. Drivers and available operations vary by engine.
- **Services** — Run a Dockerfile, image or Compose project against a running Docker engine. Check logs and resource use beside your source.
- **Terminal and SSH** — Keep a shell open alongside the editor and manage remote connections.

<details>
<summary>Explore the keymap and SSH settings</summary>

![Keyboard shortcuts in Osiris on macOS](docs/screenshots/mac-keymap.png)
![SSH settings on Windows](docs/screenshots/ssh-settings.png)

</details>

## Coding agents

Give **Codex** a failing test and ask **Claude Code** to review the same change in a separate Git worktree. Compare their diffs, keep the best changes and open a pull request. The task board shows which jobs are running and which need your input.

![Agent Tasks board in Osiris](docs/screenshots/agent-tasks.png)

- **Handoff** keeps the conversation and working directory together when you switch providers.
- **Swarm Board** lets a coordinator divide work among agents and share progress with the team.
- **Automations** schedule repeatable jobs such as a weekday review of open pull requests.
- **Provider choice** includes Gemini CLI, GitHub Copilot, OpenCode and ACP-compatible agents. Bring your own CLI sign-ins. Agent processes consume additional memory and provider usage may incur charges.

<details>
<summary>See the Swarm Board</summary>

![Agent collaboration on the Swarm Board](docs/screenshots/swarm-board.png)

</details>

## Benchmarks

### Mac mini M4 · Osiris 0.2.2

**132.2 ms median time to the first visible window** across five launches opening [Spring Petclinic](https://github.com/spring-projects/spring-petclinic) on a Mac mini M4 with 16 GB RAM and macOS 15.8.3.

| Measurement | Median | Range |
|---|---:|---:|
| Process start to first visible window | 132.2 ms | 120.0–164.2 ms |
| IDE physical footprint 3 seconds after the window appeared | 37.4 MiB | 25.3–38.5 MiB |

Each launch used a fresh settings directory. The system file cache was left intact. The [measurement script](docs/benchmarks/mac_launch.swift) polls for a visible window every 15 ms. This measures opening the project, excluding any Spring Boot build or server startup. [See all five runs](docs/benchmarks/mac-launch.csv).

### macOS · 13 languages, 39 samples

**35.0–45.0 MiB for Osiris** at the final sample while a small program was still running. These Apple M4 measurements came from the 0.2.1 macOS development build before 0.2.2. Each program did a small amount of work and waited. We sampled physical footprint separately for the IDE and the program.

| Language | IDE at first sample | IDE after 30–40 s | Program after 30–40 s |
|---|---:|---:|---:|
| C | 38.0 MiB | **43.8 MiB** | 2.45 MiB |
| C# | 103.7 MiB | **35.0 MiB** | 18.8 MiB |
| C++ | 105.5 MiB | **37.2 MiB** | 2.27 MiB |
| Go | 104.7 MiB | **37.1 MiB** | 3.53 MiB |
| Java | 37.4 MiB | **43.3 MiB** | 20.9 MiB |
| JavaScript | 114.2 MiB | **45.0 MiB** | 14.8 MiB |
| PHP | 37.9 MiB | **43.7 MiB** | 11.0 MiB |
| Perl | 37.6 MiB | **43.4 MiB** | 1.75 MiB |
| Python | 112.0 MiB | **35.4 MiB** | 6.0 MiB |
| Ruby | 104.2 MiB | **35.3 MiB** | 25.0 MiB |
| Rust | 37.3 MiB | **43.3 MiB** | 2.14 MiB |
| Swift | 37.5 MiB | **43.6 MiB** | 2.19 MiB |
| TypeScript | 37.5 MiB | **43.8 MiB** | 24.7 MiB |

[All 39 macOS measurements](docs/benchmarks/mac-run.csv) · Python's last sample was at 30 seconds, the others at 40. These are individual observations. During the run, the IDE reached 114.2 MiB in one sample. Large builds, active debugging and application servers can use substantially more memory.

### Windows · 72 launches across six projects

Windows working set and macOS physical footprint use different accounting. The Windows test opens source trees while the Mac test runs small programs. Compare rows within each test.

**Six languages, 72 launches, one Windows 11 laptop.** With a source file open, Osiris v0.2.1 used **43.5–45.0 MiB** of working memory across the six project medians. The median time to a visible project window with the requested file in its title ranged from **255 to 304 ms**.

#### How quickly does the project open?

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

#### How much memory does the editor use?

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


## Shortcuts

### macOS

| Shortcut | Action |
|---|---|
| Double Shift | Search Everywhere |
| ⇧⌘O / ⌘E | Go to File / Recent Files |
| ⌘S / ⌘W | Save All / Close Tab |
| ⌘F / ⇧⌘F | Find / Find in Files |
| ⌘L / ⌘G / ⇧⌘G | Go to Line / Find Next / Find Previous |
| ⌃⌘B | Build Project |
| ⌃R / ⌃D | Run / Debug the selected configuration |
| ⌃⇧R / ⌃⇧D | Run / Debug the current file |
| ⌘F2 / ⌘F8 | Stop / Toggle Breakpoint |
| F8 / F7 / ⇧F8 | Step Over / Into / Out |
| ⌘1 / ⌘4 / ⌥F12 | Project / Run / Terminal |
| ⌘, | Settings |

When Terminal has focus, ⌃R and ⌃D go to the shell. Use the Run menu to start a configuration. Some keyboards require Fn for function keys.

### Windows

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


## Build from source

Use stable Rust. For Windows, check out `v0.2.1` and install the Windows SDK. NSIS is required for the installer.

```sh
git checkout v0.2.1
cargo build --locked --release -p osiris -p osiris-grammars --features osiris/split-grammars
```

For macOS, use the [0.2.2 source tree](https://github.com/tuancris/osiris/tree/v0.2.2). Install Xcode Command Line Tools, Python 3 and dmgbuild.

```sh
git checkout v0.2.2
cargo build --locked --release -p osiris
rustup target add aarch64-apple-darwin x86_64-apple-darwin
packaging/macos/build-dmg.sh universal
```

The Universal image lands in `dist/`. Set `DMGBUILD_BIN` to use dmgbuild from a virtual environment.

## Contributing

[Report a bug](https://github.com/tuancris/osiris/issues) with your OS, Osiris version, project type and steps to reproduce it. For performance reports, include the workload, sampling time and memory metric.

## 📄 License

Apache License 2.0 — see [`LICENSE`](LICENSE). Third-party notices are in [`NOTICE`](NOTICE) and
[`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

Osiris is not affiliated with, endorsed or sponsored by JetBrains s.r.o. IntelliJ IDEA, PyCharm, WebStorm,
GoLand, RustRover, CLion, PhpStorm, RubyMine, Rider and DataGrip are trademarks of JetBrains s.r.o.
