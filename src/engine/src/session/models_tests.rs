use eukhe_ai::auth::{ApiKeyResolveInput, ModelAuth};
use eukhe_ai::models::chat_models;
use eukhe_ai::providers::all::get_builtin_models;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_types::pi_ai::{Modality, ProviderHeaders};
use futures::future::BoxFuture;
use serde_json::json;

use super::*;
use crate::providers::models::ModelRegistry;
use crate::resources::settings::types::Settings;

/// The two views of one models.json — the registry (`ModelRegistry`,
/// the picker and model lists) and this collection (the sessions) —
/// come from one parse and one composition: on the same document they
/// list the same models with the same fields, including the cases the
/// two parsers used to disagree on (an override's `thinkingLevelMap` on
/// a model without one, an override without `compat` on a model with
/// one, a custom model's `headers`).
#[tokio::test]
async fn the_registry_and_the_collection_agree_on_models_json() {
  let dir = tempfile::tempdir().unwrap();
  let (compat_provider, compat_model) = builtin_providers()
    .into_iter()
    .find_map(|provider| {
      let models = (provider.get_models)().ok()?;
      let model = chat_models(&models)
        .find(|model| model.compat.is_some())?
        .clone();
      Some((provider.id, model))
    })
    .expect("a built-in model with compat");
  let anthropic = get_builtin_models("anthropic")
    .into_iter()
    .find(|model| model.thinking_level_map.is_none())
    .expect("an anthropic model without a thinking-level map");
  let models_json = BATTERY_MODELS_JSON.replace(
    "\"providers\": {",
    &format!(
      r#""providers": {{
                    "anthropic": {{
                        "modelOverrides": {{ "{anthropic}": {{ "name": "Renamed", "maxTokens": 1234,
                            "thinkingLevelMap": {{ "xhigh": "xhigh" }} }} }},
                        "models": [ {{ "id": "anthropic-extra", "headers": {{ "X-Extra": "1" }} }} ]
                    }},
                    "{compat_provider}": {{
                        "baseUrl": "http://127.0.0.1:9/v1",
                        "modelOverrides": {{ "{compat}": {{ "contextWindow": 4321 }} }}
                    }},"#,
      anthropic = anthropic.id,
      compat = compat_model.id,
    ),
  );
  let models = battery_models(dir.path(), &models_json);
  let auth = crate::providers::auth::AuthStorage::in_memory_without_env(
    &crate::providers::auth::AuthStorageData::default(),
    Arc::new(crate::providers::auth::NoOAuth),
  );
  let registry = ModelRegistry::create(auth, dir.path().join("models.json"));
  assert_eq!(registry.diagnostics(), [] as [String; 0]);

  for provider in ["anthropic", compat_provider.as_str(), "battery"] {
    let mut listed: Vec<eukhe_types::ai::Model> = registry
      .get_all()
      .filter(|model| model.provider == provider)
      .cloned()
      .collect();
    for model in &mut listed {
      model.max_tokens_explicit = false;
      model.int = None;
      model.tps = None;
      model.reasoning |= model
        .thinking_level_map
        .as_ref()
        .is_some_and(|map| map.values().any(Option::is_some));
    }
    let served = legacy_models(&models.get_models(Some(provider))).unwrap();
    let key = |model: &eukhe_types::ai::Model| model.id.clone();
    listed.sort_by_key(key);
    let mut served = served;
    served.sort_by_key(key);
    assert_eq!(listed, served, "provider {provider}");
  }

  let renamed = registry
    .get_all()
    .find(|model| model.id.as_ref() == anthropic.id.as_ref())
    .unwrap();
  assert_eq!(
    (renamed.name.as_ref(), renamed.max_tokens),
    ("Renamed", 1234)
  );
  assert!(renamed.max_tokens_explicit);
  assert!(renamed.thinking_level_map.is_some());
  let compat = registry
    .get_all()
    .find(|model| {
      model.id.as_ref() == compat_model.id.as_ref() && model.provider == compat_provider
    })
    .unwrap();
  assert!(
    compat.compat.is_some(),
    "an override without compat keeps it"
  );
  assert_eq!(compat.context_window, 4321);
  let extra = models.get_model("anthropic", "anthropic-extra").unwrap();
  assert_eq!(extra.api, anthropic.api);
  assert_eq!(extra.base_url, anthropic.base_url);

  // The configured apiKey authenticates the custom provider in both.
  assert!(registry
    .get_available()
    .iter()
    .any(|model| model.provider == "battery"));
  let available = models
    .get_available(Some("battery"), AuthOperationOptions::default())
    .await
    .unwrap();
  assert_eq!(available.len(), 2);
}

