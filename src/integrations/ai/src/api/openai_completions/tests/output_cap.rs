use std::sync::PoisonError;

use serde_json::json;

use super::support::{collect, model, payload_recorder, sse_fetch, stop_chunks, user_context};
use super::tool_choice::{run_simple, simple_options};
use crate::api::openai_completions::stream_simple;
use crate::types::{
  AssistantMessage, JsonValue, Message, Model, ProviderRequestOptions, SimpleStreamOptions,
  StopReason, StreamOptions, ThinkingLevel, TranscriptContext,
};
use crate::utils::context_tokens::{
  calculate_context_tokens, context_tokens, model_tokenizer, output_cap_prompt_tokens,
};

fn prompt_tokens(model: &Model, context: &TranscriptContext) -> u64 {
  output_cap_prompt_tokens(&model_tokenizer(model), context.messages())
}

// Test helpers take literal JSON by value, mirroring the TS call shape.
#[allow(clippy::needless_pass_by_value)]
fn custom_model(
  base_url: &str,
  context_window: u64,
  max_tokens: u64,
  overrides: JsonValue,
) -> Model {
  let mut base = json!({
      "id": "qwen3.8-27b",
      "name": "Qwen 3.8 27B",
      "api": "openai-completions",
      "provider": "elpis",
      "baseUrl": base_url,
      "reasoning": true,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": context_window,
      "maxTokens": max_tokens,
  });
  if let (Some(base), Some(overrides)) = (base.as_object_mut(), overrides.as_object()) {
    base.extend(overrides.clone());
  }
  model(base)
}

const REMOTE: &str = "https://server.example.ts.net/v1";
const LOCAL: &str = "http://localhost:8000/v1";

async fn capture(model: &Model, context: &TranscriptContext, max_tokens: Option<u64>) -> JsonValue {
  let (fetch, _) = sse_fetch(stop_chunks());
  let (on_payload, seen) = payload_recorder();
  collect(stream_simple(
    model,
    context,
    SimpleStreamOptions {
      stream: StreamOptions {
        max_tokens,
        request: ProviderRequestOptions {
          api_key: Some("test".to_owned()),
          fetch: Some(fetch),
          on_payload: Some(on_payload),
          ..ProviderRequestOptions::default()
        },
        ..StreamOptions::default()
      },
      reasoning: Some(ThinkingLevel::High),
      ..SimpleStreamOptions::default()
    },
  ))
  .await;
  let payloads = seen.lock().unwrap_or_else(PoisonError::into_inner);
  payloads.last().cloned().expect("payload captured")
}

fn caps(params: &JsonValue) -> (Option<u64>, Option<u64>) {
  let field = |name: &str| params.get(name).and_then(JsonValue::as_u64);
  (field("max_tokens"), field("max_completion_tokens"))
}

#[tokio::test]
async fn a_custom_model_sends_its_max_as_the_output_cap() {
  let context = user_context("Hi");
  let window_as_max = custom_model(REMOTE, 262_144, 262_144, json!({}));
  let configured = custom_model(REMOTE, 262_144, 32_768, json!({}));
  let max_tokens_field = custom_model(
    REMOTE,
    262_144,
    32_768,
    json!({ "compat": { "maxTokensField": "max_tokens" } }),
  );
  assert_eq!(
    [
      caps(&capture(&window_as_max, &context, None).await),
      caps(&capture(&configured, &context, None).await),
      caps(&capture(&max_tokens_field, &context, None).await),
    ],
    [
      (None, Some(64_000)),
      (None, Some(32_768)),
      (Some(32_768), None)
    ]
  );
}

#[tokio::test]
async fn only_a_local_backend_takes_a_cap_above_64000() {
  let context = user_context("Hi");
  let mut sent = Vec::new();
  for (base_url, overrides) in [
    (LOCAL, json!({})),
    ("http://192.168.1.20:8000/v1", json!({})),
    (REMOTE, json!({})),
    (
      REMOTE,
      json!({ "compat": { "clampOutputToModelMax": true } }),
    ),
    (
      LOCAL,
      json!({ "compat": { "clampOutputToModelMax": false } }),
    ),
  ] {
    let model = custom_model(base_url, 262_144, 81_920, overrides);
    sent.push(caps(&capture(&model, &context, None).await));
  }
  assert_eq!(
    sent,
    [
      (None, Some(81_920)),
      (None, Some(81_920)),
      (None, Some(64_000)),
      (None, Some(81_920)),
      (None, Some(64_000)),
    ]
  );
}

