use super::*;

/// Regression: an error tool result's image went to Bedrock as an image
/// block, which Anthropic models refuse in an error result. It now goes
/// as a text line; a successful result keeps its image.
#[test]
fn an_error_tool_result_sends_text_only() {
  let content = vec![
    UserContentBlock::Text(eukhe_types::pi_ai::TextContent::new("failed")),
    UserContentBlock::Image(eukhe_types::pi_ai::ImageContent {
      data: "AA==".to_string(),
      mime_type: "image/png".to_string(),
    }),
  ];
  assert_eq!(
    (
      convert_tool_result_content(&content, /*is_error*/ true).unwrap(),
      convert_tool_result_content(&content, /*is_error*/ false)
        .unwrap()
        .len(),
    ),
    (
      vec![
        json!({ "text": "failed" }),
        json!({ "text": "[image omitted: error result]" })
      ],
      2,
    )
  );
}

/// eukhe addition: with breakpoints on, a marked assistant text block is
/// followed by a cache point; without them the blocks go unmarked.
#[test]
fn a_marked_assistant_text_block_is_followed_by_a_cache_point() {
  let model = crate::providers::all::get_builtin_model(
    "amazon-bedrock",
    "global.anthropic.claude-opus-4-6-v1",
  )
  .expect("catalog model");
  let content = vec![
    AssistantContentBlock::Text(eukhe_types::pi_ai::TextContent::new("draft")),
    AssistantContentBlock::Text(eukhe_types::pi_ai::TextContent {
      cache_breakpoint: Some(eukhe_types::pi_ai::CacheBreakpoint::Ephemeral),
      ..eukhe_types::pi_ai::TextContent::new("answer")
    }),
  ];
  assert_eq!(
    (
      convert_assistant_content(&content, &model, true),
      convert_assistant_content(&content, &model, false),
    ),
    (
      vec![
        json!({ "text": "draft" }),
        json!({ "text": "answer" }),
        json!({ "cachePoint": { "type": "default" } }),
      ],
      vec![json!({ "text": "draft" }), json!({ "text": "answer" })],
    )
  );
}

#[test]
fn normalizes_tool_call_ids_like_the_ts_regex() {
  assert_eq!(normalize_tool_call_id("call|a.b"), "call_a_b");
  assert_eq!(normalize_tool_call_id("x😀"), "x__");
  assert_eq!(normalize_tool_call_id(&"a".repeat(70)).len(), 64);
}

#[test]
fn decodes_base64_like_atob() {
  assert_eq!(
    base64_to_wire_bytes("A A E =").ok().as_deref(),
    Some("AAE=")
  );
  assert_eq!(base64_to_wire_bytes("AAE").ok().as_deref(), Some("AAE="));
  assert_eq!(
    base64_to_wire_bytes("!!").map_err(|error| error.to_string()),
    Err("Invalid character".to_owned())
  );
  assert_eq!(
    base64_to_wire_bytes("AAAAA").map_err(|error| error.to_string()),
    Err("The string to be decoded is not correctly encoded.".to_owned())
  );
}

#[test]
fn maps_stop_reasons() {
  assert_eq!(map_stop_reason(Some("end_turn")), (StopReason::Stop, None));
  assert_eq!(
    map_stop_reason(Some("model_context_window_exceeded")),
    (StopReason::Length, None)
  );
  assert_eq!(
    map_stop_reason(Some("guardrail_intervened")),
    (
      StopReason::Error,
      Some("Provider stopped with: guardrail_intervened".to_owned())
    )
  );
  assert_eq!(map_stop_reason(None), (StopReason::Error, None));
}
