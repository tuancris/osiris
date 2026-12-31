# What's New in Osiris

Release notes, newest first. Each `## <version>` section is shown in the What's New tab
of that version and is used as the body of its GitHub release.

## 0.2.29

The Database tools do the work now, not only show it.

- **New Table and Modify Table (Ctrl+F6):** columns with types, defaults, NOT NULL and comments, primary and unique keys, indexes, foreign keys and checks in one dialog, with table properties and grants on their own tabs. The SQL is shown as you type. On PostgreSQL, SQLite and SQL Server everything is applied in one transaction, so a change that fails leaves nothing half done, and the dialog stays open with the server's message.
- **Back up and restore** with `pg_dump`, `pg_restore`, `psql`, `mysqldump` and `mysql`: pick the format, schemas and tables, see the command, follow its output live and stop it. The format of a dump is recognized, and Osiris warns before a restore drops anything. Vietnamese and other non-English names work.
- **Run SQL Script** on a data source, database or schema: one or more files with progress, Stop and a link to the statement that failed.
- **Import CSV and TSV files** into a table from its menu, or by dropping the file on it: preview, column mapping, header and NULL handling, progress and Cancel. Everything goes in within one transaction, and an error names its line and column.
- **A fuller data grid:** editors by column type, related rows through foreign keys, filter completion and history, choosing columns, cloned and pasted rows, a preview of pending changes, row count and Auto-Refresh. Result tabs can be pinned and renamed.
- **Diagrams** of a schema, a folder or the selected tables, laid out by their foreign keys. Zoom, drag, collapse, find a table and save as PNG; hundreds of tables stay smooth.
- **Compare Structure** of two schemas, also on different servers: tables, columns, keys, indexes and checks side by side, with the script that makes the target match the source.
- **Quick Documentation (Ctrl+Q)** in the Database tree: columns, keys, size, first rows and definition.
- **Select several nodes** to drop, refresh or move them together. Drag a table or column name into a SQL file. Check constraints have a folder, a data source can have several query consoles, and data sources of `.idea/dataSources.xml` can be imported.
- **Rename, drop, truncate, new database and new schema** have real dialogs with options such as CASCADE, IF EXISTS, owner, template and encoding, a preview of the SQL, and the server's error in place. Databases can be renamed, and dropped while other clients are connected.
- **Tables in Search Everywhere:** press Shift twice and type a table name. Only what was already read is searched, so it never connects.
- **Show Table Sizes** in the menu of the tables folder. Column types now show their length and precision, such as `numeric(10,2)`.

## 0.2.28

- **Database tree:** a PostgreSQL, SQL Server or Snowflake data source now lists every database of the server, not only the one it connects to. Under a schema there are folders with counts for tables, views, materialized views, routines, packages and sequences; a table opens into columns with their types, keys, foreign keys, indexes and triggers.
- **It tells you what is going on:** nodes show "Loading…", "Empty" or the server's error instead of nothing, a green dot marks a connected data source, and a new data source connects and opens as soon as you press OK. Refresh keeps what you had expanded.
- **"3 of 6":** click the counter next to a data source or database to choose which databases or schemas the tree shows.
- **Find a table by typing** while the tree has the keyboard. Expand All and Collapse All are in the header.
- **More in the context menu:** new database and schema, rename, drop, truncate, duplicate a data source, Copy Reference, SQL Scripts (SELECT, INSERT, UPDATE, DELETE templates and DDL into a console), Go to Referenced Table, and rename or delete a folder. Anything that deletes shows its SQL and asks first.
- **Query consoles for any database:** a console opened from another database runs there, and the data source menu above `.sql` files lists the other databases too.
- **Test Connection** says "Succeeded" in green with the time it took and the server version, or shows the error in red.

## 0.2.27

- **Editor tabs:** "Enable preview tab" is now off by default, matching JetBrains IDEs. Single-clicking a file in the Project tree no longer opens an italic preview tab unless you turn the option on in Settings > Editor > General > Editor Tabs.

