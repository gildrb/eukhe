//! `compat` validation for catalog entries (`isModelCompat` in the TS).
//!
//! Ported from `packages/ai/src/model-compat-schema.ts`: the top-level keys
//! of a `compat` object must match the schema the model's `api` selects
//! (unknown keys reject the entry), and every value must match its declared
//! type. Nested routing, price and threshold objects likewise accept only
//! their declared fields. Validation is structural and independent of the
//! permissive `eukhe_types` wire structs.

use serde_json::Value;

const COMPLETIONS_FLAGS: &[&str] = &[
    "zaiToolStream",
    "sendSessionAffinityHeaders",
    "supportsStore",
    "supportsDeveloperRole",
    "supportsReasoningEffort",
    "supportsUsageInStreaming",
    "requiresToolResultName",
    "requiresAssistantAfterToolResult",
    "requiresThinkingAsText",
    "requiresReasoningContentOnAssistantMessages",
    "supportsStrictMode",
    "supportsLongCacheRetention",
];

const OPENAI_RESPONSES_KEYS: &[&str] = &["sendSessionIdHeader", "supportsLongCacheRetention"];

const ANTHROPIC_MESSAGES_KEYS: &[&str] = &[
    "supportsEagerToolInputStreaming",
    "supportsLongCacheRetention",
];

const THINKING_FORMATS: &[&str] = &[
    "openai",
    "openrouter",
    "deepseek",
    "zai",
    "qwen",
    "qwen-chat-template",
];

/// Whether a catalog entry's `compat` object is valid for its `api`.
///
/// `None` (no compat) is always valid. APIs without a declared compat shape
/// reject every compat object: catalog data can only select among transports
/// the client knows, and unknown compat surfaces are exactly that.
///
#[must_use]
pub fn is_model_compat(api: &str, compat: Option<&serde_json::Map<String, Value>>) -> bool {
    let Some(compat) = compat else {
        return true;
    };
    let flags = match api {
        "openai-completions" => {
            return compat
                .iter()
                .all(|(key, value)| completions_field_valid(key, value))
        }
        "openai-responses" | "openai-codex-responses" | "azure-openai-responses" => {
            OPENAI_RESPONSES_KEYS
        }
        "anthropic-messages" => ANTHROPIC_MESSAGES_KEYS,
        _ => return false,
    };
    compat
        .iter()
        .all(|(key, value)| flags.contains(&key.as_str()) && value.is_boolean())
}

fn completions_field_valid(key: &str, value: &Value) -> bool {
    match key {
        "maxTokensField" => matches!(value.as_str(), Some("max_completion_tokens" | "max_tokens")),
        "thinkingFormat" => THINKING_FORMATS.contains(&value.as_str().unwrap_or_default()),
        "cacheControlFormat" => value.as_str() == Some("anthropic"),
        "openRouterRouting" => open_router_routing_valid(value),
        "vercelGatewayRouting" => object_fields(value, |key, value| {
            matches!(key, "only" | "order") && string_list_valid(value)
        }),
        _ => COMPLETIONS_FLAGS.contains(&key) && value.is_boolean(),
    }
}

fn object_fields(value: &Value, valid: impl Fn(&str, &Value) -> bool) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.iter().all(|(key, value)| valid(key, value)))
}

fn string_list_valid(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(Value::is_string))
}

fn open_router_routing_valid(value: &Value) -> bool {
    object_fields(value, |key, value| match key {
        "allow_fallbacks" | "require_parameters" | "zdr" | "enforce_distillable_text" => {
            value.is_boolean()
        }
        "data_collection" => matches!(value.as_str(), Some("deny" | "allow")),
        "order" | "only" | "ignore" | "quantizations" => string_list_valid(value),
        "sort" => sort_valid(value),
        "max_price" => max_price_valid(value),
        "preferred_min_throughput" | "preferred_max_latency" => threshold_valid(value),
        _ => false,
    })
}

fn sort_valid(value: &Value) -> bool {
    value.is_string()
        || object_fields(value, |key, value| match key {
            "by" => value.is_string(),
            "partition" => value.is_string() || value.is_null(),
            _ => false,
        })
}