/// No ambient credentials: no environment variables, no credential files.
struct EmptyAuthContext;

impl AuthContext for EmptyAuthContext {
  fn env<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, Option<String>> {
    Box::pin(async { None })
  }

  fn file_exists<'a>(&'a self, _path: &'a str) -> BoxFuture<'a, bool> {
    Box::pin(async { false })
  }
}

const BATTERY_MODELS_JSON: &str = r#"{
        // comments and trailing commas are allowed, like today
        "providers": {
            "battery": {
                "baseUrl": "http://127.0.0.1:9/v1",
                "apiKey": "battery-key",
                "api": "openai-completions",
                "headers": { "X-Battery": "1" },
                "models": [
                    { "id": "mock-reason", "reasoning": true, "contextWindow": 64000,
                      "maxTokens": 4096, "headers": { "X-Model": "m" } },
                    { "id": "mock-plain", "input": ["text", "image"] },
                ],
            },
        },
    }"#;

pub(super) fn offline_models(agent_dir: &Path) -> SessionModels {
  build_models(agent_dir, Some(Arc::new(EmptyAuthContext)))
}

fn battery_models(agent_dir: &Path, models_json: &str) -> Models {
  std::fs::write(agent_dir.join("models.json"), models_json).unwrap();
  let loaded = offline_models(agent_dir);
  assert_eq!(loaded.diagnostics, Vec::<String>::new());
  loaded.models
}

pub(super) fn settings(value: Value) -> SettingsManager {
  let settings: Settings = serde_json::from_value(value).unwrap();
  SettingsManager::in_memory(&settings)
}

async fn resolve(
  models: &Models,
  settings: &SettingsManager,
  requested: Option<(&str, &str)>,
  thinking: Option<ModelThinkingLevel>,
) -> Result<Option<ResolvedModel>, ModelsError> {
  let requested = requested.map(|(provider, pattern)| ModelRequest {
    provider: Some(provider.to_owned()),
    pattern: pattern.to_owned(),
  });
  resolve_session_model(
    models,
    settings,
    requested.as_ref(),
    thinking.map_or(ThinkingRequest::Default, ThinkingRequest::Explicit),
    &BACKGROUND_CONTEXT,
  )
  .await
}

fn resolved(provider: &str, model_id: &str, thinking: ModelThinkingLevel) -> ResolvedModel {
  ResolvedModel {
    model: ModelRef {
      provider: provider.to_owned(),
      model_id: model_id.to_owned(),
    },
    thinking,
    substituted: None,
  }
}

fn substitution(provider: &str, model_id: &str, reason: DefaultMiss) -> Substitution {
  Substitution {
    wanted: format!("{provider}/{model_id}"),
    setting: SavedSetting::DefaultModel,
    reason,
  }
}

#[tokio::test]
async fn catalog_discovery_recovers_after_a_bad_credential_is_replaced() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let models = offline_models(dir.path()).models;
  let path = dir.path().join("auth.json");
  std::fs::write(&path, r#"{"openai":{"type":"api_key","key":42}}"#)?;
  let result = models
    .get_available(None, AuthOperationOptions::default())
    .await;
  assert!(result.is_err_and(|error| error.to_string().contains("openai")));
  std::fs::write(
    &path,
    r#"{"openai":{"type":"api_key","key":"replacement"}}"#,
  )?;
  let available = models
    .get_available(None, AuthOperationOptions::default())
    .await
    .map_err(|error| anyhow::anyhow!("{error}"))?;
  assert!(available
    .iter()
    .any(|model| model.provider.as_str() == "openai"));
  std::fs::remove_file(path)?;
  let available = models
    .get_available(None, AuthOperationOptions::default())
    .await
    .map_err(|error| anyhow::anyhow!("{error}"))?;
  assert!(!available
    .iter()
    .any(|model| model.provider.as_str() == "openai"));
  Ok(())
}