## 0.2.26

- **SQL file toolbar & smart completion:** `.sql` files now have a toolbar above the editor to pick a data source, run statements or scripts, switch `Tx: Auto` / `Manual` (with Commit/Rollback), set the row limit (`500 rows`), view query history, and run Explain Plan. Unsafe `UPDATE` / `DELETE` / `DROP` statements ask for confirmation in the editor, parameterized queries prompt for and remember parameter values, executed statements keep gutter marks that follow edits, and table/column/join names complete directly from the attached data source.
- **Editor upgrades:** breadcrumbs above or below the code, method separators, rainbow brackets, default folding for file headers/imports/doc comments, smooth caret animation, simultaneous HTML/XML tag editing, CamelHumps navigation, drag-and-drop text selection, rich HTML copy, pasting images directly into Markdown files, and Python Auto Import & Actions on Save (Ruff, Black, Optimize Imports, `@formatter:off`/`@formatter:on`, and Do Not Format globs).
- **Editor tabs & tool windows:** multi-row tabs, left/right/bottom/none tab placement, preview tab, tab limit and closing policy, widescreen tool windows, tool window stripe names and badges, per-tool remembered sizes, high-contrast scrollbars, and color-vision accessibility palette.
- **Agent chat & notifications:** upgraded conversation view with foldable reasoning and tool-call summaries, per-turn file change diffs and rollback, inline interactive cards for agent questions (`AskUserQuestion`, Codex questions, MCP forms), usage limit and duration facts, and sound/system alerts when Osiris is in the background.
- **Run/Debug & Console options:** confirmation prompts before stopping or rerunning a live configuration, configurable console buffer size and line folding, auto-open/pinning rules, and debugger editor hover helpers.
- **macOS catches up:** the Universal build is back in step with Windows, with everything added since 0.2.15, including code hints, sticky lines, SQL tools, split terminals and the new agent chat. ⌘ and ⌃ shortcuts now follow the macOS keymap, and menus, tips and the Keymap page show them as Mac keys. Deleted files go to the Trash, and agent alerts use Notification Center.
- **Local History:** reverting a file no longer risks recording an empty revision.

## 0.2.25

- **Hints inside the code:** parameter names and inferred types appear as small grey labels, as in PyCharm. In SQL, every value of `INSERT ... VALUES` and every output of `INSERT ... SELECT` shows the column it goes into, also inside functions between `$$`. Right-click a hint to turn its kind off.
- **SQL column pairs:** put the caret on a column of an INSERT to highlight its values, or on a value to highlight its column.
- **Sticky lines:** the class, function or block you are in stays visible at the top of the editor while you scroll. Click a line to go there. Set the number of lines in Settings > Editor > General > Sticky Lines.
- **Folding arrows** now appear in the gutter as soon as a file is open. Before, they needed a folding command first.

## 0.2.24

- **SQL files have syntax colors:** keywords, strings, numbers and comments, including the bodies of functions and procedures between `$$`. Before, a `.sql` file was shown in a single color. Query consoles and SQL blocks in agent replies are colored too.

## 0.2.23

- **Code Vision** shows usage counts and Git authors above declarations. Python, Java and JavaScript syntax colors distinguish more names.
- **Editor** adds live templates, postfix completion, quick-fix previews and in-place rename. Try Ctrl+J for templates and Alt+Enter for intentions.
- **Navigation** brings tree views and previews to Find Usages, Structure, Bookmarks, TODO and Hierarchy.
- **Terminal** gains split panes, search and improved handling of wide characters.
- **Services** groups run configurations and Docker connections. Run requests from .http and .rest files and inspect responses in the HTTP Client.
- **Markdown** preview follows the source as you scroll.

## 0.2.22

