use super::{identifier, is_identifier};

#[test]
fn the_codec_carries_each_question_through_the_core() {
  assert_eq!(identifier("1st.tool😀").unwrap(), "_st_tool_");
  assert_eq!(identifier("").unwrap(), "_");
  assert!(is_identifier("$x_1").unwrap());
  assert!(!is_identifier("my-tool").unwrap());
}
