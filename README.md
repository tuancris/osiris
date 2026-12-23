<p align="center"><img src="assets/osiris.png" alt="" width="96"></p>
<h1 align="center">Osiris</h1>
<p align="center"><strong>One native Rust IDE for your entire stack. Fast startup, low memory use, and parallel AI agents.</strong></p>

<p align="center">
  <a href="https://github.com/tuancris/osiris/releases/download/v0.2.13/Osiris-0.2.13-macos-universal.dmg"><img alt="Download macOS Universal 0.2.13" src="https://img.shields.io/badge/macOS_Universal-0.2.13-7956E8?style=for-the-badge&amp;logo=apple"></a>
  <a href="https://github.com/tuancris/osiris/releases/download/v0.2.13/Osiris-0.2.13-windows-x64-setup.exe"><img alt="Download Windows x64 0.2.13" src="https://img.shields.io/badge/Windows_x64-0.2.13-087AC1?style=for-the-badge"></a>
  <a href="LICENSE"><img alt="Apache 2.0" src="https://img.shields.io/badge/Apache-2.0-25845E?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="#architecture">Architecture</a> · <a href="#quick-start">Install</a> · <a href="#inside-the-ide">Features</a> · <a href="#coding-agents">Agents</a> · <a href="#benchmarks">Benchmarks</a> · <a href="#shortcuts">Shortcuts</a> · <a href="#build-from-source">Build</a>
</p>

Many developers love JetBrains IDEs for the way they navigate code, debug applications and explore databases. I do too. But open a few large projects across PyCharm, IntelliJ IDEA and WebStorm, and the IDEs alone can take up gigabytes of RAM.

**I built Osiris to bring the tools I love across JetBrains IDEs into one IDE that opens as quickly as a text editor and uses very little memory.** I want to jump from a TypeScript component to a Python breakpoint to a SQL query without switching apps or relearning shortcuts.