#[tokio::test]
async fn custom_models_json_providers_and_overrides_appear_in_models() {
  let dir = tempfile::tempdir().unwrap();
  let anthropic = get_builtin_models("anthropic").remove(0);
  let models_json = BATTERY_MODELS_JSON.replace(
            "\"providers\": {",
            &format!(
                "\"providers\": {{ \"anthropic\": {{ \"modelOverrides\": {{ \"{}\": {{ \"name\": \"Renamed\", \"maxTokens\": 1234 }} }} }},",
                anthropic.id
            ),
        );
  let models = battery_models(dir.path(), &models_json);

  let reason = models.get_model("battery", "mock-reason").unwrap();
  assert_eq!(
    serde_json::to_value(&reason).unwrap(),
    json!({
        "id": "mock-reason", "name": "mock-reason", "api": "openai-completions",
        "provider": "battery", "baseUrl": "http://127.0.0.1:9/v1",
        "input": ["text"],
        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
        "headers": { "X-Model": "m" },
        "reasoning": true, "contextWindow": 64000, "maxTokens": 4096
    })
  );
  let plain = models.get_model("battery", "mock-plain").unwrap();
  assert_eq!(plain.input, [Modality::Text, Modality::Image]);
  assert_eq!((plain.context_window, plain.max_tokens), (128_000, 16_384));

  let overridden = models.get_model("anthropic", &anthropic.id).unwrap();
  assert_eq!(overridden.name.as_ref(), "Renamed");
  assert_eq!(overridden.max_tokens, 1234);
  assert_eq!(overridden.cost, anthropic.cost);

  // The configured apiKey authenticates the custom provider (and only
  // it: nothing else has credentials); its headers ride the auth.
  let available = models
    .get_available(None, AuthOperationOptions::default())
    .await
    .unwrap();
  let available: Vec<(&str, &str)> = available
    .iter()
    .map(|model| (model.provider.as_str(), model.id.as_ref()))
    .collect();
  assert_eq!(
    available,
    [("battery", "mock-reason"), ("battery", "mock-plain")]
  );
  let provider = models.get_provider("battery").unwrap();
  let auth = provider
    .auth
    .api_key
    .as_ref()
    .unwrap()
    .resolve(ApiKeyResolveInput {
      ctx: Arc::new(EmptyAuthContext),
      credential: None,
      signal: operation_signal(None),
    })
    .await
    .unwrap()
    .unwrap();
  assert_eq!(
    auth.auth,
    ModelAuth {
      api_key: Some("battery-key".to_owned()),
      headers: Some(ProviderHeaders::from([(
        "X-Battery".to_owned(),
        Some("1".to_owned())
      )])),
      base_url: None,
    }
  );
}

/// eukhe's thinking capability rule (#2858): a model whose map
/// addresses a level can think even with `reasoning: false`, for
/// models.json models and built-in catalog models alike; an all-null
/// map claims nothing.
#[test]
fn a_map_addressed_level_makes_a_model_thinking_capable() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(
    dir.path(),
    r#"{ "providers": { "battery": {
                "baseUrl": "http://127.0.0.1:9/v1",
                "api": "openai-completions",
                "apiKey": "TEST_KEY",
                "models": [
                    { "id": "map-model", "reasoning": false,
                      "thinkingLevelMap": { "off": null, "xhigh": "xhigh" } },
                    { "id": "null-map", "thinkingLevelMap": { "off": null } },
                ]
            } } }"#,
  );
  let levels = |provider: &str, id: &str| {
    eukhe_ai::models::get_supported_thinking_levels(&models.get_model(provider, id).unwrap())
  };
  assert_eq!(
    levels("battery", "map-model"),
    [
      ModelThinkingLevel::Minimal,
      ModelThinkingLevel::Low,
      ModelThinkingLevel::Medium,
      ModelThinkingLevel::High,
      ModelThinkingLevel::Xhigh,
    ]
  );
  assert_eq!(levels("battery", "null-map"), [ModelThinkingLevel::Off]);
  assert!(
    models
      .get_model("openai", "gpt-5.3-chat-latest")
      .unwrap()
      .reasoning
  );
}

