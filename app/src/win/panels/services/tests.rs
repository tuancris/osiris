use super::*;

#[test]
fn separate_service_lists_by_project_and_setting() {
    let a = Path::new("project a");
    let b = Path::new("project b");
    assert_ne!(list_key("hidden", a), list_key("hidden", b));
    assert_ne!(list_key("hidden", a), list_key("pinned", a));
    assert_eq!(stored("hidden", None), None);
}
