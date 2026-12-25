use serde_json::Value;

type FieldCheck = (&'static str, fn(&Value) -> bool);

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
  const FLAG_APIS: [(&str, &[&str]); 4] = [
    ("openai-responses", OPENAI_RESPONSES_KEYS),
    ("openai-codex-responses", OPENAI_RESPONSES_KEYS),
    ("azure-openai-responses", OPENAI_RESPONSES_KEYS),
    ("anthropic-messages", ANTHROPIC_MESSAGES_KEYS),
  ];
  let Some(compat) = compat else {
    return true;
  };
  if api == "openai-completions" {
    return compat
      .iter()
      .all(|(key, value)| completions_field_valid(key, value));
  }
  let Some((_, flags)) = FLAG_APIS.iter().find(|(name, _)| *name == api) else {
    return false;
  };
  compat
    .iter()
    .all(|(key, value)| flags.contains(&key.as_str()) && value.is_boolean())
}

fn max_tokens_field_valid(value: &Value) -> bool {
  matches!(value.as_str(), Some("max_completion_tokens" | "max_tokens"))
}

fn thinking_format_valid(value: &Value) -> bool {
  THINKING_FORMATS.contains(&value.as_str().unwrap_or_default())
}

fn cache_control_format_valid(value: &Value) -> bool {
  value.as_str() == Some("anthropic")
}

fn vercel_gateway_routing_valid(value: &Value) -> bool {
  object_fields(value, |key, value| {
    matches!(key, "only" | "order") && string_list_valid(value)
  })
}

fn completions_field_valid(key: &str, value: &Value) -> bool {
  const FIELD_CHECKS: [FieldCheck; 5] = [
    ("maxTokensField", max_tokens_field_valid),
    ("thinkingFormat", thinking_format_valid),
    ("cacheControlFormat", cache_control_format_valid),
    ("openRouterRouting", open_router_routing_valid),
    ("vercelGatewayRouting", vercel_gateway_routing_valid),
  ];
  if let Some((_, check)) = FIELD_CHECKS.iter().find(|(name, _)| *name == key) {
    return check(value);
  }
  COMPLETIONS_FLAGS.contains(&key) && value.is_boolean()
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
#[path = "compat_tests.rs"]
mod tests;