fn max_price_valid(value: &Value) -> bool {
    object_fields(value, |key, value| {
        matches!(key, "prompt" | "completion" | "image" | "audio" | "request")
            && (value.is_number() || value.is_string())
    })
}

fn threshold_valid(value: &Value) -> bool {
    value.is_number()
        || object_fields(value, |key, value| {
            matches!(key, "p50" | "p75" | "p90" | "p99") && value.is_number()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn compat(value: Value) -> serde_json::Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => unreachable!(),
        }
    }

    #[test]
    fn absent_compat_is_always_valid() {
        assert!(is_model_compat("gemini", None));
        assert!(is_model_compat("openai-completions", None));
    }

    #[test]
    fn completions_compat_accepts_declared_keys_only() {
        assert!(is_model_compat(
            "openai-completions",
            Some(&compat(
                json!({"supportsStore": true, "thinkingFormat": "zai"})
            ))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(json!({"supportsStore": true, "nope": 1})))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(json!({"supportsStore": "yes"})))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(json!({"thinkingFormat": "ultra"})))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(json!({"cacheControlFormat": "openai"})))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(json!({"maxTokensField": "maxOutputTokens"})))
        ));
        assert!(is_model_compat(
            "openai-completions",
            Some(&compat(json!({"maxTokensField": "max_completion_tokens"})))
        ));
    }

    #[test]
    fn responses_compat_shape() {
        assert!(is_model_compat(
            "openai-responses",
            Some(&compat(json!({"sendSessionIdHeader": true})))
        ));
        assert!(is_model_compat(
            "azure-openai-responses",
            Some(&compat(json!({"supportsLongCacheRetention": false})))
        ));
        assert!(!is_model_compat(
            "openai-responses",
            Some(&compat(json!({"supportsStore": true})))
        ));
        assert!(!is_model_compat(
            "openai-responses",
            Some(&compat(json!({"sendSessionIdHeader": "no"})))
        ));
    }

    #[test]
    fn anthropic_compat_shape() {
        assert!(is_model_compat(
            "anthropic-messages",
            Some(&compat(json!({"supportsEagerToolInputStreaming": true})))
        ));
        assert!(!is_model_compat(
            "anthropic-messages",
            Some(&compat(json!({"sendSessionIdHeader": true})))
        ));
    }

    #[test]
    fn unknown_api_rejects_compat_objects() {
        assert!(!is_model_compat(
            "gemini",
            Some(&compat(json!({"supportsLongCacheRetention": true})))
        ));
    }

    #[test]
    fn nested_routing_types_are_checked() {
        assert!(is_model_compat(
            "openai-completions",
            Some(&compat(
                json!({"openRouterRouting": {"allow_fallbacks": true, "order": ["a"]}})
            ))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(
                json!({"openRouterRouting": {"allow_fallbacks": "yes"}})
            ))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(
                json!({"openRouterRouting": {"data_collection": "maybe"}})
            ))
        ));
        assert!(is_model_compat(
            "openai-completions",
            Some(&compat(
                json!({"openRouterRouting": {"data_collection": "deny"}})
            ))
        ));
        assert!(is_model_compat(
            "openai-completions",
            Some(&compat(json!({"openRouterRouting": {
                "sort": {"by": "throughput", "partition": null},
                "max_price": {"prompt": "auto", "completion": 1.5},
                "preferred_min_throughput": {"p50": 100},
                "preferred_max_latency": 30,
            }})))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(
                json!({"openRouterRouting": {"max_price": {"prompt": {"deep": 1}}}})
            ))
        ));
        assert!(is_model_compat(
            "openai-completions",
            Some(&compat(
                json!({"vercelGatewayRouting": {"only": ["prov-a"], "order": []}})
            ))
        ));
        assert!(!is_model_compat(
            "openai-completions",
            Some(&compat(json!({"vercelGatewayRouting": {"only": "prov-a"}})))
        ));
    }
}
