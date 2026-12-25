use eukhe_ai::utils::json_parse::parse_tool_call_arguments;
use serde_json::json;

use super::*;

fn schema() -> ToolSchema {
  ToolSchema::from(json!({
      "type": "object",
      "properties": {
          "path": { "type": "string" },
          "case": { "type": "boolean" },
          "skip": { "type": "integer" },
      },
      "additionalProperties": false,
  }))
}

fn dialect() -> ArgDialect {
  ArgDialect::default()
    .alias("path", &["file_path"])
    .refuse(&["old_string"], "send a hashline patch")
}

fn object(value: PiJsonValue) -> PiJsonObject {
  let PiJsonValue::Object(object) = value else {
    panic!("arguments are an object");
  };
  object
}

#[test]
fn renames_aliases_and_coerces_declared_scalars_with_receipts() {
  let repaired = repair_arguments(
    "grep",
    &schema(),
    &dialect(),
    object(json!({ "file_path": "a.rs", "case": "False", "skip": " 3 " })),
  )
  .unwrap();
  assert_eq!(
    repaired.arguments,
    object(json!({ "path": "a.rs", "case": false, "skip": 3 }))
  );
  let warnings: Vec<String> = repaired.repairs.iter().map(ToString::to_string).collect();
  assert_eq!(
    warnings,
    [
      "Repaired argument: file_path read as path",
      "Repaired argument: case=\"False\" read as false",
      "Repaired argument: skip=\" 3 \" read as 3",
    ]
  );
}

#[test]
fn leaves_strings_that_are_not_the_declared_scalar_for_validation() {
  let repaired = repair_arguments(
    "grep",
    &schema(),
    &dialect(),
    object(json!({ "path": "true", "case": "maybe" })),
  )
  .unwrap();
  assert_eq!(
    repaired.arguments,
    object(json!({ "path": "true", "case": "maybe" }))
  );
  assert_eq!(repaired.repairs.len(), 0);
}

#[test]
fn rejects_unknown_doubled_and_refused_keys_naming_the_fix() {
  let error = |raw| {
    repair_arguments("grep", &schema(), &dialect(), object(raw))
      .unwrap_err()
      .to_string()
  };
  assert_eq!(
    error(json!({ "pattern": "x" })),
    "grep has no argument `pattern`. Valid arguments: path, case, skip."
  );
  assert_eq!(
    error(json!({ "path": "a", "file_path": "b" })),
    "grep got `path` twice (as `path` and `file_path`); send it once as `path`."
  );
  assert_eq!(
    error(json!({ "old_string": "a" })),
    "grep does not take `old_string`: send a hashline patch"
  );
}

#[test]
fn an_open_schema_keeps_unknown_keys() {
  let open = ToolSchema::from(json!({ "type": "object", "properties": {} }));
  let repaired = repair_arguments(
    "echo",
    &open,
    &ArgDialect::default(),
    object(json!({ "text": "hi" })),
  )
  .unwrap();
  assert_eq!(repaired.arguments, object(json!({ "text": "hi" })));
}

#[test]
fn reads_containers_lone_strings_and_scalars_as_their_declared_type_with_receipts() {
  let schema = ToolSchema::from(json!({
      "type": "object",
      "properties": {
          "path": { "type": "string" },
          "paths": { "type": "array", "items": { "type": "string" } },
          "edits": { "type": "array", "items": { "type": "object" } },
          "options": { "type": "object" },
          "lines": { "type": "array", "items": { "type": "integer" } },
          "ranges": { "type": "array", "items": { "type": "integer" } },
          "title": { "type": "string" },
      },
      "additionalProperties": false,
  }));
  let repaired = repair_arguments(
    "edit",
    &schema,
    &ArgDialect::default(),
    object(json!({
        "path": 42,
        "paths": "src/a.rs",
        "edits": "[{\"line\": 1}]",
        "options": " {'dry': True} ",
        "lines": "[1,",
        "ranges": "7",
        "title": false,
    })),
  )
  .unwrap();
  let coercion = |key: &str, from: PiJsonValue, to: PiJsonValue| Repair::Coercion {
    key: key.to_owned(),
    from,
    to,
  };
  assert_eq!(
    repaired,
    Repaired {
      arguments: object(json!({
          "path": "42",
          "paths": ["src/a.rs"],
          "edits": [{ "line": 1 }],
          "options": { "dry": true },
          "lines": "[1,",
          "ranges": "7",
          "title": "false",
      })),
      repairs: vec![
        coercion("path", json!(42), json!("42")),
        coercion("paths", json!("src/a.rs"), json!(["src/a.rs"])),
        coercion("edits", json!("[{\"line\": 1}]"), json!([{ "line": 1 }])),
        coercion("options", json!(" {'dry': True} "), json!({ "dry": true })),
        coercion("title", json!(false), json!("false")),
      ],
    }
  );
  assert_eq!(
    repaired.repairs[0].to_string(),
    "Repaired argument: path=42 read as \"42\""
  );
}

#[test]
fn decodes_json_encoded_keys_unless_the_plain_key_is_sent_too() {
  let repaired = repair_arguments(
    "grep",
    &schema(),
    &dialect(),
    object(json!({ "\"\\\"file_path\\\"\"": "a.rs", "\"case\"": "yes" })),
  )
  .unwrap();
  let alias = |from: &str, to: &str| Repair::Alias {
    from: from.to_owned(),
    to: to.to_owned(),
  };
  assert_eq!(
    repaired,
    Repaired {
      arguments: object(json!({ "path": "a.rs", "case": true })),
      repairs: vec![
        alias("\"\\\"file_path\\\"\"", "file_path"),
        alias("file_path", "path"),
        alias("\"case\"", "case"),
        Repair::Coercion {
          key: "case".to_owned(),
          from: json!("yes"),
          to: json!(true),
        },
      ],
    }
  );
  assert_eq!(
    repair_arguments(
      "grep",
      &schema(),
      &dialect(),
      object(json!({ "\"path\"": "a", "path": "b" })),
    ),
    Err(ArgumentError::Unknown {
      tool: "grep".to_owned(),
      key: "\"path\"".to_owned(),
      valid: vec!["path".to_owned(), "case".to_owned(), "skip".to_owned()],
    })
  );
}

#[test]
fn arguments_that_are_not_json_name_the_parse_error_and_the_raw_text() {
  let raw = parse_tool_call_arguments(Some(r#"{"path": "a.rs""#));
  let error = repair_arguments("grep", &schema(), &dialect(), raw).unwrap_err();
  assert_eq!(
    error,
    ArgumentError::NotJson {
      tool: "grep".to_owned(),
      error: "Expected ',' or '}' after property value in JSON at position 15 (line 1 column 16)"
        .to_owned(),
      raw: r#"{"path": "a.rs""#.to_owned(),
    }
  );
  assert_eq!(
            error.to_string(),
            "grep got arguments that are not valid JSON. Send one JSON object.\n\
             Parse error: Expected ',' or '}' after property value in JSON at position 15 (line 1 column 16)\n\
             Raw JSON:\n\
             {\"path\": \"a.rs\""
        );
}
