//! Tool windows: Commit, PullRequests, GitHubIssues, GitHubActions, RemoteHost, GraphQL, Logcat, NuGet.

use super::super::panel::Panel;
use super::super::tools::Tool;

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    match tool {
        _ => None,
    }
}
