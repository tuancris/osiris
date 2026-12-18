//! Settings › Editor pages, ported from OpenIDEA's `features/settings/pages/editor/*`,
//! `pages/builtins.tsx` (File Types) and the Editor pages of the vim / todo / templates features.

use super::spec::{Opt::*, Page, Section};

const MS: &str = "ms";

const ENCODINGS: &[(&str, &str)] = &[
    ("utf-8", "UTF-8"),
    ("utf-16le", "UTF-16LE"),
    ("utf-16be", "UTF-16BE"),
    ("gbk", "GBK"),
    ("gb18030", "GB18030"),
    ("big5", "Big5"),
    ("shift_jis", "Shift_JIS"),
    ("euc-kr", "EUC-KR"),
    ("windows-1252", "windows-1252"),
    ("iso-8859-1", "ISO-8859-1"),
    ("iso-8859-15", "ISO-8859-15"),
    ("koi8-r", "KOI8-R"),
];

const CODE_VISION_POSITIONS: &[(&str, &str)] = &[("top", "Top"), ("right", "Right")];

const FONT_WEIGHTS: &[(&str, &str)] = &[
    ("100", "Thin"),
    ("200", "ExtraLight"),
    ("300", "Light"),
    ("400", "Regular"),
    ("500", "Medium"),
    ("600", "SemiBold"),
    ("700", "Bold"),
    ("800", "ExtraBold"),
    ("900", "Black"),
];

const WORD_CASES: &[(&str, &str)] = &[("upper", "To upper"), ("lower", "To lower"), ("keep", "Do not change")];

/// Code Style › <Language> › Tabs and Indents.
macro_rules! cs_indents {
    ($l:literal) => {
        Section {
            title: "Tabs and Indents",
            opts: &[
                Toggle { key: concat!("editor.codeStyle.languages.", $l, ".useTab"), label: "Use tab character", hint: "", children: &[] },
                Number { key: concat!("editor.codeStyle.languages.", $l, ".tabSize"), label: "Tab size", hint: "", min: 1.0, max: 16.0, integer: true, unit: "" },
                Number { key: concat!("editor.codeStyle.languages.", $l, ".indent"), label: "Indent", hint: "", min: 1.0, max: 16.0, integer: true, unit: "" },
            ],
        }
    };
}

/// Code Style › <Language> › Wrapping.
macro_rules! cs_wrapping {
    ($l:literal) => {
        Section {
            title: "Wrapping",
            opts: &[Number {
                key: concat!("editor.codeStyle.languages.", $l, ".hardWrapAt"),
                label: "Hard wrap at",
                hint: "Shown as the right margin guide in the editor.",
                min: 1.0,
                max: 999.0,
                integer: true,
                unit: "columns",
            }],
        }
    };
}

/// Code Style › <Language> › Comment Code (languages with a line comment).
macro_rules! cs_comments {
    ($l:literal) => {
        Section {
            title: "Comment Code",
            opts: &[
                Toggle { key: concat!("editor.codeStyle.languages.", $l, ".lineCommentAtFirstColumn"), label: "Line comment at first column", hint: "", children: &[] },
                Toggle { key: concat!("editor.codeStyle.languages.", $l, ".lineCommentAddSpace"), label: "Add a space at line comment start", hint: "", children: &[] },
            ],
        }
    };
}

macro_rules! ts_space {
    ($l:literal, $k:literal, $label:literal) => {
        Toggle { key: concat!("editor.codeStyle.languages.", $l, ".spaces.", $k), label: $label, hint: "", children: &[] }
    };
}

/// Code Style › JavaScript / TypeScript page: indents, wrapping, comments, then the
/// TypeScript server's Spaces, Punctuation and Imports.
macro_rules! cs_ts_page {
    ($l:literal, $title:literal) => {
        cs_page!($l, $title, CS_KEYWORDS_TS, &[
            cs_indents!($l),
            cs_wrapping!($l),
            cs_comments!($l),
            Section {
                title: "Spaces",
                opts: &[
                    ts_space!($l, "insertSpaceAfterCommaDelimiter", "After comma"),
                    ts_space!($l, "insertSpaceAfterSemicolonInForStatements", "After semicolon in for statements"),
                    ts_space!($l, "insertSpaceBeforeAndAfterBinaryOperators", "Around binary operators"),
                    ts_space!($l, "insertSpaceAfterKeywordsInControlFlowStatements", "After control flow keywords"),
                    ts_space!($l, "insertSpaceAfterFunctionKeywordForAnonymousFunctions", "After function keyword in anonymous functions"),
                    ts_space!($l, "insertSpaceBeforeFunctionParenthesis", "Before function declaration parentheses"),
                    ts_space!($l, "insertSpaceAfterConstructor", "After constructor keyword"),
                    ts_space!($l, "insertSpaceAfterOpeningAndBeforeClosingNonemptyParenthesis", "Within parentheses"),
                    ts_space!($l, "insertSpaceAfterOpeningAndBeforeClosingNonemptyBrackets", "Within brackets"),
                    ts_space!($l, "insertSpaceAfterOpeningAndBeforeClosingNonemptyBraces", "Within braces"),
                    ts_space!($l, "insertSpaceAfterOpeningAndBeforeClosingEmptyBraces", "Within empty braces"),
                    ts_space!($l, "insertSpaceAfterOpeningAndBeforeClosingTemplateStringBraces", "Within template string interpolations"),
                    ts_space!($l, "insertSpaceAfterOpeningAndBeforeClosingJsxExpressionBraces", "Within JSX expressions"),
                    ts_space!($l, "insertSpaceAfterTypeAssertion", "After type assertion"),
                ],
            },
            Section {
                title: "Punctuation",
                opts: &[
                    Select {
                        key: concat!("editor.codeStyle.languages.", $l, ".semicolons"),
                        label: "Semicolons",
                        hint: "",
                        options: &[("ignore", "Keep as is"), ("insert", "Use semicolons"), ("remove", "Don't use semicolons")],
                    },
                    Select {
                        key: concat!("editor.codeStyle.languages.", $l, ".quotes"),
                        label: "Quotes",
                        hint: "For the strings and imports the TypeScript server adds.",
                        options: &[("auto", "As in the file"), ("single", "Single quotes"), ("double", "Double quotes")],
                    },
                ],
            },
            Section {
                title: "Imports",
                opts: &[
                    Select {
                        key: concat!("editor.codeStyle.languages.", $l, ".importModuleSpecifier"),
                        label: "Import paths",
                        hint: "For the imports the TypeScript server adds.",
                        options: &[
                            ("shortest", "Shortest"),
                            ("relative", "Relative"),
                            ("non-relative", "Non-relative (paths, baseUrl)"),
                            ("project-relative", "Relative within the project"),
                        ],
                    },
                    Select {
                        key: concat!("editor.codeStyle.languages.", $l, ".importModuleSpecifierEnding"),
                        label: "Import path ending",
                        hint: "",
                        options: &[
                            ("auto", "Automatic"),
                            ("minimal", "Minimal (./components)"),
                            ("index", "Index file (./components/index)"),
                            ("js", "Extension (./components/index.js)"),
                        ],
                    },
                    List {
                        key: concat!("editor.codeStyle.languages.", $l, ".autoImportFileExcludePatterns"),
                        label: "Do not auto-import from",
                        hint: "Files matching these globs, e.g. **/index.ts.",
                        placeholder: "**/index.ts",
                    },
                    List {
                        key: concat!("editor.codeStyle.languages.", $l, ".autoImportSpecifierExcludeRegexes"),
                        label: "Do not auto-import specifiers matching",
                        hint: "Regular expressions for the import path, e.g. ^node: or /index$.",
                        placeholder: "/index$",
                    },
                ],
            },
            Section {
                title: "",
                opts: &[Note {
                    text: "The TypeScript server applies Spaces and Punctuation to Reformat Code and to the code it adds. Files below a Prettier, Biome or oxfmt configuration are formatted by that tool.",
                }],
            },
        ])
    };
}

