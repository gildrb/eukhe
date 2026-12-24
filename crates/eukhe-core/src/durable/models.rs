pub mod accounts;
pub mod backups;
mod catalog;
#[cfg(test)]
mod chat_role_tests;
mod compose;
pub(crate) mod failover;
pub mod fallback;
pub(crate) mod image_route;
pub(crate) mod park;
pub(crate) mod provider;
mod stores;
pub(crate) mod timing;

use std::path::Path;
use std::sync::Arc;

use eukhe_ai::auth::{AuthContext, AuthOperationOptions};
use eukhe_ai::models::{
  clamp_thinking_level, create_models as create_pi_models, CreateModelsOptions, Models,
};
use eukhe_ai::providers::all::builtin_providers;
use eukhe_ai::utils::abort::operation_signal;
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_chord::context::Context;
use eukhe_durable::harness::types::ModelRef;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::{Model, ModelThinkingLevel, TranscriptContext};
use serde_json::Value;

use super::deps::ModelRequest;
use crate::models::resolver::default_selection;
use crate::models::roles::{role_model, RoleSource};
use crate::models::{
  model_allowed, resolve_cli_model, resolve_model_scope_from_models, DefaultMiss,
  ModelAllowlistRefusal,
};
use crate::settings::SettingsManager;

type ProviderStream<Options> =
  Arc<dyn Fn(&Model, &TranscriptContext, Options) -> AssistantMessageEventStream + Send + Sync>;

pub const DEFAULT_MODEL_NOTICE_CUSTOM_TYPE: &str = "eukhe.default_model";

pub const MODEL_BACKUP_SWITCH_CUSTOM_TYPE: &str = "eukhe.model_backup_switch";

#[must_use]
pub fn resolve_model_backup_references(
  settings: &SettingsManager,
  all: &[Model],
  primary: Option<(&str, &str)>,
) -> (Vec<String>, Vec<String>) {
  let mut references = Vec::new();
  let mut diagnostics = Vec::new();
  for selector in settings.get_model_backups() {
    let (provider, id) = selector.split_once('/').unwrap_or(("", &selector));
    let id = crate::models::resolver::model_id_alias(provider, id).unwrap_or(id);
    let why = if model_by_id(all, provider, id).is_none() {
      format!("no model \"{selector}\" in the catalog")
    } else if primary == Some((provider, id)) {
      format!("\"{selector}\" is the session model")
    } else if references
      .iter()
      .any(|known: &String| known.split_once('/') == Some((provider, id)))
    {
      format!("\"{selector}\" repeats an earlier entry")
    } else {
      references.push(format!("{provider}/{id}"));
      continue;
    };
    diagnostics.push(format!("model.backups: {why}; entry dropped"));
  }
  (references, diagnostics)
}

