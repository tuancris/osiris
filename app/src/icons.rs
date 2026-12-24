//! The IntelliJ expui icon set (the same SVGs the original workbench used),
//! embedded at compile time. Only icons referenced here end up in the binary.

#[derive(Clone, Copy)]
pub struct Icon {
    pub light: &'static [u8],
    pub dark: Option<&'static [u8]>,
}

macro_rules! icon {
    ($p:literal) => {
        Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, ".svg")), dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, "_dark.svg"))) }
    };
    ($p:literal, light_only) => {
        Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, ".svg")), dark: None }
    };
}

pub(crate) use icon;

pub const MAIN_MENU: Icon = icon!("osiris/general/mainMenu", light_only);
pub const WIN_MIN: Icon = icon!("osiris/general/windowMinimize", light_only);
pub const WIN_MAX: Icon = icon!("osiris/general/windowMaximize", light_only);
pub const WIN_RESTORE: Icon = icon!("osiris/general/windowRestore", light_only);
pub const WIN_CLOSE: Icon = icon!("osiris/general/windowClose", light_only);
pub const CHEVRON_DOWN: Icon = icon!("expui/general/chevronDown");
pub const CHEVRON_RIGHT: Icon = icon!("expui/general/chevronRight");
pub const CLOSE: Icon = icon!("expui/general/close");
pub const SEARCH: Icon = icon!("expui/general/search@20x20");
pub const SETTINGS: Icon = icon!("expui/general/settings@20x20");
pub const HIDE: Icon = icon!("expui/general/remove");
pub const EXPAND_ALL: Icon = icon!("expui/general/expandAll");
pub const LOCATE: Icon = icon!("expui/general/locate");
pub const COLLAPSE_ALL: Icon = icon!("expui/general/collapseAll");
pub const BRANCH: Icon = icon!("expui/general/vcs");
pub const RUN: Icon = icon!("expui/run/run");
pub const DEBUG: Icon = icon!("expui/run/debug");
pub const STOP: Icon = icon!("expui/run/stop");
pub const RERUN: Icon = icon!("expui/run/rerun");

pub const TW_PROJECT: Icon = icon!("expui/toolwindows/project@20x20");
pub const TW_COMMIT: Icon = icon!("expui/toolwindows/commit@20x20");
pub const TW_STRUCTURE: Icon = icon!("expui/toolwindows/structure@20x20");
pub const TW_RUN: Icon = icon!("expui/toolwindows/run@20x20");
pub const TW_TERMINAL: Icon = icon!("expui/toolwindows/terminal@20x20");
pub const TERMINAL: Icon = icon!("expui/toolwindows/terminal");
pub const TW_PROBLEMS: Icon = icon!("expui/toolwindows/problems@20x20");
pub const TW_VCS: Icon = icon!("expui/toolwindows/vcs@20x20");
pub const TW_NOTIFICATIONS: Icon = icon!("expui/toolwindows/notifications@20x20");

pub const TW_BOOKMARKS: Icon = icon!("expui/toolwindows/bookmarks@20x20");
pub const TW_PULL_REQUESTS: Icon = icon!("expui/toolwindows/pullRequests");
pub const TW_DEBUG: Icon = icon!("expui/toolwindows/debug@20x20");
pub const TW_HIERARCHY: Icon = icon!("expui/toolwindows/hierarchy@20x20");
pub const TW_COVERAGE: Icon = icon!("expui/toolwindows/coverage@20x20");
pub const TW_DATA_VIEW: Icon = icon!("expui/toolwindows/toolWindowDataView@20x20");
pub const TW_BUILD: Icon = icon!("expui/toolwindows/build@20x20");
pub const TW_DUPLICATES: Icon = icon!("expui/toolwindows/toolWindowDuplicates@20x20");
pub const TW_FIND: Icon = icon!("expui/toolwindows/find@20x20");
pub const TW_INSPECTION: Icon = icon!("expui/toolwindows/toolWindowInspection@20x20");
pub const TW_PROFILER: Icon = icon!("expui/toolwindows/profiler@20x20");
pub const TW_SERVICES: Icon = icon!("expui/toolwindows/services@20x20");
pub const TW_TODO: Icon = icon!("expui/toolwindows/todo@20x20");
pub const TW_DATABASE: Icon = icon!("osiris/toolwindows/database@20x20", light_only);
pub const TW_DOCUMENTATION: Icon = icon!("osiris/toolwindows/documentation@20x20", light_only);
pub const TW_ENDPOINTS: Icon = icon!("osiris/toolwindows/endpoints@20x20", light_only);
pub const TW_GITHUB_ACTIONS: Icon = icon!("osiris/toolwindows/githubActions@20x20", light_only);
pub const TW_GITHUB_ISSUES: Icon = icon!("osiris/toolwindows/githubIssues@20x20", light_only);
pub const TW_GRAPHQL: Icon = icon!("osiris/toolwindows/graphql@20x20", light_only);
pub const TW_JUPYTER: Icon = icon!("osiris/toolwindows/jupyterVariables@20x20", light_only);
pub const TW_LOGCAT: Icon = icon!("osiris/toolwindows/logcat@20x20", light_only);
pub const TW_NUGET: Icon = icon!("osiris/toolwindows/nuget@20x20", light_only);
pub const TW_PYTHON_CONSOLE: Icon = icon!("osiris/toolwindows/pythonConsole@20x20", light_only);
pub const TW_PYTHON_PACKAGES: Icon = icon!("osiris/toolwindows/pythonPackages@20x20", light_only);
pub const TW_UNIT_TESTS: Icon = icon!("osiris/toolwindows/unitTests@20x20", light_only);
pub const TW_USAGES: Icon = icon!("osiris/toolwindows/usages@20x20", light_only);