- **Agent chat:** select text in the conversation with the mouse and copy it with Ctrl+C. Code blocks have syntax colors and a copy button. Messages sent while the agent works are listed above the box: send now, edit or remove them. A button brings you back to the newest message.
- **Test results for Python:** pytest and unittest runs show a live tree of files, classes and tests with status and duration, and the output of the selected test. Rerun, rerun failed tests, stop, hide passed or ignored tests, sort, step through failures, jump to the source, and see the difference of a failed comparison. Test classes and functions have a Run icon in the gutter.
- **Database tables open in an editor tab** with a real data grid: select and copy cells, sort, filter with WHERE and ORDER BY, page through rows, find, and view long values. Edit cells, add and delete rows, then submit or revert them together. Osiris asks before unsubmitted changes are lost.
- **Export** a table or result as CSV, TSV, JSON, SQL or Markdown, to a file or the clipboard.
- SQL consoles are `.sql` files: Ctrl+Enter runs the statement at the caret and shows its result in a tab.
- **Project tree:** Alt+Insert opens the New popup. Ctrl+C, Ctrl+X, Ctrl+V, F5, F6 and Shift+F6 copy, move and rename through dialogs that handle name conflicts and update Python imports. Delete looks for usages and uses the Recycle Bin. Ctrl+Z in the tree undoes the last copy, move, rename or delete.
- Drag files within the tree, or drop them from Explorer. Ctrl+click selects several rows.
- F5 in the project tree now copies, as in IntelliJ IDEA. Ctrl+Alt+Y reloads from disk.
- Rerun works for tests started from the gutter.

## 0.2.21

- **Long messages wrap in the agent composer.** The box grows with the text, then scrolls. The arrow keys, Home and End move by visible row, and you can select with the mouse. Before, a long line ran out of the box. The other multi-line fields wrap too.
- **Long agent replies are laid out properly:** line breaks are kept, tables have real columns whose long cells wrap, plan steps show in full, and permission requests show the whole command with buttons that no longer run off the card. Open a tool call to see its full command.
- **File colors update right away.** When an agent, a terminal or another program changes files, the project tree, the tabs, the branch name and the open editors follow on their own. Before, colors only changed with the Commit window open or after a restart. New and deleted files also show up in the tree and in Go to File.
- Editor tabs use the color of the file's Git status.
- **Images** open in a viewer: zoom, fit, chessboard, pixel grid, size and format. **SVG** files have an editor and preview side by side.
- **Binary files** and files over 64 MB open in a read-only hex view instead of garbled text or an error.
- Reload All from Disk can no longer load a binary file as text.

## 0.2.20

- **Annotate older revisions.** Right-click an annotation for **Annotate Revision**, **Annotate Previous Revision** and **Annotate at Revision…**. They open a diff with the annotations of the old version beside it, and you can go further back from there. Renamed files are followed.
- Diffs of Git files can be annotated too: right-click either side.
- **Compare with Revision…** picks a commit of the file from a searchable list with its message.
- The **Git** submenu of the editor, its tabs and the project tree has the same commands, order and groups as IntelliJ IDEA. New there: Commit File…, Rollback…, Add to .gitignore, Compare with Branch…, Show Current Revision, and the push, pull, merge, branch, stash and GitHub commands.
- **Add** in that menu no longer opens the terminal.
- Rollback and Stash with the Commit window open no longer clear the commit message and the selected files.

## 0.2.19

- **Settings > Languages & Frameworks > Language Servers** lists the servers and debuggers of each language: which one is in use, its version and where it is. Install, reinstall, **uninstall**, cancel a download, check for updates, pick one server or none, or choose your own executable. The page used to be a single line of text.
- The language server icon in the status bar is always there for supported files. Its menu starts, stops, restarts or installs the server and opens the new page.
- Odoo projects no longer show false errors such as "no attribute `with_delay`" for methods and fields that Odoo adds through `_inherit`. Other errors are still reported.
- Links in notifications are no longer cut off, and an answered install offer loses its buttons.

## 0.2.18

