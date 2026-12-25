use super::*;

#[test]
fn insertion_replaces_the_selection_in_utf16_units() {
  assert_eq!(replace_utf16("héllo", 1, 1, "e").as_deref(), Some("hello"));
  assert_eq!(replace_utf16("ab", 2, 0, "c").as_deref(), Some("abc"));
  // 😀 is two UTF-16 units: a range that splits it is refused.
  assert_eq!(replace_utf16("😀x", 1, 0, "y"), None);
  assert_eq!(replace_utf16("😀x", 2, 1, "y").as_deref(), Some("😀y"));
  assert_eq!(replace_utf16("ab", 3, 0, "c"), None);
}

#[test]
fn modifiers_map_to_quartz_flags() {
  let held = Modifiers::NONE.with(Modifier::Meta).with(Modifier::Shift);
  assert_eq!(modifier_flags(held), 0x0012_0000);
  assert_eq!(modifier_flags(Modifiers::NONE), 0);
}