/// The faux verification seam: `models.json` composes over the scripted
/// provider, so a models.json faux-api model is listed next to the
/// scripted model.
#[tokio::test]
async fn models_json_composes_over_a_faux_script_collection() {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(
            dir.path().join("models.json"),
            r#"{ "providers": { "faux": { "api": "faux", "baseUrl": "http://localhost:0",
                "apiKey": "sk-faux",
                "models": [ { "id": "plain-model", "api": "faux", "baseUrl": "http://localhost:0" } ]
            } } }"#,
        )
        .unwrap();
  let script = eukhe_ai::providers::faux_script::parse_faux_script_value(
    &json!({ "responses": ["scripted"] }),
  )
  .unwrap();
  let (models, provider) = eukhe_ai::providers::faux_script::create_faux_script_models(script);
  assert_eq!(
    compose_models_json(&models, dir.path()),
    Vec::<String>::new()
  );
  let mut ids: Vec<String> = models
    .get_models(Some("faux"))
    .into_iter()
    .map(|model| model.id.to_string())
    .collect();
  let mut expected = vec![
    provider.get_model().id.to_string(),
    "plain-model".to_owned(),
  ];
  ids.sort();
  expected.sort();
  assert_eq!(ids, expected);
}

/// Upstream #755 (configured max tokens clamped to a 32000 default
/// ceiling): the durable path has no such ceiling. A models.json
/// `maxTokens` reaches the provider request unchanged, only clamped to
/// the context window's room.
#[test]
fn a_models_json_max_tokens_reaches_the_request_unchanged() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(
    dir.path(),
    r#"{ "providers": { "glm-h200": {
                "baseUrl": "http://127.0.0.1:9/v1",
                "api": "openai-completions",
                "apiKey": "TEST_KEY",
                "models": [ { "id": "glm-5.2", "reasoning": true,
                              "contextWindow": 393216, "maxTokens": 131072 } ]
            } } }"#,
  );
  let model = models.get_model("glm-h200", "glm-5.2").unwrap();
  assert_eq!(model.max_tokens, 131_072);
  let context = eukhe_types::pi_ai::TranscriptContext::from_normalized_messages(Vec::new());
  let base = eukhe_ai::api::simple_options::build_base_options(&model, &context, None, None);
  assert_eq!(base.max_tokens, Some(131_072));
}

/// Regression (user report: with the local `qwen3.8-27b` Eukhe sent no
/// output cap, so the server cut every reply at its own default of
/// 4096; v0.10.59 had sent a made-up 16384): a models.json model
/// without `maxTokens` takes the max of the catalog model its id names
/// and the request carries it.
#[test]
fn a_models_json_model_without_max_tokens_sends_the_max_of_the_catalog_model_of_its_id() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(
    dir.path(),
    r#"{ "providers": { "local": {
                "baseUrl": "http://127.0.0.1:9/v1",
                "api": "openai-completions",
                "apiKey": "TEST_KEY",
                "models": [ { "id": "qwen3.8-27b", "reasoning": true,
                              "contextWindow": 262144 } ]
            } } }"#,
  );
  let model = models.get_model("local", "qwen3.8-27b").unwrap();
  let catalog_max = crate::providers::models::reference::limits("qwen3.8-27b")
    .unwrap()
    .max_tokens;
  let context = eukhe_types::pi_ai::TranscriptContext::from_normalized_messages(Vec::new());
  let base = eukhe_ai::api::simple_options::build_base_options(&model, &context, None, None);
  assert!(
    catalog_max < 262_144,
    "the window has room for {catalog_max}"
  );
  assert_eq!(
    (model.max_tokens, base.max_tokens),
    (catalog_max, Some(catalog_max))
  );
}