pub const MORE_H: Icon = icon!("expui/general/moreHorizontal@20x20");
pub const MORE_V: Icon = icon!("expui/general/moreVertical");
pub const ADD: Icon = icon!("expui/general/add");
pub const REMOVE: Icon = icon!("expui/general/remove");
pub const DELETE: Icon = icon!("expui/general/delete");
pub const EDIT: Icon = icon!("expui/general/edit");
pub const REFRESH: Icon = icon!("expui/general/refresh");
pub const INFO: Icon = icon!("expui/status/info");
pub const FILTER: Icon = icon!("expui/general/filter");
pub const CUT: Icon = icon!("expui/general/cut");
pub const DIFF: Icon = icon!("expui/vcs/diff");
pub const SHOW: Icon = icon!("expui/general/show");
pub const FOLDER16: Icon = icon!("expui/nodes/folder");
pub const LIST_FILES: Icon = icon!("expui/general/listFiles");
pub const COMMIT_NODE: Icon = icon!("expui/vcs/commit");
pub const CHERRY_PICK: Icon = icon!("expui/vcs/cherryPick");
pub const FETCH: Icon = icon!("expui/vcs/fetch");
pub const BRANCH_LABEL: Icon = icon!("expui/vcs/branchLabel");
pub const CURRENT_BRANCH: Icon = icon!("expui/vcs/currentBranchLabel");
pub const ERROR: Icon = icon!("expui/status/error");
pub const WARNING: Icon = icon!("expui/status/warning");
pub const N_CONSTRUCTOR: Icon = icon!("expui/nodes/constructor");
pub const COPY: Icon = icon!("expui/general/copy");
pub const CHECKMARK: Icon = icon!("expui/general/greenCheckmark");
pub const CHECKED: Icon = icon!("expui/actions/checked");
pub const RUN_ANYTHING: Icon = icon!("expui/general/runAnything");
pub const PROJECT_STRUCTURE: Icon = icon!("expui/general/projectStructure");
pub const SETTINGS16: Icon = icon!("expui/general/settings");
pub const EXTERNAL_TOOLS: Icon = icon!("expui/general/externalTools");
pub const HISTORY: Icon = icon!("expui/general/history");
pub const LAYOUT: Icon = icon!("expui/general/layout");
pub const APPEARANCE: Icon = icon!("expui/meetNewUi/lightTheme");
pub const ARROW_UP: Icon = icon!("expui/general/up");
pub const ARROW_DOWN: Icon = icon!("expui/general/down");
pub const SCROLL_TO_END: Icon = icon!("expui/general/scrollDown");
pub const CHEVRON_UP: Icon = icon!("expui/general/chevronUp");
pub const CHEVRON_LEFT: Icon = icon!("expui/general/chevronLeft");
pub const SEARCH_HISTORY: Icon = icon!("expui/inline/searchHistory");
pub const MATCH_CASE: Icon = icon!("expui/inline/matchCase");
pub const EXACT_WORDS: Icon = icon!("expui/inline/exactWords");
pub const REGEX: Icon = icon!("expui/inline/regex");
pub const NEW_LINE: Icon = icon!("expui/inline/newLine");
pub const PRESERVE_CASE: Icon = icon!("expui/inline/preserveCase");
pub const PIN: Icon = icon!("expui/general/pin");
pub const OPEN_IN_TOOL: Icon = icon!("expui/general/openInToolWindow");
pub const PREVIEW_PANE: Icon = icon!("expui/general/previewHorizontally");
pub const SPLIT_RIGHT: Icon = icon!("expui/general/splitVertically");
pub const SPLIT_DOWN: Icon = icon!("expui/general/splitHorizontally");
pub const INTENTION: Icon = icon!("expui/codeInsight/intentionBulb");
pub const BOOKMARK: Icon = icon!("expui/bookmarks/bookmark");
pub const PACKAGE: Icon = icon!("expui/nodes/package");
pub const SCRATCH: Icon = icon!("expui/fileTypes/scratch");
pub const GROUP_BY: Icon = icon!("expui/actions/groupBy");
pub const SORT_ALPHA: Icon = icon!("expui/objectBrowser/sortAlphabetically");
pub const EXPORT: Icon = icon!("osiris/general/export", light_only);
pub const EDIT_SOURCE: Icon = icon!("expui/actions/editSource");
pub const READ_ACCESS: Icon = icon!("expui/actions/showReadAccess");
pub const WRITE_ACCESS: Icon = icon!("expui/actions/showWriteAccess");
pub const IMPORT_USAGES: Icon = icon!("expui/actions/showImportStatements");
pub const SCROLL_TO_SOURCE: Icon = icon!("expui/general/autoscrollToSource");
pub const SCROLL_FROM_SOURCE: Icon = icon!("expui/general/autoscrollFromSource");
pub const N_CLASS: Icon = icon!("expui/nodes/class");
pub const N_METHOD: Icon = icon!("expui/nodes/method");
pub const N_FUNCTION: Icon = icon!("expui/nodes/function");
pub const N_FIELD: Icon = icon!("expui/nodes/field");
pub const N_PROPERTY: Icon = icon!("expui/nodes/property");
pub const N_VARIABLE: Icon = icon!("expui/nodes/variable");
pub const N_CONSTANT: Icon = icon!("expui/nodes/constant");
pub const N_ENUM: Icon = icon!("expui/nodes/enum");
pub const N_INTERFACE: Icon = icon!("expui/nodes/interface");
pub const N_TYPE: Icon = icon!("expui/nodes/type");
pub const UPDATE_AVAILABLE: Icon = icon!("osiris/general/updateAvailable", light_only);
pub const DOWNLOAD: Icon = icon!("osiris/general/download", light_only);
pub const RUN_ALL: Icon = icon!("expui/actions/runAll");

