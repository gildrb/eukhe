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
  chat_models, clamp_thinking_level, create_models as create_pi_models, CreateModelsOptions, Models,
};
use eukhe_ai::providers::all::builtin_providers;
use eukhe_ai::utils::abort::operation_signal;
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_chord::context::Context;
use eukhe_durable::harness::types::ModelRef;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::{AnyModel, Model, ModelThinkingLevel, TranscriptContext};
use serde_json::Value;

use crate::providers::models::resolver::default_selection;
use crate::providers::models::roles::{role_model, RoleSource};
use crate::providers::models::{
  model_allowed, resolve_cli_model, resolve_model_scope_from_models, DefaultMiss,
  ModelAllowlistRefusal,
};
use crate::resources::settings::SettingsManager;
use crate::session::deps::ModelRequest;

type ProviderStream<Options> =
  Arc<dyn Fn(&Model, &TranscriptContext, Options) -> AssistantMessageEventStream + Send + Sync>;

pub const DEFAULT_MODEL_NOTICE_CUSTOM_TYPE: &str = "eukhe.default_model";

pub const MODEL_BACKUP_SWITCH_CUSTOM_TYPE: &str = "eukhe.model_backup_switch";

pub(super) fn catalog_models(snapshot: &[Arc<[AnyModel]>]) -> impl Iterator<Item = &Model> {
  snapshot.iter().flat_map(|models| chat_models(models))
}

#[must_use]
pub fn resolve_model_backup_references<'a, I: Iterator<Item = &'a Model>>(
  selectors: Vec<String>,
  all: impl Fn() -> I,
  primary: Option<(&str, &str)>,
) -> (Vec<String>, Vec<String>) {
  let mut references = Vec::new();
  let mut diagnostics = Vec::new();
  for selector in selectors {
    let (provider, id) = selector.split_once('/').unwrap_or(("", &selector));
    let id = crate::providers::models::resolver::model_id_alias(provider, id).unwrap_or(id);
    let why = if model_by_id(all(), provider, id).is_none() {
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
    agent_dir.join(crate::providers::auth::AUTH_FILE_NAME),
  ));
  let models = create_pi_models(CreateModelsOptions {
    credentials: Some(Arc::new(stores::AuthJsonCredentialStore::new(Arc::clone(
      &accounts,
    )))),
    models_store: None,
    auth_context,
  });
  let (providers, catalog) = std::thread::scope(|scope| {
    let catalog = scope.spawn(crate::providers::models::ModelRegistry::built_in_catalog_models);
    let providers = builtin_providers();
    let catalog = catalog
      .join()
      .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    (providers, catalog)
  });
  let builtins = catalog::with_catalog_models(providers, catalog);
  let refreshed = crate::providers::models::refresh::overlay_catalog_models(agent_dir, catalog);
  let mut overlay = catalog::grouped(&refreshed);
  let mut builtins: Vec<_> = builtins
    .into_iter()
    .map(|provider| {
      let entries = overlay.shift_remove(&provider.id).unwrap_or_default();
      catalog::with_overlay(&models, provider, entries)
    })
    .collect();
  builtins.extend(
    overlay
      .into_iter()
      .map(|(id, entries)| catalog::with_overlay(&models, catalog::empty_provider(id), entries)),
  );
  let (providers, diagnostics) =
    compose::compose_providers(builtins, &agent_dir.join("models.json"));
  for provider in providers {
    models.set_provider(provider);
  }
  crate::providers::tiny::judge::add_local_provider(&models, agent_dir);
  SessionModels {
    models,
    diagnostics,
    accounts,
  }
}

pub fn join_refreshed_models(models: &Models, refreshed: &[eukhe_types::ai::Model]) {
  let mut overlay = catalog::grouped(refreshed);
  models.replace_catalog_overlay(&mut overlay);
  for (id, entries) in overlay {
    let provider = models.get_provider(&id).map_or_else(
      || catalog::empty_provider(id),
      |provider| eukhe_ai::models::Provider::clone(&provider),
    );
    models.set_provider(catalog::with_overlay(models, provider, entries));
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
  let all = models.provider_models(None);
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
  let all_legacy = legacy_models(catalog_models(&all))?;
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

  let Some(model) = model_by_id(catalog_models(&all), &model.provider, &model.id) else {
    return Err(::core::convert::Into::into(ModelsError::ModelNotFound {
      provider: model.provider.clone(),
      model_id: model.id.to_string(),
    }));
  };
  enforce_allowlist(settings, &failover::model_reference(model))?;
  let thinking = match (thinking, pattern_thinking) {
    (ThinkingRequest::Explicit(level), _)
    | (ThinkingRequest::Carried(_) | ThinkingRequest::Default, Some(level))
    | (ThinkingRequest::Carried(level), None) => level,
    (ThinkingRequest::Default, None) => crate::session::default_thinking_level(settings),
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

fn legacy_models<'a>(
  models: impl IntoIterator<Item = &'a Model>,
) -> Result<Vec<eukhe_types::ai::Model>, ModelsError> {
  models
    .into_iter()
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

fn model_by_id<'a>(
  all: impl IntoIterator<Item = &'a Model>,
  provider: &str,
  id: &str,
) -> Option<&'a Model> {
  all
    .into_iter()
    .find(|model| model.provider.as_str() == provider && model.id.as_ref() == id)
}

fn model_by_reference<'a>(
  all: impl IntoIterator<Item = &'a Model>,
  reference: &str,
) -> Option<&'a Model> {
  all.into_iter().find(|model| {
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
#[path = "models_tests.rs"]
mod tests;