/// Regression (audit M1): a models.json with one bad provider entry
/// failed the session collection as a whole, while the registry kept
/// the built-ins only and stored an error most callers ignored. Now
/// both views keep the good provider, drop the bad one, and report the
/// same diagnostic naming `providers.<id>`.
#[tokio::test]
async fn a_bad_provider_entry_drops_only_that_provider_in_both_views() {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(
    dir.path().join("models.json"),
    BATTERY_MODELS_JSON.replace(
      "\"providers\": {",
      r#""providers": { "custom": { "models": [{ "id": "x" }] },"#,
    ),
  )
  .unwrap();
  let session = offline_models(dir.path());
  let auth = crate::providers::auth::AuthStorage::in_memory_without_env(
    &crate::providers::auth::AuthStorageData::default(),
    Arc::new(crate::providers::auth::NoOAuth),
  );
  let registry = ModelRegistry::create(auth, dir.path().join("models.json"));
  let diagnostic =
    "models.json providers.custom: \"baseUrl\" is required when defining custom models.";
  assert_eq!(
    (registry.diagnostics().to_vec(), session.diagnostics.clone()),
    (vec![diagnostic.to_owned()], vec![diagnostic.to_owned()])
  );
  let custom = |provider: &str| -> (Vec<String>, Vec<String>) {
    let mut listed: Vec<String> = registry
      .get_all()
      .filter(|model| model.provider == provider)
      .map(|model| model.id.to_string())
      .collect();
    let mut served: Vec<String> = session
      .models
      .get_models(Some(provider))
      .into_iter()
      .map(|model| model.id.to_string())
      .collect();
    listed.sort();
    served.sort();
    (listed, served)
  };
  let battery = vec!["mock-plain".to_owned(), "mock-reason".to_owned()];
  assert_eq!(custom("battery"), (battery.clone(), battery));
  assert_eq!(custom("custom"), (Vec::new(), Vec::new()));
}

/// Regression (audit H4): a saved default missing from the catalog
/// was replaced by the next startup default with only a log line. Now
/// the resolution carries the substitution and its reason.
#[tokio::test]
async fn a_saved_default_missing_from_the_catalog_is_a_substitution() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(dir.path(), BATTERY_MODELS_JSON);
  let gone = settings(json!({
      "defaultProvider": "battery", "defaultModel": "gone",
      "enabledModels": ["battery/mock-plain"]
  }));
  assert_eq!(
    resolve(&models, &gone, None, None).await.unwrap(),
    Some(ResolvedModel {
      substituted: Some(substitution("battery", "gone", DefaultMiss::NotInCatalog)),
      ..resolved("battery", "mock-plain", ModelThinkingLevel::Off)
    })
  );
  // A saved default outside the enabledModels scope.
  let outside = settings(json!({
      "defaultProvider": "battery", "defaultModel": "mock-reason",
      "enabledModels": ["battery/mock-plain"]
  }));
  assert_eq!(
    resolve(&models, &outside, None, None).await.unwrap(),
    Some(ResolvedModel {
      substituted: Some(substitution(
        "battery",
        "mock-reason",
        DefaultMiss::NotInScope
      )),
      ..resolved("battery", "mock-plain", ModelThinkingLevel::Off)
    })
  );
}

/// Regression (audit H4): a saved default whose provider has no
/// credentials moved the session to another provider in silence. Now
/// it is the typed error, and no other provider runs.
#[tokio::test]
async fn a_saved_default_without_credentials_never_moves_provider() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(dir.path(), BATTERY_MODELS_JSON);
  let anthropic = get_builtin_models("anthropic").remove(0);
  let unkeyed = settings(json!({
      "defaultProvider": "anthropic", "defaultModel": anthropic.id
  }));
  let wanted = substitution("anthropic", &anthropic.id, DefaultMiss::NoCredentials);
  match resolve(&models, &unkeyed, None, None).await {
    Err(ModelsError::DefaultUnusable(refused)) => assert_eq!(refused, wanted),
    other => panic!("expected the typed error, got {other:?}"),
  }
  let opened = resolve_open_model(
    &models,
    &unkeyed,
    None,
    ThinkingRequest::Default,
    &BACKGROUND_CONTEXT,
  )
  .await
  .unwrap();
  assert_eq!(
            (opened.notice(), opened),
            (
                Some(format!(
                    "The saved default model anthropic/{} is unavailable: its provider has no credentials. eukhe does not move to another provider. Sign in with /login, set the provider's API key, or change defaultProvider/defaultModel. The session has no model.",
                    anthropic.id
                )),
                OpenModel {
                    resolved: None,
                    refused: Some(wanted),
                }
            )
        );
}