pub const FOLDER: Icon = icon!("expui/nodes/folder");
pub const MODULE: Icon = icon!("expui/nodes/module");
pub const FT_TEXT: Icon = icon!("expui/fileTypes/text");
pub const FT_UNKNOWN: Icon = icon!("expui/fileTypes/unknown");

/// File-type icon by name, as the Project view picks it.
pub fn for_file(name: &str) -> Icon {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match lower.as_str() {
        "cargo.toml" => return icon!("expui/fileTypes/cargo"),
        "cargo.lock" => return icon!("expui/fileTypes/cargoLock"),
        "dockerfile" | "docker-compose.yml" | "docker-compose.yaml" | "compose.yaml" => return icon!("expui/fileTypes/docker"),
        "makefile" => return icon!("expui/fileTypes/makefile"),
        ".gitignore" | ".dockerignore" => return icon!("expui/fileTypes/ignored"),
        _ if lower.starts_with("requirements") && lower.ends_with(".txt") => return icon!("expui/fileTypes/requirements"),
        "pyproject.toml" => return icon!("expui/fileTypes/pyprojectToml"),
        "pipfile" | "pipfile.lock" => return icon!("expui/fileTypes/pipenv"),
        "pom.xml" => return icon!("expui/fileTypes/maven"),
        "build.gradle" | "settings.gradle" => return icon!("expui/fileTypes/gradle"),
        "build.gradle.kts" | "settings.gradle.kts" => return icon!("expui/fileTypes/kotlinGradleScript"),
        "manifest.mf" => return icon!("expui/fileTypes/manifest"),
        "license" | "license.md" | "license.txt" => return icon!("osiris/fileTypes/license"),
        "package.json" => return icon!("osiris/fileTypes/npm"),
        _ => {}
    }
    match ext {
        "py" | "pyi" | "pyw" => icon!("expui/fileTypes/python"),
        "ipynb" => icon!("expui/fileTypes/jupyter"),
        "rs" => icon!("expui/fileTypes/rust"),
        "java" => icon!("expui/fileTypes/java"),
        "kt" => icon!("expui/fileTypes/kotlin"),
        "kts" => icon!("expui/fileTypes/kotlinScript"),
        "js" | "mjs" | "cjs" | "jsx" => icon!("expui/fileTypes/javaScript"),
        "ts" | "tsx" | "mts" | "cts" => icon!("expui/fileTypes/typeScript"),
        "json" | "jsonc" | "json5" => icon!("expui/fileTypes/json"),
        "xml" | "xsl" | "xslt" | "svg" | "plist" | "csproj" => icon!("expui/fileTypes/xml"),
        "xsd" => icon!("expui/fileTypes/xsd"),
        "html" | "htm" => icon!("expui/fileTypes/html"),
        "xhtml" => icon!("expui/fileTypes/xhtml"),
        "css" | "scss" | "sass" | "less" => icon!("expui/fileTypes/css"),
        "md" | "markdown" => icon!("osiris/fileTypes/markdown"),
        "rst" => icon!("expui/fileTypes/rst"),
        "toml" => icon!("expui/fileTypes/toml"),
        "yml" | "yaml" => icon!("expui/fileTypes/yaml"),
        "csv" | "tsv" => icon!("expui/fileTypes/csv"),
        "sql" => icon!("expui/fileTypes/sql"),
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => icon!("expui/fileTypes/shell"),
        "c" => icon!("expui/fileTypes/c"),
        "h" | "hpp" | "hh" => icon!("expui/fileTypes/h"),
        "cpp" | "cc" | "cxx" => icon!("expui/fileTypes/cpp"),
        "cs" => icon!("expui/fileTypes/Csharp"),
        "go" => icon!("expui/fileTypes/text"),
        "dart" => icon!("expui/fileTypes/dart"),
        "swift" => icon!("expui/fileTypes/swiftLang"),
        "groovy" | "gradle" => icon!("expui/fileTypes/groovy"),
        "graphql" | "gql" => icon!("expui/fileTypes/graphql"),
        "proto" => icon!("expui/fileTypes/protoFile"),
        "properties" | "ini" | "cfg" | "conf" | "env" => icon!("expui/fileTypes/properties"),
        "tf" | "tfvars" | "hcl" => icon!("expui/fileTypes/terraform"),
        "pl" | "pm" => icon!("expui/fileTypes/perl"),
        "patch" | "diff" => icon!("expui/fileTypes/patch"),
        "regexp" => icon!("expui/fileTypes/regexp"),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico" | "webp" | "icns" => icon!("expui/fileTypes/image"),
        "ttf" | "otf" | "woff" | "woff2" => icon!("expui/fileTypes/font"),
        "zip" | "jar" | "tar" | "gz" | "tgz" | "7z" | "rar" | "whl" | "egg" => icon!("expui/fileTypes/archive"),
        "exe" | "dll" | "so" | "dylib" | "bin" | "pyc" | "class" | "o" | "obj" | "wasm" | "pdb" => icon!("expui/fileTypes/binaryData"),
        "txt" | "log" | "po" | "pot" | "mo" => FT_TEXT,
        "lock" => icon!("expui/fileTypes/config"),
        _ => FT_UNKNOWN,
    }
}

