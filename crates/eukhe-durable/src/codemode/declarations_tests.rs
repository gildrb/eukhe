use serde_json::json;

use super::*;

#[test]
fn primitive_and_boolean_schemas() {
  assert_eq!(schema_to_type(&json!(true)), "unknown");
  assert_eq!(schema_to_type(&json!(false)), "never");
  assert_eq!(schema_to_type(&json!(3)), "unknown");
  assert_eq!(schema_to_type(&json!({"type": "integer"})), "number");
  assert_eq!(
    schema_to_type(&json!({"type": ["string", "null"]})),
    "string | null"
  );
  assert_eq!(schema_to_type(&json!({"type": "date"})), "unknown");
  assert_eq!(schema_to_type(&json!({})), "unknown");
}

#[test]
fn const_enum_and_unions() {
  assert_eq!(schema_to_type(&json!({"const": "a\"b"})), "\"a\\\"b\"");
  assert_eq!(
    schema_to_type(&json!({"enum": ["a", 1, "a", null]})),
    "\"a\" | 1 | null"
  );
  assert_eq!(schema_to_type(&json!({"enum": []})), "never");
  assert_eq!(
    schema_to_type(&json!({"anyOf": [{"type": "string"}, {"type": "number"}, {"type": "string"}]})),
    "string | number"
  );
  assert_eq!(
    schema_to_type(&json!({"oneOf": [{"type": "string"}, {}]})),
    "unknown"
  );
  assert_eq!(
    schema_to_type(&json!({"allOf": [{"enum": ["a", "b"]}, {}, {"type": "string"}]})),
    "(\"a\" | \"b\") & string"
  );
  assert_eq!(schema_to_type(&json!({"allOf": [{}]})), "unknown");
}

#[test]
fn arrays_and_tuples() {
  assert_eq!(
    schema_to_type(&json!({"type": "array", "items": {"type": "string"}})),
    "Array<string>"
  );
  assert_eq!(
    schema_to_type(&json!({"prefixItems": [{"type": "string"}, {"type": "number"}]})),
    "[string, number]"
  );
  assert_eq!(
    schema_to_type(&json!({"type": "array", "items": [{"type": "null"}]})),
    "[null]"
  );
  assert_eq!(schema_to_type(&json!({"type": "array"})), "unknown[]");
}

#[test]
fn objects_on_one_line() {
  assert_eq!(
    schema_to_type(&json!({
        "type": "object",
        "properties": {"b": {"type": "number"}, "a": {"type": "string"}, "my-key": {}},
        "required": ["a"],
        "additionalProperties": false
    })),
    "{ a: string; b?: number; \"my-key\"?: unknown; }"
  );
  assert_eq!(
    schema_to_type(&json!({"type": "object"})),
    "{ [key: string]: unknown; }"
  );
  assert_eq!(
    schema_to_type(&json!({"type": "object", "additionalProperties": false})),
    "{}"
  );
  assert_eq!(
    schema_to_type(&json!({"additionalProperties": {"type": "number"}})),
    "{ [key: string]: number; }"
  );
}

#[test]
fn objects_with_comments() {
  let schema = json!({
      "type": "object",
      "properties": {
          "limit": {
              "type": "integer",
              "description": "  How many.\nAt most 100. ",
              "minimum": 1,
              "maximum": 100,
              "default": 20
          },
          "nested": {
              "type": "object",
              "properties": {"x": {"type": "string", "description": "X"}}
          },
          "query": {"type": "string"}
      },
      "required": ["query"],
      "additionalProperties": true
  });
  assert_eq!(
            schema_to_type(&schema),
            "{\n  // How many.\n  // At most 100.\n  // @integer @minimum 1 @maximum 100 @default 20\n  limit?: number;\n  nested?: {\n    // X\n    x?: string;\n  };\n  query: string;\n  [key: string]: unknown;\n}"
        );
  assert_eq!(
            schema_to_type_within(&schema, 150),
            "{\n  // How many.\n  // At most 100.\n  limit?: number;\n  nested?: {\n    // X\n    x?: string;\n  };\n  query: string;\n  [key: string]: unknown;\n}"
        );
  assert_eq!(schema_to_type_within(&schema, 10), "unknown");
}