**I also wanted to coordinate a team of AI coding agents from the same editor.** Give one agent the Python API, another the TypeScript UI, and a third the regression tests. Let them work in parallel while you keep coding. The [Agent Tasks board](#coding-agents) shows who needs your input, and separate Git worktrees let you review each diff before deciding what to merge.

Osiris runs natively on Windows and macOS. In early tests, the first window appeared in **under a third of a second** on both machines, and the IDE used **under 50 MiB of RAM** three seconds later.

| Machine and workload | Time to visible window | IDE memory 3 seconds later |
|---|---:|---:|
| Mac mini M4 · Spring Petclinic · v0.2.2 | **132.2 ms** | **37.4 MiB** physical footprint |
| Windows 11 · Ryzen 5 5500U · six projects opened at a source file · v0.2.1 | **255–304 ms** | **43.5–45.0 MiB** working set |

These early benchmarks measure the IDE process alone, with system caches left intact. They stop the clock when the window appears. Indexing, language servers and the application you run have their own costs. [Inspect the raw data and reproduce the tests](#benchmarks).

![Spring controller in the Osiris macOS editor with project navigation and a breakpoint](docs/screenshots/mac-editor.png)

## Architecture

I recently came across [OpenIDEA](https://github.com/l0ng-ai/openidea) on GitHub. What caught my eye was the team's goal of giving developers the familiar JetBrains experience while using much less RAM. I downloaded it to see how close they'd come.

I felt at home navigating projects, switching tabs and running code. Then I opened Task Manager. A large share of the memory I saw was going to the WebView processes that drew the interface. Seeing that breakdown convinced me I could bring RAM usage down much further while keeping the parts of the experience I loved.

**My goal for Osiris is to use just one-tenth of the RAM I saw OpenIDEA consume, including its WebView processes.**

That goal drove my biggest architectural decision. I chose to build the interface twice, using **Rust + Win32 + Direct2D** on Windows and **Rust + AppKit** on macOS. Each version draws the IDE directly through the operating system's native APIs, so there's no WebView to keep in memory for the lifetime of the editor.

### Why build two renderers?

| Approach | What happens between a keystroke and the next frame |
|---|---|
| Rust + [Tauri](https://v2.tauri.app/concept/architecture/) | The system WebView lays out and paints a web interface. OpenIDEA uses this approach. |
| Rust + [GPUI](https://gpui.rs/) | A shared Rust framework handles layout and GPU rendering without a WebView. |
| Osiris | Rust workbench code calculates where to draw. Each platform calls its own graphics and text APIs directly. |

The reason to go this far is control. I can decide which text layouts to reuse, when to repaint a panel and how to handle fractional display scaling. The published benchmarks measure Osiris alone.

Take the breakpoint in the screenshot. The red dot has to stay aligned with the line number and the source text as you scroll, resize the window or change display scaling. The workbench decides where the line belongs. Each platform has its own way of getting it onto the screen.

| Platform | Window and input | Drawing and text |
|---|---|---|
| [Windows renderer](app/src/win/gfx.rs) | Win32 | Direct2D draws the gutter, selection and panels. DirectWrite lays out the text. |
| [macOS renderer](app/src/mac/gfx.rs) | AppKit | Core Graphics draws the same elements. Core Text lays out the text. |

Maintaining two renderers means chasing down the same one-pixel misalignment on two operating systems. I chose that work because I want opening a single Python file to feel as quick as opening a text editor, even with a full debugger built in.

## Quick start

Download the [latest release](https://github.com/tuancris/osiris/releases/latest). Each installer has a matching `.sha256` file.

| Platform | Choose | Install |
|---|---|---|
| Windows x64 | `windows-x64-setup.exe` | Run setup for your user account. The installer needs no administrator rights. |
| macOS 11 or later, Apple Silicon or Intel | `macos-universal.dmg` | Open the disk image and drag Osiris into Applications. |

The macOS app has an ad-hoc signature and has not been notarized by Apple. Gatekeeper may block it. A matching checksum confirms the download matches the published file.

1. Open a local repository. Press **Shift twice** and search for a file by name.
2. Choose a run configuration and point it at your project’s interpreter or SDK. Install the runtime and debug adapter your project requires.
3. Run with **Shift+F10** on Windows or **⌃R** on macOS. Use **Help → Check for Updates** to check for newer releases.

## Inside the IDE

### Follow a Python request from breakpoint to fix

1. Press **Shift+F9** and reproduce the request in your browser.
2. Pick a stack frame and inspect the local variables. Add a watch for a value you want to follow, then press **F8** to step over a call.
3. Use **Evaluate expression** to investigate a value. The debugger highlights variables that changed since the previous step.
4. Check the resulting records in **Database**, then review the diff before pushing.

### Configure a second project

A Spring Boot project uses a JDK and a different run configuration. Keep its working directory and environment variables with the configuration so you can switch projects without rewriting your shell commands.

![Osiris run and debug configuration editor on macOS](docs/screenshots/mac-run.png)

| Working on | What you can do |
|---|---|
| Java & Kotlin | Navigate a JVM project, build with Maven or Gradle and attach to a JVM for debugging. |
| TypeScript & JavaScript | Trace a Node.js handler, jump from a stack trace to the source and run Vitest. |
| Python & PHP | Select a virtual environment for Django, debug with debugpy or attach Xdebug to Laravel. |
| Go, Rust, C & C++ | Run a Go service or Cargo project and inspect native code with Delve or LLDB. |
| Swift & C# | Select a Swift Package executable on Mac or run an ASP.NET service with the .NET SDK. |
| SQL & Docker | Browse schemas, execute queries and inspect container logs, processes, CPU and memory. |

### Everyday tools

| Task | Where to start |
|---|---|
| Explore unfamiliar code | Search Everywhere, Recent Files and File Structure help you move from a project to a file to a symbol. |
| Edit long lines | Drag the horizontal scrollbar without losing your selection. On Windows, hold Shift and scroll the mouse wheel. |
| Review a change | Open Git Log, inspect a diff and preview the outgoing commits before pushing. |
| Check data | Browse schemas and run SQL against PostgreSQL, MySQL, SQLite and other supported databases. Available operations vary by driver. |
| Investigate a service | Inspect Docker logs and resource use, open a terminal or configure SSH. |

Language support depends on your platform, toolchain and debug adapter. A language that runs in Osiris may have more limited debugging or refactoring support.

<details>
<summary>Explore the keymap and SSH settings</summary>

![Keyboard shortcuts in Osiris on macOS](docs/screenshots/mac-keymap.png)
![SSH settings on Windows](docs/screenshots/ssh-settings.png)

</details>

## Coding agents

### One feature, three agents working in parallel

Imagine adding CSV export to a reporting dashboard. Start by agreeing on the endpoint, column order, and a sample CSV. Give each agent that same small spec and its own Git worktree.

| Agent | Assignment | What to check in review |
| --- | --- | --- |
| Backend | Stream filtered rows from the Python API. | Does the export respect the user's permissions? |
| Frontend | Add an Export button to the TypeScript dashboard. | Does it send the filters currently on screen? |
| Tests | Write regression tests against the sample CSV. | Do commas, quotes, and non-English names survive a round trip? |

While the agents work, you can keep your own checkout open in the debugger. If the frontend agent asks what to do with an empty report, answer from the board while the other two keep working. Review each diff separately, then run the tests against the combined changes.

![Agent Tasks board in Osiris](docs/screenshots/agent-tasks.png)

- **Task board** highlights sessions waiting for input. Set a parallel task limit per machine to leave room for your own builds.
- **Git worktrees** give independent tasks separate working directories so you can review changes in isolation.
- **Experimental workflows** include handoff between providers, Swarm Board and scheduled tasks. Support varies by CLI and model.

### Start your first task

On Windows, open **New Agent Task**, choose an installed provider and select a model. Use **Refresh models** to query the CLI again. Try pasting a screenshot of a UI bug, describing the expected behavior and asking for a regression test. The macOS agent panel has a different set of controls.

Sign in through your provider’s CLI, such as Claude Code or Codex. Image input requires a compatible provider. Agent processes use additional memory and your provider may charge for usage.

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

<details>
<summary>Memory samples for 13 languages</summary>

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

</details>

### Windows · 72 launches across six projects

Windows working set and macOS physical footprint use different accounting. Use the figures to compare workloads within each test.

**Six languages, 72 launches, one Windows 11 laptop.** With a source file open, Osiris v0.2.1 used **43.5–45.0 MiB** of working memory across the six project medians. The median time to a visible project window with the requested file in its title ranged from **255 to 304 ms**.

<details>
<summary>Project revisions, first launch and per-project memory measurements</summary>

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

</details>

## Shortcuts

These shortcuts use the default platform keymaps. See **Settings → Keymap** for your active bindings.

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

Install stable Rust with Cargo and clone the repository. To build a published version, check out its release tag before running Cargo.

```sh
git clone https://github.com/tuancris/osiris.git
cd osiris
```

### Windows x64

Install the MSVC C++ build tools and Windows SDK. Run the following from the repository root in a developer shell.

```powershell
cargo build --locked --release -p osiris -p osiris-grammars --features osiris/split-grammars
```

Keep `target/release/osiris.exe` and the grammar DLL together. The [Windows installer](packaging/windows/osiris.nsi) uses NSIS.

### macOS

Install Xcode Command Line Tools. For a local build on the current architecture, run `cargo build --locked --release -p osiris`. To package both architectures, install Python 3 and run the following from the repository root.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
python3 -m venv .venv
.venv/bin/python -m pip install dmgbuild
DMGBUILD_BIN="$PWD/.venv/bin/dmgbuild" bash packaging/macos/build-dmg.sh universal
```

The [packaging script](packaging/macos/build-dmg.sh) writes the Universal disk image to `dist/`.

## Contributing

[Open an issue](https://github.com/tuancris/osiris/issues/new) with your OS, Osiris version, project type and the smallest example that reproduces the problem. For rendering issues, include display scaling and a screenshot with private information removed. For performance reports, include the workload, sampling time, memory metric and which processes you counted.

## License and notices

Apache License 2.0 — see [`LICENSE`](LICENSE). Third-party notices are in [`NOTICE`](NOTICE) and
[`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

Osiris is not affiliated with, endorsed or sponsored by JetBrains s.r.o. IntelliJ IDEA, PyCharm, WebStorm,
GoLand, RustRover, CLion, PhpStorm, RubyMine, Rider and DataGrip are trademarks of JetBrains s.r.o.
