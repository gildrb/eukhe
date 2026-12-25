use super::*;
use serde_json::json;

fn object(value: Value) -> Map<String, Value> {
  match value {
    Value::Object(object) => object,
    Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
      panic!("not an object")
    }
  }
}

/// A read as data: missing, the parsed document, or the broken
/// reason's text.
fn shown(read: DocRead) -> Result<Option<Map<String, Value>>, String> {
  match read {
    DocRead::Missing => Ok(None),
    DocRead::Parsed(document) => Ok(Some(document)),
    DocRead::Broken(reason) => Err(reason.to_string()),
  }
}

/// The glue around the compiled core: each level of a path is read as
/// missing, parsed or broken, and the document comes back in order.
#[test]
fn an_edit_reaches_the_core_at_each_level_of_its_path() {
  let document = json!({ "a": 1, "b": { "c": "x", "d": [1] }, "e": null, "f": "oops" });
  let set = |path: &[&str]| {
    edit_read(
      DocRead::Parsed(object(document.clone())),
      path,
      &KeyEdit::Set(json!(true)),
    )
    .map(|(written, replaced)| (Value::Object(written), replaced))
    .map_err(|error| error.to_string())
  };
  assert_eq!(
    (
      set(&["b", "c"]),
      set(&["e", "g"]),
      set(&["f", "g"]),
      edit_read(DocRead::Missing, &["x", "y"], &KeyEdit::Remove).map_err(|error| error.to_string()),
      edit_read(
        DocRead::Broken(BrokenDocument::Unreadable(anyhow::anyhow!("unparsed"))),
        &["a"],
        &KeyEdit::Remove
      )
      .map_err(|error| error.to_string()),
    ),
    (
      Ok((
        json!({ "a": 1, "b": { "c": true, "d": [1] }, "e": null, "f": "oops" }),
        Some(json!("x"))
      )),
      Ok((
        json!({ "a": 1, "b": { "c": "x", "d": [1] }, "e": { "g": true }, "f": "oops" }),
        None
      )),
      Err("`f` is not an object, so `f.g` cannot be written".to_string()),
      Ok((Map::new(), None)),
      Err("unparsed".to_string()),
    )
  );
}

#[test]
fn a_read_is_missing_parsed_or_broken() {
  assert_eq!(shown(read_document(None)), Ok(None));
  assert_eq!(
    shown(read_document(Some("{\"a\": 1}"))),
    Ok(Some(object(json!({ "a": 1 }))))
  );
  assert_eq!(
    shown(read_document(Some("[]"))),
    Err("the document is not a JSON object".to_string())
  );
  assert_eq!(
    shown(read_document(Some("{\"a\": 1,}"))),
    Err("trailing comma at line 1 column 9".to_string())
  );
}
