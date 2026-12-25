use super::*;
use crate::capabilities::mock_server::{headers, model, options, serve, Recorded, Reply};
use crate::capabilities::WebSource;
use crate::types::{Context, Message, UserContent, UserMessage};
use crate::utils::transcript::normalize_context;

fn context() -> TranscriptContext {
  normalize_context(Context {
    system_prompt: Some("Be brief.".to_owned()),
    messages: vec![Message::User(UserMessage {
      content: UserContent::Text("Hello".to_owned()),
      timestamp: 1,
    })],
    tools: Some(vec![serde_json::from_value(json!({
        "name": "lookup",
        "description": "Look a word up",
        "parameters": {
            "type": "object",
            "properties": { "word": { "type": "string" } },
            "required": ["word"]
        }
    }))
    .expect("tool")]),
  })
}

fn openai(root: &str) -> Model {
  model("openai", "openai-responses", "gpt-5", &format!("{root}/v1"))
}

fn post(path: &str, key: &str, body: JsonValue) -> Recorded {
  Recorded {
    method: "POST".to_owned(),
    path: path.to_owned(),
    headers: headers([
      ("accept", "application/json"),
      ("authorization", &format!("Bearer {key}")),
      ("content-type", "application/json"),
    ]),
    body: Some(body),
  }
}

#[tokio::test]
async fn count_tokens_posts_the_responses_input() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "object": "response.input_tokens",
      "input_tokens": 42
  }))])
  .await;
  let count = count_tokens(&openai(&root), &context(), &options("sk-test"))
    .await
    .expect("count");
  assert_eq!(count, TokenCount { input_tokens: 42 });
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1/responses/input_tokens",
      "sk-test",
      json!({
          "model": "gpt-5",
          "input": [
              { "role": "system", "content": "Be brief." },
              { "role": "user", "content": [{ "type": "input_text", "text": "Hello" }] }
          ],
          "tools": [{
              "type": "function",
              "name": "lookup",
              "description": "Look a word up",
              "parameters": {
                  "type": "object",
                  "properties": { "word": { "type": "string" } },
                  "required": ["word"]
              }
          }]
      })
    )]
  );
}

#[tokio::test]
async fn list_models_reads_openrouter_and_mistral_items() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "object": "list",
      "data": [
          {
              "id": "openai/gpt-5",
              "name": "OpenAI: GPT-5",
              "context_length": 400_000,
              "top_provider": { "max_completion_tokens": 128_000 }
          },
          {
              "id": "mistral-large-latest",
              "object": "model",
              "max_context_length": 131_072
          },
          { "id": "gpt-4o", "object": "model", "owned_by": "openai" }
      ]
  }))])
  .await;
  let models = list_models(&openai(&root), &options("sk-test"))
    .await
    .expect("models");
  assert_eq!(
    models,
    vec![
      ListedModel {
        id: "openai/gpt-5".to_owned(),
        name: Some("OpenAI: GPT-5".to_owned()),
        context_window: Some(400_000),
        max_output_tokens: Some(128_000),
        ..ListedModel::default()
      },
      ListedModel {
        id: "mistral-large-latest".to_owned(),
        name: None,
        context_window: Some(131_072),
        max_output_tokens: None,
        ..ListedModel::default()
      },
      ListedModel {
        id: "gpt-4o".to_owned(),
        name: None,
        context_window: None,
        max_output_tokens: None,
        ..ListedModel::default()
      },
    ]
  );
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "GET".to_owned(),
      path: "/v1/models".to_owned(),
      headers: headers([
        ("accept", "application/json"),
        ("authorization", "Bearer sk-test"),
      ]),
      body: None,
    }]
  );
}

#[tokio::test]
async fn list_models_without_a_key_sends_no_authorization() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "object": "list",
      "data": [{ "id": "qwen3-8b", "object": "model", "owned_by": "llamacpp" }]
  }))])
  .await;
  let model = model(
    "llama.cpp",
    "openai-completions",
    "qwen3-8b",
    &format!("{root}/v1"),
  );
  let mut keyless = options("");
  keyless.api_key = None;
  let models = list_models(&model, &keyless).await.expect("models");
  assert_eq!(
    models,
    vec![ListedModel {
      id: "qwen3-8b".to_owned(),
      name: None,
      context_window: None,
      max_output_tokens: None,
      ..ListedModel::default()
    }]
  );
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "GET".to_owned(),
      path: "/v1/models".to_owned(),
      headers: headers([("accept", "application/json")]),
      body: None,
    }]
  );
}