#[tokio::test]
async fn a_cap_the_window_cannot_hold_shrinks_to_the_room() {
  let short = user_context("Hi");
  let long = user_context(&"word ".repeat(2_000));
  let sizer = custom_model(LOCAL, 0, 4000, json!({}));
  let (short_prompt, long_prompt) = (prompt_tokens(&sizer, &short), prompt_tokens(&sizer, &long));
  assert_eq!(
    [
      caps(
        &capture(
          &custom_model(LOCAL, 262_144, 262_144, json!({})),
          &short,
          None
        )
        .await
      ),
      caps(
        &capture(
          &custom_model(LOCAL, long_prompt + 64 + 3000, 4000, json!({})),
          &long,
          None
        )
        .await
      ),
      caps(
        &capture(
          &custom_model(LOCAL, long_prompt + 64 + 500, 4000, json!({})),
          &long,
          None
        )
        .await
      ),
    ],
    [
      (None, Some(262_144 - short_prompt - 64)),
      (None, Some(3000)),
      (None, Some(1024)),
    ],
    "prompts {short_prompt} {long_prompt}"
  );
}

#[tokio::test]
async fn openrouter_sends_no_default_cap() {
  let context = user_context("Hi");
  let openrouter = |id: &str| {
    custom_model(
      "https://openrouter.ai/api/v1",
      262_144,
      32_768,
      json!({ "id": id, "provider": "openrouter" }),
    )
  };
  assert_eq!(
    [
      caps(&capture(&openrouter("qwen/qwen3.8-27b"), &context, None).await),
      caps(&capture(&openrouter("qwen/qwen3.8-27b"), &context, Some(2000)).await),
      caps(&capture(&openrouter("moonshotai/kimi-k2.6"), &context, None).await),
    ],
    [(None, None), (None, Some(2000)), (None, Some(32_768))]
  );
}

#[tokio::test]
async fn a_host_rule_lifts_the_64000_ceiling() {
  let context = user_context("Hi");
  let hosted = |provider: &str, base_url: &str, id: &str, max_tokens: u64| {
    custom_model(
      base_url,
      1_000_000,
      max_tokens,
      json!({ "id": id, "provider": provider }),
    )
  };
  let zai = hosted(
    "zai",
    "https://api.z.ai/api/coding/paas/v4",
    "glm-5.3",
    131_072,
  );
  let flash = hosted(
    "deepseek",
    "https://api.deepseek.com",
    "deepseek-flash",
    384_000,
  );
  let pro = hosted(
    "deepseek",
    "https://api.deepseek.com",
    "deepseek-v4-pro",
    384_000,
  );
  assert_eq!(
    [
      caps(&capture(&zai, &context, None).await),
      caps(&capture(&flash, &context, None).await),
      caps(&capture(&pro, &context, None).await),
    ],
    [
      (Some(131_072), None),
      (Some(384_000), None),
      (Some(64_000), None)
    ]
  );
}

async fn reply(model: &Model, usage: JsonValue) -> AssistantMessage {
  let chunks = vec![
    json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}),
    json!({"choices": [], "usage": usage}),
  ];
  let (_, _, message) = run_simple(model, &user_context("hi"), simple_options(), chunks).await;
  assert_eq!(message.stop_reason, StopReason::Stop);
  message
}

#[tokio::test]
async fn usage_anchor_preserves_the_reported_total_without_inventing_cost() {
  let model = custom_model(
    LOCAL,
    8192,
    4096,
    json!({"cost": {"input": 1_000_000, "output": 1_000_000, "cacheRead": 0, "cacheWrite": 0}}),
  );
  let tokenizer = model_tokenizer(&model);
  for total in [105, 7, u64::MAX - 1] {
    let response = reply(
      &model,
      json!({"prompt_tokens": 60, "cached_tokens": 40, "completion_tokens": 5, "total_tokens": total}),
    )
    .await;
    assert_eq!(response.usage.total_tokens, total);
    assert_eq!(response.usage.input, 20);
    assert_eq!(response.usage.cost.total.to_bits(), 25_f64.to_bits());
    assert_eq!(
      output_cap_prompt_tokens(&tokenizer, &[Message::Assistant(response)]),
      total
    );
  }
}

#[tokio::test]
async fn usage_anchor_requires_more_than_output_alone() {
  let model = custom_model(LOCAL, 8192, 4096, json!({}));
  let response = reply(&model, json!({"completion_tokens": 5})).await;
  assert_eq!(response.usage.output, 5);
  assert_eq!(calculate_context_tokens(&response.usage), 0);
  let tokenizer = model_tokenizer(&model);
  let mut messages = user_context(&"word ".repeat(200)).messages().to_vec();
  messages.push(Message::Assistant(response));
  assert_eq!(context_tokens(&tokenizer, &messages).last_usage_index, None);
  assert!(output_cap_prompt_tokens(&tokenizer, &messages) >= 200);
}

