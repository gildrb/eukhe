use serde_json::json;

use super::*;

#[test]
fn repairs_control_characters_and_invalid_escapes() {
  assert_eq!(repair_json("{\"a\":\"x\ny\"}"), "{\"a\":\"x\\ny\"}");
  assert_eq!(repair_json(r#"{"a":"C:\path"}"#), r#"{"a":"C:\\path"}"#);
  assert_eq!(repair_json(r#"{"a":"\u00e9\q"}"#), r#"{"a":"\u00e9\\q"}"#);
  assert_eq!(repair_json("\"\u{1}\""), "\"\\u0001\"");
  assert_eq!(repair_json("\"ab\\"), "\"ab\\\\");
  assert_eq!(
    parse_json_with_repair(r#"{"a":"C:\path"}"#).unwrap(),
    json!({"a": "C:\\path"})
  );
}

#[test]
fn parses_streaming_json() {
  assert_eq!(parse_streaming_json(None), json!({}));
  assert_eq!(parse_streaming_json(Some("  ")), json!({}));
  assert_eq!(
    parse_streaming_json(Some(r#"{"path": "a.t"#)),
    json!({"path": "a.t"})
  );
  assert_eq!(parse_streaming_json(Some("null")), JsonValue::Null);
  assert_eq!(parse_streaming_json_object(Some("[1]")), JsonObject::new());
}

#[test]
fn repairs_the_relaxed_dialect_after_the_strict_parses() {
  assert_eq!(
    parse_json_with_repair("{'path': 'a.rs', case: True, skip: None,}"),
    Ok(json!({"path": "a.rs", "case": true, "skip": null}))
  );
  assert_eq!(
    parse_json_with_repair(r#"{"a": 1"#),
    Err(JsonSyntaxError {
      message: "Expected ',' or '}' after property value in JSON at position 7 (line 1 column 8)"
        .to_owned()
    })
  );
}

#[test]
fn final_tool_call_arguments_keep_the_parse_error_and_the_raw_text() {
  let invalid = |error: &str, raw: &str| {
    JsonObject::from_iter([
      (PARSE_ERROR_KEY.to_owned(), json!(error)),
      (RAW_JSON_KEY.to_owned(), json!(raw)),
    ])
  };
  assert_eq!(parse_tool_call_arguments(None), JsonObject::new());
  assert_eq!(parse_tool_call_arguments(Some(" \n")), JsonObject::new());
  assert_eq!(
    parse_tool_call_arguments(Some("{path: 'a.rs'}")),
    JsonObject::from_iter([("path".to_owned(), json!("a.rs"))])
  );
  // The streaming preview auto-closes a truncated call; the final
  // parse keeps none of its keys.
  assert_eq!(
    parse_streaming_json_object(Some(r#"{"path": "a.rs", "text": "x"#)),
    JsonObject::from_iter([
      ("path".to_owned(), json!("a.rs")),
      ("text".to_owned(), json!("x")),
    ])
  );
  assert_eq!(
    parse_tool_call_arguments(Some(r#"{"path": "a.rs", "text": "x"#)),
    invalid(
      "Unterminated string in JSON at position 27 (line 1 column 28)",
      r#"{"path": "a.rs", "text": "x"#
    )
  );
  assert_eq!(
    parse_tool_call_arguments(Some("[1]")),
    invalid("Tool call arguments are not a JSON object", "[1]")
  );
  let long = format!("{{\"text\": \"{}", "é".repeat(600));
  assert_eq!(
    parse_tool_call_arguments(Some(&long)),
    invalid(
      "Unterminated string in JSON at position 610 (line 1 column 611)",
      &format!("{}… [truncated 98 chars]", &long[..long.len() - 196])
    )
  );
}