- **Annotate with Git Blame** colors lines by commit age, shows date and author, and stays in place while you type. Hover for the commit, click to open it in the Git log, right-click for its diff, revision number, ignoring the commit, and column, name and color options.
- Inline blame: author, age and message after the caret's line. Turn it on with "Show inline blame" in Settings; the setting did nothing before.
- New **Local History** window for files and folders: a list of revisions beside the diff. Revert to a revision or label, compare two revisions, or restore deleted files. It also records changes made by other programs, and by Replace in Files and refactoring. It used to keep only a few revisions.
- **Put Label** marks the whole project. Osiris also adds a label before Git operations that change files.
- **Show History for Selection** shows how the selected lines changed, from Git or Local History.
- **Git > Show History** opens the file's log and follows renames. It used to open Local History, and from the project tree it printed to the terminal, as Annotate did.
- Recent Changes lists changes across the project with their time and opens the file's history.

## 0.2.17

- New diff viewer: side by side or unified, changed words highlighted, unchanged code folded, both sides scrolling together. F7 and Shift+F7 step through the differences and on to the next file. Whitespace can be ignored.
- Edit the current version inside the diff, or put back a single change with the arrow between the two sides.
- Resolve merge conflicts in a three-pane editor: yours, the result and theirs. Accept or ignore each change, apply all non-conflicting changes at once, and undo any step. The Conflicts dialog lists the files and can take one whole side.
- Click a change marker in the gutter to see the old text, roll the change back, copy it or open the diff. Ctrl+Alt+Shift+Down and Up move between changes.
- **Show Diff** in the project tree opens the diff viewer. It used to print the diff in the terminal.

## 0.2.16

- Code completion in the debugger: the Evaluate field, the Evaluate dialog and the Console prompt suggest variables, attributes and methods of the selected frame while you type, after a dot, or on Ctrl+Space. Enter or Tab inserts. A breakpoint's condition and logged expression complete too, with the language server and without a running program.
- The Evaluate dialog (Alt+F8) shows its result inside the dialog as a tree you can expand. It runs statements such as `x = 5`, takes several lines (Shift+Enter), and keeps a history between sessions.
- View as Table for pandas DataFrames and Series and for numpy arrays, from the link next to the value or its menu. It reads one page of rows and columns at a time and follows you while stepping with F8.
- Variables and watches refresh after an evaluated expression changes them.
- Data grids no longer draw scrolled cells over the row numbers and the header.
- Values beside the code stay on one line. Arrays and data frames used to spill over the lines below.

## 0.2.15

- Breakpoints are saved with the project and stay on their code when lines above them are added or removed. Bookmarks follow too. Previously breakpoints were lost on restart.
- Right-click a breakpoint for its properties: enable, suspend, condition, hit count, a hit message, and an expression to log. **More** opens the new Breakpoints dialog.
- The Breakpoints dialog lists line and method breakpoints, mutes or removes them, and has the exception filters of your debuggers.
- In the gutter, middle-click disables a breakpoint, Shift+click adds one that only logs, and Alt+click adds one that is removed once hit. The marker now covers the line number, so run arrows stay visible.
- Usages of the symbol at the caret come from the language server, so other variables with the same name are no longer marked. Writes have their own color and usages show along the scrollbar. Ctrl+Shift+F7 keeps them highlighted until Escape.
- Code suggestions show parameters beside the name and only the result type at the right. Middle-click closes a tab.

## 0.2.14

- Code suggestions show an icon and type for each item, and Ctrl+Q opens its documentation beside the list.
- Accepting a suggestion can add its import, fill in call parentheses and insert snippets. Tab and Shift+Tab move between snippet fields.
- Rest the pointer on an underlined problem to read the message and apply a quick fix. Alt+Shift+Enter applies the first one.
- Documentation cards render Markdown with syntax colors and clickable links, and scroll when the text is long.
- Files without a language server suggest words already in the file. Osiris can offer to install a missing server.

## 0.2.13

- Windows updates target the running installation, wait for exit and verify the new version before relaunching. Failed replacements report an error instead of silently restarting the old version.
- If an older installation still prompts repeatedly, close all Osiris windows and run the Windows installer once in the same folder as your existing osiris.exe.
- macOS Universal is rebuilt at the same version. The installer changes are Windows-specific.