#[tokio::test]
async fn usage_anchor_requires_prompt_evidence_even_when_cache_is_billed() {
  let model = custom_model(
    LOCAL,
    8192,
    4096,
    json!({"cost": {"input": 0, "output": 0, "cacheRead": 1_000_000, "cacheWrite": 2_000_000}}),
  );
  let tokenizer = model_tokenizer(&model);
  let response = reply(
    &model,
    json!({"prompt_tokens_details": {"cached_tokens": 1}}),
  )
  .await;
  assert_eq!(response.usage.cache_read, 1);
  assert_eq!(response.usage.cost.total.to_bits(), 1_f64.to_bits());
  assert_eq!(response.usage.total_tokens, 0);
  let mut messages = user_context(&"word ".repeat(200)).messages().to_vec();
  messages.push(Message::Assistant(response));
  assert_eq!(context_tokens(&tokenizer, &messages).last_usage_index, None);
  assert!(output_cap_prompt_tokens(&tokenizer, &messages) >= 200);

  let chunks = vec![
    json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}),
    json!({"usage": {"prompt_tokens_details": {"cached_tokens": 60, "cache_write_tokens": 40}}}),
    json!({"usage": {"prompt_tokens": 100, "completion_tokens": 5}}),
  ];
  let (_, _, response) = run_simple(&model, &user_context("hi"), simple_options(), chunks).await;
  assert_eq!(response.usage.input, 0);
  assert_eq!(response.usage.cost.total.to_bits(), 140_f64.to_bits());
  assert_eq!(calculate_context_tokens(&response.usage), 105);
}

#[tokio::test]
async fn usage_anchor_merges_partial_snapshots_without_adding_duplicates() {
  let model = custom_model(LOCAL, 8192, 4096, json!({}));
  let chunks = vec![
    json!({"choices": [{"delta": {"content": "ok"}, "usage": {
      "prompt_tokens_details": {"cached_tokens": 50}, "total_tokens": 90
    }}]}),
    json!({"choices": [{"delta": {}, "finish_reason": "stop", "usage": {
      "completion_tokens": 4, "completion_tokens_details": {"reasoning_tokens": 3}
    }}], "usage": {"prompt_tokens": 100, "completion_tokens": 5, "total_tokens": 7}}),
    json!({"usage": {"prompt_tokens": 100, "prompt_tokens_details": {"cache_write_tokens": 30}}}),
    json!({"usage": {"prompt_tokens": -1, "completion_tokens": 2.5, "cached_tokens": "4", "total_tokens": 0}}),
    json!({"usage": {"total_tokens": 8.5}}),
  ];
  let (_, _, response) = run_simple(&model, &user_context("hi"), simple_options(), chunks).await;
  let usage = response.usage;
  assert_eq!(
    (usage.input, usage.cache_read, usage.cache_write),
    (20, 50, 30)
  );
  assert_eq!(
    (usage.output, usage.reasoning, usage.total_tokens),
    (5, Some(3), 7)
  );
}

#[tokio::test]
async fn usage_anchor_fallback_is_exact_and_saturating() {
  let model = custom_model(LOCAL, 8192, 4096, json!({}));
  for (output, total) in [(5, u64::MAX - 1), (10, u64::MAX)] {
    let response = reply(
      &model,
      json!({
        "prompt_tokens": u64::MAX - 6, "completion_tokens": output,
        "prompt_tokens_details": {"cached_tokens": -1}, "prompt_cache_hit_tokens": 4,
        "total_tokens": 1e30
      }),
    )
    .await;
    assert_eq!(response.usage.input, u64::MAX - 10);
    assert_eq!(response.usage.cache_read, 4);
    assert_eq!(response.usage.total_tokens, total);
  }
}

#[tokio::test]
async fn usage_anchor_does_not_cross_a_model_switch_even_when_switching_back() {
  let model = custom_model(LOCAL, 8192, 4096, json!({}));
  let first = reply(&model, json!({"prompt_tokens": 500})).await;
  let tokenizer = model_tokenizer(&model);
  let other = custom_model(LOCAL, 8192, 4096, json!({"id": "other"}));
  let second = reply(&other, json!({})).await;
  let third = reply(&model, json!({})).await;
  let messages = [first, second, third].map(Message::Assistant);
  assert_eq!(context_tokens(&tokenizer, &messages[..1]).usage_tokens, 500);
  assert_eq!(context_tokens(&tokenizer, &messages).last_usage_index, None);
}

#[tokio::test]
async fn usage_anchor_recounts_before_dispatch_to_a_different_reader() {
  let model = custom_model(LOCAL, 8192, 8192, json!({}));
  let mut response = reply(&model, json!({"total_tokens": 9})).await;
  let transcript = |reply: &AssistantMessage| {
    super::support::context(json!({"messages": [
      {"role": "user", "content": "word ".repeat(2000), "timestamp": 1},
      reply,
      {"role": "user", "content": "next", "timestamp": reply.timestamp + 1}
    ]}))
  };
  let anchored = transcript(&response);
  response.usage.total_tokens = 0;
  let unmeasured = transcript(&response);
  assert!(prompt_tokens(&model, &anchored) < prompt_tokens(&model, &unmeasured));
  for overrides in [
    json!({"id":"other"}),
    json!({"provider":"other"}),
    json!({"api":"openai-responses"}),
  ] {
    let active = custom_model(LOCAL, 8192, 8192, overrides);
    let recounted = prompt_tokens(&active, &unmeasured);
    assert_eq!(prompt_tokens(&active, &anchored), recounted);
    if active.api == model.api {
      assert_eq!(
        caps(&capture(&active, &anchored, None).await),
        (None, Some(8192 - recounted - 64))
      );
    }
  }
}
