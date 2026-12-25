use super::*;

#[test]
fn string_to_number_matches_ecmascript() {
  let cases: [(&str, f64); 14] = [
    ("42", 42.0),
    (" 42 ", 42.0),
    ("4.5e1", 45.0),
    (".5", 0.5),
    ("5.", 5.0),
    ("+1", 1.0),
    ("-0", -0.0),
    ("0x10", 16.0),
    ("0b101", 5.0),
    ("0o17", 15.0),
    ("Infinity", f64::INFINITY),
    ("-Infinity", f64::NEG_INFINITY),
    ("", 0.0),
    ("\u{FEFF}7\n", 7.0),
  ];
  for (input, expected) in cases {
    assert_eq!(
      string_to_number(input).to_bits(),
      expected.to_bits(),
      "{input:?}"
    );
  }
  for input in [
    "abc", "1e", "-0x10", "1_000", "inf", "NaN", "0x", "1.2.3", "e5", ".",
  ] {
    assert!(string_to_number(input).is_nan(), "{input:?}");
  }
}

#[test]
fn object_entries_list_array_index_keys_first() {
  let map = [("b", 1), ("2", 2), ("a", 3), ("1", 4)]
    .into_iter()
    .map(|(key, n)| (key.to_owned(), JsonValue::from(n)))
    .collect();
  let object = JsValue::object_from_json(&map);
  assert_eq!(object.keys().collect::<Vec<_>>(), vec!["1", "2", "b", "a"]);
}

#[test]
fn has_property_key_sees_inherited_members_except_unsafe_keys() {
  let object = JsObject::default();
  assert!(object.has_property_key("toString"));
  assert!(!object.has_property_key("constructor"));
  assert!(!object.has_property_key("__proto__"));
  assert!(object.get("constructor").is_some());
  assert!(!object.has_property_key("missing"));
}

#[test]
fn decode_uri_component_rejects_malformed_sequences() {
  assert_eq!(decode_uri_component("%2Fa%20b").as_deref(), Ok("/a b"));
  assert_eq!(decode_uri_component("%C3%A9").as_deref(), Ok("é"));
  for input in ["%E0", "%zz", "%C3", "%ED%A0%80", "%"] {
    assert_eq!(
      decode_uri_component(input).map_err(|error| error.message),
      Err("URI malformed".to_owned()),
      "{input}"
    );
  }
}

#[test]
fn structured_clone_rejects_functions() {
  let mut object = JsObject::default();
  assert!(object.coercion_slot("toString").is_some());
  let error = JsValue::Object(object)
    .structured_clone()
    .expect_err("functions are not cloneable");
  assert_eq!(
    error.message,
    "function toString() { [native code] } could not be cloned."
  );
}