const CS_KEYWORDS: &[&str] = &["Scheme", "Tabs and Indents", "Tab size", "Indent", "Use tab character", "Wrapping", "Hard wrap at"];
const CS_KEYWORDS_COMMENTS: &[&str] = &["Scheme", "Tabs and Indents", "Tab size", "Indent", "Wrapping", "Hard wrap at", "Comment Code"];
const CS_KEYWORDS_TS: &[&str] = &["Scheme", "Tabs and Indents", "Wrapping", "Comment Code", "Spaces", "Punctuation", "Semicolons", "Imports"];

macro_rules! cs_page {
    ($l:literal, $title:literal, $kw:expr, $sections:expr) => {
        Page {
            id: concat!("editor.codeStyle.", $l),
            title: $title,
            group: "Editor",
            order: 100,
            keywords: $kw,
            project_scope: true,
            default_project: false,
            master: None,
            sections: $sections,
            native: "",
        }
    };
}

macro_rules! note_page {
    ($id:literal, $title:literal, $order:expr, $kw:expr, $project:expr, $note:literal) => {
        Page {
            id: $id,
            title: $title,
            group: "Editor",
            order: $order,
            keywords: $kw,
            project_scope: $project,
            default_project: false,
            master: None,
            sections: &[Section { title: "", opts: &[Note { text: $note }] }],
            native: "",
        }
    };
}

