mod anthropic_support;

use anthropic_support::{collect, minimal_sse, mock_fetch, requests};
use eukhe_ai::api::anthropic_messages::stream;
use eukhe_ai::providers::all::get_builtin_model;
use eukhe_ai::types::ProviderStreamOptions;
use eukhe_ai::utils::transcript::normalize_context;
use eukhe_types::pi_ai::{Context, Model, TranscriptContext};
use serde_json::json;

fn context() -> TranscriptContext {
  let context: Context = serde_json::from_value(json!({
      "systemPrompt": "You are a helpful assistant.",
      "messages": [{ "role": "user", "content": "Hello", "timestamp": 1 }],
  }))
  .expect("context");
  normalize_context(context)
}

fn copilot_model(id: &str) -> Model {
  get_builtin_model("github-copilot", id).unwrap_or_else(|| panic!("github-copilot/{id}"))
}

fn betas(header: Option<String>) -> Vec<String> {
  header.map_or_default(|value| {
    value
      .split(',')
      .map(|beta| beta.trim().to_owned())
      .collect()
  })
}

#[tokio::test]
async fn uses_bearer_auth_copilot_headers_and_valid_anthropic_messages_payload() {
  let model = copilot_model("claude-sonnet-4.6");
  let (fetch, captured) = mock_fetch(minimal_sse());
  let mut options = ProviderStreamOptions::default();
  options.stream.request.api_key = Some("tid_copilot_session_test_token".into());
  options.stream.request.fetch = Some(fetch);
  let _ = collect(stream(&model, &context(), options)).await;

  let request = requests(&captured).into_iter().next().expect("request");

  assert_eq!(request.header("x-api-key"), None);
  assert_eq!(
    request.header("authorization").as_deref(),
    Some("Bearer tid_copilot_session_test_token")
  );

  assert!(request
    .header("user-agent")
    .unwrap_or_default()
    .contains("GitHubCopilotChat"));
  assert_eq!(
    request.header("copilot-integration-id").as_deref(),
    Some("vscode-chat")
  );

  assert_eq!(request.header("x-initiator").as_deref(), Some("user"));
  assert_eq!(
    request.header("openai-intent").as_deref(),
    Some("conversation-edits")
  );

  let params = &request.body;
  assert!(!betas(request.header("anthropic-beta"))
    .contains(&"fine-grained-tool-streaming-2025-05-14".to_owned()));
  assert_eq!(params["model"], "claude-sonnet-4.6");
  assert_eq!(params["stream"], true);
  assert_eq!(params["max_tokens"], json!(model.max_tokens));
  assert!(params["messages"].is_array());
}

#[tokio::test]
async fn omits_interleaved_thinking_beta_for_adaptive_thinking_models() {
  let model = copilot_model("claude-sonnet-4.6");
  let (fetch, captured) = mock_fetch(minimal_sse());
  let mut options = ProviderStreamOptions::default();
  options.stream.request.api_key = Some("tid_copilot_session_test_token".into());
  options.stream.request.fetch = Some(fetch);
  options
    .extra
    .insert("interleavedThinking".into(), json!(true));
  let _ = collect(stream(&model, &context(), options)).await;

  let request = requests(&captured).into_iter().next().expect("request");
  assert!(!betas(request.header("anthropic-beta"))
    .contains(&"interleaved-thinking-2025-05-14".to_owned()));
}
