use eukhe_types::pi_ai::ModelThinkingLevel;

use super::*;

fn provider(document: &str) -> ProviderConfig {
  let load = ModelsConfig::parse(document, &|_| false);
  assert_eq!(rendered(&load.diagnostics), Vec::<String>::new());
  load.config.providers.into_values().next().unwrap()
}

fn rendered(diagnostics: &[ModelsJsonError]) -> Vec<String> {
  diagnostics.iter().map(ToString::to_string).collect()
}

/// The provider ids a load keeps, and its diagnostics.
fn kept(load: ModelsJsonLoad) -> (Vec<String>, Vec<String>) {
  (
    load.config.providers.into_keys().collect(),
    rendered(&load.diagnostics),
  )
}

#[test]
fn strips_comments_and_trailing_commas() {
  let input = r#"{
            // a comment
            "providers": {
                "ollama": { "baseUrl": "http://localhost", "apiKey": "x // kept", }, // trailing
            },
        }"#;
  let parsed: Value = serde_json::from_str(&strip_json_comments(input)).unwrap();
  assert_eq!(parsed["providers"]["ollama"]["apiKey"], "x // kept");
}

#[test]
fn validates_custom_provider_requirements() {
  let document =
    r#"{ "providers": { "custom": { "baseUrl": "http://x", "models": [ { "id": "m" } ] } } }"#;
  // Custom provider without apiKey fails.
  assert_eq!(
    kept(ModelsConfig::parse(document, &|_| false)),
    (
      Vec::new(),
      vec![
        "models.json providers.custom: \"apiKey\" is required when defining custom models."
          .to_owned()
      ]
    )
  );
  // Built-in providers are exempt.
  assert_eq!(
    kept(ModelsConfig::parse(document, &|p| p == "custom")),
    (vec!["custom".to_owned()], Vec::new())
  );
}

/// Regression (audit M1): one bad provider entry dropped every custom
/// model. Now a bad entry drops only its provider, and a diagnostic
/// names it; the good provider stays.
#[test]
fn a_bad_provider_entry_drops_only_that_provider() {
  let load = ModelsConfig::parse(
    r#"{ "providers": {
                "bad": { "baseUrl": "http://x", "models": [ { "id": "m" } ] },
                "good": { "baseUrl": "http://y", "apiKey": "k", "api": "openai-completions",
                          "models": [ { "id": "g" } ] },
                "typed": { "models": "not a list" },
            } }"#,
    &|_| false,
  );
  assert_eq!(
    kept(load),
    (
      vec!["good".to_owned()],
      vec![
        "models.json providers.bad: \"apiKey\" is required when defining custom models.".to_owned(),
        "models.json providers.typed: invalid type: string \"not a list\", expected a sequence"
          .to_owned(),
      ]
    )
  );
}

/// A file that does not parse is one diagnostic and no providers.
#[test]
fn a_file_that_does_not_parse_is_one_diagnostic() {
  assert_eq!(
    kept(ModelsConfig::parse("{ not json", &|_| false)),
    (
      Vec::new(),
      vec!["models.json is not valid JSON: key must be a string at line 1 column 3".to_owned()]
    )
  );
}

/// A definition whose id names no catalog model takes the default
/// limits (a 128000 window, 16384 output tokens) and stays
/// catalog-like: only a configured value is explicit.
#[test]
fn parses_custom_models_with_defaults() {
  let config = provider(
    r#"{ "providers": { "ollama": {
                "baseUrl": "http://localhost:11434",
                "apiKey": "none",
                "api": "openai-completions",
                "models": [ { "id": "house-chat", "name": "House Chat" }, { "id": "bare" } ]
            } } }"#,
  );
  let models = config.custom_models("ollama", None).unwrap();
  assert_eq!(models[0].id.as_ref(), "house-chat");
  assert_eq!(models[0].base_url, "http://localhost:11434");
  assert_eq!(
    (models[1].context_window, models[1].max_tokens),
    (128_000, 16_384)
  );
  assert!(!config.configures_max_tokens("bare"));
}