pub static PAGES: &[Page] = &[
    // ---- Editor › General ----
    Page {
        id: "editor.general",
        title: "General",
        group: "Editor",
        order: 20,
        keywords: &["mouse", "scroll", "wrap", "trailing spaces", "save"],
        project_scope: true,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "Markdown Images",
                opts: &[
                    Text { key: "editor.general.markdownImageFolder", label: "Image folder", hint: "Relative to the Markdown file.", placeholder: "" },
                    Text {
                        key: "editor.general.markdownImageNamePattern",
                        label: "Image name pattern",
                        hint: "For clipboard images: {timestamp} becomes YYYYMMDD-HHmmss. Source file names are preserved.",
                        placeholder: "",
                    },
                ],
            },
            Section {
                title: "Mouse Control",
                opts: &[
                    Toggle {
                        key: "editor.general.wheelZoom",
                        label: "Change font size with Ctrl/Command+Mouse Wheel",
                        hint: "",
                        children: &[Select { key: "editor.general.wheelZoomScope", label: "", hint: "", options: &[("active", "Active editor"), ("all", "All editors")] }],
                    },
                    Toggle { key: "editor.general.dragAndDrop", label: "Enable drag-and-drop functionality in editor", hint: "", children: &[] },
                ],
            },
            Section {
                title: "Soft Wraps",
                opts: &[Toggle {
                    key: "editor.softWrap",
                    label: "Soft-wrap files",
                    hint: "",
                    children: &[
                        Text { key: "editor.general.softWrapFiles", label: "File patterns", hint: "Use ; to separate patterns. * matches every file.", placeholder: "*.md; *.txt" },
                        Toggle { key: "editor.general.softWrapIndent", label: "Use original line's indent for wrapped parts", hint: "", children: &[] },
                    ],
                }],
            },
            Section {
                title: "Virtual Space",
                opts: &[Toggle { key: "editor.general.scrollPastEnd", label: "Show virtual space at file bottom", hint: "", children: &[] }],
            },
            Section {
                title: "Scrolling",
                opts: &[Select {
                    key: "editor.general.caretScroll",
                    label: "When caret is moved:",
                    hint: "",
                    options: &[
                        ("center", "Prefer scrolling editor canvas to keep caret line centered"),
                        ("minimize", "Prefer moving caret line to minimize editor scrolling"),
                    ],
                }],
            },
            Section {
                title: "Gutter",
                opts: &[Toggle {
                    key: "editor.general.highlightModifiedLines",
                    label: "Highlight modified lines in the gutter",
                    hint: "",
                    children: &[Toggle {
                        key: "editor.general.highlightModifiedLinesInScrollbar",
                        label: "Highlight modified lines in error stripe on the scrollbar",
                        hint: "",
                        children: &[],
                    }],
                }],
            },
            Section {
                title: "Large Files",
                opts: &[Number {
                    key: "editor.maxCodeInsightFileSizeMb",
                    label: "Maximum file size for code insight",
                    hint: "Reopen files to apply the new limit.",
                    min: 1.0,
                    max: 50.0,
                    integer: true,
                    unit: "MiB",
                }],
            },
            Section {
                title: "Save Files",
                opts: &[
                    Toggle {
                        key: "files.trimTrailingWhitespace",
                        label: "Remove trailing spaces on:",
                        hint: "",
                        children: &[
                            Select { key: "editor.general.stripTrailingScope", label: "", hint: "", options: &[("modified", "Modified lines"), ("all", "All lines")] },
                            Toggle { key: "editor.general.keepTrailingOnCaretLine", label: "Keep trailing spaces on caret line", hint: "", children: &[] },
                        ],
                    },
                    Toggle { key: "editor.general.removeTrailingBlankLines", label: "Remove trailing blank lines at the end of saved files", hint: "", children: &[] },
                    Toggle { key: "files.ensureFinalNewline", label: "Ensure every saved file ends with a line break", hint: "", children: &[] },
                    Toggle {
                        key: "editor.formatOnSave",
                        label: "Reformat code on save",
                        hint: "Runs the language server's formatter before an explicit save (Actions on Save).",
                        children: &[],
                    },
                ],
            },
        ],
        native: "",
    },
    Page {
        id: "editor.general.autoImport",
        title: "Auto Import",
        group: "Editor",
        order: 0,
        keywords: &["import", "organize imports", "unambiguous", "paste"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Select { key: "editor.autoImport.importsOnPaste", label: "Insert imports on paste", hint: "", options: &[("always", "Always"), ("ask", "Ask"), ("never", "Never")] },
                Toggle {
                    key: "editor.autoImport.addUnambiguous",
                    label: "Add unambiguous imports on the fly",
                    hint: "Applies the import quick fix of an unresolved reference when the language server offers exactly one.",
                    children: &[],
                },
                Toggle {
                    key: "editor.autoImport.optimizeOnTheFly",
                    label: "Optimize imports on the fly",
                    hint: "Runs Optimize Imports when the file has no errors, unless it would change the caret line.",
                    children: &[],
                },
            ],
        }],
        native: "",
    },
    Page {
        id: "editor.general.appearance",
        title: "Appearance",
        group: "Editor",
        order: 1,
        keywords: &["caret", "line numbers", "whitespace", "indent guides", "distraction free", "zen"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "Caret",
                opts: &[
                    Toggle {
                        key: "editor.appearance.caretBlinking",
                        label: "Caret blinking (ms):",
                        hint: "",
                        children: &[Number { key: "editor.appearance.caretBlinkPeriod", label: "", hint: "", min: 100.0, max: 2000.0, integer: true, unit: "" }],
                    },
                    Toggle { key: "editor.appearance.smoothCaretBlinking", label: "Use smooth caret blinking", hint: "", children: &[] },
                    Toggle { key: "editor.appearance.blockCaret", label: "Use block caret", hint: "", children: &[] },
                    Toggle {
                        key: "editor.appearance.smoothCaretMovement",
                        label: "Use smooth caret movement",
                        hint: "",
                        children: &[Select { key: "editor.appearance.caretMovementStyle", label: "", hint: "", options: &[("snappy", "Snappy"), ("gliding", "Gliding")] }],
                    },
                ],
            },
            Section {
                title: "Code Structure",
                opts: &[
                    Toggle { key: "editor.appearance.hardWrapGuides", label: "Show hard wrap and visual guides (configured in Code Style options)", hint: "", children: &[] },
                    Toggle {
                        key: "editor.appearance.lineNumbers",
                        label: "Show line numbers",
                        hint: "",
                        children: &[Select {
                            key: "editor.appearance.lineNumberMode",
                            label: "",
                            hint: "",
                            options: &[("absolute", "Absolute"), ("relative", "Relative"), ("hybrid", "Hybrid")],
                        }],
                    },
                    Toggle { key: "editor.appearance.methodSeparators", label: "Show method separators", hint: "", children: &[] },
                    Toggle {
                        key: "editor.appearance.indentGuides",
                        label: "Show indent guides",
                        hint: "",
                        children: &[Toggle {
                            key: "editor.appearance.rainbowIndentGuides",
                            label: "Rainbow indent guides",
                            hint: "",
                            children: &[Toggle { key: "editor.appearance.rainbowIndentGuidesFill", label: "Fill indent levels", hint: "", children: &[] }],
                        }],
                    },
                ],
            },
            Section {
                title: "Presentation",
                opts: &[
                    Toggle {
                        key: "editor.showWhitespace",
                        label: "Show whitespaces",
                        hint: "",
                        children: &[
                            Toggle { key: "editor.appearance.whitespaceLeading", label: "Leading", hint: "", children: &[] },
                            Toggle { key: "editor.appearance.whitespaceInner", label: "Inner", hint: "", children: &[] },
                            Toggle { key: "editor.appearance.whitespaceTrailing", label: "Trailing", hint: "", children: &[] },
                        ],
                    },
                    Toggle { key: "editor.appearance.renderDocComments", label: "Render documentation comments", hint: "", children: &[] },
                    Number {
                        key: "editor.appearance.distractionFreeWidth",
                        label: "Distraction free mode text width:",
                        hint: "",
                        min: 20.0,
                        max: 500.0,
                        integer: true,
                        unit: "chars",
                    },
                ],
            },
            Section {
                title: "Code Assistance",
                opts: &[Toggle { key: "editor.appearance.intentionBulb", label: "Show intention bulb", hint: "", children: &[] }],
            },
        ],
        native: "",
    },
    Page {
        id: "editor.general.breadcrumbs",
        title: "Breadcrumbs",
        group: "Editor",
        order: 2,
        keywords: &[],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Toggle {
                    key: "editor.breadcrumbs.show",
                    label: "Show breadcrumbs:",
                    hint: "The project path is always shown in the status bar navigation bar.",
                    children: &[Select { key: "editor.breadcrumbs.placement", label: "", hint: "", options: &[("top", "Top"), ("bottom", "Bottom")] }],
                },
                List {
                    key: "editor.breadcrumbs.disabledLanguages",
                    label: "Hide breadcrumbs for languages",
                    hint: "Language ids without breadcrumbs (Show breadcrumbs for: unchecked languages).",
                    placeholder: "markdown; yaml",
                },
            ],
        }],
        native: "",
    },
    Page {
        id: "editor.general.codeCompletion",
        title: "Code Completion",
        group: "Editor",
        order: 3,
        keywords: &["autocomplete", "suggestions", "case sensitive", "parameter info", "popup", "sort", "parentheses"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Toggle {
                        key: "editor.completion.matchCase",
                        label: "Match case:",
                        hint: "",
                        children: &[Select {
                            key: "editor.completion.caseSensitivity",
                            label: "",
                            hint: "",
                            options: &[("first", "First letter only"), ("all", "All letters")],
                        }],
                    },
                    Toggle {
                        key: "editor.completion.autoInsertSingle",
                        label: "Automatically insert single suggestions",
                        hint: "When Basic Completion (\u{2303}Space) finds only one suggestion.",
                        children: &[],
                    },
                    Toggle {
                        key: "editor.completion.sortAlphabetically",
                        label: "Sort suggestions alphabetically",
                        hint: "Also toggled by Sort by name in the completion popup.",
                        children: &[],
                    },
                    Toggle {
                        key: "editor.completion.autoPopup",
                        label: "Show suggestions as you type",
                        hint: "",
                        children: &[Toggle {
                            key: "editor.completion.insertOnSpecialKeys",
                            label: "Insert selected suggestion by pressing space, dot, or other context-dependent keys",
                            hint: "",
                            children: &[],
                        }],
                    },
                    Toggle {
                        key: "editor.completion.showDocumentation",
                        label: "Show the documentation popup in",
                        hint: "",
                        children: &[Number { key: "editor.completion.documentationDelay", label: "", hint: "", min: 0.0, max: 5000.0, integer: true, unit: MS }],
                    },
                    Toggle {
                        key: "editor.completion.insertParentheses",
                        label: "Insert parentheses automatically when applicable",
                        hint: "Function and method suggestions get (); the caret goes inside unless there are no parameters.",
                        children: &[],
                    },
                ],
            },
            Section {
                title: "Parameter Info",
                opts: &[Toggle {
                    key: "editor.completion.parameterInfo",
                    label: "Show the parameter info popup in",
                    hint: "",
                    children: &[Number { key: "editor.completion.parameterInfoDelay", label: "", hint: "", min: 0.0, max: 5000.0, integer: true, unit: MS }],
                }],
            },
        ],
        native: "",
    },
    Page {
        id: "editor.general.codeFolding",
        title: "Code Folding",
        group: "Editor",
        order: 4,
        keywords: &["fold", "collapse"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[Toggle {
                    key: "editor.folding.showOutline",
                    label: "Show code folding outline",
                    hint: "",
                    children: &[
                        Select { key: "editor.folding.outlineVisibility", label: "", hint: "", options: &[("hover", "On hover"), ("always", "Always")] },
                        Toggle { key: "editor.folding.showBottomArrows", label: "Show bottom arrows", hint: "", children: &[] },
                    ],
                }],
            },
            Section {
                title: "Fold by default:",
                opts: &[
                    Toggle { key: "editor.folding.fileHeader", label: "File header", hint: "", children: &[] },
                    Toggle { key: "editor.folding.imports", label: "Imports", hint: "", children: &[] },
                    Toggle { key: "editor.folding.docComments", label: "Documentation comments", hint: "", children: &[] },
                    Toggle { key: "editor.folding.goShortBlocks", label: "Short Go error guards and case clauses", hint: "", children: &[] },
                ],
            },
        ],
        native: "",
    },
    Page {
        id: "editor.general.editorTabs",
        title: "Editor Tabs",
        group: "Editor",
        order: 5,
        keywords: &["tab limit", "preview tab", "close button", "pinned", "squeeze", "rows"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "Appearance",
                opts: &[
                    Select {
                        key: "editor.tabs.placement",
                        label: "Tab placement",
                        hint: "",
                        options: &[("top", "Top"), ("bottom", "Bottom"), ("left", "Left"), ("right", "Right"), ("none", "None")],
                    },
                    Select {
                        key: "editor.tabs.multipleRows",
                        label: "Show tabs in:",
                        hint: "",
                        options: &[("false", "One row"), ("true", "Multiple rows")],
                    },
                    Select {
                        key: "editor.tabs.oneRowOverflow",
                        label: "One row, and if tabs don't fit:",
                        hint: "",
                        options: &[("scroll", "Scroll the tabs panel"), ("squeeze", "Squeeze tabs")],
                    },
                    Toggle { key: "editor.tabs.pinnedSeparateRow", label: "Show pinned tabs in a separate row", hint: "", children: &[] },
                    Toggle { key: "editor.tabs.showFileIcon", label: "Show file icon", hint: "", children: &[] },
                    Toggle { key: "editor.tabs.showExtension", label: "Show file extension", hint: "", children: &[] },
                    Toggle { key: "editor.tabs.showDirectoryForNonUnique", label: "Show directory for non-unique file names", hint: "", children: &[] },
                    Toggle { key: "editor.tabs.markModified", label: "Mark modified (*)", hint: "", children: &[] },
                    Toggle { key: "editor.tabs.showFullPathOnHover", label: "Show full path on mouse hover", hint: "", children: &[] },
                    Toggle {
                        key: "editor.tabs.showCloseButton",
                        label: "Show close button",
                        hint: "",
                        children: &[Select { key: "editor.tabs.closeButtonPosition", label: "Close button position", hint: "", options: &[("right", "Right"), ("left", "Left")] }],
                    },
                ],
            },
            Section {
                title: "Tab Order",
                opts: &[
                    Toggle { key: "editor.tabs.sortAlphabetically", label: "Sort tabs alphabetically", hint: "", children: &[] },
                    Toggle { key: "editor.tabs.openAtEnd", label: "Open new tabs at the end", hint: "", children: &[] },
                ],
            },
            Section {
                title: "Opening Policy",
                opts: &[Toggle { key: "editor.tabs.previewTab", label: "Enable preview tab", hint: "", children: &[] }],
            },
            Section {
                title: "Closing Policy",
                opts: &[
                    Number { key: "editor.tabs.tabLimit", label: "Tab limit", hint: "", min: 1.0, max: 100.0, integer: true, unit: "" },
                    Select {
                        key: "editor.tabs.closingPolicy",
                        label: "When the tab limit is reached:",
                        hint: "",
                        options: &[("unchanged", "Close non-modified files first"), ("lru", "Close least recently used files")],
                    },
                    Select {
                        key: "editor.tabs.activateOnClose",
                        label: "When the current tab is closed, activate:",
                        hint: "",
                        options: &[("left", "The tab on the left"), ("right", "The tab on the right"), ("mru", "Most recently opened tab")],
                    },
                ],
            },
        ],
        native: "",
    },
    Page {
        id: "editor.general.gutterIcons",
        title: "Gutter Icons",
        group: "Editor",
        order: 6,
        keywords: &[],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[Toggle {
                key: "editor.showGutterIcons",
                label: "Show gutter icons",
                hint: "",
                children: &[List {
                    key: "editor.gutterIconsDisabled",
                    label: "Hidden gutter icons",
                    hint: "Ids of hidden icons: run (Run configurations and tests), bookmarks, inheritors (Implemented and overridden declarations), supers (Implementing and overriding methods), colors (Color preview), springRequests (Spring request mappings).",
                    placeholder: "run; bookmarks",
                }],
            }],
        }],
        native: "",
    },
    Page {
        id: "editor.general.inlineCompletion",
        title: "Inline Completion",
        group: "Editor",
        order: 7,
        keywords: &["ghost text", "inline suggestions", "full line completion", "copilot"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Note {
                        text: "Gray suggestions at the caret from language servers that support inline completion. Tab accepts a suggestion, Escape dismisses it.",
                    },
                    Toggle {
                        key: "editor.inlineCompletion.enabled",
                        label: "Enable inline completion",
                        hint: "",
                        children: &[Toggle {
                            key: "editor.inlineCompletion.onlyOnPause",
                            label: "Show only when typing pauses for",
                            hint: "",
                            children: &[Number { key: "editor.inlineCompletion.pauseMs", label: "", hint: "", min: 0.0, max: 3000.0, integer: true, unit: MS }],
                        }],
                    },
                ],
            },
            Section {
                title: "Languages",
                opts: &[List {
                    key: "editor.inlineCompletion.disabledLanguages",
                    label: "Hide inline completion for languages",
                    hint: "Language ids without inline completion (Show inline completion for: unchecked languages).",
                    placeholder: "markdown; yaml",
                }],
            },
        ],
        native: "",
    },
    note_page!(
        "editor.general.postfixCompletion",
        "Postfix Completion",
        7,
        &["postfix", "template", ".if", ".var", ".for"],
        false,
        "Postfix templates are configured in the editor window."
    ),
    Page {
        id: "editor.general.richTextCopy",
        title: "Rich-Text Copy",
        group: "Editor",
        order: 8,
        keywords: &[],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[Toggle {
                key: "editor.general.richTextCopy",
                label: "Copy as rich text by default",
                hint: "Copied code keeps the editor's syntax colors and font when pasted into documents and mail.",
                children: &[],
            }],
        }],
        native: "",
    },
    Page {
        id: "editor.general.smartKeys",
        title: "Smart Keys",
        group: "Editor",
        order: 9,
        keywords: &["brackets", "quotes", "home", "camel humps", "clipboard", "paste", "indent", "snake case"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Toggle { key: "editor.smartKeys.smartHome", label: "Home moves caret to first non-whitespace character", hint: "", children: &[] },
                    Toggle {
                        key: "editor.smartKeys.pairBrackets",
                        label: "Insert paired brackets (), [], {}",
                        hint: "Also pairs <> for generics where the syntax says a type starts.",
                        children: &[],
                    },
                    Toggle { key: "editor.smartKeys.pairQuotes", label: "Insert pair quote", hint: "", children: &[] },
                    Toggle {
                        key: "editor.smartKeys.camelHumps",
                        label: "Use \"CamelHumps\" words",
                        hint: "\u{2325}\u{2190} / \u{2325}\u{2192} and \u{2325}\u{232B} stop at humps of camelCase names.",
                        children: &[],
                    },
                    Toggle { key: "editor.smartKeys.surroundSelection", label: "Surround selection on typing quote or brace", hint: "", children: &[] },
                    Toggle { key: "editor.smartKeys.tabOutOfPair", label: "Jump outside closing bracket/quote with Tab", hint: "", children: &[] },
                    Toggle {
                        key: "editor.smartKeys.semicolonAtStatementEnd",
                        label: "Move ';' typed before ')' to the end of the statement",
                        hint: "In foo(bar|), typing ; gives foo(bar);|. Only when nothing but ) follows the caret; not in for headers, strings or comments.",
                        children: &[],
                    },
                    Toggle { key: "editor.smartKeys.simultaneousTagEditing", label: "Simultaneous <tag></tag> editing", hint: "", children: &[] },
                ],
            },
            Section {
                title: "Line Copy and Paste",
                opts: &[
                    // OpenIDEA shows these inverted ("Don't copy/cut ...", "Don't select ..."); Toggle has no invert.
                    Toggle {
                        key: "editor.smartKeys.copyLineWhenNoSelection",
                        label: "Copy/cut the current line when invoking Copy or Cut with no selection",
                        hint: "",
                        children: &[Toggle {
                            key: "editor.smartKeys.selectCopiedLine",
                            label: "Select the copied line after invoking Copy with no selection",
                            hint: "",
                            children: &[],
                        }],
                    },
                    Select {
                        key: "editor.smartKeys.linePasteMode",
                        label: "When pasting a line copied with no selection",
                        hint: "",
                        options: &[
                            ("above", "Paste above the caret line"),
                            ("caret", "Paste at the caret line"),
                            ("trim", "Trim if pasted in the middle of a line"),
                        ],
                    },
                ],
            },
            Section {
                title: "Enter",
                opts: &[
                    Toggle { key: "editor.smartKeys.smartIndent", label: "Smart indent", hint: "", children: &[] },
                    Toggle { key: "editor.smartKeys.insertDocStub", label: "Insert documentation comment stub", hint: "", children: &[] },
                ],
            },
            Section {
                title: "",
                opts: &[
                    Select {
                        key: "editor.smartKeys.backspaceUnindent",
                        label: "Unindent on Backspace",
                        hint: "",
                        options: &[("autoindent", "To proper indent position"), ("nearest", "To nearest indent position"), ("none", "Disabled")],
                    },
                    Select {
                        key: "editor.smartKeys.reformatOnPaste",
                        label: "Reformat on paste",
                        hint: "",
                        options: &[("none", "None"), ("indentBlock", "Indent Block"), ("indentEachLine", "Indent Each Line")],
                    },
                    Toggle { key: "editor.smartKeys.escapeOnPaste", label: "Escape text on paste in string literals", hint: "", children: &[] },
                ],
            },
            Section {
                title: "Cycle Identifier Case",
                opts: &[
                    Toggle { key: "editor.smartKeys.cycleCase.snake", label: "snake_case", hint: "", children: &[] },
                    Toggle { key: "editor.smartKeys.cycleCase.screaming", label: "SCREAMING_SNAKE_CASE", hint: "", children: &[] },
                    Toggle { key: "editor.smartKeys.cycleCase.kebab", label: "kebab-case", hint: "", children: &[] },
                    Toggle { key: "editor.smartKeys.cycleCase.camel", label: "camelCase", hint: "", children: &[] },
                    Toggle { key: "editor.smartKeys.cycleCase.pascal", label: "PascalCase", hint: "", children: &[] },
                ],
            },
        ],
        native: "",
    },
    Page {
        id: "editor.general.stickyLines",
        title: "Sticky Lines",
        group: "Editor",
        order: 10,
        keywords: &["sticky scroll", "Markdown"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Toggle {
                    key: "editor.stickyScroll",
                    label: "Show sticky lines while scrolling",
                    hint: "",
                    children: &[Number { key: "editor.codeEditing.stickyLinesMax", label: "Maximum number of lines", hint: "", min: 1.0, max: 20.0, integer: true, unit: "" }],
                },
                List {
                    key: "editor.codeEditing.stickyLinesDisabledLanguages",
                    label: "Hide sticky lines for languages",
                    hint: "Language ids without sticky lines (Show sticky lines for: unchecked languages).",
                    placeholder: "markdown; yaml",
                },
            ],
        }],
        native: "",
    },
    // ---- Editor › Code Editing ----
    Page {
        id: "editor.codeEditing",
        title: "Code Editing",
        group: "Editor",
        order: 21,
        keywords: &["highlight", "quick documentation", "hover", "error", "diagnostic", "tooltip"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "Highlight on Caret Movement",
                opts: &[
                    Toggle { key: "editor.codeEditing.highlightUsages", label: "Usages of element at caret", hint: "", children: &[] },
                    Toggle { key: "editor.codeEditing.highlightBraces", label: "Matched brace", hint: "", children: &[] },
                    Toggle { key: "editor.codeEditing.highlightSelection", label: "Occurrences of selected text", hint: "", children: &[] },
                ],
            },
            Section {
                title: "Quick Documentation",
                opts: &[Toggle {
                    key: "editor.codeEditing.quickDocOnHover",
                    label: "Show quick documentation on hover",
                    hint: "",
                    children: &[Number { key: "editor.codeEditing.quickDocDelay", label: "Tooltip delay", hint: "", min: 100.0, max: 5000.0, integer: true, unit: MS }],
                }],
            },
            Section {
                title: "Error Highlighting",
                opts: &[
                    Toggle { key: "editor.codeEditing.nextErrorErrorsOnly", label: "Next error action goes to high priority problems only", hint: "", children: &[] },
                    Toggle {
                        key: "editor.codeEditing.showDiagnosticSourceOnHover",
                        label: "Show diagnostic source and code on hover",
                        hint: "Shows the language server and rule code beneath each problem in editor tooltips. The Problems tool window always shows them.",
                        children: &[],
                    },
                ],
            },
        ],
        native: "",
    },
    // ---- Editor › Font ----
    Page {
        id: "editor.font",
        title: "Font",
        group: "Editor",
        order: 22,
        keywords: &["typeface", "monospace", "ligatures", "font size", "line spacing", "font weight", "bold"],
        project_scope: true,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Toggle { key: "editor.onlyMonospacedFonts", label: "Show only monospaced fonts", hint: "", children: &[] },
                    Number { key: "editor.fontSize", label: "Size:", hint: "", min: 6.0, max: 72.0, integer: false, unit: "px" },
                    Number { key: "editor.lineHeight", label: "Line height:", hint: "", min: 8.0, max: 120.0, integer: false, unit: "px" },
                    Toggle { key: "editor.ligatures", label: "Enable ligatures", hint: "", children: &[] },
                ],
            },
            Section {
                title: "Typography Settings",
                opts: &[
                    Select { key: "editor.fontWeight", label: "Main font weight:", hint: "", options: FONT_WEIGHTS },
                    Select { key: "editor.boldFontWeight", label: "Bold font weight:", hint: "Used wherever the color scheme shows text in bold", options: FONT_WEIGHTS },
                    Text { key: "editor.fallbackFont", label: "Fallback font:", hint: "For symbols not supported by the main font", placeholder: "" },
                ],
            },
        ],
        native: "font",
    },
    // ---- Editor › Color Scheme ----
    Page {
        id: "editor.colorScheme",
        title: "Color Scheme",
        group: "Editor",
        order: 23,
        keywords: &["colors", "syntax highlighting", "theme", "foreground", "background", "bold", "italic"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "",
            opts: &[
                Select {
                    key: "editor.colorScheme",
                    label: "Scheme",
                    hint: "",
                    options: &[
                        ("theme-default", "Theme default"),
                        ("light", "Islands Light"),
                        ("dark", "Islands Dark"),
                        ("dark-hc", "High Contrast"),
                        ("solarized-light", "Solarized Light"),
                        ("solarized-dark", "Solarized Dark"),
                    ],
                },
                Note { text: "Token colors are edited on the Color Scheme sub-pages in the editor window." },
            ],
        }],
        native: "",
    },
    Page {
        id: "editor.colorScheme.general",
        title: "General",
        group: "Editor",
        order: 1,
        keywords: &[],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[Section { title: "", opts: &[Note { text: "The attribute color table is edited in the editor window." }] }],
        native: "",
    },
    Page {
        id: "editor.colorScheme.language-defaults",
        title: "Language Defaults",
        group: "Editor",
        order: 2,
        keywords: &["semantic highlighting", "rainbow"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section { title: "", opts: &[Note { text: "The attribute color table is edited in the editor window." }] },
            Section {
                title: "Language Defaults",
                opts: &[
                    Toggle {
                        key: "editor.semanticHighlighting",
                        label: "Semantic highlighting",
                        hint: "Local variables and parameters get a colour derived from their name (needs a language server).",
                        children: &[],
                    },
                    Toggle {
                        key: "editor.dimInactiveCode",
                        label: "Dim inactive preprocessor code",
                        hint: "Grey out the #if/#ifdef branches clangd reports as inactive (C and C++).",
                        children: &[],
                    },
                    Toggle {
                        key: "editor.rainbowBrackets",
                        label: "Rainbow brackets",
                        hint: "Color (), [] and {} by nesting depth; unmatched brackets use the error color.",
                        children: &[
                            Toggle { key: "editor.rainbowBracketKinds.round", label: "Round brackets ( )", hint: "", children: &[] },
                            Toggle { key: "editor.rainbowBracketKinds.square", label: "Square brackets [ ]", hint: "", children: &[] },
                            Toggle { key: "editor.rainbowBracketKinds.curly", label: "Curly braces { }", hint: "", children: &[] },
                            Toggle {
                                key: "editor.rainbowBracketKinds.angle",
                                label: "Angle brackets and tags < >",
                                hint: "Type arguments and parameters, and HTML, XML and JSX tags, where the syntax tree marks them; comparisons stay uncolored. They count toward the depth of what they enclose: an element's tags take one level, its content the next.",
                                children: &[],
                            },
                            Number { key: "editor.rainbowBracketColors", label: "Number of colors", hint: "", min: 2.0, max: 5.0, integer: true, unit: "" },
                        ],
                    },
                ],
            },
        ],
        native: "",
    },
    note_page!("editor.colorScheme.debugger", "Debugger", 3, &["breakpoint", "inline values"], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.console-colors", "Console Colors", 4, &["terminal", "ansi", "console", "background"], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.git", "Git", 5, &["git", "blame", "branch", "inline blame", "decoration"], false, "The attribute color table is edited in the editor window."),
    note_page!(
        "editor.colorScheme.diff-and-merge",
        "Diff & Merge",
        6,
        &["diff", "merge", "conflict", "changed lines", "inserted", "deleted"],
        false,
        "The attribute color table is edited in the editor window."
    ),
    note_page!("editor.colorScheme.python", "Python", 7, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.shell-script", "Shell Script", 8, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.markdown", "Markdown", 9, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.regexp", "RegExp", 10, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.csharp", "C#", 11, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.c-cpp", "C/C++", 12, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.go", "Go", 13, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.java", "Java", 14, &[], false, "The attribute color table is edited in the editor window."),
    note_page!(
        "editor.colorScheme.javascript-and-typescript",
        "JavaScript and TypeScript",
        15,
        &[],
        false,
        "The attribute color table is edited in the editor window."
    ),
    note_page!("editor.colorScheme.julia", "Julia", 16, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.kotlin", "Kotlin", 17, &[], false, "The attribute color table is edited in the editor window."),
    note_page!("editor.colorScheme.php", "PHP", 18, &[], false, "The attribute color table is edited in the editor window."),
    // ---- Editor › Code Style ----
    Page {
        id: "editor.codeStyle",
        title: "Code Style",
        group: "Editor",
        order: 24,
        keywords: &["indent", "tabs", "line separator", "editorconfig", "right margin", "scheme", "formatter"],
        project_scope: true,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "General",
                opts: &[
                    Select {
                        key: "editor.codeStyle.lineSeparator",
                        label: "Line separator",
                        hint: "Used for new files.",
                        options: &[
                            ("system", "System-Dependent"),
                            ("lf", "Unix and macOS (\\n)"),
                            ("crlf", "Windows (\\r\\n)"),
                            ("cr", "Classic Mac OS (\\r)"),
                        ],
                    },
                    Number { key: "editor.codeStyle.hardWrapAt", label: "Hard wrap at", hint: "", min: 1.0, max: 999.0, integer: true, unit: "columns" },
                    Note { text: "Visual guides (column numbers) are edited in the editor window." },
                ],
            },
            Section {
                title: "Indents Detection",
                opts: &[Toggle { key: "editor.codeStyle.detectIndents", label: "Detect and use existing file indents for editing", hint: "", children: &[] }],
            },
            Section {
                title: "EditorConfig",
                opts: &[Toggle {
                    key: "editor.codeStyle.editorconfig",
                    label: "Enable EditorConfig support",
                    hint: ".editorconfig files override indentation, line separators, encodings and save options.",
                    children: &[],
                }],
            },
            Section {
                title: "Formatter",
                opts: &[
                    List {
                        key: "editor.codeStyle.doNotFormat",
                        label: "Do not format",
                        hint: "File name patterns and folders (glob), e.g. *.min.js, generated/**.",
                        placeholder: "*.min.js",
                    },
                    Toggle {
                        key: "editor.codeStyle.formatterTagsEnabled",
                        label: "Turn formatter on/off with markers in code comments",
                        hint: "",
                        children: &[
                            Text { key: "editor.codeStyle.formatterOffTag", label: "Off", hint: "", placeholder: "@formatter:off" },
                            Text { key: "editor.codeStyle.formatterOnTag", label: "On", hint: "", placeholder: "@formatter:on" },
                            Toggle { key: "editor.codeStyle.formatterTagsRegexp", label: "Enable regular expressions in formatter markers", hint: "", children: &[] },
                        ],
                    },
                    Note { text: "Plugin formatters per language are chosen in the editor window." },
                ],
            },
        ],
        native: "",
    },
    Page {
        id: "editor.codeStyle.other",
        title: "Other File Types",
        group: "Editor",
        order: 1000,
        keywords: &["tab size", "indent"],
        project_scope: true,
        default_project: false,
        master: None,
        sections: &[Section {
            title: "Tabs and Indents",
            opts: &[
                // OpenIDEA: a checkbox bound inverted to editor.insertSpaces.
                Select { key: "editor.insertSpaces", label: "Use tab character", hint: "", options: &[("false", "Yes"), ("true", "No")] },
                Number { key: "editor.tabSize", label: "Tab size", hint: "", min: 1.0, max: 16.0, integer: true, unit: "" },
            ],
        }],
        native: "",
    },
    cs_page!(
        "python",
        "Python",
        CS_KEYWORDS_COMMENTS,
        &[
            cs_indents!("python"),
            cs_wrapping!("python"),
            cs_comments!("python"),
            Section {
                title: "",
                opts: &[Note {
                    text: "Ruff formats with the indent, tab character and hard wrap set here, and Black with the hard wrap, when no Ruff or Black configuration applies.",
                }],
            },
        ]
    ),
    cs_ts_page!("javascript", "JavaScript"),
    cs_ts_page!("typescript", "TypeScript"),
    cs_page!("xml", "XML", CS_KEYWORDS, &[cs_indents!("xml"), cs_wrapping!("xml")]),
    cs_page!("html", "HTML", CS_KEYWORDS, &[cs_indents!("html"), cs_wrapping!("html")]),
    cs_page!("css", "CSS", CS_KEYWORDS, &[cs_indents!("css"), cs_wrapping!("css")]),
    cs_page!("json", "JSON", CS_KEYWORDS_COMMENTS, &[cs_indents!("json"), cs_wrapping!("json"), cs_comments!("json")]),
    cs_page!("yaml", "YAML", CS_KEYWORDS_COMMENTS, &[cs_indents!("yaml"), cs_wrapping!("yaml"), cs_comments!("yaml")]),
    cs_page!(
        "sql",
        "SQL",
        &["Scheme", "Tabs and Indents", "Wrapping", "Comment Code", "Case", "Keywords", "Identifiers", "To upper"],
        &[
            cs_indents!("sql"),
            cs_wrapping!("sql"),
            cs_comments!("sql"),
            Section {
                title: "Case",
                opts: &[
                    Select { key: "editor.codeStyle.languages.sql.keywordCase", label: "Keywords", hint: "", options: WORD_CASES },
                    Select {
                        key: "editor.codeStyle.languages.sql.identifierCase",
                        label: "Identifiers",
                        hint: "Unquoted table, column and alias names; ClickHouse names keep their case.",
                        options: WORD_CASES,
                    },
                ],
            },
        ]
    ),
    // ---- Editor › Inspections ----
    note_page!(
        "editor.inspections",
        "Inspections",
        25,
        &["inspections", "inspection profile", "code analysis", "lint", "linter", "diagnostics", "severity"],
        false,
        "The inspection tree is edited in the editor window."
    ),
    // ---- Editor › Natural Languages ----
    note_page!(
        "editor.naturalLanguages",
        "Natural Languages",
        26,
        &["natural languages", "English", "grammar", "proofreading"],
        false,
        "English (USA, UK): bundled Hunspell dictionaries (SCOWL en_US and en_GB) and common programming terms, used by Proofreading \u{203A} Typo."
    ),
    Page {
        id: "editor.naturalLanguages.spelling",
        title: "Spelling",
        group: "Editor",
        order: 1,
        keywords: &["spelling", "typo", "dictionary", "accepted words", "custom dictionaries", "hunspell"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[Select {
                    key: "spelling.defaultDictionary",
                    label: "Default dictionary",
                    hint: "The dictionary the editor's Save '\u{2026}' to dictionary quick fix writes to.",
                    options: &[("project", "Project dictionary"), ("application", "Application dictionary")],
                }],
            },
            Section {
                title: "Custom dictionaries",
                opts: &[List {
                    key: "spelling.customDictionaries",
                    label: "Dictionary files",
                    hint: "Plain-text word lists (one word per line) or Hunspell .dic files; a .dic with its .aff beside it also accepts the inflected forms and compounds its rules allow. Relative paths resolve against the project root, ~/ against the home folder.",
                    placeholder: "~/dictionaries/team.dic",
                }],
            },
            Section {
                title: "Accepted words",
                opts: &[
                    List { key: "spelling.ideWords", label: "Application dictionary", hint: "Accepted in every project.", placeholder: "word" },
                    Note { text: "The project dictionary is stored with the project and edited in the editor window." },
                ],
            },
        ],
        native: "",
    },
    // ---- Editor › File Encodings ----
    Page {
        id: "editor.fileEncodings",
        title: "File Encodings",
        group: "Editor",
        order: 27,
        keywords: &["encoding", "charset", "utf-8", "bom", "native-to-ascii", "properties"],
        project_scope: true,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[
                    Select { key: "editor.encodings.global", label: "Global Encoding", hint: "Decodes files outside the project that are not valid UTF-8.", options: ENCODINGS },
                    Select {
                        key: "editor.encodings.project",
                        label: "Project Encoding",
                        hint: "Encoding of new files; decodes project files that are not valid UTF-8 and have no BOM.",
                        options: ENCODINGS,
                    },
                ],
            },
            Section {
                title: "Properties Files (*.properties)",
                opts: &[
                    Select { key: "editor.encodings.properties", label: "Default encoding for properties files", hint: "", options: ENCODINGS },
                    Toggle { key: "editor.encodings.nativeToAscii", label: "Transparent native-to-ascii conversion", hint: "", children: &[] },
                ],
            },
            Section {
                title: "",
                opts: &[
                    Select {
                        key: "editor.encodings.utf8Bom",
                        label: "Create UTF-8 files",
                        hint: "",
                        options: &[("never", "with NO BOM"), ("always", "with BOM"), ("windows", "with BOM under Windows, with no BOM otherwise")],
                    },
                    Note { text: "A charset in .editorconfig takes precedence. Change one file's encoding from the status bar." },
                ],
            },
        ],
        native: "",
    },
    // ---- Editor › Live Templates / File and Code Templates ----
    note_page!(
        "editor.liveTemplates",
        "Live Templates",
        28,
        &["snippet", "abbreviation", "surround", "template"],
        false,
        "Live templates are edited in the editor window."
    ),
    note_page!(
        "editor.fileTemplates",
        "File and Code Templates",
        26,
        &["new file", "class", "template", "file header", "includes", "scheme"],
        false,
        "File and code templates are edited in the editor window."
    ),
    // ---- Editor › File Types ----
    Page {
        id: "editor.files",
        title: "File Types",
        group: "Editor",
        order: 29,
        keywords: &["ignore", "ignored", "excluded", "glob", "exclude patterns", "association", "extension"],
        project_scope: true,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "Recognized File Types",
                opts: &[Note { text: "File name and hashbang patterns per language are edited in the editor window." }],
            },
            Section {
                title: "Files opened in associated applications",
                opts: &[List {
                    key: "files.associatedApplications",
                    label: "File name patterns",
                    hint: "Files matching these patterns open in their system application instead of an editor.",
                    placeholder: "*.xlsx",
                }],
            },
            Section {
                title: "Ignored Files and Folders",
                opts: &[
                    List {
                        key: "files.ignoredNames",
                        label: "Ignore files and folders",
                        hint: "Names (e.g. .DS_Store, *.pyc) hidden from the project tree, navigation bar, search, indexing and Git changes.",
                        placeholder: "*.ext",
                    },
                    List {
                        key: "files.exclude",
                        label: "Exclude patterns",
                        hint: "Glob patterns (e.g. **/dist, *.log) hidden from the project tree and skipped by search and indexing.",
                        placeholder: "",
                    },
                ],
            },
        ],
        native: "",
    },
    // ---- Editor › Inlay Hints ----
    Page {
        id: "editor.inlayHints",
        title: "Inlay Hints",
        group: "Editor",
        order: 33,
        keywords: &["hints", "code vision", "code lens", "usages", "inheritors", "code author", "parameter hints", "type hints"],
        project_scope: false,
        default_project: false,
        master: None,
        sections: &[
            Section {
                title: "",
                opts: &[Toggle {
                    key: "editor.inlayHints",
                    label: "Show inlay hints",
                    hint: "",
                    children: &[
                        Toggle { key: "editor.inlay.types", label: "Types", hint: "", children: &[] },
                        Toggle {
                            key: "editor.inlay.jsTsTypes",
                            label: "JavaScript and TypeScript types",
                            hint: "Type hints: needs Types on too.",
                            children: &[],
                        },
                        Toggle { key: "editor.inlay.parameters", label: "Parameter names", hint: "", children: &[] },
                        Toggle { key: "editor.inlay.closingLabels", label: "Closing labels", hint: "", children: &[] },
                        Toggle { key: "editor.inlay.other", label: "Other hints (chaining, closing labels\u{2026})", hint: "", children: &[] },
                    ],
                }],
            },
            Section {
                title: "Code Vision",
                opts: &[Toggle {
                    key: "editor.inlay.codeVision",
                    label: "Show Code Vision",
                    hint: "",
                    children: &[
                        Toggle {
                            key: "editor.inlay.codeVisionUsages",
                            label: "Usages",
                            hint: "",
                            children: &[
                                Select { key: "editor.inlay.codeVisionUsagesPosition", label: "Position", hint: "", options: CODE_VISION_POSITIONS },
                                Toggle { key: "editor.inlay.codeVisionNoUsages", label: "Show \u{201C}no usages\u{201D}", hint: "", children: &[] },
                            ],
                        },
                        Toggle {
                            key: "editor.inlay.codeVisionAuthor",
                            label: "Code author",
                            hint: "",
                            children: &[Select { key: "editor.inlay.codeVisionAuthorPosition", label: "Position", hint: "", options: CODE_VISION_POSITIONS }],
                        },
                    ],
                }],
            },
            Section {
                title: "Languages",
                opts: &[List {
                    key: "editor.inlay.disabledLanguages",
                    label: "Hide inlay hints for languages",
                    hint: "Language ids without inlay hints (Show inlay hints for: unchecked languages).",
                    placeholder: "markdown; yaml",
                }],
            },
        ],
        native: "",
    },
    // ---- Editor › TODO / Vim ----
    note_page!(
        "editor.todo",
        "TODO",
        40,
        &["todo", "fixme", "hack", "pattern"],
        false,
        "TODO patterns and filters are edited in the editor window."
    ),
    note_page!(
        "editor.vim",
        "Vim",
        45,
        &["vim", "ideavim", "ideavimrc", "emulation", "shortcut conflicts", "handler"],
        false,
        "Vim emulation, its rc file and shortcut conflicts are configured in the editor window."
    ),
];
