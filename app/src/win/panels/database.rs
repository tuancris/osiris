//! Tool windows: Database, DatabaseOutput.

use super::super::panel::Panel;
use super::super::tools::Tool;

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    match tool {
        _ => None,
    }
}