/// Regression (user report: a local `qwen3.8-27b` without `maxTokens`
/// sent no output cap, the server cut every reply at its own default
/// of 4096): a definition whose id names a built-in catalog model
/// takes the limits it leaves out from that model; a configured limit
/// wins.
#[test]
fn a_custom_model_takes_the_limits_it_leaves_out_from_the_catalog_model_of_its_id() {
  let catalog = crate::providers::models::ModelRegistry::built_in_catalog_models()
    .iter()
    .find(|model| !model.id.starts_with('@'))
    .unwrap();
  let reference = crate::providers::models::reference::limits(&catalog.id).unwrap();
  let config = provider(&format!(
    r#"{{ "providers": {{ "local": {{
                "baseUrl": "http://vllm.example.test:8000/v1", "apiKey": "none",
                "api": "openai-completions",
                "models": [ {{ "id": "{id}" }}, {{ "id": "[Local] {id}", "maxTokens": 777 }} ]
            }} }} }}"#,
    id = catalog.id
  ));
  let limits: Vec<(u64, u64)> = config
    .custom_models("local", None)
    .unwrap()
    .iter()
    .map(|model| (model.context_window, model.max_tokens))
    .collect();
  assert_eq!(
    limits,
    [
      (reference.context_window, reference.max_tokens),
      (reference.context_window, 777)
    ]
  );
}

/// TS `thinkingLevelMap: modelDef.thinkingLevelMap`: a model
/// definition's map is the model's, so a locally-defined route that
/// declares addressable thinking levels keeps them.
#[test]
fn parses_a_custom_model_definition_thinking_level_map() {
  let config = provider(
    r#"{ "providers": { "battery": {
                "baseUrl": "http://127.0.0.1:9", "apiKey": "sk-local",
                "api": "openai-completions",
                "models": [ { "id": "chat-plus", "reasoning": false,
                              "thinkingLevelMap": { "off": null, "xhigh": "xhigh" } } ]
            } } }"#,
  );
  let models = config.custom_models("battery", None).unwrap();
  let map = models[0].thinking_level_map.as_ref().unwrap();
  assert_eq!(map.get(&ModelThinkingLevel::Off), Some(&None));
  assert_eq!(
    map.get(&ModelThinkingLevel::Xhigh),
    Some(&Some("xhigh".to_owned()))
  );
}

/// An unknown thinking level fails the model (both views reject it)
/// instead of silently dropping the whole map.
#[test]
fn an_unknown_thinking_level_fails_the_model() {
  let config = provider(
    r#"{ "providers": { "battery": {
                "baseUrl": "http://127.0.0.1:9", "apiKey": "k", "api": "openai-completions",
                "models": [ { "id": "m", "thinkingLevelMap": { "ultra": "u" } } ]
            } } }"#,
  );
  let error = config
    .custom_models("battery", None)
    .unwrap_err()
    .to_string();
  assert!(error.starts_with("Provider battery, model m: "), "{error}");
}

