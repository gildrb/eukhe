use base64::Engine as _;
use serde_json::json;

use super::*;
use crate::capabilities::mock_server::{model, options, serve, Recorded, Reply};

/// An unsigned token whose claims name account `acc_test`.
fn token() -> String {
  let claims = json!({
      "https://api.openai.com/auth": { "chatgpt_account_id": "acc_test" }
  });
  let payload =
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(claims.to_string().as_bytes());
  format!("header.{payload}.signature")
}

#[tokio::test]
async fn list_models_reads_the_plan_listing() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "models": [
          {
              "slug": "gpt-6.2",
              "display_name": "GPT-6.2",
              "context_window": 400_000,
              "default_reasoning_level": "medium",
              "input_modalities": ["text", "image"],
              "visibility": "list"
          },
          {
              "slug": "gpt-6.2-mini",
              "supported_reasoning_levels": [{ "effort": "none" }],
              "input_modalities": ["audio"]
          },
          { "slug": "gpt-internal", "visibility": "hide" },
          { "display_name": "no slug" }
      ]
  }))])
  .await;
  let token = token();
  let listed = list_models(
    &model(
      "openai-codex",
      "openai-codex-responses",
      "gpt-5.5",
      &format!("{root}/backend-api"),
    ),
    &options(&token),
  )
  .await
  .expect("models");
  assert_eq!(
    listed,
    vec![
      ListedModel {
        id: "gpt-6.2".to_owned(),
        name: Some("GPT-6.2".to_owned()),
        context_window: Some(400_000),
        max_output_tokens: None,
        reasoning: Some(true),
        input: Some(vec![Modality::Text, Modality::Image]),
        chat: Some(true),
      },
      ListedModel {
        id: "gpt-6.2-mini".to_owned(),
        name: None,
        context_window: None,
        max_output_tokens: None,
        reasoning: Some(false),
        input: None,
        chat: Some(true),
      },
    ]
  );
  let recorded: Vec<Recorded> = server.await.expect("server");
  let [request] = recorded.as_slice() else {
    panic!("one request: {recorded:?}");
  };
  assert_eq!(
    (
      request.method.as_str(),
      request.path.as_str(),
      request.headers.get("authorization").map(String::as_str),
      request
        .headers
        .get("chatgpt-account-id")
        .map(String::as_str),
      request.headers.get("version").map(String::as_str),
    ),
    (
      "GET",
      format!("/backend-api/codex/models?client_version={CLIENT_VERSION}").as_str(),
      Some(format!("Bearer {token}").as_str()),
      Some("acc_test"),
      Some(CLIENT_VERSION),
    )
  );
}

#[tokio::test]
async fn list_models_refuses_a_body_without_a_list() {
  let (root, _server) = serve(vec![Reply::ok(json!({ "detail": "x" }))]).await;
  let error = list_models(
    &model(
      "openai-codex",
      "openai-codex-responses",
      "gpt-5.5",
      &format!("{root}/backend-api/codex"),
    ),
    &options(&token()),
  )
  .await
  .expect_err("no list");
  assert_eq!(
    error.to_string(),
    unexpected(LABEL, "model list").to_string()
  );
}
