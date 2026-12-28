//! Appearance & Behavior pages and the top-level pages outside the other groups, ported from
//! OpenIDEA's `features/settings/pages/{behavior,httpProxy,scopes,updates,settingsSync,builtins}`,
//! `features/project-trust` and `features/plugins/settingsPages`.
//!
//! Orders inside "Appearance & Behavior" are OpenIDEA's times ten (it uses 1.5 / 1.6 / 1.7 for
//! File Colors / Scopes / Project Trust); the group still sorts by its smallest order, 0.

use super::spec::{Opt::*, Page, Section};

const GROUP: &str = "Appearance & Behavior";

const AA_OPTIONS: &[(&str, &str)] = &[("subpixel", "Subpixel"), ("greyscale", "Greyscale"), ("none", "No antialiasing")];

pub static PAGES: &[Page] = &[
    // ------------------------------------------------------------------ Appearance
    Page {
        id: "appearance",
        title: "Appearance",
        group: GROUP,
        order: 0,
        keywords: &["theme", "color", "dark", "light", "zoom", "font", "compact"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Note { text: "File icon theme: offered once a plugin contributes an icon theme." },
                    Toggle {
                        key: "appearance.differentToolWindowBackground",
                        label: "Different tool window background",
                        hint: "Use lighter color in the dark theme and darker color in the light theme as a background",
                        children: &[],
                    },
                    Toggle {
                        key: "appearance.useCustomFont",
                        label: "Use custom font:",
                        hint: "",
                        children: &[
                            Text { key: "appearance.uiFontFamily", label: "UI font:", hint: "", placeholder: "" },
                            Number { key: "appearance.uiFontSize", label: "Size:", hint: "", min: 10.0, max: 18.0, integer: true, unit: "" },
                            Text { key: "appearance.uiFontFallback", label: "Fallback font:", hint: "", placeholder: "" },
                        ],
                    },
                ],
            },
            Section {
                title: "Background Image",
                opts: &[
                    Path { key: "appearance.backgroundImage.path", label: "Image:", hint: "", placeholder: "None", folder: false },
                    Number { key: "appearance.backgroundImage.opacity", label: "Opacity:", hint: "", min: 0.0, max: 100.0, integer: true, unit: "%" },
                    Select {
                        key: "appearance.backgroundImage.fill",
                        label: "Fill:",
                        hint: "",
                        options: &[("scale", "Scale"), ("plain", "Original size"), ("tile", "Tile")],
                    },
                    Select {
                        key: "appearance.backgroundImage.anchor",
                        label: "Anchor:",
                        hint: "",
                        options: &[
                            ("center", "Center"),
                            ("top-left", "Top left"),
                            ("top", "Top"),
                            ("top-right", "Top right"),
                            ("left", "Left"),
                            ("right", "Right"),
                            ("bottom-left", "Bottom left"),
                            ("bottom", "Bottom"),
                            ("bottom-right", "Bottom right"),
                        ],
                    },
                ],
            },
            Section {
                title: "Accessibility",
                opts: &[
                    Select {
                        key: "appearance.zoom",
                        label: "Zoom:",
                        hint: "Change with Alt+Shift+= or Alt+Shift+-. Set to 100% with Alt+Shift+0",
                        options: &[
                            ("50", "50%"),
                            ("67", "67%"),
                            ("75", "75%"),
                            ("80", "80%"),
                            ("90", "90%"),
                            ("100", "100%"),
                            ("110", "110%"),
                            ("125", "125%"),
                            ("150", "150%"),
                            ("175", "175%"),
                            ("200", "200%"),
                            ("250", "250%"),
                            ("300", "300%"),
                        ],
                    },
                    Toggle { key: "appearance.contrastScrollbars", label: "Use contrast scrollbars", hint: "", children: &[] },
                    Toggle {
                        key: "appearance.redGreenVision",
                        label: "Adjust colors for red-green vision deficiency",
                        hint: "For protanopia and deuteranopia.",
                        children: &[],
                    },
                    Toggle {
                        key: "appearance.reduceMotion",
                        label: "Reduce motion",
                        hint: "The caret moves and blinks without transitions.",
                        children: &[],
                    },
                ],
            },
            Section {
                title: "UI Options",
                opts: &[
                    Toggle { key: "appearance.showMainToolbar", label: "Show main toolbar", hint: "", children: &[] },
                    Toggle { key: "appearance.showStatusBar", label: "Show status bar", hint: "", children: &[] },
                    Select {
                        key: "appearance.navigationBar",
                        label: "Navigation bar:",
                        hint: "",
                        options: &[("top", "Top"), ("statusBar", "Status Bar"), ("hidden", "Don't show")],
                    },
                    Toggle { key: "appearance.compactMode", label: "Compact mode", hint: "UI elements take up less screen space", children: &[] },
                    Toggle { key: "appearance.fullPathInTitle", label: "Always show full path in window header", hint: "", children: &[] },
                    Toggle {
                        key: "appearance.projectColorsInToolbar",
                        label: "Use project colors in main toolbar",
                        hint: "Distinguish projects with different colors in the main toolbar",
                        children: &[Number {
                            key: "appearance.projectColorStrength",
                            label: "Project color strength:",
                            hint: "",
                            min: 10.0,
                            max: 70.0,
                            integer: true,
                            unit: "%",
                        }],
                    },
                    Toggle {
                        key: "appearance.dndWithAltOnly",
                        label: "Drag-and-drop with Alt pressed only",
                        hint: "Applies to editor tabs and tool window buttons",
                        children: &[],
                    },
                    Toggle {
                        key: "appearance.smallTreeIndents",
                        label: "Use smaller indents in trees",
                        hint: "Project, Structure, Commit and other tool window trees indent less per level",
                        children: &[],
                    },
                    Toggle { key: "appearance.menuIcons", label: "Display icons in menu items", hint: "", children: &[] },
                    Toggle {
                        key: "appearance.mainMenuAlt",
                        label: "Open main menu with a lone Alt press",
                        hint: "When off, Alt key combinations still work but pressing Alt alone does not focus the main menu",
                        children: &[],
                    },
                ],
            },
            Section {
                title: "Antialiasing",
                opts: &[
                    Select { key: "appearance.ideAntialiasing", label: "IDE:", hint: "", options: AA_OPTIONS },
                    Select { key: "appearance.editorAntialiasing", label: "Editor:", hint: "", options: AA_OPTIONS },
                ],
            },
            Section {
                title: "Tool Windows",
                opts: &[
                    Toggle { key: "appearance.showToolWindowBars", label: "Show tool window bars", hint: "", children: &[] },
                    Toggle { key: "appearance.showToolWindowNames", label: "Show tool window names", hint: "", children: &[] },
                    Toggle {
                        key: "appearance.showToolWindowBadges",
                        label: "Show tool window badges",
                        hint: "Counts on the stripe icons: changed files, errors and running configurations",
                        children: &[],
                    },
                    Toggle {
                        key: "appearance.widescreenToolWindows",
                        label: "Widescreen tool window layout",
                        hint: "Side tool windows take the full height; the bottom ones fit between them",
                        children: &[],
                    },
                    Toggle {
                        key: "appearance.rememberToolWindowSizes",
                        label: "Remember size for each tool window",
                        hint: "Off, the tool windows of one side share its size",
                        children: &[],
                    },
                    Toggle {
                        key: "appearance.toggleToolWindowsOnShortcut",
                        label: "Hide open tool windows on shortcut",
                        hint: "Off, a shortcut focuses an unfocused tool window before hiding it",
                        children: &[],
                    },
                ],
            },
        ],
        native: "appearance",
    },
    Page {
        id: "appearance.presentationAssistant",
        title: "Presentation Assistant",
        group: "",
        order: 0,
        keywords: &["action names", "shortcuts", "screencast", "demo", "presentation"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Toggle {
                    key: "appearance.presentationAssistant.enabled",
                    label: "Show action names and shortcuts",
                    hint: "Each action you run shows its name and shortcut in a popup, for screencasts and demos.",
                    children: &[],
                },
                Select {
                    key: "appearance.presentationAssistant.size",
                    label: "Popup size:",
                    hint: "",
                    options: &[("small", "Small"), ("medium", "Medium"), ("large", "Large")],
                },
                Number {
                    key: "appearance.presentationAssistant.durationSeconds",
                    label: "Duration:",
                    hint: "",
                    min: 1.0,
                    max: 60.0,
                    integer: true,
                    unit: "seconds",
                },
                Select {
                    key: "appearance.presentationAssistant.position",
                    label: "Popup position:",
                    hint: "",
                    options: &[
                        ("top-left", "Top left"),
                        ("top", "Top center"),
                        ("top-right", "Top right"),
                        ("bottom-left", "Bottom left"),
                        ("bottom", "Bottom center"),
                        ("bottom-right", "Bottom right"),
                    ],
                },
            ],
        }],
        native: "",
    },
    // ------------------------------------------------------------------ System Settings
    Page {
        id: "general",
        title: "System Settings",
        group: GROUP,
        order: 10,
        keywords: &["general", "startup", "exit", "save", "local history", "welcome", "editor tabs"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[Toggle { key: "general.confirmExit", label: "Confirm before exiting the IDE", hint: "", children: &[] }],
            },
            Section {
                title: "Project",
                opts: &[
                    Toggle { key: "general.reopenLastProject", label: "Reopen projects on startup", hint: "", children: &[] },
                    Select {
                        key: "general.openProjectIn",
                        label: "Open project in:",
                        hint: "",
                        options: &[("new", "New window"), ("same", "Current window"), ("ask", "Ask")],
                    },
                    Path {
                        key: "general.defaultProjectDirectory",
                        label: "Default directory:",
                        hint: "This directory is preselected in \"Open…\" and \"New Window\" dialogs.",
                        placeholder: "System default",
                        folder: true,
                    },
                ],
            },
            Section {
                title: "Files",
                opts: &[
                    Toggle {
                        key: "general.saveOnIdle",
                        label: "Save files if the IDE is idle for",
                        hint: "",
                        children: &[Number { key: "general.idleSeconds", label: "Idle time:", hint: "", min: 1.0, max: 3600.0, integer: true, unit: "seconds" }],
                    },
                    Toggle {
                        key: "files.autoSave",
                        label: "Save files when switching to a different application or a built-in terminal",
                        hint: "",
                        children: &[],
                    },
                    Toggle {
                        key: "files.syncOnFocus",
                        label: "Synchronize external changes when switching to the IDE window",
                        hint: "",
                        children: &[],
                    },
                ],
            },
            Section {
                title: "Caches",
                opts: &[Note {
                    text: "Local data directory: where tools, language servers, indexes and caches live; changing it moves the data and restarts the IDE.",
                }],
            },
            Section {
                title: "Local History",
                opts: &[
                    Number {
                        key: "files.localHistoryDays",
                        label: "Keep local history for:",
                        hint: "Days on which files changed; older revisions are removed when a project opens.",
                        min: 1.0,
                        max: 365.0,
                        integer: true,
                        unit: "working days",
                    },
                    Number {
                        key: "files.localHistoryMaxMb",
                        label: "Maximum local history size per project:",
                        hint: "",
                        min: 16.0,
                        max: 16384.0,
                        integer: true,
                        unit: "MB",
                    },
                ],
            },
            Section {
                title: "Exit",
                opts: &[
                    Toggle {
                        key: "general.closeWithoutWelcome",
                        label: "Close the window instead of showing the Welcome screen",
                        hint: "When this is the only window, closing a project or a file closes the window. On macOS, the app stays in the Dock.",
                        children: &[],
                    },
                    Toggle {
                        key: "general.closeTabsWithWindow",
                        label: "Close all editor tabs when the window closes",
                        hint: "Files left open are not restored the next time that project or a standalone file is opened.",
                        children: &[],
                    },
                ],
            },
        ],
        native: "",
    },
    Page {
        id: "general.language",
        title: "Language and Region",
        group: "",
        order: 0,
        keywords: &["locale", "translation", "language"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[Select {
                key: "appearance.locale",
                label: "Language:",
                hint: "Language of menus and dialogs; untranslated text stays in English.",
                options: &[
                    ("en", "English"),
                    ("zh", "简体中文 (Chinese, Simplified)"),
                    ("zh-TW", "繁體中文 (Chinese, Traditional)"),
                    ("ko", "한국어 (Korean)"),
                    ("fr", "Français (French)"),
                    ("pl", "Polski (Polish)"),
                    ("pt", "Português (Portuguese)"),
                    ("es", "Español (Spanish)"),
                    ("tr", "Türkçe (Turkish)"),
                    ("ru", "Русский (Russian)"),
                ],
            }],
        }],
        native: "",
    },
    Page {
        id: "general.dateFormats",
        title: "Date Formats",
        group: "",
        order: 1,
        keywords: &["date", "time", "pretty", "24-hour"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Toggle {
                    key: "general.dateFormat.overrideSystem",
                    label: "Override system date and time format",
                    hint: "",
                    children: &[
                        Text {
                            key: "general.dateFormat.pattern",
                            label: "Date format:",
                            hint: "Placeholders: yyyy, yy, MMMM, MMM, MM, M, dd, d",
                            placeholder: "",
                        },
                        Toggle { key: "general.dateFormat.use24Hour", label: "Use 24-hour time format", hint: "", children: &[] },
                    ],
                },
                Toggle {
                    key: "general.dateFormat.pretty",
                    label: "Use pretty formatting",
                    hint: "Show \"Today\", \"Yesterday\" and \"N min ago\" for recent dates",
                    children: &[],
                },
            ],
        }],
        native: "",
    },
    Page {
        id: "general.httpProxy",
        title: "HTTP Proxy",
        group: "",
        order: 2,
        keywords: &["proxy", "network", "socks", "http_proxy", "no_proxy", "connection"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Select {
                    key: "proxy.mode",
                    label: "Proxy:",
                    hint: "Auto-detect uses the system proxy: the HTTP_PROXY, HTTPS_PROXY and NO_PROXY environment variables.",
                    options: &[("none", "No proxy"), ("auto", "Auto-detect proxy settings"), ("manual", "Manual proxy configuration")],
                },
                Select { key: "proxy.kind", label: "Proxy type:", hint: "", options: &[("http", "HTTP"), ("socks", "SOCKS")] },
                Text { key: "proxy.host", label: "Host name:", hint: "", placeholder: "" },
                Number { key: "proxy.port", label: "Port number:", hint: "", min: 1.0, max: 65535.0, integer: true, unit: "" },
                Text {
                    key: "proxy.noProxy",
                    label: "No proxy for:",
                    hint: "Comma-separated host names; * matches any characters, e.g. *.example.com, 192.168.*",
                    placeholder: "",
                },
                Toggle {
                    key: "proxy.authenticate",
                    label: "Proxy authentication",
                    hint: "",
                    children: &[
                        Text { key: "proxy.login", label: "Login:", hint: "", placeholder: "" },
                        Text { key: "proxy.password", label: "Password:", hint: "", placeholder: "" },
                    ],
                },
                Note { text: "Check connection… asks for a URL and fetches it through these proxy settings." },
            ],
        }],
        native: "",
    },
    Page {
        id: "general.updates",
        title: "Updates",
        group: "",
        order: 3,
        keywords: &["update", "upgrade", "version", "automatic", "channel", "nightly", "stable"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Toggle {
                    key: "general.autoCheckUpdates",
                    label: "Check for updates automatically",
                    hint: "At startup and every 4 hours while OpenIDEA runs. Each new version is announced once per session.",
                    children: &[],
                },
                Select {
                    key: "general.updateChannel",
                    label: "Update channel:",
                    hint: "Nightly builds are less tested and come from GitHub only. Switching back to Stable keeps the nightly until the next stable release. Settings are shared, and an older stable may not read ones a nightly changed.",
                    options: &[("stable", "Stable"), ("nightly", "Nightly")],
                },
                Select {
                    key: "general.updateSource",
                    label: "Update source:",
                    hint: "Where updates are downloaded from. If it can't be reached, the other source is tried.",
                    options: &[("auto", "Automatic"), ("github", "GitHub"), ("cnb", "CNB (China mirror)")],
                },
                Toggle {
                    key: "general.showWhatsNewAfterUpdate",
                    label: "Show What's New after an update",
                    hint: "Opens a page with the release notes when a new version starts. Help › What's New opens it any time.",
                    children: &[],
                },
            ],
        }],
        native: "updates",
    },
    Page {
        id: "general.settingsSync",
        title: "Settings Sync",
        group: "",
        order: 4,
        keywords: &["settings repository", "git", "gist", "webdav", "backup", "share settings"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Select { key: "settingsSync.backend", label: "Sync via:", hint: "", options: &[("git", "Git repository"), ("webdav", "WebDAV")] },
                    Text {
                        key: "settingsSync.repository",
                        label: "Repository URL:",
                        hint: "A Git repository only you can read and write. A secret Gist's clone URL works too, but anyone with its link can read it. Git signs in with your own credentials; OpenIDEA stores none.",
                        placeholder: "",
                    },
                    Text {
                        key: "settingsSync.webdavUrl",
                        label: "Server URL:",
                        hint: "A WebDAV collection only you can read and write (Jianguoyun, Nextcloud, Alist…). A missing directory is created on the first sync.",
                        placeholder: "https://dav.example.com/dav/openidea",
                    },
                    Text { key: "settingsSync.webdavUsername", label: "Username:", hint: "", placeholder: "user@example.com" },
                    Text {
                        key: "settingsSync.webdavPassword",
                        label: "Password:",
                        hint: "Kept in the system credential store, never in the settings file.",
                        placeholder: "",
                    },
                    Toggle {
                        key: "settingsSync.auto",
                        label: "Sync automatically",
                        hint: "On startup and 30 seconds after the settings change. Templates and macros sync on startup and with Sync Now.",
                        children: &[],
                    },
                    Note { text: "Sync Now (in the project window) syncs the applied settings right away." },
                ],
            },
            Section {
                title: "Sync",
                opts: &[
                    Toggle { key: "settingsSync.appearance", label: "Appearance and themes", hint: "", children: &[] },
                    Toggle {
                        key: "settingsSync.editor",
                        label: "Editor",
                        hint: "Fonts, color schemes, code style, inspections and spelling.",
                        children: &[],
                    },
                    Toggle { key: "settingsSync.keymaps", label: "Keymaps", hint: "", children: &[] },
                    Toggle { key: "settingsSync.templates", label: "Live, file and postfix templates", hint: "", children: &[] },
                    Toggle { key: "settingsSync.macros", label: "Macros", hint: "", children: &[] },
                    Toggle { key: "settingsSync.ui", label: "Tool window layouts and view options", hint: "", children: &[] },
                    Toggle {
                        key: "settingsSync.plugins",
                        label: "Plugins",
                        hint: "Plugins installed on your other computers are offered here; nothing is installed or uninstalled without asking.",
                        children: &[],
                    },
                    Toggle {
                        key: "settingsSync.other",
                        label: "Other settings",
                        hint: "Never synced: passwords and tokens, environment variables, arguments, commands and paths, proxy, SSH, deployment, run targets, the download mirror, the MCP server and agent permissions.",
                        children: &[],
                    },
                ],
            },
        ],
        native: "",
    },
    // ------------------------------------------------------------------ File Colors, Scopes, Trust
    Page {
        id: "fileColors",
        title: "File Colors",
        group: GROUP,
        order: 15,
        keywords: &["colour", "color", "tab", "background", "tests", "non-project"],
        project_scope: true,
        default_project: true,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Toggle {
                    key: "fileColors.enabled",
                    label: "Enable file colors",
                    hint: "",
                    children: &[
                        Toggle { key: "fileColors.editorTabs", label: "Use in editor tabs", hint: "", children: &[] },
                        Toggle { key: "fileColors.projectView", label: "Use in project view", hint: "", children: &[] },
                    ],
                },
                Note { text: "File colors: a table of scopes and the background color each one gets." },
            ],
        }],
        native: "",
    },
    Page {
        id: "scopes",
        title: "Scopes",
        group: GROUP,
        order: 16,
        keywords: &["scope", "file set", "pattern"],
        project_scope: true,
        default_project: true,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[Note { text: "Scopes: named file sets, each a name and a pattern, edited in a list." }],
        }],
        native: "",
    },
    Page {
        id: "projectTrust",
        title: "Project Trust",
        group: GROUP,
        order: 17,
        keywords: &[],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[Note {
                text: "Trusted projects, restricted projects and trusted locations; decisions are saved in your user data and take effect immediately.",
            }],
        }],
        native: "",
    },
    // ------------------------------------------------------------------ Notifications
    Page {
        id: "notifications",
        title: "Notifications",
        group: GROUP,
        order: 20,
        keywords: &["balloon", "popup", "sound", "alerts", "system", "terminal", "command"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Toggle { key: "notifications.balloons", label: "Display balloon notifications", hint: "", children: &[] },
                    Toggle { key: "notifications.sound", label: "Play sound", hint: "", children: &[] },
                    Toggle { key: "notifications.systemNotifications", label: "Enable system notifications", hint: "", children: &[] },
                ],
            },
            Section {
                title: "Groups",
                opts: &[Note {
                    text: "Each notification group has its own popup type (Balloon, Sticky balloon, No popup) and Show in tool window switch.",
                }],
            },
            Section {
                title: "Terminal",
                opts: &[
                    Select {
                        key: "notifications.terminalCompletion",
                        label: "Notify when a terminal command finishes:",
                        hint: "Only while the tab cannot be seen. A command stopped with Ctrl-C, shell startup and short commands stay quiet; a non-zero exit always reports its code.",
                        options: &[("off", "Off"), ("longRunning", "Long-running commands"), ("all", "All commands")],
                    },
                    Number {
                        key: "notifications.terminalThresholdSeconds",
                        label: "Minimum run time of a long-running command:",
                        hint: "",
                        min: 1.0,
                        max: 86400.0,
                        integer: true,
                        unit: "seconds",
                    },
                ],
            },
        ],
        native: "",
    },
    // ------------------------------------------------------------------ Top level
    Page {
        id: "keymap",
        title: "Keymap",
        group: "",
        order: 10,
        keywords: &["shortcut", "keyboard", "hotkey", "binding", "preset", "vs code", "intellij"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[],
        native: "keymap",
    },
    Page {
        id: "plugins",
        title: "Plugins",
        group: "",
        order: 250,
        keywords: &["plugin", "extension", "wasm", "install", "theme", "marketplace"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[],
        native: "plugins",
    },
];