/// `requestDedup` takes exactly `"lasting"` and alone configures a
/// provider; a window or any other value drops the entry (a window
/// never lets a cut request go out again).
#[test]
fn request_dedup_is_lasting_or_nothing() {
  let config = provider(r#"{ "providers": { "anthropic": { "requestDedup": "lasting" } } }"#);
  assert_eq!(config.request_dedup, Some(RequestDedupConfig::Lasting));
  assert_eq!(
    provider(r#"{ "providers": { "p": { "baseUrl": "http://x" } } }"#).request_dedup,
    None
  );
  for bad in [r#"{ "windowSeconds": 60 }"#, r#""expiring""#, "true"] {
    let load = ModelsConfig::parse(
      &format!(
        r#"{{ "providers": {{ "p": {{ "baseUrl": "http://x", "requestDedup": {bad} }} }} }}"#
      ),
      &|_| false,
    );
    assert!(load.config.providers.is_empty(), "{bad}");
    assert_eq!(load.diagnostics.len(), 1, "{bad}");
  }
}

/// TS `755-configured-max-tokens.test.ts`: a models.json `maxTokens`
/// (a definition's or an override's) is configuration.
#[test]
fn a_configured_max_tokens_is_explicit() {
  let config = provider(
    r#"{ "providers": { "glm-h200": {
                "baseUrl": "http://vllm.example.test:8000/v1", "api": "openai-completions",
                "apiKey": "TEST_KEY",
                "models": [ { "id": "glm-5.2", "contextWindow": 393216, "maxTokens": 131072 } ],
                "modelOverrides": { "built-in": { "maxTokens": 200000 }, "renamed": { "name": "R" } }
            } } }"#,
  );
  assert_eq!(
    config.custom_models("glm-h200", None).unwrap()[0].max_tokens,
    131_072
  );
  assert!(config.configures_max_tokens("glm-5.2"));
  assert!(config.configures_max_tokens("built-in"));
  assert!(!config.configures_max_tokens("renamed"));
}

#[test]
fn model_overrides_merge_into_the_built_in_model() {
  let config = provider(
    r#"{ "providers": { "p": { "modelOverrides": { "m": {
                "name": "Renamed", "contextWindow": 2000, "cost": { "output": 9 },
                "thinkingLevelMap": { "xhigh": "xhigh" }, "headers": { "X-Over": "1" }
            } } } } }"#,
  );
  let base = json!({
      "id": "m", "name": "M", "api": "openai-completions", "provider": "p",
      "baseUrl": "http://x", "reasoning": false, "input": ["text"],
      "cost": { "input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 1000, "maxTokens": 100,
      "compat": { "supportsStore": false }
  });
  let merged = config.rewrite_built_in(&base).unwrap();
  assert_eq!(merged.name.as_ref(), "Renamed");
  assert_eq!(merged.context_window, 2000);
  assert_eq!((merged.cost.input, merged.cost.output), (1.0, 9.0));
  // A map merges in even when the built-in model has none.
  assert_eq!(
    merged
      .thinking_level_map
      .unwrap()
      .get(&ModelThinkingLevel::Xhigh),
    Some(&Some("xhigh".to_owned()))
  );
  // An override without compat keeps the model's compat.
  assert_eq!(
    serde_json::to_value(merged.compat).unwrap(),
    json!({ "supportsStore": false })
  );
  assert_eq!(merged.headers.unwrap()["X-Over"], "1");
}

#[test]
fn compat_routing_sub_objects_merge() {
  let mut object = Map::new();
  object.insert(
    "compat".to_owned(),
    json!({ "openRouterRouting": { "only": ["a"] }, "kept": 1 }),
  );
  merge_compat(
    &mut object,
    Some(&json!({ "openRouterRouting": { "order": ["b"] }, "added": 2 })),
  );
  assert_eq!(
    object["compat"],
    json!({
        "openRouterRouting": { "only": ["a"], "order": ["b"] },
        "kept": 1, "added": 2
    })
  );
}

#[test]
fn request_auth_from_the_provider_config() {
  let headers_only = provider(r#"{ "providers": { "p": { "headers": { "X-K": "v" } } } }"#);
  assert!(headers_only.has_request_auth());
  let bearer =
    provider(r#"{ "providers": { "p": { "headers": { "X-K": "v" }, "authHeader": true } } }"#);
  // `authHeader` needs a key: headers alone do not authenticate.
  assert!(!bearer.has_request_auth());
  assert_eq!(
    bearer.bearer_header("p", None).unwrap_err().to_string(),
    "No API key found for \"p\""
  );
  assert_eq!(
    bearer.bearer_header("p", Some("k")).unwrap(),
    Some(("Authorization".to_owned(), "Bearer k".to_owned()))
  );
  assert_eq!(headers_only.bearer_header("p", None).unwrap(), None);
}
