use super::*;
use serde_json::json;

#[test]
fn cached_tokens_follow_the_alias_chain() {
  let JsonValue::Object(usage) = json!({
      "prompt_tokens_details": { "cached_tokens": null },
      "num_cached_tokens": 5,
  }) else {
    unreachable!()
  };
  assert!((get_mistral_cached_prompt_tokens(&usage, 4.0) - 4.0).abs() < f64::EPSILON);
}

#[test]
fn stop_reasons() {
  assert!(matches!(
    map_chat_stop_reason("model_length"),
    (StopReason::Length, None)
  ));
  assert_eq!(
    map_chat_stop_reason("x").1.as_deref(),
    Some("Provider stopped with: x")
  );
}
