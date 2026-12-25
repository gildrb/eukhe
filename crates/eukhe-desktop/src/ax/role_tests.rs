use super::*;

#[test]
fn platform_roles_map_onto_the_vocabulary() {
  assert_eq!(Role::from_macos("AXPopUpButton"), Role::PopUpButton);
  assert_eq!(
    Role::from_macos("AXSplitGroup"),
    Role::Other("splitgroup".to_owned())
  );
  assert_eq!(
    Role::from_atspi("push button", TextLines::Single),
    Role::Button
  );
  assert_eq!(Role::from_atspi("text", TextLines::Multi), Role::TextArea);
  assert_eq!(
    Role::from_atspi("tree item", TextLines::Single),
    Role::OutlineItem
  );
  assert_eq!(
    Role::from_atspi("scroll pane", TextLines::Single),
    Role::Other("scrollpane".to_owned())
  );
  assert_eq!(Role::from_name("radio").to_string(), "radio");
}
