use super::*;

#[test]
fn remap_appends_new_target_and_keeps_order() {
  let JsonValue::Object(mut record) = json!({ "a": 1, "maxTokens": 2, "b": 3 }) else {
    unreachable!()
  };
  remap_property(&mut record, "maxTokens", "max_tokens");
  assert_eq!(
    json_stringify(&JsonValue::Object(record)),
    r#"{"a":1,"b":3,"max_tokens":2}"#
  );
}

#[test]
fn tool_result_text_variants() {
  assert_eq!(
    build_tool_result_text(" x ", true, false, true),
    "[tool error] x\n[tool image omitted: model does not support images]"
  );
  assert_eq!(
    build_tool_result_text("", true, true, false),
    "(see attached image)"
  );
  assert_eq!(
    build_tool_result_text("", false, false, true),
    "[tool error] (no tool output)"
  );
}
