use super::*;

fn replay(provider: &str, id: &str, api: &str) -> ThinkingReplayTokens {
  resolve_thinking_replay_tokens(ModelRef { id, provider, api })
}

#[test]
fn claude_bills_replayed_thinking_as_output_on_every_host() {
  for (provider, id, api) in [
    ("anthropic", "claude-opus-5", "anthropic-messages"),
    (
      "amazon-bedrock",
      "us.anthropic.claude-sonnet-4-6",
      "bedrock-converse-stream",
    ),
    ("google-vertex", "claude-fable-5@20250929", "google-vertex"),
    (
      "openrouter",
      "anthropic/claude-haiku-4.5",
      "openai-completions",
    ),
    ("", "claude-3-5-sonnet-20241022", ""),
  ] {
    assert_eq!(
      replay(provider, id, api),
      ThinkingReplayTokens::Output,
      "{provider}/{id}"
    );
  }
}

#[test]
fn other_readers_bill_the_signature() {
  for (provider, id, api) in [
    ("openai", "gpt-5.5", "openai-responses"),
    ("google", "gemini-3.5-flash", "google-generative-ai"),
    ("deepseek", "deepseek-v4-pro", "openai-completions"),
    ("", "", "anthropic-messages"),
  ] {
    assert_eq!(
      replay(provider, id, api),
      ThinkingReplayTokens::Signature,
      "{provider}/{id}"
    );
  }
}