#[derive(Debug, thiserror::Error)]
pub enum ModelsError {
  #[error("Failed to determine the available models: {0}")]
  Catalog(String),
  #[error("{0}")]
  Requested(String),
  #[error(
    "Model \"{provider}/{model_id}\" not found. Use \"eukhe model list\" to see available models."
  )]
  ModelNotFound { provider: String, model_id: String },
  #[error(transparent)]
  NotAllowed(#[from] ModelAllowlistRefusal),
  #[error(
        "The daemon model allowlist could not be read ({reason}); refusing to resolve model \"{selector}\" -- the daemon fails closed instead of bypassing the configured allowedModels policy. Fix settings.json and retry."
    )]
  AllowlistUnreadable { reason: String, selector: String },
  #[error("{}", .0.refusal())]
  DefaultUnusable(Substitution),
  #[error("Model resolution was cancelled")]
  Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedSetting {
  DefaultModel,
  AllRoles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substitution {
  pub wanted: String,
  pub setting: SavedSetting,
  pub reason: DefaultMiss,
}

impl Substitution {
  #[must_use]
  pub fn missed(&self) -> String {
    let (wanted, reason) = (&self.wanted, self.reason);
    match self.setting {
      SavedSetting::DefaultModel => {
        format!("The saved default model {wanted} is unavailable: {reason}.")
      }
      SavedSetting::AllRoles => {
        format!("The all-roles model {wanted} (modelRoles.all) is unavailable: {reason}.")
      }
    }
  }

  #[must_use]
  pub fn refusal(&self) -> String {
    let setting = match self.setting {
      SavedSetting::DefaultModel => "defaultProvider/defaultModel",
      SavedSetting::AllRoles => "modelRoles.all",
    };
    let fix = match self.reason {
            DefaultMiss::NoCredentials => format!(
                "eukhe does not move to another provider. Sign in with /login, set the provider's API key, or change {setting}."
            ),
            DefaultMiss::NotInCatalog => {
                "Use /login to add a provider, or pick a model with /model.".to_string()
            }
            DefaultMiss::NotInScope => {
                format!("No other model is in the scope. Change enabledModels or {setting}.")
            }
        };
    format!("{} {fix}", self.missed())
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModel {
  pub model: ModelRef,
  pub thinking: ModelThinkingLevel,
  pub substituted: Option<Substitution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingRequest {
  Explicit(ModelThinkingLevel),
  Carried(ModelThinkingLevel),
  Default,
}

pub struct SessionModels {
  pub models: Models,
  pub diagnostics: Vec<String>,
  pub accounts: Arc<accounts::AccountBook>,
}

#[must_use]
pub fn create_models(agent_dir: &Path) -> SessionModels {
  build_models(agent_dir, None)
}

fn build_models(agent_dir: &Path, auth_context: Option<Arc<dyn AuthContext>>) -> SessionModels {
  let accounts = Arc::new(accounts::AccountBook::new(
    agent_dir.join(crate::auth::AUTH_FILE_NAME),
  ));
  let models = create_pi_models(CreateModelsOptions {
    credentials: Some(Arc::new(stores::AuthJsonCredentialStore::new(Arc::clone(
      &accounts,
    )))),
    models_store: None,
    auth_context,
  });
  let (providers, catalog) = std::thread::scope(|scope| {
    let catalog = scope.spawn(crate::models::ModelRegistry::built_in_catalog_models);
    let providers = builtin_providers();
    let catalog = catalog
      .join()
      .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    (providers, catalog)
  });
  let builtins = catalog::with_catalog_models(providers, catalog);
  let refreshed = crate::models::refresh::overlay_catalog_models(agent_dir, catalog);
  let builtins = catalog::with_catalog_models(builtins, &refreshed);
  let (providers, diagnostics) =
    compose::compose_providers(builtins, &agent_dir.join("models.json"));
  for provider in providers {
    models.set_provider(provider);
  }
  crate::tiny::judge::add_local_provider(&models, agent_dir);
  SessionModels {
    models,
    diagnostics,
    accounts,
  }
}

pub fn join_refreshed_models(models: &Models, refreshed: &[eukhe_types::ai::Model]) {
  let providers: std::collections::HashSet<&str> = refreshed
    .iter()
    .map(|model| model.provider.as_str())
    .collect();
  let current = models
    .get_providers()
    .iter()
    .filter(|provider| providers.contains(provider.id.as_str()))
    .map(|provider| eukhe_ai::models::Provider::clone(provider))
    .collect();
  for provider in catalog::with_catalog_models(current, refreshed) {
    models.set_provider(provider);
  }
}

#[must_use]
pub fn compose_models_json(models: &Models, agent_dir: &Path) -> Vec<String> {
  let base = models
    .get_providers()
    .iter()
    .map(|provider| eukhe_ai::models::Provider::clone(provider))
    .collect();
  let (providers, diagnostics) = compose::compose_providers(base, &agent_dir.join("models.json"));
  for provider in providers {
    models.set_provider(provider);
  }
  diagnostics
}

/// # Errors
pub async fn resolve_session_model(
  models: &Models,
  settings: &SettingsManager,
  requested: Option<&ModelRequest>,
  thinking: ThinkingRequest,
  cx: &Context,
) -> Result<Option<ResolvedModel>, ModelsError> {
  let signal = operation_signal(cx.abort_signal());
  let all = models.get_models(None);
  let available = models
    .get_available(None, AuthOperationOptions::with_signal(signal.clone()))
    .await
    .map_err(|error| {
      if signal.aborted() {
        ModelsError::Cancelled
      } else {
        ModelsError::Catalog(error.to_string())
      }
    })?;
  let all_legacy = legacy_models(&all)?;
  let available_legacy = legacy_models(&available)?;

  let (model, pattern_thinking, substituted) = if let Some(requested) = requested {
    let result = resolve_cli_model(
      requested.provider.as_deref(),
      &requested.pattern,
      &all_legacy,
    )
    .map_err(ModelsError::Requested)?;
    (result.model, result.thinking_level, None)
  } else {
    let patterns = settings.get_enabled_models().unwrap_or_default();
    let scoped = resolve_model_scope_from_models(&patterns, &available_legacy);
    let chat = role_model(settings.cvars(), ModelRole::Chat);
    let setting = match chat.source {
      RoleSource::Own => Some(SavedSetting::DefaultModel),
      RoleSource::All => Some(SavedSetting::AllRoles),
      RoleSource::Default => None,
    };
    let choice = default_selection(
      chat.provider_model(),
      all_legacy.iter(),
      &available_legacy,
      &scoped,
    );
    let substituted = choice.miss.and_then(|reason| {
      setting
        .zip(chat.selector.as_deref())
        .map(|(setting, wanted)| Substitution {
          wanted: wanted.to_owned(),
          setting,
          reason,
        })
    });
    let Some(picked) = choice.selected else {
      return substituted.map_or(Ok(None), |substitution| {
        Err(ModelsError::DefaultUnusable(substitution))
      });
    };
    (picked.model, picked.thinking_level, substituted)
  };

  let model =
    model_by_id(&all, &model.provider, &model.id).ok_or_else(|| ModelsError::ModelNotFound {
      provider: model.provider.clone(),
      model_id: model.id.to_string(),
    })?;
  enforce_allowlist(settings, &failover::model_reference(model))?;
  let thinking = match (thinking, pattern_thinking) {
    (ThinkingRequest::Explicit(level), _)
    | (ThinkingRequest::Carried(_) | ThinkingRequest::Default, Some(level))
    | (ThinkingRequest::Carried(level), None) => level,
    (ThinkingRequest::Default, None) => super::default_thinking_level(settings),
  };
  Ok(Some(ResolvedModel {
    thinking: clamp_thinking_level(model, thinking),
    model: ModelRef {
      provider: model.provider.as_str().to_owned(),
      model_id: model.id.to_string(),
    },
    substituted,
  }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenModel {
  pub(crate) resolved: Option<ResolvedModel>,
  pub(crate) refused: Option<Substitution>,
}

impl OpenModel {
  pub(crate) fn notice(&self) -> Option<String> {
    match (&self.resolved, &self.refused) {
      (Some(resolved), _) => resolved.substituted.as_ref().map(|substitution| {
        format!(
          "{} The session runs on {}/{}; /model changes it.",
          substitution.missed(),
          resolved.model.provider,
          resolved.model.model_id
        )
      }),
      (None, Some(substitution)) => Some(format!(
        "{} The session has no model.",
        substitution.refusal()
      )),
      (None, None) => {
        Some("No model selected. /login adds a provider; /model picks a model.".to_string())
      }
    }
  }
}

/// # Errors
pub(crate) async fn resolve_open_model(
  models: &Models,
  settings: &SettingsManager,
  requested: Option<&ModelRequest>,
  thinking: ThinkingRequest,
  cx: &Context,
) -> Result<OpenModel, ModelsError> {
  match resolve_session_model(models, settings, requested, thinking, cx).await {
    Ok(resolved) => Ok(OpenModel {
      resolved,
      refused: None,
    }),
    Err(ModelsError::DefaultUnusable(substitution)) => Ok(OpenModel {
      resolved: None,
      refused: Some(substitution),
    }),
    Err(error) => Err(error),
  }
}

fn legacy_models(models: &[Model]) -> Result<Vec<eukhe_types::ai::Model>, ModelsError> {
  models
    .iter()
    .map(|model| {
      eukhe_models::pi_ai_model::registry_model(model).map_err(|error| {
        ModelsError::Catalog(format!(
          "model {}/{} cannot be matched: {error}",
          model.provider, model.id
        ))
      })
    })
    .collect()
}

fn model_by_id<'a>(all: &'a [Model], provider: &str, id: &str) -> Option<&'a Model> {
  all
    .iter()
    .find(|model| model.provider.as_str() == provider && model.id.as_ref() == id)
}

fn model_by_reference<'a>(all: &'a [Model], reference: &str) -> Option<&'a Model> {
  all.iter().find(|model| {
    reference
      .strip_prefix(model.provider.as_str())
      .and_then(|tail| tail.strip_prefix('/'))
      == Some(model.id.as_ref())
  })
}

fn enforce_allowlist(settings: &SettingsManager, selector: &str) -> Result<(), ModelsError> {
  let unreadable = |reason: String| ModelsError::AllowlistUnreadable {
    reason,
    selector: selector.to_owned(),
  };
  if let Some(error) = settings.global_load_error() {
    return Err(unreadable(error.to_owned()));
  }
  if let Some(patterns) = settings.get_allowed_models() {
    if model_allowed(selector, &patterns) {
      return Ok(());
    }
    return Err(ModelsError::NotAllowed(ModelAllowlistRefusal {
      selector: selector.to_owned(),
    }));
  }
  if let Some(raw) = settings.global_raw() {
    if !raw.is_object() {
      return Err(unreadable(
        "the global settings document is not a JSON object".to_owned(),
      ));
    }
    let malformed = match raw.get("allowedModels") {
      None | Some(Value::Null) => false,
      Some(value) => value
        .as_array()
        .is_none_or(|items| items.iter().any(|item| item.as_str().is_none())),
    };
    if malformed {
      return Err(unreadable(
        "allowedModels is present but is not an array of strings".to_owned(),
      ));
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use eukhe_ai::auth::{ApiKeyResolveInput, ModelAuth};
  use eukhe_ai::models::chat_models;
  use eukhe_ai::providers::all::get_builtin_models;
  use eukhe_chord::context::BACKGROUND_CONTEXT;
  use eukhe_types::pi_ai::{Modality, ProviderHeaders};
  use futures::future::BoxFuture;
  use serde_json::json;

  use super::*;
  use crate::models::ModelRegistry;
  use crate::settings::types::Settings;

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
    let auth = crate::auth::AuthStorage::in_memory_without_env(
      &crate::auth::AuthStorageData::default(),
      Arc::new(crate::auth::NoOAuth),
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
    let catalog_max = crate::models::reference::limits("qwen3.8-27b")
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
    let auth = crate::auth::AuthStorage::in_memory_without_env(
      &crate::auth::AuthStorageData::default(),
      Arc::new(crate::auth::NoOAuth),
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
    let plain = settings(json!({
        "defaultProvider": "battery", "defaultModel": "mock-plain",
        "defaultThinkingLevel": "high"
    }));
    assert_eq!(
      resolve(&models, &plain, None, None).await.unwrap(),
      Some(resolved("battery", "mock-plain", ModelThinkingLevel::Off))
    );
    let unset = settings(json!({ "defaultProvider": "battery", "defaultModel": "mock-reason" }));
    assert_eq!(
      resolve(&models, &unset, None, None).await.unwrap(),
      Some(resolved(
        "battery",
        "mock-reason",
        ModelThinkingLevel::Medium
      ))
    );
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
}
