//! Port of `test/anthropic-empty-thinking-signature-compat.test.ts`.

mod anthropic_support;

use anthropic_support::{capturing_on_payload, model, take_payload};
use eukhe_ai::api::anthropic_messages::stream_simple;
use eukhe_ai::providers::all::{get_builtin_model, get_builtin_models};
use eukhe_ai::types::SimpleStreamOptions;
use eukhe_ai::utils::transcript::normalize_context;
use eukhe_types::pi_ai::{Context, JsonValue, Model};
use serde_json::json;

fn make_model(allow_empty_signature: Option<bool>) -> Model {
    let mut overrides = json!({
        "id": "mimo-v2.5-pro",
        "name": "MiMo-V2.5-Pro",
        "provider": "xiaomi-token-plan-ams",
        "baseUrl": "http://127.0.0.1:9/anthropic",
        "reasoning": true,
        "contextWindow": 1_048_576,
        "maxTokens": 1024,
    });
    if let Some(allow_empty_signature) = allow_empty_signature {
        overrides["compat"] = json!({ "allowEmptySignature": allow_empty_signature });
    }
    model(&overrides)
}

fn make_context_value(
    thinking_signature: &str,
    thinking: &str,
    provider: &str,
    model: &str,
) -> JsonValue {
    json!({
        "messages": [
            { "role": "user", "content": "first", "timestamp": 1 },
            {
                "role": "assistant",
                "content": [{ "type": "thinking", "thinking": thinking, "thinkingSignature": thinking_signature }],
                "provider": provider,
                "api": "anthropic-messages",
                "model": model,
                "timestamp": 1,
                "usage": {
                    "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                    "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
                },
                "stopReason": "stop",
            },
            { "role": "user", "content": "second", "timestamp": 1 },
        ],
    })
}

fn make_context(thinking_signature: &str) -> JsonValue {
    make_context_value(
        thinking_signature,
        "internal reasoning",
        "xiaomi-token-plan-ams",
        "mimo-v2.5-pro",
    )
}

async fn capture_payload(model: &Model, context: &JsonValue) -> JsonValue {
    let (on_payload, captured) = capturing_on_payload();
    let mut options = SimpleStreamOptions::default();
    options.stream.request.api_key = Some("fake-key".into());
    options.stream.request.on_payload = Some(on_payload);
    let context: Context = serde_json::from_value(context.clone()).expect("context");
    let _ = stream_simple(model, &normalize_context(context), &options)
        .result()
        .await;
    take_payload(&captured)
}

fn assistant_content(payload: &JsonValue) -> JsonValue {
    payload["messages"]
        .as_array()
        .and_then(|messages| {
            messages
                .iter()
                .find(|message| message["role"] == "assistant")
        })
        .map(|message| message["content"].clone())
        .expect("assistant message")
}

fn compat_value(model: &Model, key: &str) -> JsonValue {
    serde_json::to_value(model).expect("model json")["compat"][key].clone()
}

#[tokio::test]
async fn converts_empty_signature_thinking_to_text_by_default() {
    let payload = capture_payload(&make_model(None), &make_context("")).await;
    assert_eq!(
        assistant_content(&payload),
        json!([{ "type": "text", "text": "internal reasoning" }])
    );
}

#[tokio::test]
async fn preserves_empty_thinking_text_when_the_signature_is_present() {
    let payload = capture_payload(
        &make_model(None),
        &make_context_value(
            "signed-thinking",
            "",
            "xiaomi-token-plan-ams",
            "mimo-v2.5-pro",
        ),
    )
    .await;
    assert_eq!(
        assistant_content(&payload),
        json!([{ "type": "thinking", "thinking": "", "signature": "signed-thinking" }])
    );
}

#[tokio::test]
async fn preserves_empty_signature_thinking_when_allow_empty_signature_is_enabled() {
    let payload = capture_payload(&make_model(Some(true)), &make_context(" ")).await;
    assert_eq!(
        assistant_content(&payload),
        json!([{ "type": "thinking", "thinking": "internal reasoning", "signature": "" }])
    );
}

// Regression for #9676: Vercel AI Gateway emits unsigned thinking for translated models.
#[test]
fn allows_empty_thinking_signatures_for_every_vercel_ai_gateway_model() {
    let models = get_builtin_models("vercel-ai-gateway");
    assert_ne!(models, [] as [eukhe_ai::types::Model; 0]);
    assert!(models
        .iter()
        .all(|model| compat_value(model, "allowEmptySignature") == json!(true)));
}

#[tokio::test]
async fn allows_empty_signatures_for_kimi_coding() {
    for model_id in ["k3"] {
        let model = get_builtin_model("kimi-coding", model_id).expect("kimi-coding model");
        assert_eq!(
            compat_value(&model, "allowEmptySignature"),
            json!(true),
            "{model_id}"
        );

        let payload = capture_payload(
            &model,
            &make_context_value(" ", "internal reasoning", "kimi-coding", model_id),
        )
        .await;
        assert_eq!(
            assistant_content(&payload),
            json!([{ "type": "thinking", "thinking": "internal reasoning", "signature": "" }]),
            "{model_id}"
        );
    }
}
