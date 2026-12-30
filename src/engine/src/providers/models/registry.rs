use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use eukhe_models::bundled::BundledCatalogFallback;
use eukhe_models::ModelCatalog;
use eukhe_types::ai::{CompatKind, Model, ModelCompat, ModelThinkingLevel, OpenAiResponsesCompat};
use eukhe_types::pi_ai::Api;

use crate::providers::auth::manager::AuthStorage;
use crate::providers::auth::types::AuthCredential;

use super::custom::{ModelsConfig, ModelsJsonError, ModelsJsonLoad, ProviderConfig, ProviderError};
use super::resolver::model_key;

static BUILT_IN_CATALOG: LazyLock<ModelCatalog> = LazyLock::new(ModelCatalog::new);

pub(crate) const LOGIN_EXPIRED_REPORT: &str = "The stored login expired and its refresh failed.";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedRequestAuth {
  pub ok: bool,
  pub api_key: Option<String>,
  pub headers: Option<BTreeMap<String, String>>,
  pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetModelSelectionError {
  ProviderUnauthenticated { provider: String },
  NotFound { provider: String, model_id: String },
}

impl SetModelSelectionError {
  #[must_use]
  pub fn unauthenticated_provider(&self) -> Option<&str> {
    match self {
      SetModelSelectionError::ProviderUnauthenticated { provider } => Some(provider),
      SetModelSelectionError::NotFound { .. } => None,
    }
  }
}

impl std::fmt::Display for SetModelSelectionError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
            SetModelSelectionError::ProviderUnauthenticated { provider } => write!(
                f,
                "Provider \"{provider}\" is not signed in. Sign in to the provider (the TUI's /login command), then set the model again."
            ),
            SetModelSelectionError::NotFound { provider, model_id } => {
                write!(f, "Model not found: {provider}/{model_id}")
            }
        }
  }
}

impl std::error::Error for SetModelSelectionError {}

pub struct ModelRegistry {
  pub auth: AuthStorage,
  models: Vec<ModelSlot>,
  config: ModelsConfig,
  diagnostics: Vec<String>,
}

type ModelSlot = Option<Box<Model>>;

fn model_views(slots: &[ModelSlot]) -> impl ExactSizeIterator<Item = &Model> + Clone {
  let catalog = BUILT_IN_CATALOG.models();
  slots
    .iter()
    .enumerate()
    .map(move |(index, slot)| slot.as_deref().unwrap_or_else(|| &catalog[index]))
}

fn xai_subscription_model(adapted: &mut Model) {
  adapted.api = Api::parse("openai-responses");
  adapted.base_url = "https://api.x.ai/v1".to_string();
  if adapted.thinking_level_map.is_none() {
    let ladder = eukhe_ai::models::registry_rule_ladder(adapted).unwrap_or_else(|| {
      ModelThinkingLevel::ALL
        .iter()
        .map(|&level| (level, None))
        .collect()
    });
    adapted.thinking_level_map = Some(ladder);
  }
  adapted.compat = Some(ModelCompat::from_kind(CompatKind::OpenAiResponses(
    OpenAiResponsesCompat {
      send_session_id_header: None,
      supports_long_cache_retention: Some(false),
    },
  )));
}

impl ModelRegistry {
  pub fn create(auth: AuthStorage, models_json_path: impl AsRef<Path>) -> Self {
    let (config, models, diagnostics) = compose(models_json_path.as_ref());
    Self::with_models(auth, config, models, diagnostics)
  }

  #[cfg(test)]
  pub(crate) fn in_memory(auth: AuthStorage) -> Self {
    Self::with_models(
      auth,
      ModelsConfig::default(),
      built_in_models(Vec::new()),
      Vec::new(),
    )
  }

  fn with_models(
    auth: AuthStorage,
    config: ModelsConfig,
    models: Vec<ModelSlot>,
    diagnostics: Vec<String>,
  ) -> Self {
    let mut registry = Self {
      auth,
      models,
      config,
      diagnostics,
    };
    registry.apply_subscription_model_adaptations();
    registry
  }

  #[must_use]
  pub fn diagnostics(&self) -> &[String] {
    &self.diagnostics
  }

