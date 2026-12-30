use serde_json::json;

use super::*;

#[test]
fn reads_the_relaxed_dialect() {
  assert_eq!(
    parse("{'path': 'a.rs', limit: 3, /* note */ case: True, skip: None,}"),
    Some(json!({"path": "a.rs", "limit": 3, "case": true, "skip": null}))
  );
  assert_eq!(
    parse("// lead\n[,1,,+2, .5, 0x10, 0b11,] // tail"),
    Some(json!([1, 2, 0.5, 16, 3]))
  );
  assert_eq!(
    parse("{\"text\": \"a\tb\\q\\u00e9\\ud83d\\ude00\\ud800\"}"),
    Some(json!({"text": "a\tb\\q\u{e9}\u{1F600}\u{FFFD}"}))
  );
  assert_eq!(
    parse("{'note': 'it's', 'path': C:\\dir\\é, 'url': http://x/y }"),
    Some(json!({"note": "it's", "path": "C:\\dir\\é", "url": "http://x/y"}))
  );
  assert_eq!(
    parse("{\"name\": , \"2\": 1, \"1\": 0, \"name\": 'n'}"),
    Some(json!({"1": 0, "2": 1, "name": "n"}))
  );
  assert_eq!(parse("'\\é'"), Some(json!("\\é")));
}

#[test]
fn rejects_truncation_trailing_garbage_and_unsafe_barewords() {
  for text in [
    "",
    "{\"path\": \"a.rs\"",
    "{\"path\": \"a.rs",
    "{\"path\": \"a\\",
    "[1, 2",
    "{\"path\": a.rs",
    "{\"a\": 1} x",
    "{\"a\": 1}}",
    "{\"a\": foo \"b\": 2}",
    "{\"a\": 1 \"b\": 2}",
    "{\"a\": x: 1}",
    "{\"a\": NaN}",
    "{\"a\": -Infinity}",
    "{\"a\": 1e400}",
    "{\"a\": 1.2.3}",
    "{\"a\" 1}",
    "bare",
  ] {
    assert_eq!(parse(text), None, "{text:?}");
  }
}
