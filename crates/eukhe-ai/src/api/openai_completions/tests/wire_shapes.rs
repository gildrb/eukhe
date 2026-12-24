use std::sync::PoisonError;

use serde_json::json;

use super::support::{payload_recorder, sse_fetch, stop_chunks};
use crate::providers::all::get_builtin_model;
use crate::types::{
  Context, JsonValue, Model, ProviderEnv, ProviderRequestOptions, SimpleStreamOptions,
  StreamOptions, ThinkingLevel,
};

const EFFORT_FIELDS: [&str; 6] = [
  "reasoning_effort",
  "thinking",
  "enable_thinking",
  "preserve_thinking",
  "chat_template_kwargs",
  "reasoning",
];

fn model(provider: &str, id: &str) -> Model {
  get_builtin_model(provider, id).unwrap_or_else(|| panic!("missing model {provider}/{id}"))
}

fn level(name: &str) -> Option<ThinkingLevel> {
  match name {
    "off" | "unset" => None,
    other => Some(
      serde_json::from_value(json!(other))
        .unwrap_or_else(|_| panic!("unknown thinking level {other}")),
    ),
  }
}

async fn payload(model: &Model, reasoning: Option<ThinkingLevel>, disable: bool) -> JsonValue {
  let (fetch, _requests) = sse_fetch(stop_chunks());
  let (hook, seen) = payload_recorder();
  let options = SimpleStreamOptions {
    stream: StreamOptions {
      request: ProviderRequestOptions {
        api_key: Some("test-key".to_owned()),
        fetch: Some(fetch),
        on_payload: Some(hook),
        env: Some(ProviderEnv::from([
          ("CLOUDFLARE_ACCOUNT_ID".to_owned(), "account-id".to_owned()),
          ("CLOUDFLARE_GATEWAY_ID".to_owned(), "gateway-id".to_owned()),
        ])),
        ..ProviderRequestOptions::default()
      },
      ..StreamOptions::default()
    },
    reasoning,
    disable_reasoning: disable,
    ..SimpleStreamOptions::default()
  };
  let context: Context = serde_json::from_value(json!({
      "messages": [{ "role": "user", "content": "test", "timestamp": 0 }],
  }))
  .expect("valid context JSON");
  let message = super::support::builtin()
    .stream_simple(model, context, options.into())
    .result()
    .await;
  let payloads = seen.lock().unwrap_or_else(PoisonError::into_inner);
  payloads
    .first()
    .cloned()
    .unwrap_or_else(|| panic!("no payload captured: {:?}", message.error_message))
}

async fn effort_fields(provider: &str, id: &str, level_name: &str) -> JsonValue {
  let payload = payload(&model(provider, id), level(level_name), level_name == "off").await;
  let fields: serde_json::Map<String, JsonValue> = EFFORT_FIELDS
    .iter()
    .filter_map(|key| {
      payload
        .get(*key)
        .map(|value| ((*key).to_owned(), value.clone()))
    })
    .collect();
  JsonValue::Object(fields)
}

