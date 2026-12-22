//! Every tool window the workbench knows, with the anchor, stripe icon and
//! shortcut the original uses. Tools not on a stripe by default are listed
//! under the stripe's "More tool windows" (⋯) button.

use crate::icons::{self, Icon};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Tool {
    // Left stripe.
    Project,
    Commit,
    Structure,
    Bookmarks,
    PullRequests,
    // Right stripe.
    Notifications,
    Database,
    Documentation,
    Hierarchy,
    Coverage,
    Plots,
    RemoteHost,
    Agents,
    // Bottom.
    Run,
    Debug,
    Terminal,
    Problems,
    Git,
    Build,
    DatabaseOutput,
    Duplicates,
    Find,
    FindUsages,
    GitHubActions,
    GitHubIssues,
    GraphQL,
    InspectionResults,
    JupyterVariables,
    Logcat,
    Maven,
    Gradle,
    Sbt,
    Flutter,
    Dependencies,
    HttpClient,
    Endpoints,
    Notebook,

    NuGet,
    Profiler,
    PythonConsole,
    PythonPackages,
    Services,
    Todo,
    UnitTests,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    Left,
    Right,
    Bottom,
}

impl Tool {
    pub const ALL: [Tool; 44] = [
        Tool::Project,
        Tool::Commit,
        Tool::Structure,
        Tool::Bookmarks,
        Tool::PullRequests,
        Tool::Notifications,
        Tool::Database,
        Tool::Documentation,
        Tool::Hierarchy,
        Tool::Coverage,
        Tool::Plots,
        Tool::RemoteHost,
        Tool::Agents,
        Tool::Run,
        Tool::Debug,
        Tool::Terminal,
        Tool::Problems,
        Tool::Git,
        Tool::Build,
        Tool::DatabaseOutput,
        Tool::Duplicates,
        Tool::Find,
        Tool::FindUsages,
        Tool::GitHubActions,
        Tool::GitHubIssues,
        Tool::GraphQL,
        Tool::InspectionResults,
        Tool::JupyterVariables,
        Tool::Logcat,
        Tool::Maven,
        Tool::Gradle,
        Tool::Sbt,
        Tool::Flutter,
        Tool::Dependencies,
        Tool::HttpClient,
        Tool::Endpoints,
        Tool::Notebook,
        Tool::NuGet,
        Tool::Profiler,
        Tool::PythonConsole,
        Tool::PythonPackages,
        Tool::Services,
        Tool::Todo,
        Tool::UnitTests,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tool::Project => "Project",
            Tool::Commit => "Commit",
            Tool::Structure => "Structure",
            Tool::Bookmarks => "Bookmarks",
            Tool::PullRequests => "Pull Requests",
            Tool::Notifications => "Notifications",
            Tool::Database => "Database",
            Tool::Documentation => "Documentation",
            Tool::Hierarchy => "Hierarchy",
            Tool::Coverage => "Coverage",
            Tool::Plots => "Plots",
            Tool::RemoteHost => "Remote Host",
            Tool::Agents => "Agents",
            Tool::Run => "Run",
            Tool::Debug => "Debug",
            Tool::Terminal => "Terminal",
            Tool::Problems => "Problems",
            Tool::Git => "Git",
            Tool::Build => "Build",
            Tool::DatabaseOutput => "Database Output",
            Tool::Duplicates => "Duplicates",
            Tool::Find => "Find",
            Tool::FindUsages => "Find Usages",
            Tool::GitHubActions => "GitHub Actions",
            Tool::GitHubIssues => "GitHub Issues",
            Tool::GraphQL => "GraphQL",
            Tool::InspectionResults => "Inspection Results",
            Tool::JupyterVariables => "Jupyter Variables",
            Tool::Maven => "Maven",
            Tool::Gradle => "Gradle",
            Tool::Sbt => "sbt",
            Tool::Flutter => "Flutter",
            Tool::Dependencies => "Dependency Analyzer",
            Tool::HttpClient => "HTTP Client",
            Tool::Endpoints => "Endpoints",
            Tool::Notebook => "Notebook",
            Tool::Logcat => "Logcat",
            Tool::NuGet => "NuGet Packages",
            Tool::Profiler => "Profiler",
            Tool::PythonConsole => "Python Console",
            Tool::PythonPackages => "Python Packages",
            Tool::Services => "Services",
            Tool::Todo => "TODO",
            Tool::UnitTests => "Unit Tests",
        }
    }

    /// Where the window shows: its default edge unless moved (Move To in its options menu).
    pub fn anchor(self) -> Anchor {
        super::tool_chrome::moved(self).unwrap_or(self.default_anchor())
    }

    pub fn default_anchor(self) -> Anchor {
        match self {
            Tool::Project | Tool::Commit | Tool::Structure | Tool::Bookmarks | Tool::PullRequests => Anchor::Left,
            Tool::Maven
            | Tool::Gradle
            | Tool::Sbt
            | Tool::Flutter
            | Tool::Notifications
            | Tool::Database
            | Tool::Documentation
            | Tool::Hierarchy
            | Tool::Coverage
            | Tool::Plots
            | Tool::RemoteHost
            | Tool::Agents => Anchor::Right,
            _ => Anchor::Bottom,
        }
    }

    pub fn is_bottom(self) -> bool {
        self.anchor() == Anchor::Bottom
    }

    /// The 20px stripe icon.
    pub fn icon(self) -> Icon {
        match self {
            Tool::Project => icons::TW_PROJECT,
            Tool::Commit => icons::TW_COMMIT,
            Tool::Structure => icons::TW_STRUCTURE,
            Tool::Bookmarks => icons::TW_BOOKMARKS,
            Tool::PullRequests => icons::TW_PULL_REQUESTS,
            Tool::Notifications => icons::TW_NOTIFICATIONS,
            Tool::Database => icons::TW_DATABASE,
            Tool::Documentation => icons::TW_DOCUMENTATION,
            Tool::Hierarchy => icons::TW_HIERARCHY,
            Tool::Coverage => icons::TW_COVERAGE,
            Tool::Plots => icons::TW_DATA_VIEW,
            Tool::RemoteHost => icons::TW_ENDPOINTS,
            Tool::Agents => super::agents::TW_AGENTS,
            Tool::Run => icons::TW_RUN,
            Tool::Debug => icons::TW_DEBUG,
            Tool::Terminal => icons::TW_TERMINAL,
            Tool::Problems => icons::TW_PROBLEMS,
            Tool::Git => icons::TW_VCS,
            Tool::Build => icons::TW_BUILD,
            Tool::DatabaseOutput => icons::TW_DATABASE,
            Tool::Duplicates => icons::TW_DUPLICATES,
            Tool::Find => icons::TW_FIND,
            Tool::FindUsages => icons::TW_USAGES,
            Tool::GitHubActions => icons::TW_GITHUB_ACTIONS,
            Tool::GitHubIssues => icons::TW_GITHUB_ISSUES,
            Tool::GraphQL => icons::TW_GRAPHQL,
            Tool::InspectionResults => icons::TW_INSPECTION,
            Tool::JupyterVariables => icons::TW_JUPYTER,
            Tool::Maven => icons::TW_BUILD,
            Tool::Gradle => icons::TW_BUILD,
            Tool::Sbt => icons::TW_BUILD,
            Tool::Flutter => icons::TW_SERVICES,
            Tool::Dependencies => icons::TW_HIERARCHY,
            Tool::HttpClient => icons::TW_ENDPOINTS,
            Tool::Endpoints => icons::TW_ENDPOINTS,
            Tool::Notebook => icons::TW_JUPYTER,
            Tool::Logcat => icons::TW_LOGCAT,
            Tool::NuGet => icons::TW_NUGET,
            Tool::Profiler => icons::TW_PROFILER,
            Tool::PythonConsole => icons::TW_PYTHON_CONSOLE,
            Tool::PythonPackages => icons::TW_PYTHON_PACKAGES,
            Tool::Services => icons::TW_SERVICES,
            Tool::Todo => icons::TW_TODO,
            Tool::UnitTests => icons::TW_UNIT_TESTS,
        }
    }

    /// The shortcut shown in menus (the default Windows keymap).
    pub fn shortcut(self) -> &'static str {
        match self {
            Tool::Project => "Alt+1",
            Tool::Bookmarks => "Alt+2",
            Tool::Find => "Alt+3",
            Tool::Run => "Alt+4",
            Tool::Debug => "Alt+5",
            Tool::Problems => "Alt+6",
            Tool::Structure => "Alt+7",
            Tool::Services => "Alt+8",
            Tool::Git => "Alt+9",
            Tool::Commit => "Alt+0",
            Tool::Terminal => "Alt+F12",
            _ => "",
        }
    }

    /// On a stripe without being opened from the ⋯ menu first.
    pub fn default_on_stripe(self) -> bool {
        matches!(
            self,
            Tool::Project
                | Tool::Commit
                | Tool::Structure
                | Tool::Notifications
                | Tool::Database
                | Tool::Agents
                | Tool::Terminal
                | Tool::Problems
                | Tool::Git
        )
    }

    /// A stable id for persisted state.
    pub fn key(self) -> String {
        format!("{self:?}")
    }

    pub fn from_key(s: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.key() == s)
    }
}
