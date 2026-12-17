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
