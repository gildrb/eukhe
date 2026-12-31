use serde_json::json;

use super::*;

#[test]
fn prints_numbers_like_ecmascript() {
  // Expected strings computed with node.
  let cases = [
    (0.000_003, "0.000003"),
    (1e21, "1e+21"),
    (1.5e-7, "1.5e-7"),
    (123_456_789_012_345_680_000.0, "123456789012345680000"),
    (1e-7, "1e-7"),
    (0.1 + 0.2, "0.30000000000000004"),
    (-2.5e-10, "-2.5e-10"),
    (255.0, "255"),
    (1e300, "1e+300"),
  ];
  for (number, expected) in cases {
    assert_eq!(number_to_js_string(number), expected);
  }
}

#[test]
fn parses_floats_like_number_parse_float() {
  let cases = [
    (" 12px", 12.0),
    ("1e3x", 1000.0),
    (".5", 0.5),
    ("-.5e-1", -0.05),
    ("Infinityx", f64::INFINITY),
    ("1e", 1.0),
    ("5.", 5.0),
  ];
  for (text, expected) in cases {
    assert!(
      (js_parse_float(text) - expected).abs() < 1e-12 || js_parse_float(text).is_infinite(),
      "{text}"
    );
  }
  assert!(js_parse_float("+-1").is_nan());
  assert!(js_parse_float("abc").is_nan());
}

#[test]
fn stringifies_like_json_stringify() {
  let value = json!({ "b": 1, "2": 2, "10": 3, "01": 4, "a": [1.5, 1e21, null] });
  assert_eq!(
            json_stringify_pretty(&value),
            "{\n  \"2\": 2,\n  \"10\": 3,\n  \"b\": 1,\n  \"01\": 4,\n  \"a\": [\n    1.5,\n    1e+21,\n    null\n  ]\n}"
        );
  assert_eq!(
    json_stringify(&json!({ "x": [], "y": {} })),
    r#"{"x":[],"y":{}}"#
  );
  assert_eq!(js_trim("\u{FEFF} a \u{2028}"), "a");
  assert_eq!(utf16_len("a🙈"), 3);
  assert_eq!(eukhe_chord::json::utf16_prefix("a🙈b", 2), "a");
}

#[test]
fn escapes_provider_keys_and_nested_text_without_changing_indentation() {
  let value = json!({"tool\"\\\u{1}": ["", {"名\n": "λ\t\r\n\\\"\u{1f}\u{2028}"}]});
  assert_eq!(
    json_stringify(&value),
    serde_json::to_string(&value).unwrap()
  );
  assert_eq!(
    json_stringify_pretty(&value),
    serde_json::to_string_pretty(&value).unwrap()
  );
}
