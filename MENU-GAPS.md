# Windows menu verification, 2026-12-19

The Win32 test `title_menu_navigation` finds 424 bindings in the sample project.
The count includes repeated actions and dynamic tool windows. It checks all bindings
again before opening a document, verifies that every Code item is enabled, and
resolves every file chooser action against a temporary Python file.

| Context | Expected behavior |
|---|---|
| Project open, no tabs | Code commands request a file. Reformat Code uses the selected project paths. |
| No selection or clipboard history | Clipboard operations depend on the focused pane and available content. |
| No open tab | Tab switching and closing require an existing tab. |
| No navigation history | Back and Forward become available after navigation. |
| Project root selected | Safe Delete must not delete the root. |

## Release blockers

- Remote Development opens the SSH browser. It lacks a project backend session.
- Stop Remote Backend lacks a shutdown request to a project backend. Reload Environment refreshes the file listing.
- Reopen in Container starts a shell. The project services still run locally.
- Binding tests cannot certify debugger, language server, Git and SVN behavior on every target.

## Historical inventory before 0.2.0

The sample project has 364/424 bound leaves. Entries include repeats and dynamic panels. A binding alone does not verify behavior. Unbound entries include commands requiring another context. Source matches identify files for review and do not prove upstream behavior.

| Menu path | Candidate ID | OpenIDEA source |
|---|---|---|
| File > Manage Workspace… | workspace.manage | ID in src/features/app/windows.ts#537 |
| File > Remote Development… | remote.connect | ID in src/features/remote-dev/index.ts#142 |
| File > Reopen in Container | remote.reopenInContainer | ID in src/features/remote-dev/index.ts#448 |
| File > Disconnect from Remote Host | remote.disconnect | ID in src/features/remote-dev/index.ts#403 |
| File > Stop Remote Backend | remote.stopBackend | ID in src/features/remote-dev/index.ts#419 |
| File > Reload Environment | remote.reloadEnvironment | ID in src/features/remote-dev/index.ts#459 |
| File > File Properties > Line Separators > CR - Classic Mac OS (\r) | file.lineSeparators.cr | Reference in src/editor/core/actions.ts#665 |
| File > Manage IDE Settings > Import Settings from JetBrains IDE… | file.importJetBrainsSettings | ID in src/features/app/projectActions.ts#258 |
| File > Manage IDE Settings > Import Recent Projects from JetBrains IDE… | file.importJetBrainsRecentProjects | ID in src/features/app/projectActions.ts#265 |
| File > Manage IDE Settings > Sync Settings Now | file.syncSettings | ID in src/features/app/settingsSync.ts#292 |
| Edit > Find > Search Structurally… | find.structural | ID in src/features/analysis/index.ts#126 |
| Edit > Find > Replace Structurally… | find.replaceStructural | ID in src/features/analysis/index.ts#135 |
| Edit > Column Selection Mode | editor.toggleColumnSelection | ID in src/editor/core/actions.ts#1712 |
| Edit > Bookmarks > Toggle Bookmark with Mnemonic | navigate.toggleBookmarkWithMnemonic | ID in src/features/search/index.ts#618 |
| View > Appearance > Compact Mode | view.toggleCompactMode | Reference in src/features/settings/appearanceRuntime.ts#291 |
| View > Appearance > Presentation Assistant | view.togglePresentationAssistant | ID in src/features/settings/appearanceRuntime.ts#306 |
| View > Appearance > Customize Main Toolbar… | toolbar.customize | ID in src/workbench/shellActions.ts#137 |
| View > Appearance > Navigation Bar > Top | view.navigationBarTop | Reference in src/features/settings/appearanceRuntime.ts#345 |
| View > Appearance > Navigation Bar > Status Bar | view.navigationBarStatusBar, view.toggleStatusBar | Reference in src/features/settings/appearanceRuntime.ts#298 |
| View > Appearance > Navigation Bar > Don't Show | view.navigationBarHidden | Reference in src/features/settings/appearanceRuntime.ts#347 |
| View > Active Editor > Soft-Wrap | editor.toggleSoftWrap | ID in src/editor/core/actions.ts#1294 |
| View > Active Editor > Render Documentation Comments | editor.toggleRenderedDocs | ID in src/editor/core/actions.ts#1313 |
| View > Active Editor > Show Gutter Icons | editor.toggleLocalGutterIcons | Reference in src/editor/core/actions.ts#1120 |
| View > Quick Definition | code.quickDefinition | Reference in src/editor/lsp/actions.ts#431 |
| View > Quick Type Definition | code.quickTypeDefinition | Reference in src/editor/lsp/actions.ts#433 |
| View > Recent Changes | localHistory.recentChanges | ID in src/features/vcs/localHistoryActions.ts#54 |
| Navigate > Back | navigate.back | ID in src/editor/core/actions.ts#1903 |
| Navigate > Forward | navigate.forward | ID in src/editor/core/actions.ts#1910 |
| Navigate > Source Definition | navigate.sourceDefinition | Reference in src/editor/core/contextMenus.ts#160 |
| Code > Code Completion > Smart Type | code.smartTypeCompletion | Reference in src/editor/lsp/actions.ts#416 |
| Code > Generate… | code.generate | Reference in src/editor/core/contextMenus.ts#204 |
| Code > Rearrange Code | code.rearrange | Reference in src/editor/lsp/actions.ts#479 |
| Refactor > Safe Delete… | refactor.safeDelete | Reference in src/editor/core/contextMenus.ts#201 |
| Build > Build Artifacts | build.buildArtifacts | ID in src/features/build/index.ts#153 |
| Run > Open Profiler Snapshot… | profiler.openSnapshot | ID in src/features/profiler/index.ts#77 |
| Run > Update Application | run.updateApplication | ID in src/features/run/index.ts#834 |
| Run > Attach to Process… | debug.attachToProcess | ID in src/features/debugger/actions.ts#1332 |
| Run > Force Step Over | debug.forceStepOver | ID in src/features/debugger/actions.ts#1196 |
| Run > Force Step Into | debug.forceStepInto | ID in src/features/debugger/actions.ts#1214 |
| Run > Smart Step Into | debug.smartStepInto | ID in src/features/debugger/actions.ts#1229 |
| Run > Force Run to Cursor | debug.forceRunToCursor | ID in src/features/debugger/actions.ts#1374 |
| Run > Reset Frame | debug.resetFrame | ID in src/features/debugger/actions.ts#1249 |
| Run > Debugging Actions > Reload Changed Classes | debug.reloadChangedClasses | ID in src/features/debugger/actions.ts#863 |
| Run > Toggle Temporary Line Breakpoint | debug.toggleTemporaryBreakpoint | ID in src/features/debugger/actions.ts#1418 |
| Run > Toggle Method Breakpoint | debug.toggleMethodBreakpoint | ID in src/features/debugger/actions.ts#1433 |
| Run > Toggle Field Watchpoint | debug.toggleFieldWatchpoint | ID in src/features/debugger/actions.ts#1456 |
| Git(S) > Subversion > Configure Branches… | svn.configureBranches | ID in src/features/vcs/actions.tsx#1460 |
| Git(S) > Subversion > Copy URL | svn.copyUrl | ID in src/features/vcs/actions.tsx#1542 |
| Tools > Vim | vim.toggle | ID in src/features/vim/index.ts#82 |
| Tools > Install 'osiris' Command | app.installCli | ID in src/features/app/cliCommand.ts#59 |
| Tools > Uninstall 'osiris' Command | app.uninstallCli | ID in src/features/app/cliCommand.ts#66 |
| Window > Active Tool Window > Close Active Tab | toolwindow.closeContent | ID in src/workbench/toolwindows/actions.ts#293 |
| Window > Editor Tabs > Open in Opposite Group | editor.openInOppositeGroup | ID in src/editor/core/actions.ts#2325 |
| Window > Merge All Project Windows | window.mergeAllWindows | ID in src/features/app/windows.ts#544 |
| Window > Move Tab to New Window | window.detachTab | ID in src/features/app/windows.ts#553 |
| Window > Next Project Tab | window.nextTab | ID in src/features/app/windows.ts#640 |
| Window > Previous Project Tab | window.previousTab | ID in src/features/app/windows.ts#648 |
| Window > Next Project Window | window.next | ID in src/features/app/sharedWindowActions.ts#13 |
| Window > Previous Project Window | window.previous | ID in src/features/app/sharedWindowActions.ts#19 |
| Help > Show Log in Explorer | help.showLog | ID in src/features/app/appActions.ts#160 |

## Upstream declarations absent from the shared spec

No additional literal declarations found.