/// Recolours the light expui palette for dark themes when a `_dark` file doesn't exist.
pub fn darken(svg: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(svg);
    s.replace("#6C707E", "#CED0D6").replace("#6c707e", "#CED0D6").replace("#818594", "#B4B8BF").replace("#000000", "#DFE1E5").into_bytes()
}

pub const DB_LINK: Icon = icon!("expui/ide/externalLink");
pub const DB_PASTE: Icon = icon!("expui/general/paste");

/// Icon of a run configuration type (`RunType::icon`), the SVGs OpenIDEA's
/// "Add New Configuration" list uses.
pub fn run_type(name: &str) -> Icon {
    match name {
        "python" => icon!("expui/fileTypes/python"),
        "javascript" => icon!("expui/fileTypes/javaScript"),
        "bun" => icon!("osiris/fileTypes/bun"),
        "npm" => icon!("osiris/fileTypes/npm"),
        "go" | "goTest" => icon!("osiris/fileTypes/go"),
        "csharp" => icon!("expui/fileTypes/Csharp"),
        "class" => icon!("expui/nodes/class"),
        "java" | "binary" => icon!("expui/fileTypes/binaryData"),
        "gradle" => icon!("expui/fileTypes/gradle"),
        "maven" => icon!("expui/fileTypes/maven"),
        "docker" => icon!("expui/fileTypes/docker"),
        "ruby" => icon!("osiris/fileTypes/ruby"),
        "php" => icon!("expui/language/php"),
        "shell" => icon!("expui/fileTypes/shell"),
        "compound" => icon!("expui/actions/runAll"),
        "test" => icon!("expui/nodes/test"),
        "tomcat" => icon!("osiris/runConfigurations/tomcat"),
        "springBoot" => icon!("osiris/runConfigurations/springBoot"),
        "attach" => icon!("expui/run/attachToProcess"),
        "cpp" => icon!("expui/fileTypes/cpp"),
        "swift" => icon!("expui/fileTypes/swiftLang"),
        "godot" => icon!("osiris/fileTypes/gdscript"),
        "chrome" => icon!("osiris/browsers/chrome", light_only),
        "flutter" => icon!("osiris/brands/flutter", light_only),
        _ => RUN,
    }
}

