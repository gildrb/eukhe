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

/// Both provider stream APIs have the same dispatch shape; only the options differ.
type ProviderStream<Options> =
  Arc<dyn Fn(&Model, &TranscriptContext, Options) -> AssistantMessageEventStream + Send + Sync>;

/// The custom type of the row that tells why a session did not open on the
/// saved default model (display-only: the user sees it, the model does
/// not).
pub const DEFAULT_MODEL_NOTICE_CUSTOM_TYPE: &str = "eukhe.default_model";

/// The custom type of the row that announces a `model.backups` switch
/// (display-only: the user sees it, the model does not).
pub const MODEL_BACKUP_SWITCH_CUSTOM_TYPE: &str = "eukhe.model_backup_switch";

/// The `model.backups` selectors resolved against the catalog `all`,
/// first occurrence wins, in the order the user listed them: each entry
/// that names a catalog model (`provider/model-id`, an alias resolved)
/// and is not `primary` itself. The `String` of each dropped entry is a
/// diagnostic ("no model", "the session model", "repeats an earlier
/// entry").
///
/// The runtime resolves the live setting through this at every chain
/// build (the catalog or the primary may have changed); the session open
/// reports the diagnostics on the settings-error row.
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

/// Errors resolving a model.
#[derive(Debug, thiserror::Error)]
pub enum ModelsError {
  /// Reading the credentials or the model catalog failed.
  #[error("Failed to determine the available models: {0}")]
  Catalog(String),
  /// The requested model does not resolve (eukhe's `--model` messages).
  #[error("{0}")]
  Requested(String),
  /// The model resolves only to a template rebuilt for an unknown id;
  /// pi-ai serves registered models only.
  #[error(
    "Model \"{provider}/{model_id}\" not found. Use \"eukhe model list\" to see available models."
  )]
  ModelNotFound { provider: String, model_id: String },
  /// The resolved model is outside the settings `allowedModels` allowlist.
  #[error(transparent)]
  NotAllowed(#[from] ModelAllowlistRefusal),
  /// The global settings could not be read, so the allowlist policy is
  /// unknown: resolution fails closed.
  #[error(
        "The daemon model allowlist could not be read ({reason}); refusing to resolve model \"{selector}\" -- the daemon fails closed instead of bypassing the configured allowedModels policy. Fix settings.json and retry."
    )]
  AllowlistUnreadable { reason: String, selector: String },
  /// The saved default model cannot run and no model runs in its place:
  /// its provider has no credentials (no other provider takes its
  /// place), or no other model has credentials.
  #[error("{}", .0.refusal())]
  DefaultUnusable(Substitution),
  /// The caller's context was cancelled.
  #[error("Model resolution was cancelled")]
  Cancelled,
}

/// The setting that holds the saved chat model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedSetting {
  /// `defaultProvider`/`defaultModel` (the chat role's own setting).
  DefaultModel,
  /// `modelRoles.all`, the all-roles model.
  AllRoles,
}

/// The saved chat model a session does not run on, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substitution {
  /// The saved model as its setting holds it (`provider/model`).
  pub wanted: String,
  pub setting: SavedSetting,
  pub reason: DefaultMiss,
}

impl Substitution {
  /// The sentence that names the saved model, its setting, and the
  /// reason.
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

  /// The text of [`ModelsError::DefaultUnusable`]: the saved model, the
  /// reason, and what to do.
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

/// The model and thinking level of a new conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModel {
  pub model: ModelRef,
  pub thinking: ModelThinkingLevel,
  /// The saved chat model this model runs in place of; `None` when the
  /// model is the saved one, nothing is saved, or the caller requested
  /// the model.
  pub substituted: Option<Substitution>,
}

/// The thinking level a conversation asks for when its model resolves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingRequest {
  /// A level the caller names (`--thinking`): it wins over the model
  /// pattern's `:level`.
  Explicit(ModelThinkingLevel),
  /// The level a continued session carries to its next model
  /// ([`carried_thinking_level`](super::carried_thinking_level)): the
  /// model pattern's `:level` wins over it.
  Carried(ModelThinkingLevel),
  /// The model pattern's or scoped entry's `:level`, else the settings
  /// default.
  Default,
}

/// The model collection of a session and the models.json diagnostics.
pub struct SessionModels {
  pub models: Models,
  /// One diagnostic for each bad `providers.<id>` entry (that provider
  /// is dropped), or one for a file that cannot be read or parsed (no
  /// custom models). Empty when the file is good or absent.
  pub diagnostics: Vec<String>,
  /// The accounts of the collection's providers: the account each
  /// provider's requests use ([`accounts::AccountBook`]).
  pub accounts: Arc<accounts::AccountBook>,
}

/// `eukhe_ai::models::Models` with every built-in provider serving
/// the built-in catalog, credentials from eukhe's auth storage, and custom
/// providers/models from eukhe `models.json`. See the module docs.
#[must_use]
pub fn create_models(agent_dir: &Path) -> SessionModels {
  build_models(agent_dir, None)
}