  #[must_use]
  pub fn built_in_catalog_fallback() -> Option<&'static BundledCatalogFallback> {
    BUILT_IN_CATALOG.bundled_fallback()
  }

  #[must_use]
  pub fn built_in_catalog_models() -> &'static [Model] {
    BUILT_IN_CATALOG.models()
  }

  pub fn get_all(&self) -> impl ExactSizeIterator<Item = &Model> + Clone {
    model_views(&self.models)
  }

  fn filter_per_provider<'a>(
    &self,
    models: impl Iterator<Item = &'a Model>,
    keep: impl Fn(&Self, &Model) -> bool,
  ) -> Vec<&'a Model> {
    let mut kept_by_provider: HashMap<&str, bool> = HashMap::new();
    models
      .filter(|model| {
        *kept_by_provider
          .entry(model.provider.as_str())
          .or_insert_with(|| keep(self, model))
      })
      .collect()
  }

  pub fn get_available(&self) -> Vec<&Model> {
    self.filter_per_provider(self.get_all(), Self::has_configured_auth)
  }

  pub fn get_rlm_searchable_models(&self) -> Vec<&Model> {
    self.filter_per_provider(self.get_available().into_iter(), |registry, model| {
      !registry.provider_auth_expired(&model.provider)
    })
  }

  pub fn has_configured_auth(&self, model: &Model) -> bool {
    self.auth.has_auth(&model.provider)
      || self
        .config
        .providers
        .get(&model.provider)
        .is_some_and(ProviderConfig::has_request_auth)
  }

  pub fn get_provider_auth_status(
    &self,
    provider: &str,
  ) -> crate::providers::auth::types::AuthStatus {
    self.auth.get_auth_status(provider)
  }

  pub(crate) fn provider_auth_expired(&self, provider: &str) -> bool {
    let status = self.get_provider_auth_status(provider);
    status.source == Some(crate::providers::auth::types::AuthSource::Stale)
  }

  fn provider_models_mut<'a>(
    &'a mut self,
    provider: &'a str,
  ) -> impl Iterator<Item = &'a mut Model> + 'a {
    let catalog = BUILT_IN_CATALOG.models();
    self
      .models
      .iter_mut()
      .enumerate()
      .filter_map(move |(index, slot)| {
        let model = slot.as_deref().unwrap_or_else(|| &catalog[index]);
        if model.provider != provider {
          return None;
        }
        let owned = slot.get_or_insert_with(|| Box::new(catalog[index].clone()));
        Some(owned.as_mut())
      })
  }

  fn apply_subscription_model_adaptations(&mut self) {
    let copilot_credential = self
      .auth
      .get_all()
      .credential(crate::providers::auth::GITHUB_COPILOT_PROVIDER_ID);
    if let Some(AuthCredential::Oauth {
      access,
      enterprise_url,
      ..
    }) = copilot_credential
    {
      let base_url = eukhe_ai::auth::oauth::get_github_copilot_base_url(
        Some(&access),
        enterprise_url.as_deref(),
      );
      for model in self.provider_models_mut(crate::providers::auth::GITHUB_COPILOT_PROVIDER_ID) {
        model.base_url.clone_from(&base_url);
      }
    }
    let xai_stored = matches!(
      self
        .auth
        .get_all()
        .credential(crate::providers::auth::XAI_PROVIDER_ID),
      Some(AuthCredential::Oauth { .. })
    ) && self
      .auth
      .get_auth_status(crate::providers::auth::XAI_PROVIDER_ID)
      .source
      == Some(crate::providers::auth::types::AuthSource::Stored);
    if xai_stored {
      for model in self.provider_models_mut(crate::providers::auth::XAI_PROVIDER_ID) {
        xai_subscription_model(model);
      }
    }
  }

  pub fn get_api_key_and_headers(&mut self, model: &Model) -> ResolvedRequestAuth {
    let failure = |error: String| ResolvedRequestAuth {
      ok: false,
      error: Some(error),
      ..ResolvedRequestAuth::default()
    };
    let stored = self
      .auth
      .get_api_key_with_source_token(&model.provider, false);
    let config = self.config.providers.get(&model.provider);
    let api_key = stored
      .api_key
      .or_else(|| config.and_then(ProviderConfig::configured_api_key));
    if let (None, Some(refresh_error)) = (&api_key, stored.refresh_error) {
      return failure(format!("{refresh_error}\n\n{LOGIN_EXPIRED_REPORT}"));
    }
    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    if let Some(config) = config {
      let configured = config.headers.iter().chain(config.model_headers(&model.id));
      headers.extend(configured.flatten().map(|(k, v)| (k.clone(), v.clone())));
      match config.bearer_header(&model.provider, api_key.as_deref()) {
        Ok(bearer) => headers.extend(bearer),
        Err(error) => return failure(error.to_string()),
      }
    }
    if let Some(model_headers) = &model.headers {
      headers.extend(model_headers.clone());
    }
    ResolvedRequestAuth {
      ok: true,
      api_key,
      headers: (!headers.is_empty()).then_some(headers),
      error: None,
    }
  }
}

