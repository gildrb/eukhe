use serde_json::json;

use super::*;
use crate::capabilities::mock_server::{headers, model, options, serve, Recorded, Reply};
use crate::types::Context;
use crate::utils::transcript::normalize_context;

#[tokio::test]
async fn tokenize_posts_the_text_without_a_key() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "tokens": [{ "id": 9906, "piece": "Hello" }, { "id": 1917, "piece": " world" }]
  }))])
  .await;
  let model = model(
    "llama.cpp",
    "openai-completions",
    "qwen3",
    &format!("{root}/v1"),
  );
  let tokens = tokenize(&model, "Hello world", &options(""))
    .await
    .expect("tokenize");
  assert_eq!(
    tokens,
    Tokens {
      ids: vec![9906, 1917]
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "POST".to_owned(),
      path: "/tokenize".to_owned(),
      headers: headers([
        ("accept", "application/json"),
        ("content-type", "application/json"),
      ]),
      body: Some(json!({
          "model": "qwen3",
          "content": "Hello world",
          "add_special": false,
          "parse_special": false,
      })),
    }]
  );
}

#[tokio::test]
async fn count_tokens_renders_the_template_and_tokenizes_it() {
  let (root, server) = serve(vec![
    Reply::ok(json!({ "prompt": "<|system|>Be brief.<|user|>Hi<|assistant|>" })),
    Reply::ok(json!({ "tokens": [1, 2, 3, 4, 5] })),
  ])
  .await;
  let model = model("llama.cpp", "openai-completions", "qwen3", &root);
  let context: Context = serde_json::from_value(json!({
      "systemPrompt": "Be brief.",
      "messages": [{ "role": "user", "content": "Hi", "timestamp": 1 }],
  }))
  .expect("context");
  let count = count_tokens(&model, &normalize_context(context), &options("llama-key"))
    .await
    .expect("count");
  assert_eq!(count, TokenCount { input_tokens: 5 });
  let auth = headers([
    ("accept", "application/json"),
    ("authorization", "Bearer llama-key"),
    ("content-type", "application/json"),
  ]);
  assert_eq!(
    server.await.expect("server"),
    vec![
      Recorded {
        method: "POST".to_owned(),
        path: "/apply-template".to_owned(),
        headers: auth.clone(),
        body: Some(json!({
            "model": "qwen3",
            "messages": [
                { "role": "system", "content": "Be brief." },
                { "role": "user", "content": "Hi" },
            ],
        })),
      },
      Recorded {
        method: "POST".to_owned(),
        path: "/tokenize".to_owned(),
        headers: auth,
        body: Some(json!({
            "model": "qwen3",
            "content": "<|system|>Be brief.<|user|>Hi<|assistant|>",
            "add_special": true,
            "parse_special": true,
        })),
      },
    ]
  );
}
