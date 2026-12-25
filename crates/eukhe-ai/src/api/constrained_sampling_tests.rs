use serde_json::json;

use super::*;

fn tool(parameters: &JsonValue, strict: JsonSchemaStrictness) -> Tool {
  serde_json::from_value(json!({
      "name": "sample_tool",
      "description": "Sample tool",
      "parameters": parameters,
      "constrainedSampling": { "type": "json_schema", "strict": strict.as_str() },
  }))
  .expect("tool")
}

fn ranked_tool(name: &str, priority: u32, strict: JsonSchemaStrictness) -> Tool {
  Tool {
    name: name.to_owned(),
    priority,
    ..tool(&json!({ "type": "object", "properties": {} }), strict)
  }
}

#[test]
fn a_strict_plan_sends_tools_past_the_cap_loose_and_drops_none() {
  let tools = [
    ranked_tool("low", 0, JsonSchemaStrictness::Prefer),
    ranked_tool("high", 2, JsonSchemaStrictness::Prefer),
    ranked_tool("mid", 1, JsonSchemaStrictness::Prefer),
  ];
  let support = StrictSupport {
    supported: true,
    cap: Some(2),
  };
  let plan = StrictPlan::new(&tools, support, None).unwrap();
  let resolved: Vec<Option<bool>> = tools
    .iter()
    .map(|tool| plan.resolve(tool, None).unwrap())
    .collect();
  assert_eq!(resolved, vec![None, Some(true), Some(true)]);

  let required = [
    ranked_tool("kept", 1, JsonSchemaStrictness::Prefer),
    ranked_tool("needs", 0, JsonSchemaStrictness::Require),
  ];
  let one = StrictSupport {
    supported: true,
    cap: Some(1),
  };
  assert_eq!(
    StrictPlan::new(&required, one, None),
    Err(ConstrainedSamplingError::Invalid(
      "Tool \"needs\" requires JSON-schema constrained sampling, but the provider \
                 takes at most 1 strict tools per request."
        .to_owned()
    ))
  );
}

/// `TypeBox` schemas are written as the JSON `TypeBox` serializes.
#[test]
fn derives_strict_provider_schemas_without_changing_tool_definitions() {
  let parameters = json!({
      "type": "object",
      "properties": {
          "path": { "type": "string" },
          "offset": { "type": "number" },
          "metadata": {
              "type": "object",
              "properties": { "enabled": { "type": "boolean" } },
          },
          "nullable": { "anyOf": [{ "type": "string" }, { "type": "null" }] },
      },
      "required": ["path", "metadata"],
  });
  let original = parameters.clone();

  let strict = make_strict_json_schema(&parameters, None).expect("strict");

  assert_eq!(parameters, original);
  assert_eq!(
    JsonValue::Object(strict),
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string" },
            "offset": { "anyOf": [{ "type": "number" }, { "type": "null" }] },
            "metadata": {
                "type": "object",
                "properties": { "enabled": { "anyOf": [{ "type": "boolean" }, { "type": "null" }] } },
                "required": ["enabled"],
                "additionalProperties": false,
            },
            "nullable": { "anyOf": [{ "type": "string" }, { "type": "null" }] },
        },
        "required": ["path", "offset", "metadata", "nullable"],
        "additionalProperties": false,
    })
  );
}

/// The `constrained-sampling.ts` assertions of this case; the
/// `convertResponsesTools` assertions live with openai-responses-shared.
#[test]
fn falls_back_or_rejects_schemas_that_cannot_be_safely_converted() {
  let cases = [
    (
      json!({
          "type": "object",
          "properties": {
              "metadata": { "type": "object", "properties": {}, "additionalProperties": { "type": "string" } },
          },
          "required": ["metadata"],
      }),
      "additionalProperties is unsupported",
    ),
    (
      json!({
          "allOf": [
              { "type": "object", "properties": { "a": { "type": "string" } }, "required": ["a"] },
              { "type": "object", "properties": { "b": { "type": "number" } }, "required": ["b"] },
          ],
      }),
      "allOf schemas are unsupported",
    ),
    (
      json!({
          "type": "object",
          "properties": {
              "value": {
                  "anyOf": [
                      { "type": "object", "properties": { "nested": { "type": "string" } }, "required": ["nested"] },
                      { "type": "null" },
                  ],
              },
          },
          "required": ["value"],
      }),
      "object and array unions are unsupported",
    ),
    (
      json!({
          "type": "object",
          "properties": { "child": { "$ref": "https://example.com/child.json" } },
          "required": ["child"],
      }),
      "$ref schemas are unsupported",
    ),
  ];

  for (parameters, error) in cases {
    let message = make_strict_json_schema(&parameters, None)
      .expect_err("unsupported")
      .to_string();
    assert!(message.contains(error), "{message}");

    let prefer = tool(&parameters, JsonSchemaStrictness::Prefer);
    assert_eq!(
      resolve_json_schema_strict_sampling(&prefer, true, None),
      Ok(None)
    );

    let require = tool(&parameters, JsonSchemaStrictness::Require);
    let message = resolve_json_schema_strict_sampling(&require, true, None)
      .expect_err("required")
      .to_string();
    assert!(message.contains(error), "{message}");
  }
}

#[test]
fn keeps_grammar_input_json_deltas_append_only() {
  let mut buffer = GrammarToolInputJsonBuffer::default();
  let first = append_grammar_tool_input_json_delta(
    &mut buffer,
    "payload",
    "a\"",
    GrammarInputClose::KeepOpen,
  )
  .expect("first")
  .expect("delta");
  let second = append_grammar_tool_input_json_delta(
    &mut buffer,
    "payload",
    "a\"\nb",
    GrammarInputClose::Close,
  )
  .expect("second")
  .expect("delta");

  assert_eq!(
    serde_json::from_str::<JsonValue>(&format!("{first}{second}")).expect("json"),
    json!({ "payload": "a\"\nb" })
  );
  assert_eq!(
    append_grammar_tool_input_json_delta(
      &mut buffer,
      "payload",
      "a\"\nb",
      GrammarInputClose::Close
    ),
    Ok(None)
  );
  assert_eq!(
    append_grammar_tool_input_json_delta(
      &mut buffer,
      "payload",
      "changed",
      GrammarInputClose::Close
    )
    .expect_err("closed")
    .to_string(),
    "grammar tool input for property \"payload\" changed after it was closed"
  );
}
