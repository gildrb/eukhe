use eukhe_types::pi_ai::{ImageContent, ImagesStopReason, ProviderId, TextContent};
use serde_json::json;
use std::sync::Arc;

use super::*;
use crate::capabilities::mock_server::{headers, model, options, serve, Recorded, Reply};

#[tokio::test]
async fn usage_reads_the_key_endpoint() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "data": {
          "label": "sk-or-v1-abc...xyz",
          "usage": 12.5,
          "limit": 50,
          "limit_remaining": 37.5,
          "is_free_tier": false,
          "usage_daily": 1.25
      }
  }))])
  .await;
  let model = model(
    "openrouter",
    "openai-completions",
    "openai/gpt-5",
    &format!("{root}/api/v1"),
  );
  let usage = usage(&model, &options("or-key")).await.expect("usage");
  assert_eq!(
    usage,
    AccountUsage::Credits {
      label: Some("sk-or-v1-abc...xyz".to_owned()),
      used: 12.5,
      limit: Some(50.0),
      remaining: Some(37.5),
      free_tier: false,
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "GET".to_owned(),
      path: "/api/v1/key".to_owned(),
      headers: headers([
        ("accept", "application/json"),
        ("authorization", "Bearer or-key"),
      ]),
      body: None,
    }]
  );
}

#[test]
fn images_of_keeps_the_image_blocks() {
  let output = AssistantImages {
    api: "openrouter-images".to_owned(),
    provider: ProviderId::parse("openrouter"),
    model: Arc::from("google/gemini-2.5-flash-image"),
    output: vec![
      UserContentBlock::Text(TextContent::new("here")),
      UserContentBlock::Image(ImageContent {
        data: "aGVsbG8=".to_owned(),
        mime_type: "image/png".to_owned(),
      }),
    ],
    response_id: None,
    usage: None,
    stop_reason: ImagesStopReason::Stop,
    error_message: None,
    timestamp: 0,
  };
  assert_eq!(
    images_of(&output),
    vec![GeneratedImage::Base64 {
      data: "aGVsbG8=".to_owned(),
      mime_type: Some("image/png".to_owned()),
    }]
  );
}
