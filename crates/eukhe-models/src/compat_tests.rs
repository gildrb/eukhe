use super::*;
use serde_json::json;

fn compat(value: Value) -> serde_json::Map<String, Value> {
  if let Value::Object(map) = value {
    map
  } else {
    unreachable!()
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
