use super::*;

#[test]
fn token_count_formats() {
  assert_eq!(format_token_count(100), "100");
  assert_eq!(format_token_count(128_000), "128K");
  assert_eq!(format_token_count(163_840), "163.8K");
  assert_eq!(format_token_count(1_310_720), "1.3M");
  assert_eq!(format_token_count(1_000_000), "1M");
  assert_eq!(format_token_count(4_000), "4K");
}

fn codex_model(id: &str) -> eukhe_types::ai::Model {
  serde_json::from_value(serde_json::json!({
      "id": id,
      "name": id,
      "api": "openai-codex-responses",
      "provider": "openai-codex",
      "baseUrl": "https://chatgpt.com/backend-api",
      "reasoning": true,
      "input": ["text", "image"],
      "cost": {"input": 5, "output": 30, "cacheRead": 0.5, "cacheWrite": 0},
      "contextWindow": 272_000,
      "maxTokens": 128_000,
  }))
  .expect("a model")
}

#[test]
fn models_the_account_listing_left_out_read_unavailable() {
  let models = [codex_model("gpt-6-luna"), codex_model("gpt-6-sol")];
  let refreshed: RefreshOverlay = serde_json::from_value(serde_json::json!({
      "refreshedAt": "2026-11-16T00:56:50.550Z",
      "providers": {},
      "offered": { "openai-codex": ["gpt-6-luna", "gpt-5.6-luna"] },
  }))
  .expect("an overlay");
  assert_eq!(
    (
      table_text(&models, &refreshed),
      table_text(&models, &RefreshOverlay::default()),
    ),
    (
      [
        "provider      model       context  max-out  thinking  images  account    ",
        &format!(
          "openai-codex  gpt-6-luna  272K     128K     yes       yes     {:11}",
          ""
        ),
        "openai-codex  gpt-6-sol   272K     128K     yes       yes     unavailable",
        "",
        NOT_OFFERED_NOTE,
      ]
      .join("\n"),
      [
        "provider      model       context  max-out  thinking  images",
        "openai-codex  gpt-6-luna  272K     128K     yes       yes   ",
        "openai-codex  gpt-6-sol   272K     128K     yes       yes   ",
      ]
      .join("\n"),
    )
  );
}