fn built_in_models(refreshed: Vec<Model>) -> Vec<ModelSlot> {
  let count = BUILT_IN_CATALOG.models().len();
  let mut slots = Vec::with_capacity(count + refreshed.len());
  slots.resize_with(count, || None);
  slots.extend(refreshed.into_iter().map(|model| Some(Box::new(model))));
  slots
}

type ProviderLayer = Result<(Vec<(usize, Model)>, Vec<Model>), ProviderError>;

fn compose(models_json: &Path) -> (ModelsConfig, Vec<ModelSlot>, Vec<String>) {
  let compiled = eukhe_models::transports::compiled_models();
  let ModelsJsonLoad {
    mut config,
    mut diagnostics,
  } = ModelsConfig::load(models_json, &|provider| {
    compiled.iter().any(|model| model.provider == provider)
  });
  let refreshed = models_json.parent().map_or_default(|agent_dir| {
    super::refresh::overlay_catalog_models(agent_dir, BUILT_IN_CATALOG.models())
  });
  let mut models = built_in_models(refreshed);
  let built_in_count = models.len();
  config.providers.retain(|provider_id, provider| {
    let layer = provider_layer(provider_id, provider, &models[..built_in_count], compiled);
    let (rewritten, custom) = match layer {
      Ok(layer) => layer,
      Err(source) => {
        diagnostics.push(ModelsJsonError::Provider {
          id: provider_id.clone(),
          source,
        });
        return false;
      }
    };
    for (index, model) in rewritten {
      models[index] = Some(Box::new(model));
    }
    for model in custom {
      let index = model_views(&models).position(|entry| model_key(entry) == model_key(&model));
      let slot = Some(Box::new(model));
      if let Some(index) = index {
        models[index] = slot;
      } else {
        models.push(slot);
      }
    }
    true
  });
  let diagnostics = diagnostics.iter().map(ToString::to_string).collect();
  (config, models, diagnostics)
}

fn provider_layer(
  provider_id: &str,
  provider: &ProviderConfig,
  built_in: &[ModelSlot],
  compiled: &[Model],
) -> ProviderLayer {
  let mut rewritten = Vec::new();
  for (index, slot) in model_views(built_in).enumerate() {
    if slot.provider == provider_id && provider.rewrites(&slot.id) {
      let model = provider.rewrite_built_in(slot)?;
      let mut view = registry_view(&model, provider)?;
      view.int = slot.int;
      view.tps = slot.tps;
      rewritten.push((index, view));
    }
  }
  let defaults = compiled
    .iter()
    .find(|model| model.provider == provider_id)
    .map(|model| (model.api.as_str(), model.base_url.as_str()));
  let custom = provider
    .custom_models(provider_id, defaults)?
    .iter()
    .map(|model| registry_view(model, provider))
    .collect::<Result<_, _>>()?;
  Ok((rewritten, custom))
}

fn registry_view(
  model: &eukhe_types::pi_ai::Model,
  provider: &ProviderConfig,
) -> Result<Model, ProviderError> {
  let mut view = eukhe_models::pi_ai_model::registry_model(model)?;
  view.max_tokens_explicit = provider.configures_max_tokens(&model.id);
  Ok(view)
}

#[cfg(test)]
mod tests;
