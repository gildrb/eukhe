use super::*;
use crate::capabilities::mock_server::{headers, model, options, serve, Recorded, Reply};
use crate::capabilities::WebSource;
use crate::utils::transcript::normalize_context;

fn claude(root: &str) -> Model {
  model("anthropic", "anthropic-messages", "claude-sonnet-4-5", root)
}

#[tokio::test]
async fn count_tokens_posts_the_count_fields_of_the_chat_request() {
  let (root, server) = serve(vec![Reply::ok(json!({ "input_tokens": 21 }))]).await;
  let context = normalize_context(
    serde_json::from_value(json!({
        "systemPrompt": "Be brief.",
        "messages": [{ "role": "user", "content": "Hello", "timestamp": 0 }],
    }))
    .expect("a context"),
  );
  let counted = count_tokens(
    &claude(&format!("{root}/v1")),
    &context,
    &options("sk-ant-api"),
  )
  .await
  .expect("count");
  assert_eq!(counted, TokenCount { input_tokens: 21 });
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "POST".to_owned(),
      path: "/v1/messages/count_tokens".to_owned(),
      headers: headers([
        ("accept", "application/json"),
        ("anthropic-version", "2023-06-01"),
        ("content-type", "application/json"),
        ("x-api-key", "sk-ant-api"),
      ]),
      body: Some(json!({
          "model": "claude-sonnet-4-5",
          "messages": [{
              "role": "user",
              "content": [{ "type": "text", "text": "Hello", "cache_control": { "type": "ephemeral" } }]
          }],
          "system": [{ "type": "text", "text": "Be brief.", "cache_control": { "type": "ephemeral" } }],
      })),
    }]
  );
}

#[tokio::test]
async fn list_models_follows_pages_with_an_oauth_token() {
  let (root, server) = serve(vec![
    Reply::ok(json!({
        "data": [{
            "type": "model",
            "id": "claude-opus-4-1",
            "display_name": "Claude Opus 4.1",
            "created_at": "2025-08-05T00:00:00Z",
            "max_input_tokens": 200_000,
            "max_tokens": 32_000
        }],
        "has_more": true,
        "first_id": "claude-opus-4-1",
        "last_id": "claude-opus-4-1"
    })),
    Reply::ok(json!({
        "data": [{
            "type": "model",
            "id": "claude-haiku-4-5",
            "display_name": "Claude Haiku 4.5",
            "created_at": "2025-10-01T00:00:00Z"
        }],
        "has_more": false,
        "first_id": "claude-haiku-4-5",
        "last_id": "claude-haiku-4-5"
    })),
  ])
  .await;
  let listed = list_models(&claude(&root), &options("sk-ant-oat01-token"))
    .await
    .expect("models");
  assert_eq!(
    listed,
    vec![
      ListedModel {
        id: "claude-opus-4-1".to_owned(),
        name: Some("Claude Opus 4.1".to_owned()),
        context_window: Some(200_000),
        max_output_tokens: Some(32_000),
        ..ListedModel::default()
      },
      ListedModel {
        id: "claude-haiku-4-5".to_owned(),
        name: Some("Claude Haiku 4.5".to_owned()),
        context_window: None,
        max_output_tokens: None,
        ..ListedModel::default()
      },
    ]
  );
  let oauth = headers([
    ("accept", "application/json"),
    ("anthropic-beta", "oauth-2025-04-20"),
    ("anthropic-version", "2023-06-01"),
    ("authorization", "Bearer sk-ant-oat01-token"),
  ]);
  assert_eq!(
    server.await.expect("server"),
    vec![
      Recorded {
        method: "GET".to_owned(),
        path: "/v1/models?limit=1000".to_owned(),
        headers: oauth.clone(),
        body: None,
      },
      Recorded {
        method: "GET".to_owned(),
        path: "/v1/models?limit=1000&after_id=claude-opus-4-1".to_owned(),
        headers: oauth,
        body: None,
      },
    ]
  );
}

#[tokio::test]
async fn web_search_collects_the_answer_and_deduplicated_sources() {
  let (root, server) = serve(vec![Reply::ok(json!({
            "type": "message",
            "role": "assistant",
            "content": [
                { "type": "server_tool_use", "id": "srvtoolu_1", "name": "web_search", "input": { "query": "rust release" } },
                {
                    "type": "web_search_tool_result",
                    "tool_use_id": "srvtoolu_1",
                    "content": [
                        { "type": "web_search_result", "url": "https://blog.rust-lang.org/a", "title": "Rust 1.90", "encrypted_content": "x" },
                        { "type": "web_search_result", "url": "https://example.com/b", "title": "News", "encrypted_content": "y" }
                    ]
                },
                {
                    "type": "text",
                    "text": "Rust 1.90 shipped.",
                    "citations": [
                        { "type": "web_search_result_location", "url": "https://blog.rust-lang.org/a", "title": "Rust 1.90", "cited_text": "1.90" },
                        { "type": "web_search_result_location", "url": "https://example.org/c", "title": "Other", "cited_text": "c" }
                    ]
                },
                { "type": "text", "text": " It is stable." }
            ]
        }))])
        .await;
  let result = web_search(
    &claude(&root),
    &WebSearchRequest {
      query: "latest rust release".to_owned(),
      max_searches: Some(3),
    },
    &options("sk-ant-api"),
  )
  .await
  .expect("answer");
  assert_eq!(
    result,
    WebSearchResult {
      answer: "Rust 1.90 shipped. It is stable.".to_owned(),
      sources: vec![
        WebSource {
          url: "https://blog.rust-lang.org/a".to_owned(),
          title: Some("Rust 1.90".to_owned()),
        },
        WebSource {
          url: "https://example.com/b".to_owned(),
          title: Some("News".to_owned()),
        },
        WebSource {
          url: "https://example.org/c".to_owned(),
          title: Some("Other".to_owned()),
        },
      ],
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "POST".to_owned(),
      path: "/v1/messages".to_owned(),
      headers: headers([
        ("accept", "application/json"),
        ("anthropic-version", "2023-06-01"),
        ("content-type", "application/json"),
        ("x-api-key", "sk-ant-api"),
      ]),
      body: Some(json!({
          "model": "claude-sonnet-4-5",
          "max_tokens": 4096,
          "messages": [{ "role": "user", "content": "latest rust release" }],
          "tools": [{ "type": "web_search_20250305", "name": "web_search", "max_uses": 3 }],
      })),
    }]
  );
}

#[tokio::test]
async fn web_search_fails_with_the_tool_error_code() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "type": "message",
      "content": [{
          "type": "web_search_tool_result",
          "tool_use_id": "srvtoolu_1",
          "content": { "type": "web_search_tool_result_error", "error_code": "max_uses_exceeded" }
      }]
  }))])
  .await;
  let failure = web_search(
    &claude(&root),
    &WebSearchRequest {
      query: "anything".to_owned(),
      max_searches: None,
    },
    &options("sk-ant-api"),
  )
  .await
  .expect_err("a tool error");
  assert_eq!(
    failure.to_string(),
    "Anthropic web search failed: max_uses_exceeded"
  );
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "POST".to_owned(),
      path: "/v1/messages".to_owned(),
      headers: headers([
        ("accept", "application/json"),
        ("anthropic-version", "2023-06-01"),
        ("content-type", "application/json"),
        ("x-api-key", "sk-ant-api"),
      ]),
      body: Some(json!({
          "model": "claude-sonnet-4-5",
          "max_tokens": 4096,
          "messages": [{ "role": "user", "content": "anything" }],
          "tools": [{ "type": "web_search_20250305", "name": "web_search" }],
      })),
    }]
  );
}