/// Icon of a New Project generator (`project-python`, `folder`), OpenIDEA's brand icons.
pub fn generator(name: &str) -> Icon {
    match name.trim_start_matches("project-") {
        "angular" => icon!("osiris/brands/angular", light_only),
        "astro" => icon!("osiris/brands/astro", light_only),
        "cpp" => icon!("osiris/brands/cpp", light_only),
        "dart" => icon!("osiris/brands/dart", light_only),
        "django" => icon!("osiris/brands/django", light_only),
        "dotnet" => icon!("osiris/brands/dotnet"),
        "electron" => icon!("osiris/brands/electron", light_only),
        "elixir" => icon!("osiris/brands/elixir", light_only),
        "expo" => icon!("osiris/brands/expo", light_only),
        "express" => icon!("osiris/brands/express", light_only),
        "fastapi" => icon!("osiris/brands/fastapi", light_only),
        "flask" => icon!("osiris/brands/flask", light_only),
        "flutter" => icon!("osiris/brands/flutter", light_only),
        "go" => icon!("osiris/brands/go", light_only),
        "haskell" => icon!("osiris/brands/haskell", light_only),
        "html" => icon!("osiris/brands/html", light_only),
        "java" => icon!("osiris/brands/java", light_only),
        "kotlin" => icon!("osiris/brands/kotlin", light_only),
        "ktor" => icon!("osiris/brands/ktor", light_only),
        "laravel" => icon!("osiris/brands/laravel", light_only),
        "nestjs" => icon!("osiris/brands/nestjs", light_only),
        "nextjs" => icon!("osiris/brands/nextjs", light_only),
        "node" => icon!("osiris/brands/node", light_only),
        "nuxt" => icon!("osiris/brands/nuxt", light_only),
        "odin" => icon!("osiris/brands/odin", light_only),
        "phoenix" => icon!("osiris/brands/phoenix", light_only),
        "php" => icon!("osiris/brands/php", light_only),
        "python" => icon!("osiris/brands/python", light_only),
        "quarkus" => icon!("osiris/brands/quarkus", light_only),
        "rails" => icon!("osiris/brands/rails", light_only),
        "ruby" => icon!("osiris/brands/ruby", light_only),
        "rust" => icon!("osiris/brands/rust", light_only),
        "scala" => icon!("osiris/brands/scala", light_only),
        "spring-boot" => icon!("osiris/brands/spring-boot", light_only),
        "sveltekit" => icon!("osiris/brands/sveltekit", light_only),
        "swift" => icon!("osiris/brands/swift", light_only),
        "symfony" => icon!("osiris/brands/symfony", light_only),
        "vite" => icon!("osiris/brands/vite", light_only),
        "vue" => icon!("osiris/brands/vue", light_only),
        "zig" => icon!("osiris/brands/zig", light_only),
        "plugin" => icon!("expui/nodes/plugin"),
        _ => FOLDER,
    }
}

/// Docker objects in the Services window.
pub mod docker {
    use super::Icon;
    pub const DOCKER: Icon = icon!("expui/fileTypes/docker");
    pub const CONNECTED: Icon = icon!("expui/docker/dockerConnected");
    pub const CONTAINERS: Icon = icon!("expui/docker/containersList");
    pub const RUNNING: Icon = icon!("expui/docker/singleRunningContainer");
    pub const STOPPED: Icon = icon!("expui/docker/singleStoppedContainer");
    pub const COMPOSE_UP: Icon = icon!("expui/docker/dockerComposeServiceUp");
    pub const COMPOSE_STOPPED: Icon = icon!("expui/docker/dockerComposeServiceStopped");
    pub const IMAGES: Icon = icon!("expui/docker/imagesList");
    pub const IMAGE: Icon = icon!("expui/docker/singleImage");
    pub const NETWORK: Icon = icon!("expui/docker/network");
    pub const VOLUME: Icon = icon!("expui/docker/volume");
    pub const PULL: Icon = icon!("expui/docker/pullImage");
}
