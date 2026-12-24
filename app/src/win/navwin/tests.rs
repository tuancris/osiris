use super::*;

#[test]
fn overflow_button_has_a_tip_even_with_no_actions() {
    assert_eq!(rail_tip(&[], RAIL_MORE), Some(("More".into(), "")));
    assert_eq!(rail_tip(&[], RAIL_MORE + 1), None);
}