#[tokio::test]
async fn settings_default_model_and_thinking_resolve_clamped() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(dir.path(), BATTERY_MODELS_JSON);
  let reason = settings(json!({
      "defaultProvider": "battery", "defaultModel": "mock-reason",
      "defaultThinkingLevel": "high"
  }));
  assert_eq!(
    resolve(&models, &reason, None, None).await.unwrap(),
    Some(resolved("battery", "mock-reason", ModelThinkingLevel::High))
  );
  // A non-reasoning default clamps the level to off.
  let plain = settings(json!({
      "defaultProvider": "battery", "defaultModel": "mock-plain",
      "defaultThinkingLevel": "high"
  }));
  assert_eq!(
    resolve(&models, &plain, None, None).await.unwrap(),
    Some(resolved("battery", "mock-plain", ModelThinkingLevel::Off))
  );
  // Without a default level the session starts at medium.
  let unset = settings(json!({ "defaultProvider": "battery", "defaultModel": "mock-reason" }));
  assert_eq!(
    resolve(&models, &unset, None, None).await.unwrap(),
    Some(resolved(
      "battery",
      "mock-reason",
      ModelThinkingLevel::Medium
    ))
  );
  // The enabledModels scope picks its first model and its `:level`.
  let scoped = settings(json!({ "enabledModels": ["battery/mock-reason:low"] }));
  assert_eq!(
    resolve(&models, &scoped, None, None).await.unwrap(),
    Some(resolved("battery", "mock-reason", ModelThinkingLevel::Low))
  );
}

#[tokio::test]
async fn a_requested_model_and_level_win_over_settings() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(dir.path(), BATTERY_MODELS_JSON);
  let defaults = settings(json!({
      "defaultProvider": "battery", "defaultModel": "mock-plain",
      "defaultThinkingLevel": "minimal"
  }));
  assert_eq!(
    resolve(
      &models,
      &defaults,
      Some(("battery", "mock-reason")),
      Some(ModelThinkingLevel::Low)
    )
    .await
    .unwrap(),
    Some(resolved("battery", "mock-reason", ModelThinkingLevel::Low))
  );
  // The requested level clamps to the model: max needs an explicit map entry.
  assert_eq!(
    resolve(
      &models,
      &defaults,
      Some(("battery", "mock-reason")),
      Some(ModelThinkingLevel::Max)
    )
    .await
    .unwrap(),
    Some(resolved("battery", "mock-reason", ModelThinkingLevel::High))
  );
  assert_eq!(
    resolve(&models, &defaults, Some(("battery", "nope")), None)
      .await
      .unwrap_err()
      .to_string(),
    "Model \"battery/nope\" not found. Use \"eukhe model list\" to see available models."
  );
}

#[tokio::test]
async fn allowed_models_refuses_models_outside_the_allowlist() {
  let dir = tempfile::tempdir().unwrap();
  let models = battery_models(dir.path(), BATTERY_MODELS_JSON);
  let allowlisted = settings(json!({
      "defaultProvider": "battery", "defaultModel": "mock-plain",
      "allowedModels": ["battery/mock-reason"]
  }));
  match resolve(&models, &allowlisted, None, None).await {
    Err(ModelsError::NotAllowed(refusal)) => {
      assert_eq!(refusal.selector, "battery/mock-plain");
    }
    other => panic!("expected an allowlist refusal, got {other:?}"),
  }
  assert_eq!(
    resolve(
      &models,
      &allowlisted,
      Some(("battery", "mock-reason")),
      None
    )
    .await
    .unwrap(),
    Some(resolved(
      "battery",
      "mock-reason",
      ModelThinkingLevel::Medium
    ))
  );
}

#[tokio::test]
async fn nothing_resolves_without_credentials() {
  let dir = tempfile::tempdir().unwrap();
  let models = offline_models(dir.path()).models;
  assert_ne!(models.get_models(None).len(), 0);
  assert_eq!(
    resolve(&models, &settings(json!({})), None, None)
      .await
      .unwrap(),
    None
  );
}