/// [`create_models`] with an injectable auth context (`None`: the process
/// environment and file system).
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
  // The refreshed models (`models-refresh.json`) the catalog lacks join
  // their providers the same way.
  let refreshed = crate::models::refresh::overlay_catalog_models(agent_dir, catalog);
  let builtins = catalog::with_catalog_models(builtins, &refreshed);
  let (providers, diagnostics) =
    compose::compose_providers(builtins, &agent_dir.join("models.json"));
  for provider in providers {
    models.set_provider(provider);
  }
  // The installed tiny models as `local/<id>` classifiers (S9 `judge`).
  crate::tiny::judge::add_local_provider(&models, agent_dir);
  SessionModels {
    models,
    diagnostics,
    accounts,
  }
}

/// `models` with `refreshed` (the overlay's models the built-in catalog
/// lacks, `crate::models::refresh`) joined into their providers: a
/// running session selects the models a refresh added. A model a provider
/// already serves keeps its entry.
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

/// `<agent_dir>/models.json` composed over the providers already in
/// `models` (the scripted faux verification seam's collection), plus the
/// custom providers it defines: a `models.json` faux-api model streams
/// through the registered scripted provider, as it did through the old
/// registry. A missing file changes nothing. Returns the models.json
/// diagnostics ([`SessionModels::diagnostics`]).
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

/// Model + thinking of a new root conversation, as eukhe's daemon resolves
/// a fresh session (registry model resolution and effective thinking):
///
/// 1. `requested` resolves against the full catalog like `--provider` +
///    `--model` (`resolve_cli_model`), whether or not it has credentials;
/// 2. otherwise the startup chain over the models with credentials
///    (`default_selection`): the settings `enabledModels` scope (the saved
///    chat model when in scope, else the first scoped model), the saved
///    chat model (the chat role's: `defaultProvider`/`defaultModel`, else
///    `modelRoles.all`), a provider default, the first available model.
///    A saved model that is not in the catalog (a `modelRoles.all` without
///    `/` never is) or not in the scope gives the next startup default
///    with the [`Substitution`]; a saved model whose provider has no
///    credentials is [`ModelsError::DefaultUnusable`];
/// 3. the result must pass the settings `allowedModels` allowlist (no
///    fallback on refusal; an unreadable global settings document fails
///    closed);
/// 4. thinking ([`ThinkingRequest`]): an explicit level, else the model
///    pattern's `:level`, else the scoped entry's `:level`, else a carried
///    level, else `defaultThinkingLevel`, else `medium` — clamped to the
///    model's supported levels.
///
/// `Ok(None)` when nothing was requested, nothing is saved, and no model
/// has credentials.
///
/// # Errors
///
/// [`ModelsError::Requested`] / [`ModelsError::ModelNotFound`] for a
/// requested model that does not resolve, [`ModelsError::DefaultUnusable`]
/// for a saved default that cannot run with no model in its place, the
/// allowlist errors, [`ModelsError::Catalog`] when the credential checks
/// fail, and [`ModelsError::Cancelled`] when `cx` is cancelled.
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

  let Some(model) = model_by_id(&all, &model.provider, &model.id) else {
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

/// The model a session opens with ([`resolve_open_model`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenModel {
  /// The model and thinking level; `None` when no model resolves.
  pub(crate) resolved: Option<ResolvedModel>,
  /// The saved default that cannot run when no model runs in its place
  /// ([`ModelsError::DefaultUnusable`]).
  pub(crate) refused: Option<Substitution>,
}

impl OpenModel {
  /// The text of the session's notice row: the saved default, why it
  /// is unavailable, and the model in its place (or none); with nothing
  /// saved and no model, where to get one. `None` when the session runs
  /// on the saved default or on the chain's pick with nothing saved.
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

/// [`resolve_session_model`] for a session that opens: a saved default
/// that cannot run ([`ModelsError::DefaultUnusable`]) opens the session
/// with no model and the reason, so the user can sign in or change the
/// default from the session.
///
/// # Errors
///
/// Every other error of [`resolve_session_model`].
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

/// The resolver's view of the pi-ai models (eukhe's resolver matches on
/// provider, id, and name).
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

/// Match the complete wire reference, even if a provider or id contains a slash.
fn model_by_reference<'a>(all: &'a [Model], reference: &str) -> Option<&'a Model> {
  all.iter().find(|model| {
    reference
      .strip_prefix(model.provider.as_str())
      .and_then(|tail| tail.strip_prefix('/'))
      == Some(model.id.as_ref())
  })
}

/// The daemon's `allowedModels` gate (`eukhe-daemon` `model_allowlist`):
/// unset is unrestricted, a configured list refuses other models, and an
/// unreadable or malformed global document fails closed.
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
