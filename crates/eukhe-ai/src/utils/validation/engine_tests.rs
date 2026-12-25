use super::*;

#[test]
fn grapheme_lengths_follow_typebox() {
  assert!(is_max_length("abc", 3.0));
  assert!(!is_max_length("abcd", 3.0));
  // "e" + combining acute counts as one grapheme.
  assert!(is_max_length("e\u{301}", 1.0));
  assert!(!is_min_length("e\u{301}", 2.0));
  // Astral characters count once.
  assert!(is_max_length("😀😀", 2.0));
  assert!(is_min_length("ab", -1.0));
  assert!(is_max_length("a\u{200d}b\u{301}", 1.0));
  assert!(is_min_length("a\u{200d}", 2.0));
  assert!(is_max_length("\u{1f1e6}\u{1f1e7}\u{1f1e8}", 2.0));
}

#[test]
fn multiple_of_tolerates_float_error() {
  assert!(is_multiple_of(0.3, 0.1));
  assert!(is_multiple_of(10.0, 0.5));
  assert!(!is_multiple_of(10.0, 3.0));
  assert!(is_multiple_of(7.0, 0.0001));
}

#[test]
fn hash_ignores_constructor_keys_and_key_order() {
  let left = JsValue::from_json(&serde_json::json!({ "a": 1, "b": [true, null] }));
  let right =
    JsValue::from_json(&serde_json::json!({ "b": [true, null], "a": 1, "constructor": 5 }));
  assert_eq!(hash(&left), hash(&right));
  assert_ne!(
    hash(&JsValue::Number(1.0)),
    hash(&JsValue::String("1".to_owned()))
  );
}
