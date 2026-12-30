use super::*;

#[test]
fn pointer_get_reads_objects_arrays_and_inherited_members() {
  let document = JsValue::from_json(&serde_json::json!({ "a": [{ "b~/c": true }], "n": null }));
  assert!(matches!(
    pointer_get(&document, "/a/0/b~0~1c"),
    Some(Resolved::Value(JsValue::Bool(true)))
  ));
  assert!(
    matches!(pointer_get(&document, "/a/length"), Some(Resolved::Number(length)) if length.to_bits() == 1.0_f64.to_bits())
  );
  assert!(matches!(
    pointer_get(&document, "/a/map"),
    Some(Resolved::Function)
  ));
  assert!(matches!(
    pointer_get(&document, "/toString"),
    Some(Resolved::Function)
  ));
  assert!(matches!(
    pointer_get(&document, "/n"),
    Some(Resolved::Value(JsValue::Null))
  ));
  assert!(pointer_get(&document, "/missing/x").is_none());
  assert!(pointer_get(&document, "/constructor").is_none());
}

#[test]
fn resolve_finds_defs_and_ids() {
  let document = JsValue::from_json(&serde_json::json!({
      "$defs": { "A": { "$id": "A", "type": "string" }, "B": { "type": "number" } }
  }));
  let by_pointer = resolve(Some(&document), "", "#/$defs/B")
    .expect("resolves")
    .and_then(Resolved::schema_object);
  assert_eq!(
    by_pointer.map(|schema| keywords::id(schema).is_none()),
    Some(true)
  );
  let by_id = resolve(Some(&document), "", "A")
    .expect("resolves")
    .and_then(Resolved::schema_object);
  assert_eq!(by_id.and_then(keywords::id), Some("A"));
  assert!(resolve(Some(&document), "", "missing")
    .expect("resolves")
    .is_none());
  assert!(matches!(
    resolve(Some(&document), "", "toString"),
    Ok(Some(Resolved::Function))
  ));
  assert_eq!(
    resolve(Some(&document), "", "http://[")
      .map(|_| ())
      .map_err(|error| error.message),
    Err("Invalid URL".to_owned())
  );
}
