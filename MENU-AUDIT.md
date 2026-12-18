# Windows context menu audit, 2026-12-17

The reference for this pass is OpenIDEA in src/editor/core/contextMenus.ts, src/workbench/contributions/menus.ts, src/features/project-tree/contextMenu.ts and src/features/debugger/ui/VariablesView.tsx.

| Area | Behavior in Osiris | Remaining differences |
|---|---|---|
| Tabs | Bulk close uses the clicked group. Pinned tabs survive directional, unmodified and other-tab closes. Explicit Close All includes pins. Pins last for the session. | Open the same buffer in multiple panes, detach, normalize and maximize splits, close read-only tabs. |
| Editor | Go To, Folding, path and line number, compare with clipboard, Git, Open In and Local History. | Clipboard history and rich text, column selection, hierarchy views, language-specific refactors beyond server actions. |
| Project | Color multiple paths, inherit directory color in tabs, look up saved history off the UI thread. | Custom palette and scope rules. Directory history shows one earlier differing revision for up to 32 existing files. Deleted files and full directory snapshots are outside that view. |
| Git | Staged and unstaged changes, rename-following log, per-commit stats and literal pathspecs. | Compare with arbitrary revision or branch from this submenu, selection history, scoped rollback, shared and local ignore rules. |
| Run | Copy all output, clear, scroll, close a selected console, close saved logs. | Interactive selection of arbitrary console text, soft wraps and filtered export. |
| Debug | Copy a variable name, value or pair, frame name and source location. | Edit value, compare value with clipboard, table and memory views from this menu. |
| Batch Reformat | Python via Ruff or Black, Rust via rustfmt (2024), Go via gofmt, C-family via clang-format, web files via Prettier. Preview before Apply. | Automatic edition detection, project-specific formatter selection. Missing tools stop the preview. |

## Evidence

* The default Windows suite passed 215 tests on a private desktop, including group closing, multi-path color, saved revisions, and Unicode copying from saved output.
* Eleven opt-in tests passed separately. They covered rustfmt and Ruff stdin, two basedpyright cases, debugpy, Python console and pytest, venv creation, Agent window, local Agent, MCP stdio, registry and plugin installation.
* Four Git commands were exercised in a disposable repository with a renamed Vietnamese path containing square brackets and distinct staged and unstaged content.
* The other 16 opt-in tests were not counted as passes. They require separate runtime, database, remote CLI or managed installation fixtures.
* The release smoke test on the private desktop created a Unicode folder, canceled one replacement, applied another to the selected directory with BOM and CRLF intact, then renamed a Python file from its tab and verified its contents.


## Windows main menu, 2026-12-18

The Win32 title bar and ide-host share the Windows entries in `crates/ide-host/src/menu_spec.rs`. The title bar builds one active group on demand. Find Action uses the same bindings. The menu opens on File with New selected. The navigation test covers all twelve titles, arrow keys, mouse hover, nested Escape, and scrolling to Exit at 720×460.

The initial build resolved 185 of 422 menu rows in a fresh profile. The second pass resolves 364 of 424 rows, including two additional Java and hierarchy entries from OpenIDEA dbabd5202. Counting includes repeated entries and generated tool menus. Recent projects can change the denominator. A bound entry can still need a runtime, a supported language server, a selected repository, or an active debug session.

| Group | Bound | Listed |
|---|---:|---:|
| File | 29 | 39 |
| Edit | 27 | 31 |
| View | 66 | 78 |
| Navigate | 24 | 27 |
| Code | 52 | 55 |
| Refactor | 15 | 16 |
| Build | 4 | 5 |
| Run | 23 | 35 |
| Git(S) | 65 | 67 |
| Tools | 24 | 27 |
| Window | 30 | 38 |
| Help | 5 | 6 |

[Menu gaps](MENU-GAPS.md) lists the 60 unresolved rows. Manage Workspace, Back and Forward require workspace metadata or navigation history. The other entries include missing features such as remote project backends, structural search, Safe Delete and advanced debugging. The audit links to likely registration sites by string matching. Verify the cited implementation before treating a source match as evidence of behavior.

### Behavior and limits

- Git operations use the active repository. Reset is soft. New Worktree derives the branch name from the directory. Unstash applies and keeps the stash. Shelf entries are labeled Git stashes. Commit and rollback use the native Commit panel. Patch creation compares tracked files against HEAD. GitHub and SVN actions launch external gh and svn programs which must be installed and authenticated.
- Refactor filters language server code actions by kind and title. Results vary by server and language. A provider can lack the requested action. Method Hierarchy lists implementations and Type Hierarchy lists direct subtypes. Call Hierarchy uses the native tree. Show Bytecode invokes javap for an adjacent compiled class or standard Maven and Gradle output.
- Statement moves use folding regions. Element moves use comma separators on one line. Auto-indent is heuristic. Live templates support the $SELECTION$ placeholder. Editor macros store text and editing keys up to 4,096 events. Saving a named macro persists its text locally. Paste history is session-only and bounded to 20 short editor copies.
- Deployment Configuration maps a project to an existing SSH configuration and SFTP folder. Test the SSH connection first. Manual operations work on the active saved file. Sync offers a comparison and a direction choice. Automatic Upload is opt-in per open project and handles explicit saves. It overwrites mapped files. It has no conflict detection like Remote Host's Upload to SSH Host command. Avoid enabling it on shared files.
- The 244 default tests passed on an isolated desktop with one test thread. Seven additional tests passed for basedpyright navigation, Python rename and code actions, Ruff and rustfmt, the loopback SSH terminal, debugpy module breakpoints, Python console and pytest, and creating an environment. The other 24 opt-in tests were not run. The first parallel test attempt stopped before reporting results. The local deployment fixture covers configuration persistence, upload, diff, download and remote deletion. External GitHub and SVN operations and remote production hosts were not exercised.

### Reproduce

Run `python app/tools/hidden_tests.py <test-exe> title_menu_navigation --nocapture` with OSIRIS_QA_HOME pointing at an empty test profile. Pass the resulting log to `python app/tools/menu_audit.py ../github/openidea <log>`. The executable check is `python app/tools/title_menu_smoke.py target/release/osiris.exe`. Repeat with OSIRIS_QA_BLANK_MACRO set to 1 for unnamed macro playback.
