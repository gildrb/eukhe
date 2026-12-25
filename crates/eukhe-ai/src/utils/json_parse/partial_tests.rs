use serde_json::json;

use super::*;

#[test]
fn parses_incomplete_values() {
  assert_eq!(
    parse(r#"{"a": 1, "b": "hel"#).unwrap(),
    json!({"a": 1, "b": "hel"})
  );
  assert_eq!(parse(r#"{"a": [1, 2,"#).unwrap(), json!({"a": [1, 2]}));
  assert_eq!(parse(r#"{"a": tr"#).unwrap(), json!({"a": true}));
  assert_eq!(parse(r#"["x", nu"#).unwrap(), json!(["x", null]));
  assert_eq!(parse(r#"{"a": "x\u12"#).unwrap(), json!({"a": "x"}));
  assert_eq!(parse(r#"{"a": 12.5e"#).unwrap(), json!({"a": 12.5}));
  assert_eq!(
    parse(r#"{"__proto__": {"x": 1}, "b": 2}"#).unwrap(),
    json!({"b": 2})
  );
  assert_eq!(
    parse(r#"{"b": 1, "0": 2"#).unwrap(),
    json!({"0": 2, "b": 1})
  );
  assert!(parse("   ").is_err());
  assert!(parse("-").is_err());
}