#[tokio::test]
async fn embed_orders_vectors_by_index() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "object": "list",
      "data": [
          { "object": "embedding", "index": 1, "embedding": [0.5, -0.25] },
          { "object": "embedding", "index": 0, "embedding": [0.125, 1.0] }
      ],
      "model": "text-embedding-3-small",
      "usage": { "prompt_tokens": 4, "total_tokens": 4 }
  }))])
  .await;
  let request = EmbedRequest {
    model: "text-embedding-3-small".to_owned(),
    inputs: vec!["first".to_owned(), "second".to_owned()],
  };
  let embeddings = embed(&openai(&root), &request, &options("sk-test"))
    .await
    .expect("embeddings");
  assert_eq!(
    embeddings,
    Embeddings {
      model: "text-embedding-3-small".to_owned(),
      vectors: vec![vec![0.125, 1.0], vec![0.5, -0.25]],
      input_tokens: Some(4),
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1/embeddings",
      "sk-test",
      json!({ "model": "text-embedding-3-small", "input": ["first", "second"] })
    )]
  );
}

#[tokio::test]
async fn generate_image_reads_base64_and_url_images() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "created": 1_700_000_000,
      "output_format": "png",
      "data": [
          { "b64_json": "iVBORw0KGgo=" },
          { "url": "https://images.example/cat.png" }
      ]
  }))])
  .await;
  let request = ImageRequest {
    model: "gpt-image-1".to_owned(),
    prompt: "A cat".to_owned(),
    count: 2,
  };
  let images = generate_image(&openai(&root), &request, &options("sk-test"))
    .await
    .expect("images");
  assert_eq!(
    images,
    GeneratedImages {
      images: vec![
        GeneratedImage::Base64 {
          data: "iVBORw0KGgo=".to_owned(),
          mime_type: Some("image/png".to_owned()),
        },
        GeneratedImage::Url {
          url: "https://images.example/cat.png".to_owned(),
        },
      ]
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1/images/generations",
      "sk-test",
      json!({ "model": "gpt-image-1", "prompt": "A cat", "n": 2 })
    )]
  );
}

#[tokio::test]
async fn web_search_joins_text_and_dedups_citations() {
  let citation = |url: &str, title: &str| json!({ "type": "url_citation", "start_index": 0, "end_index": 1, "url": url, "title": title });
  let (root, server) = serve(vec![Reply::ok(json!({
      "object": "response",
      "output": [
          { "type": "web_search_call", "id": "ws_1", "status": "completed" },
          {
              "type": "message",
              "role": "assistant",
              "content": [
                  {
                      "type": "output_text",
                      "text": "Rust 1.90 is out. ",
                      "annotations": [
                          citation("https://blog.rust-lang.org/a", "Announcing"),
                          citation("https://news.example/b", "News")
                      ]
                  },
                  {
                      "type": "output_text",
                      "text": "It ships LLD.",
                      "annotations": [citation("https://blog.rust-lang.org/a", "Again")]
                  }
              ]
          }
      ]
  }))])
  .await;
  let request = WebSearchRequest {
    query: "latest Rust release".to_owned(),
    max_searches: Some(3),
  };
  let result = web_search(&openai(&root), &request, &options("sk-test"))
    .await
    .expect("search");
  assert_eq!(
    result,
    WebSearchResult {
      answer: "Rust 1.90 is out. It ships LLD.".to_owned(),
      sources: vec![
        WebSource {
          url: "https://blog.rust-lang.org/a".to_owned(),
          title: Some("Announcing".to_owned()),
        },
        WebSource {
          url: "https://news.example/b".to_owned(),
          title: Some("News".to_owned()),
        },
      ],
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1/responses",
      "sk-test",
      json!({
          "model": "gpt-5",
          "input": "latest Rust release",
          "tools": [{ "type": "web_search" }],
          "max_tool_calls": 3
      })
    )]
  );
}

#[tokio::test]
async fn compact_returns_the_output_items() {
  let items = vec![
    json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "Hello" }] }),
    json!({ "type": "compaction", "id": "cmp_1", "encrypted_content": "opaque" }),
  ];
  let (root, server) = serve(vec![Reply::ok(json!({
      "object": "response.compaction",
      "output": items
  }))])
  .await;
  let compaction = compact(&openai(&root), &context(), &options("sk-test"))
    .await
    .expect("compaction");
  assert_eq!(compaction, Compaction { items });
  assert_eq!(
    server.await.expect("server"),
    vec![post(
      "/v1/responses/compact",
      "sk-test",
      json!({
          "model": "gpt-5",
          "input": [
              { "role": "system", "content": "Be brief." },
              { "role": "user", "content": [{ "type": "input_text", "text": "Hello" }] }
          ]
      })
    )]
  );
}
