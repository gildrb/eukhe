use super::*;
use crate::api::google_shared::test_support::context;
use crate::capabilities::mock_server::{headers, model, options, serve, Recorded, Reply};
use crate::capabilities::WebSource;

const API: &str = "google-generative-ai";

fn gemini(root: &str, id: &str) -> Model {
  model("google", API, id, &format!("{root}/v1beta"))
}

fn get(path: &str) -> Recorded {
  Recorded {
    method: "GET".to_owned(),
    path: path.to_owned(),
    headers: headers([
      ("accept", "application/json"),
      ("x-goog-api-key", "gemini-key"),
    ]),
    body: None,
  }
}

fn post(path: &str, body: JsonValue) -> Recorded {
  Recorded {
    method: "POST".to_owned(),
    path: path.to_owned(),
    headers: headers([
      ("accept", "application/json"),
      ("content-type", "application/json"),
      ("x-goog-api-key", "gemini-key"),
    ]),
    body: Some(body),
  }
}

#[tokio::test]
async fn count_tokens_covers_the_system_prompt_and_tools() {
  let (root, server) = serve(vec![Reply::ok(json!({ "totalTokens": 42 }))]).await;
  let model = gemini(&root, "gemini-2.5-flash");
  let context = context(&json!({
      "systemPrompt": "Be brief.",
      "messages": [{ "role": "user", "content": "hello", "timestamp": 0 }],
      "tools": [{
          "name": "lookup",
          "description": "Look a word up",
          "parameters": {
              "type": "object",
              "properties": { "word": { "type": "string" } },
              "required": ["word"]
          }
      }]
  }));
  let counted = count_tokens(&model, &context, &options("gemini-key"))
    .await
    .expect("count");
  assert_eq!(counted, TokenCount { input_tokens: 42 });
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1beta/models/gemini-2.5-flash:countTokens",
      json!({
          "generateContentRequest": {
              "model": "models/gemini-2.5-flash",
              "contents": [{ "role": "user", "parts": [{ "text": "hello" }] }],
              "systemInstruction": { "parts": [{ "text": "Be brief." }] },
              "tools": [{
                  "functionDeclarations": [{
                      "name": "lookup",
                      "description": "Look a word up",
                      "parametersJsonSchema": {
                          "type": "object",
                          "properties": { "word": { "type": "string" } },
                          "required": ["word"]
                      }
                  }]
              }]
          }
      })
    )]
  );
}

#[tokio::test]
async fn list_models_follows_the_page_token() {
  let (root, server) = serve(vec![
    Reply::ok(json!({
        "models": [{
            "name": "models/gemini-2.5-flash",
            "displayName": "Gemini 2.5 Flash",
            "inputTokenLimit": 1_048_576,
            "outputTokenLimit": 65_536,
            "supportedGenerationMethods": ["generateContent", "countTokens"]
        }],
        "nextPageToken": "page-2"
    })),
    Reply::ok(json!({
        "models": [{
            "name": "models/text-embedding-004",
            "inputTokenLimit": 2_048,
            "supportedGenerationMethods": ["embedContent"]
        }]
    })),
  ])
  .await;
  let model = gemini(&root, "gemini-2.5-flash");
  let listed = list_models(&model, &options("gemini-key"))
    .await
    .expect("models");
  assert_eq!(
    listed,
    vec![
      ListedModel {
        id: "gemini-2.5-flash".to_owned(),
        name: Some("Gemini 2.5 Flash".to_owned()),
        context_window: Some(1_048_576),
        max_output_tokens: Some(65_536),
        chat: Some(true),
        ..ListedModel::default()
      },
      ListedModel {
        id: "text-embedding-004".to_owned(),
        name: None,
        context_window: Some(2_048),
        max_output_tokens: None,
        chat: Some(false),
        ..ListedModel::default()
      },
    ]
  );
  assert_eq!(
    server.await.expect("server"),
    vec![
      get("/v1beta/models?pageSize=1000"),
      get("/v1beta/models?pageSize=1000&pageToken=page-2"),
    ]
  );
}

#[tokio::test]
async fn embed_batches_every_input() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "embeddings": [{ "values": [0.5, -0.25] }, { "values": [1.0, 0.0] }]
  }))])
  .await;
  let model = gemini(&root, "gemini-2.5-flash");
  let request = EmbedRequest {
    model: "gemini-embedding-001".to_owned(),
    inputs: vec!["first".to_owned(), "second".to_owned()],
  };
  let embeddings = embed(&model, &request, &options("gemini-key"))
    .await
    .expect("embeddings");
  assert_eq!(
    embeddings,
    Embeddings {
      model: "gemini-embedding-001".to_owned(),
      vectors: vec![vec![0.5, -0.25], vec![1.0, 0.0]],
      input_tokens: None,
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1beta/models/gemini-embedding-001:batchEmbedContents",
      json!({
          "requests": [
              { "model": "models/gemini-embedding-001", "content": { "parts": [{ "text": "first" }] } },
              { "model": "models/gemini-embedding-001", "content": { "parts": [{ "text": "second" }] } }
          ]
      })
    )]
  );
}

#[tokio::test]
async fn web_search_grounds_with_google_search() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "candidates": [{
          "content": {
              "role": "model",
              "parts": [
                  { "text": "planning", "thought": true },
                  { "text": "Rust 1.90 " },
                  { "text": "shipped." }
              ]
          },
          "groundingMetadata": {
              "groundingChunks": [
                  { "web": { "uri": "https://blog.rust-lang.org/a", "title": "Rust Blog" } },
                  { "web": { "uri": "https://example.com/b" } },
                  { "web": { "uri": "https://blog.rust-lang.org/a", "title": "Rust Blog" } }
              ]
          }
      }]
  }))])
  .await;
  let model = gemini(&root, "gemini-2.5-flash");
  let request = WebSearchRequest {
    query: "latest rust release".to_owned(),
    max_searches: Some(3),
  };
  let result = web_search(&model, &request, &options("gemini-key"))
    .await
    .expect("search");
  assert_eq!(
    result,
    WebSearchResult {
      answer: "Rust 1.90 shipped.".to_owned(),
      sources: vec![
        WebSource {
          url: "https://blog.rust-lang.org/a".to_owned(),
          title: Some("Rust Blog".to_owned()),
        },
        WebSource {
          url: "https://example.com/b".to_owned(),
          title: None,
        },
      ],
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1beta/models/gemini-2.5-flash:generateContent",
      json!({
          "contents": [{ "role": "user", "parts": [{ "text": "latest rust release" }] }],
          "tools": [{ "google_search": {} }]
      })
    )]
  );
}
