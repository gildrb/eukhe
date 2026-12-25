use super::*;

fn tok(model_id: &str, provider: &str) -> Option<&'static str> {
  resolve_model_tokenizer(model_id, provider).map(ModelTokenizer::name)
}

// Model-to-tokenizer routing cases.
#[test]
fn routes_only_tokenizer_generations_covered_by_embedded_vocabularies() {
  assert_eq!(tok("anthropic/claude-opus-4-7", ""), Some("claude-v47"));
  assert_eq!(tok("claude-sonnet-5", ""), Some("claude-v5-sonnet"));
  assert_eq!(tok("Qwen/Qwen3.8-27B", ""), Some("qwen3"));
  assert_eq!(tok("qwen3-32b", ""), None);
  assert_eq!(tok("deepseek-chat", ""), Some("deepseek-v3"));
  assert_eq!(tok("deepseek-r1-0528", ""), Some("deepseek-v3"));
  assert_eq!(tok("deepseek-r1-distill-qwen-32b", ""), None);
  assert_eq!(tok("moonshotai/Kimi-K3", ""), Some("kimi-k2"));
  assert_eq!(tok("moonshot-v1-128k", ""), None);
  assert_eq!(tok("glm-5.2", ""), Some("glm5"));
  assert_eq!(tok("glm-4.7", ""), None);
  assert_eq!(tok("gpt-6.1-sol", "openai-codex"), Some("o200k"));
  assert_eq!(tok("gpt-5.1-codex-max", ""), Some("o200k"));
  assert_eq!(tok("openai/gpt-5.5", "openrouter"), Some("o200k"));
  assert_eq!(tok("gpt-4-turbo", ""), Some("cl100k"));
  assert_eq!(tok("gpt-4-0613", ""), Some("cl100k"));
  assert_eq!(tok("gpt-3.5-turbo", ""), Some("cl100k"));
  assert_eq!(tok("gpt-4.1", ""), None);
  assert_eq!(tok("gpt-4o", ""), None);
  assert_eq!(tok("gpt-realtime-2.1", ""), None);
  assert_eq!(tok("openai/gpt-oss-120b", ""), None);
  assert_eq!(tok("yolo", ""), None);
  assert_eq!(tok("yolo-auto/yolo", "yolo-auto"), Some("qwen3"));
}

#[test]
fn splits_claude_generations() {
  assert_eq!(tok("claude-opus-5", ""), Some("claude-v5"));
  assert_eq!(tok("claude-opus-4-6", ""), Some("claude-v3"));
  assert_eq!(tok("claude-haiku-4-5", ""), Some("claude-v3"));
  assert_eq!(tok("claude-haiku-5-5", ""), Some("claude-v5-sonnet"));
  assert_eq!(tok("claude-haiku-5", ""), Some("claude-v3"));
  assert_eq!(tok("claude-fable-5-1", ""), Some("claude-v5-sonnet"));
  assert_eq!(tok("claude-mythos-preview", ""), Some("claude-v3"));
  assert_eq!(
    tok("us.anthropic.claude-opus-4-7-v1:0", "amazon-bedrock"),
    Some("claude-v47")
  );
  assert_eq!(
    tok("claude-sonnet-5@20260101", "google-vertex"),
    Some("claude-v5-sonnet")
  );
}

#[test]
fn gpt_floor_requires_a_revision_and_excludes_the_next_generation() {
  assert_eq!(tok("gpt", "openai"), None);
  assert_eq!(tok("gpt-3.4.255", "openai"), None);
  assert_eq!(tok("gpt-3.5", "openai"), Some("cl100k"));
  assert_eq!(tok("gpt-4.1", "openai"), None);
}

#[test]
fn cache_keeps_provider_and_model_boundaries() {
  assert_eq!(tok("gpt-4-turbo", "p\0opaque"), Some("cl100k"));
  assert_eq!(tok("opaque\0gpt-4-turbo", "p"), None);
}

#[test]
fn cached_resolution_matches_and_names_round_trip() {
  for _ in 0..2 {
    assert_eq!(tok("glm-5.2", "zai"), Some("glm5"));
  }
  for tokenizer in ModelTokenizer::ALL {
    assert_eq!(ModelTokenizer::from_name(tokenizer.name()), Some(tokenizer));
  }
  assert_eq!(ModelTokenizer::from_name("o200k_base"), None);
}