#[test]
fn constraint_tags_merge_branches_and_bounds() {
  let schema = json!({
      "properties": {
          "n": {
              "anyOf": [{"type": "integer", "minimum": 5, "exclusiveMaximum": true, "maximum": 9}, {"type": "null"}],
              "minimum": 2,
              "maximum": 50,
              "format": "int",
              "default": null,
              "deprecated": true
          },
          "s": {"type": "string", "pattern": "a\nb", "minLength": 1.5, "uniqueItems": true}
      }
  });
  assert_eq!(
            schema_to_type(&schema),
            "{\n  // @integer @minimum 5 @maximum 50 @exclusiveMaximum 9 @format int @deprecated\n  n?: number | null;\n  // @minLength 1.5 @pattern a\\u000ab @uniqueItems\n  s?: string;\n}"
        );
}

#[test]
fn long_tags_are_left_out() {
  let long = "x".repeat(80);
  let schema = json!({"properties": {"a": {"type": "string", "pattern": long, "default": "d"}}});
  assert_eq!(
    schema_to_type(&schema),
    "{\n  // @default \"d\"\n  a?: string;\n}"
  );
}

#[test]
fn local_references() {
  let schema = json!({
      "$defs": {"Name": {"type": "string"}, "a/b": {"type": "number"}, "Node": {"properties": {"next": {"$ref": "#/$defs/Node"}}}},
      "properties": {
          "name": {"$ref": "#/$defs/Name"},
          "escaped": {"$ref": "#/$defs/a~1b"},
          "encoded": {"$ref": "#/%24defs/Name"},
          "malformed": {"$ref": "#/$defs/%E0"},
          "remote": {"$ref": "https://example.com/schema"},
          "node": {"$ref": "#/$defs/Node"},
          "flag": {"$ref": "#/$defs/missing"}
      }
  });
  assert_eq!(
            schema_to_type(&schema),
            "{ encoded?: string; escaped?: number; flag?: unknown; malformed?: unknown; name?: string; node?: { next?: unknown; }; remote?: unknown; }"
        );
  assert_eq!(schema_to_type(&json!({"$ref": "#"})), "unknown");
}

#[test]
fn ref_expansions_are_bounded() {
  let mut properties = Map::new();
  for index in 0..33 {
    properties.insert(format!("p{index:02}"), json!({"$ref": "#/$defs/T"}));
  }
  let schema = json!({"$defs": {"T": {"type": "string"}}, "properties": properties});
  let rendered = schema_to_type(&schema);
  assert!(
    rendered.ends_with("p31?: string; p32?: unknown; }"),
    "{rendered}"
  );
}

#[test]
fn tool_signature_and_sample() {
  let tool = CodemodeToolDeclaration {
    name: "my-tool".to_owned(),
    description: Some("  Reads a file.\n".to_owned()),
    input_schema: Some(json!({"properties": {"path": {"type": "string"}}, "required": ["path"]})),
    output_schema: Some(json!({"type": "string"})),
  };
  assert_eq!(
    render_tool_signature(&tool, 16_000),
    "my_tool(args: { path: string; }): Promise<string>;"
  );
  assert_eq!(
    render_tool_signature(&tool, 5),
    "my_tool(args: unknown): Promise<string>;"
  );
  assert_eq!(
            render_tool_sample(&tool),
            "Reads a file.\n\ncodemode tool declaration:\n```ts\ndeclare const tools: { my_tool(args: { path: string; }): Promise<string>; };\n```"
        );
  let bare = CodemodeToolDeclaration {
    name: "x".to_owned(),
    description: None,
    input_schema: None,
    output_schema: None,
  };
  assert_eq!(
            render_tool_sample(&bare),
            "\n\ncodemode tool declaration:\n```ts\ndeclare const tools: { x(args: unknown): Promise<unknown>; };\n```"
        );
  assert_eq!(render_tool_output_type(None), "unknown");
}