async fn assert_rows(rows: &[(&str, &str, &str)], expected: impl Fn(&str) -> JsonValue) {
  let mut mismatches = Vec::new();
  for (provider, id, level_name) in rows {
    let sent = effort_fields(provider, id, level_name).await;
    let want = expected(level_name);
    if sent != want {
      mismatches.push(format!(
        "{provider}/{id} {level_name}: sent {sent}, expected {want}"
      ));
    }
  }
  assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

fn catalog_rows<'a>(
  providers: &[&'a str],
  keep: impl Fn(&Model) -> bool,
  levels: &[&'a str],
) -> Vec<(&'a str, String, &'a str)> {
  let mut rows = Vec::new();
  for provider in providers {
    for model in crate::providers::all::get_builtin_models(provider) {
      if keep(&model) {
        for level_name in levels {
          rows.push((*provider, model.id.as_ref().to_owned(), *level_name));
        }
      }
    }
  }
  rows
}

fn borrowed<'a>(rows: &'a [(&'a str, String, &'a str)]) -> Vec<(&'a str, &'a str, &'a str)> {
  rows
    .iter()
    .map(|(provider, id, level_name)| (*provider, id.as_str(), *level_name))
    .collect()
}

const THINKING_LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

#[tokio::test]
async fn xiaomi_mimo_sends_thinking_without_reasoning_effort() {
  let providers = [
    "xiaomi",
    "xiaomi-token-plan-ams",
    "xiaomi-token-plan-cn",
    "xiaomi-token-plan-sgp",
  ];
  let mut levels = THINKING_LEVELS.to_vec();
  levels.push("off");
  let rows = catalog_rows(&providers, |model| model.reasoning, &levels);
  assert_ne!(rows.len(), 0);
  assert_rows(&borrowed(&rows), |level_name| {
    if level_name == "off" {
      json!({ "thinking": { "type": "disabled" } })
    } else {
      json!({ "thinking": { "type": "enabled" } })
    }
  })
  .await;
}

#[tokio::test]
async fn moonshot_kimi_sends_reasoning_effort_and_k2_6_keeps_thinking() {
  for provider in ["moonshotai", "moonshotai-cn"] {
    for (level_name, effort) in [
      ("minimal", "minimal"),
      ("low", "low"),
      ("medium", "medium"),
      ("high", "high"),
      ("xhigh", "high"),
    ] {
      assert_rows(&[(provider, "kimi-k2.6", level_name)], |_| {
        json!({
            "reasoning_effort": effort,
            "thinking": { "type": "enabled", "keep": "all" },
        })
      })
      .await;
      for id in ["kimi-k2.7-code", "kimi-k2.7-code-highspeed"] {
        assert_rows(
          &[(provider, id, level_name)],
          |_| json!({ "reasoning_effort": effort }),
        )
        .await;
      }
    }
  }
}

#[tokio::test]
async fn kimi_always_sends_an_output_cap() {
  for provider in ["moonshotai", "moonshotai-cn"] {
    for id in [
      "kimi-k2.6",
      "kimi-k2.7-code",
      "kimi-k2.7-code-highspeed",
      "kimi-k3",
    ] {
      for level_name in ["off", "high"] {
        let payload = payload(&model(provider, id), level(level_name), level_name == "off").await;
        assert!(
          payload.get("max_tokens").is_some_and(JsonValue::is_u64),
          "{provider}/{id} {level_name}: no max_tokens in {payload}"
        );
      }
    }
  }
}

fn is_qwen_chat(model: &Model) -> bool {
  model.reasoning
    && model.api.as_str() == "openai-completions"
    && model.id.to_ascii_lowercase().contains("qwen")
}

#[tokio::test]
async fn qwen_sends_enable_thinking_without_reasoning_effort() {
  let rows = catalog_rows(
    &["huggingface", "cloudflare-ai-gateway", "opencode"],
    is_qwen_chat,
    &THINKING_LEVELS,
  );
  assert_ne!(rows.len(), 0);
  assert_rows(&borrowed(&rows), |_| json!({ "enable_thinking": true })).await;
  assert_rows(
    &[
      ("huggingface", "Qwen/Qwen3-32B", "off"),
      (
        "cloudflare-ai-gateway",
        "workers-ai/@cf/qwen/qwen3-30b-a3b-fp8",
        "off",
      ),
      ("opencode", "qwen3.8-max", "off"),
    ],
    |_| json!({ "enable_thinking": false }),
  )
  .await;
}

#[tokio::test]
async fn cloudflare_workers_ai_sends_reasoning_effort() {
  let rows = catalog_rows(
    &["cloudflare-ai-gateway"],
    |model| {
      model.reasoning
        && model.api.as_str() == "openai-completions"
        && model.id.starts_with("workers-ai/")
        && !is_qwen_chat(model)
    },
    &["high"],
  );
  assert_ne!(rows.len(), 0);
  assert_rows(&borrowed(&rows), |_| json!({ "reasoning_effort": "high" })).await;
}

#[tokio::test]
async fn opencode_kimi_and_deepseek_send_reasoning_effort_only() {
  assert_rows(
    &[
      ("opencode", "kimi-k2.6", "high"),
      ("opencode-go", "deepseek-v4-pro", "high"),
      ("opencode-go", "deepseek-v4-flash-vision-exp", "high"),
      ("opencode-go", "deepseek-v4.1-flash", "high"),
    ],
    |_| json!({ "reasoning_effort": "high" }),
  )
  .await;
  assert_rows(
    &[("opencode-go", "longcat-2.5-preview-free", "high")],
    |_| json!({}),
  )
  .await;
}

#[tokio::test]
async fn off_sends_the_lowest_offered_effort() {
  assert_rows(
    &[
      ("huggingface", "google/gemma-4-26B-A4B-it", "off"),
      ("huggingface", "google/gemma-4-31B-it", "off"),
      ("huggingface", "moonshotai/Kimi-K2.5", "off"),
      ("huggingface", "moonshotai/Kimi-K2.6", "off"),
    ],
    |_| json!({ "reasoning_effort": "minimal" }),
  )
  .await;
  assert_rows(
    &[
      ("huggingface", "deepseek-ai/DeepSeek-V4.1-Flash", "off"),
      ("huggingface", "XiaomiMiMo/MiMo-V2.5", "off"),
      ("huggingface", "XiaomiMiMo/MiMo-V2.5-Pro", "off"),
    ],
    |_| json!({ "reasoning_effort": "low" }),
  )
  .await;
  assert_rows(
    &[
      ("huggingface", "google/gemma-4-26B-A4B-it", "unset"),
      ("huggingface", "deepseek-ai/DeepSeek-V4.1-Flash", "unset"),
      ("fireworks", "accounts/fireworks/models/ember-1", "unset"),
      ("fireworks", "accounts/fireworks/models/inkling", "unset"),
    ],
    |_| json!({}),
  )
  .await;
}

#[tokio::test]
async fn fireworks_models_send_chat_completions_reasoning_effort() {
  let other_api: Vec<String> = crate::providers::all::get_builtin_models("fireworks")
    .into_iter()
    .filter(|model| model.api.as_str() != "openai-completions")
    .map(|model| format!("{} ({})", model.id, model.api.as_str()))
    .collect();
  assert!(other_api.is_empty(), "not chat-completions: {other_api:?}");
  let effort = |effort: &str| json!({ "reasoning_effort": effort });
  for (id, level_name, want) in [
    ("deepseek-v4p1-flash", "off", effort("low")),
    ("deepseek-v4p1-flash", "high", effort("high")),
    ("ember-1", "off", effort("none")),
    ("ember-1", "medium", effort("medium")),
    ("gpt-oss-120b", "low", effort("low")),
    ("inkling", "off", effort("none")),
    ("inkling", "minimal", effort("none")),
    ("inkling", "high", effort("high")),
    ("nemotron-3-ultra-nvfp4", "minimal", effort("none")),
    ("qwen3p8-max", "low", effort("low")),
    ("minimax-m3", "high", json!({})),
  ] {
    let id = format!("accounts/fireworks/models/{id}");
    assert_rows(&[("fireworks", id.as_str(), level_name)], |_| want.clone()).await;
  }
}

#[tokio::test]
async fn opencode_go_minimax_m3_sends_chat_completions_reasoning_effort() {
  assert_eq!(
    model("opencode-go", "minimax-m3").api.as_str(),
    "openai-completions"
  );
  assert_rows(
    &[("opencode-go", "minimax-m3", "high")],
    |_| json!({ "reasoning_effort": "high" }),
  )
  .await;
}

#[tokio::test]
async fn opencode_go_longcat_turns_reasoning_off_with_enabled_false() {
  let id = "longcat-2.5-preview-free";
  assert_rows(
    &[("opencode-go", id, "off")],
    |_| json!({ "reasoning": { "enabled": false } }),
  )
  .await;
  let rows: Vec<(&str, &str, &str)> = THINKING_LEVELS
    .iter()
    .chain(&["unset"])
    .map(|level_name| ("opencode-go", id, *level_name))
    .collect();
  assert_rows(&rows, |_| json!({})).await;
}

#[tokio::test]
async fn openrouter_models_without_reasoning_send_no_reasoning_control() {
  let ids = [
    "qwen/qwen3-14b",
    "qwen/qwen3-32b",
    "deepseek/deepseek-v3.2",
    "z-ai/glm-5-turbo",
    "z-ai/glm-5v-turbo",
  ];
  let reasoning: Vec<&str> = ids
    .into_iter()
    .filter(|id| model("openrouter", id).reasoning)
    .collect();
  assert!(reasoning.is_empty(), "reasoning models: {reasoning:?}");
  let rows: Vec<(&str, &str, &str)> = ids
    .iter()
    .flat_map(|id| {
      ["off", "high"]
        .into_iter()
        .map(move |level_name| ("openrouter", *id, level_name))
    })
    .collect();
  assert_rows(&rows, |_| json!({})).await;
}

fn cap_field(payload: &JsonValue) -> Option<&'static str> {
  ["max_tokens", "max_completion_tokens"]
    .into_iter()
    .find(|key| payload.get(*key).is_some())
}

#[tokio::test]
async fn output_cap_field_matches_the_reference() {
  let expected_field = |provider: &str, id: &str| match (provider, id) {
    ("fireworks", _) | ("opencode-go", "deepseek-v4-flash" | "deepseek-v4-pro") => "max_tokens",
    _ => "max_completion_tokens",
  };
  let mut wrong = Vec::new();
  for (provider, prefix) in [
    ("fireworks", ""),
    ("cloudflare-ai-gateway", "workers-ai/"),
    ("opencode", ""),
    ("opencode-go", ""),
  ] {
    for model in crate::providers::all::get_builtin_models(provider) {
      if model.api.as_str() != "openai-completions" || !model.id.starts_with(prefix) {
        continue;
      }
      let payload = payload(&model, level("high").filter(|_| model.reasoning), false).await;
      let sent = cap_field(&payload);
      let field = expected_field(provider, &model.id);
      if sent.is_some_and(|sent| sent != field) {
        wrong.push(format!(
          "{provider}/{}: {sent:?}, expected {field}",
          model.id
        ));
      }
    }
  }
  assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