## 0.2.12

- Long lines now have a draggable horizontal scrollbar. Drag a selection past either edge to scroll without releasing the mouse.
- Use Tab and Shift+Tab to indent and outdent selected lines. Selections ending at the next line's start no longer cause an out-of-bounds access.
- Move selected text one character left or right with Ctrl+Alt+Shift+Left/Right on Windows.
- Includes the Debug tool window improvements from 0.2.11.

## 0.2.11

- The Debug tool window is rebuilt: a tab per session, icon buttons with tooltips, and Threads & Variables beside a resizable splitter.
- Variables have colored values, types and icons. Locals show at the top level, and values changed by the last step stand out.
- Type an expression above the variables to evaluate it or keep it as a watch. Watches are remembered between sessions.
- Press F2 on a variable to change its value. Long values open in full with **Show**.
- Runs of library frames fold into one row. Click it to show them.
- Mute Breakpoints and Rerun are on the toolbar. The debug console has a prompt that evaluates in the selected frame.
- Buttons in the Run and Debug tool windows show their name and shortcut when you rest the pointer on them.

## 0.2.10

- The Git tool window has a branch tree with search, filters for text or hash, branch, user, date and path, a commit list with author and date, and a details pane with changed files and the full message. Older commits load as you scroll.
- Problems shows the current file or all project errors as a tree. Filter by severity, step through problems, and collapse files.
- Search Everywhere has a Text tab, highlights matches, lists recent files first and can include disabled actions. The search text can now be edited at any position.
- Ctrl+F12 opens a File Structure popup. The popup and the Structure tool window work without a language server for languages Osiris can parse.
- The find bar has Match Case, Words and Regex inside the field. Replace can preserve case and exclude single matches.
- Editor and tab context menus are shorter, with related commands grouped together. Run and Debug appear only for files Osiris can run.

## 0.2.9

- Windows: Follow the active Map AI Claude Code version when discovering models and starting agents. Explicit CLI paths still take precedence.

- Windows: In New Agent Task, open the model picker and choose **Refresh models** to fetch the latest list from your agent CLI. Osiris keeps your selection if it is still available. If the lookup fails, choose Retry.
- macOS: Version update only. The Windows model picker is not available on macOS.

## 0.2.7

- Windows workbench updates include a searchable Git branch picker, push review, editor gutter actions, run configurations and tool window controls.
- Ctrl+E opens Recent Files, Ctrl+Shift+E shows Recent Locations and Ctrl+Tab switches on release.
- Find results retain their filters when pinned. Settings and About have improved keyboard navigation.
- Shared syntax highlighting handles embedded scripts and styles in HTML and distinguishes Python keyword arguments.
- The shared workbench runs on Win32 and AppKit. Interactive testing for this release was performed on Windows.

## 0.2.6

- Paste screenshots and image files into new and ongoing agent chats. Preview and remove attachments before sending.
- Browse keyboard presets and project shortcuts. Holding Shift or Ctrl no longer counts as a double tap on Windows.
- Includes XML highlighting and the Windows ligature fix from 0.2.5.

## 0.2.5

- XML files now use the same colours as the IntelliJ Islands schemes. Tags and their angle brackets share the tag colour. Attribute names use the attribute colour, and attribute values, quotes included, use the string colour. Element text stays plain.
- On Windows, the editor and Terminal no longer merge character pairs like `>-`, `->`, `==` and `>=` into ligatures. `<field name="numbercall">-1</field>` now shows exactly what you typed. To turn ligatures back on, go to **Settings › Editor › Font › Enable ligatures**.

## 0.2.4

- The agent composer now loads the models of the selected coding agent, such as Claude Code, and shows them in the model chip. Click the chip to pick a model. While the list loads, the chip shows **Loading models…**. If the agent can't list its models, click **Models unavailable · Retry**.
- On Windows, drag the Project tree scrollbar to scroll. Clicking or dragging the scrollbar no longer selects the folder underneath. The mouse wheel works as before.

