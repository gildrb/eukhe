use super::*;

#[test]
fn a_command_has_exactly_one_declared_activation() {
  assert_eq!(command_index(std::iter::empty()), None);
  assert_eq!(command_index(["show", "open"].into_iter()), None);
  assert_eq!(command_index(["click", "activate"].into_iter()), None);
  assert_eq!(command_index(["show", "aCtIvAtE"].into_iter()), Some(1));
}

#[test]
fn the_accelerator_is_the_third_field_of_a_key_binding() {
  assert_eq!(accelerator("o;<Alt>f:o;<Primary>o"), Some("<Primary>o"));
  assert_eq!(accelerator("o;<Alt>f:o;"), None);
  assert_eq!(accelerator(""), None);
}
