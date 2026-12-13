//! Tool windows: Find, FindUsages, Todo, Bookmarks, Structure, Hierarchy, Documentation, Duplicates, InspectionResults.

use super::super::panel::Panel;
use super::super::tools::Tool;

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    match tool {
        _ => None,
    }
}