## 0.2.3

- On Windows and macOS, Terminal and Git output now highlight HTTP and HTTPS links. Click a repository or pull request URL to open it in your default browser.
- Wrapped terminal links open as one address. Dragging across a link does not launch the browser.
- Dragging the terminal divider now reveals history smoothly. The shell receives the new dimensions on release.

## 0.2.2

### Osiris for macOS

- Open the same Islands workbench on Apple Silicon and Intel. Use the native window controls or group project windows into tabs.
- Build with **Control + Command + B**. Run with **Control + R** or debug with **Control + D**. Add Shift to target the current file.
- Use Terminal, Git, Database, Docker Services and Agents alongside the editor. Control + R and Control + D go to the shell when Terminal has focus.
- Configure Swift packages for Run and Debug. The Java debugger bridge now targets JDK 17 for projects using different JDK versions.

### Updates and performance

- Choose **Help → Check for Updates** to check GitHub Releases. On macOS, Update and Restart verifies the Universal disk image and stages the app before closing the project.
- Read changes in **Help → What's New**. The tab opens once after an upgrade unless disabled in Settings.
- Osiris streams macOS updates to disk, limits the Core Text cache and skips caret redraws when browsing the project tree.

## 0.2.1

The Windows menu bar and main menu now display **Git** consistently. Git commands and shortcuts are unchanged.

## 0.2.0

Osiris 0.2.0 is the first public release: a JetBrains-style IDE drawn natively,
with no browser engine inside.

### Native and light

- **Native Win32 + Direct2D UI.** Every pixel (tree, tabs, editor, popups, Settings) is drawn
  by Osiris with Direct2D and DirectWrite. **No WebView, no Electron, no JVM, no JavaScript.**
- **About 30 MB of RAM** observed for the IDE process in an Odoo session, in one process with no extra UI processes.
- **Fast start:** the window appeared in about 150 ms on warm starts in local testing, with no splash screen.
- Large grammars load on demand from `osiris_grammars.dll`; language servers, debuggers and
  agents start only when needed.

### A JetBrains-like workbench

- Project tree, tabs and split editors, tool window stripes, **Search Everywhere** (Double Shift),
  Find Action, Recent Files and the IntelliJ keymap.
- Syntax highlighting for 60+ languages, LSP completion, navigation, find usages, rename,
  quick fixes (Alt+Enter) and refactorings.
- Local History, side-by-side diff, macros, live templates and Vim emulation.

### Run and debug Python and Odoo

- Run/Debug configurations for Python scripts and modules with automatic `.venv` detection;
  `odoo-bin -c odoo.conf` works out of the box.
- Run console with clickable tracebacks and stdin input; debugger with breakpoints, stepping,
  frames, variables, watches and inline values.

### Git and the Commit panel

- **Commit tool window** with partial staging, amend, commit and push, stash, shelf and rollback.
- Branches, log, blame, file history, merge and rebase, and nested repositories inside one workspace.

### Remote development

- **SSH configurations** (password, key pair or OpenSSH agent) and SSH terminal sessions.
- **Remote Host** SFTP browser: open, edit, upload, download, rename and delete remote files.
- **Deployment:** map local folders to a server, upload, download and compare, upload on save.

### AI agent team

- **Agent Tasks board:** run many coding agents in parallel, each in its own Git worktree,
  then review, merge or open a pull request in one click.
- **Swarm:** a coordinator splits a goal among member agents that talk on a shared board.
- **Handoff:** continue a conversation with another agent when one runs out of quota.
- **Automations:** schedule agents with cron expressions and time zones.

### Settings, themes and updates

- **Settings with about 650 options**, global or per project (`.osiris/settings.toml`).
- Themes: Islands Light, Islands Dark, High Contrast, Solarized Light and Solarized Dark,
  or follow the Windows theme.
- **Automatic updates** from [GitHub Releases](https://github.com/tuancris/osiris/releases):
  Osiris checks for new versions, installs them with **Update and Restart**, starts again
  and shows this page.
