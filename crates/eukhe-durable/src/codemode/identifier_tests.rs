use super::*;

#[test]
fn reaches_the_core() {
  assert_eq!(to_codemode_identifier("my-tool"), "my_tool");
  assert!(is_codemode_identifier("tools"));
}
