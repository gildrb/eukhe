use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use eukhe_ai::utils::diagnostics::Thrown;
use eukhe_models::pi_ai_model::ConversionError;
use eukhe_types::pi_ai::Model;

use crate::auth::resolve_config_value::resolve_config_value;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ModelCostConfig {
  pub input: Option<f64>,
  pub output: Option<f64>,
  pub cache_read: Option<f64>,
  pub cache_write: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ModelDefinition {
  pub id: String,
  pub name: Option<String>,
  pub api: Option<String>,
  pub base_url: Option<String>,
  pub reasoning: Option<bool>,
  pub thinking_level_map: Option<BTreeMap<String, Option<String>>>,
  pub input: Option<Vec<String>>,
  pub cost: Option<ModelCostConfig>,
  pub context_window: Option<u64>,
  pub max_tokens: Option<u64>,
  pub headers: Option<BTreeMap<String, String>>,
  pub compat: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ModelOverride {
  pub name: Option<String>,
  pub reasoning: Option<bool>,
  pub thinking_level_map: Option<BTreeMap<String, Option<String>>>,
  pub input: Option<Vec<String>>,
  pub cost: Option<ModelCostConfig>,
  pub context_window: Option<u64>,
  pub max_tokens: Option<u64>,
  pub headers: Option<BTreeMap<String, String>>,
  pub compat: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ProviderConfig {
  pub name: Option<String>,
  pub base_url: Option<String>,
  pub api_key: Option<String>,
  pub api: Option<String>,
  pub headers: Option<BTreeMap<String, String>>,
  pub compat: Option<Value>,
  pub auth_header: Option<bool>,
  pub models: Option<Vec<ModelDefinition>>,
  pub model_overrides: Option<BTreeMap<String, ModelOverride>>,
  pub request_dedup: Option<RequestDedupConfig>,
}

/// `requestDedup`: the principal's declaration that the provider drops
/// every repeat of a model request's `Idempotency-Key`, whenever it comes.
/// The one value is `"lasting"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RequestDedupConfig {
  Lasting,
}

/// The parsed and validated models.json document.
#[derive(Debug, Clone, Default)]
pub(crate) struct ModelsConfig {
  pub providers: BTreeMap<String, ProviderConfig>,
}

/// What one read of models.json gives: every good `providers.<id>` entry,
/// and one diagnostic for each bad entry. A bad entry drops only that
/// provider. A file that cannot be read or parsed is one diagnostic and
/// no providers. A missing file is the empty document.
#[derive(Debug, Default)]
pub(crate) struct ModelsJsonLoad {
  pub config: ModelsConfig,
  pub diagnostics: Vec<ModelsJsonError>,
}

impl ModelsJsonLoad {
  /// The load of a file that gives no providers, for `diagnostic`.
  fn failed(diagnostic: ModelsJsonError) -> Self {
    Self {
      config: ModelsConfig::default(),
      diagnostics: vec![diagnostic],
    }
  }
}

/// A models.json diagnostic: the file gives no providers, or one
/// `providers.<id>` entry is dropped.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ModelsJsonError {
  /// The file is there, but it cannot be read.
  #[error("models.json could not be read ({}): {source}", path.display())]
  Unreadable {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  /// The file (comments and trailing commas stripped) is not JSON.
  #[error("models.json is not valid JSON: {0}")]
  InvalidJson(#[source] serde_json::Error),
  /// The document is not a JSON object.
  #[error("models.json is not a JSON object")]
  NotAnObject,
  /// The document's `providers` is not a JSON object.
  #[error("models.json \"providers\" is not a JSON object")]
  ProvidersNotAnObject,
  /// The entry `providers.<id>` is dropped.
  #[error("models.json providers.{id}: {source}")]
  Provider {
    id: String,
    #[source]
    source: ProviderError,
  },
}

/// Why one models.json `providers.<id>` entry does not load or compose.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ProviderError {
  /// The entry does not match the provider schema.
  #[error("{0}")]
  Schema(#[source] serde_json::Error),
  /// The entry configures nothing.
  #[error(
        "must specify \"baseUrl\", \"headers\", \"compat\", \"modelOverrides\", \"models\", or \"requestDedup\"."
    )]
  NothingConfigured,
  /// A custom provider defines models without `baseUrl`.
  #[error("\"baseUrl\" is required when defining custom models.")]
  MissingBaseUrl,
  /// A custom provider defines models without `apiKey`.
  #[error("\"apiKey\" is required when defining custom models.")]
  MissingApiKey,
  /// A custom provider's model has no `api` at either level.
  #[error("model {model}: no \"api\" specified. Set at provider or model level.")]
  MissingApi { model: String },
  /// A model definition has an empty `id`.
  #[error("model missing \"id\"")]
  MissingModelId,
  /// A model definition sets `contextWindow` to 0.
  #[error("model {model}: invalid contextWindow")]
  InvalidContextWindow { model: String },
  /// A model definition sets `maxTokens` to 0.
  #[error("model {model}: invalid maxTokens")]
  InvalidMaxTokens { model: String },
  /// A composed model is not a valid model.
  #[error(transparent)]
  Model(#[from] ModelBuildError),
  /// A composed model has no registry form.
  #[error(transparent)]
  RegistryForm(#[from] ConversionError),
  /// The built-in provider's models could not be listed.
  #[error(transparent)]
  BaseModels(Thrown),
}

/// Why composing a model from models.json fails.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ModelBuildError {
  /// A built-in model did not serialize.
  #[error("{0}")]
  BuiltInUnserializable(#[source] serde_json::Error),
  /// A built-in model serialized to a JSON value other than an object.
  #[error("a built-in model did not serialize to an object")]
  BuiltInNotAnObject,
  /// The composed wire JSON is not a valid model.
  #[error("Provider {provider}, model {id}: {source}")]
  InvalidModel {
    provider: String,
    id: String,
    #[source]
    source: serde_json::Error,
  },
}

/// `authHeader` is set, and no API key resolved for the provider.
#[derive(Debug, thiserror::Error)]
#[error("No API key found for \"{provider}\"")]
pub(crate) struct MissingBearerKey {
  pub provider: String,
}

impl ModelsConfig {
  /// Read, parse, and validate `path`, one provider entry at a time.
  /// `is_built_in` answers whether a provider id has built-in models
  /// (those providers may add models without `baseUrl`/`apiKey`).
  pub(crate) fn load(path: &Path, is_built_in: &dyn Fn(&str) -> bool) -> ModelsJsonLoad {
    match std::fs::read_to_string(path) {
      Ok(content) => Self::parse(&content, is_built_in),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => ModelsJsonLoad::default(),
      Err(source) => ModelsJsonLoad::failed(ModelsJsonError::Unreadable {
        path: path.to_path_buf(),
        source,
      }),
    }
  }

  /// [`Self::load`] of the file text `content`.
  fn parse(content: &str, is_built_in: &dyn Fn(&str) -> bool) -> ModelsJsonLoad {
    let document: Value = match serde_json::from_str(&strip_json_comments(content)) {
      Ok(document) => document,
      Err(error) => return ModelsJsonLoad::failed(ModelsJsonError::InvalidJson(error)),
    };
    let Value::Object(mut document) = document else {
      return ModelsJsonLoad::failed(ModelsJsonError::NotAnObject);
    };
    let Some(entries) = document.remove("providers") else {
      return ModelsJsonLoad::default();
    };
    let Value::Object(entries) = entries else {
      return ModelsJsonLoad::failed(ModelsJsonError::ProvidersNotAnObject);
    };
    let mut load = ModelsJsonLoad::default();
    for (id, entry) in entries {
      let origin = if is_built_in(&id) {
        ProviderOrigin::BuiltIn
      } else {
        ProviderOrigin::Custom
      };
      let checked = serde_json::from_value::<ProviderConfig>(entry)
        .map_err(ProviderError::Schema)
        .and_then(|provider| provider.validate(origin).map(|()| provider));
      match checked {
        Ok(provider) => {
          load.config.providers.insert(id, provider);
        }
        Err(source) => load
          .diagnostics
          .push(ModelsJsonError::Provider { id, source }),
      }
    }
    load
  }
}

/// Whether a provider id has built-in models: a provider with built-in
/// models may add models without `baseUrl` and `apiKey`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderOrigin {
  BuiltIn,
  Custom,
}

impl ProviderConfig {
  /// TS `validateConfig` for one provider entry: the semantic checks
  /// beyond the schema.
  fn validate(&self, origin: ProviderOrigin) -> Result<(), ProviderError> {
    let models = self.models.as_deref().unwrap_or_default();
    let has_model_overrides = self
      .model_overrides
      .as_ref()
      .is_some_and(|overrides| !overrides.is_empty());
    let entry_error = if models.is_empty() {
      (self.base_url.is_none()
        && self.headers.is_none()
        && self.compat.is_none()
        && !has_model_overrides
        && self.request_dedup.is_none())
      .then_some(ProviderError::NothingConfigured)
    } else {
      (origin == ProviderOrigin::Custom)
        .then(|| {
          self
            .base_url
            .is_none()
            .then_some(ProviderError::MissingBaseUrl)
            .or_else(|| {
              self
                .api_key
                .is_none()
                .then_some(ProviderError::MissingApiKey)
            })
        })
        .flatten()
    };
    entry_error
      .or_else(|| {
        models
          .iter()
          .find_map(|model| self.model_error(model, origin))
      })
      .map_or(Ok(()), Err)
  }

  /// The first check one model definition fails, in `validate`'s order.
  fn model_error(&self, model: &ModelDefinition, origin: ProviderOrigin) -> Option<ProviderError> {
    (self.api.is_none() && model.api.is_none() && origin == ProviderOrigin::Custom)
      .then(|| ProviderError::MissingApi {
        model: model.id.clone(),
      })
      .or_else(|| model.id.is_empty().then_some(ProviderError::MissingModelId))
      .or_else(|| {
        (model.context_window == Some(0)).then(|| ProviderError::InvalidContextWindow {
          model: model.id.clone(),
        })
      })
      .or_else(|| {
        (model.max_tokens == Some(0)).then(|| ProviderError::InvalidMaxTokens {
          model: model.id.clone(),
        })
      })
  }

  /// Whether [`Self::rewrite_built_in`] changes the built-in model
  /// `model_id`.
  pub(crate) fn rewrites(&self, model_id: &str) -> bool {
    self.base_url.is_some() || self.compat.is_some() || self.model_override(model_id).is_some()
  }

  fn model_override(&self, model_id: &str) -> Option<&ModelOverride> {
    self.model_overrides.as_ref()?.get(model_id)
  }

  /// Whether models.json configures `maxTokens` for `model_id` (a
  /// definition or an override): configuration, not catalog data.
  pub(crate) fn configures_max_tokens(&self, model_id: &str) -> bool {
    if let Some(definition) = self.definition(model_id) {
      definition.max_tokens.is_some()
    } else {
      self
        .model_override(model_id)
        .is_some_and(|over| over.max_tokens.is_some())
    }
  }

  /// The last definition of `model_id` (later definitions replace
  /// earlier ones).
  pub(crate) fn definition(&self, model_id: &str) -> Option<&ModelDefinition> {
    self
      .models
      .iter()
      .flatten()
      .rev()
      .find(|definition| definition.id == model_id)
  }

  /// A built-in model with this provider's `baseUrl` and `compat` and its
  /// `modelOverrides` entry deep-merged in.
  ///
  /// # Errors
  ///
  /// The rewritten model is not a valid model.
  pub(crate) fn rewrite_built_in(&self, model: &impl Serialize) -> Result<Model, ModelBuildError> {
    let Value::Object(mut object) =
      serde_json::to_value(model).map_err(ModelBuildError::BuiltInUnserializable)?
    else {
      return Err(ModelBuildError::BuiltInNotAnObject);
    };
    set_field(&mut object, "baseUrl", self.base_url.as_ref());
    merge_compat(&mut object, self.compat.as_ref());
    let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
    if let Some(over) = self.model_override(id) {
      over.apply(&mut object);
    }
    model_from(object)
  }

  /// The custom models this provider defines (later definitions of an id
  /// replace earlier ones). `defaults` is the provider's built-in
  /// `(api, baseUrl)`; a definition that resolves neither is skipped.
  ///
  /// # Errors
  ///
  /// A definition is not a valid model.
  pub(crate) fn custom_models(
    &self,
    provider_id: &str,
    defaults: Option<(&str, &str)>,
  ) -> Result<Vec<Model>, ModelBuildError> {
    let mut models: Vec<Model> = Vec::new();
    let (default_api, default_url) = defaults.unzip();
    let provider_api = self.api.as_deref().or(default_api);
    let provider_url = self.base_url.as_deref().or(default_url);
    for definition in self.models.iter().flatten() {
      let api = definition.api.as_deref().or(provider_api);
      let base_url = definition.base_url.as_deref().or(provider_url);
      let (Some(api), Some(base_url)) = (api, base_url) else {
        continue;
      };
      let default_cost = ModelCostConfig::default();
      let cost = definition.cost.as_ref().unwrap_or(&default_cost);
      let mut object = Map::new();
      object.insert("id".to_owned(), json!(definition.id));
      object.insert(
        "name".to_owned(),
        json!(definition.name.as_ref().unwrap_or(&definition.id)),
      );
      object.insert("api".to_owned(), json!(api));
      object.insert("provider".to_owned(), json!(provider_id));
      object.insert("baseUrl".to_owned(), json!(base_url));
      object.insert(
        "reasoning".to_owned(),
        json!(definition.reasoning.unwrap_or(false)),
      );
      set_field(
        &mut object,
        "thinkingLevelMap",
        definition.thinking_level_map.as_ref(),
      );
      object.insert("input".to_owned(), inputs(definition.input.as_deref()));
      object.insert(
        "cost".to_owned(),
        json!({
            "input": cost.input.unwrap_or(0.0),
            "output": cost.output.unwrap_or(0.0),
            "cacheRead": cost.cache_read.unwrap_or(0.0),
            "cacheWrite": cost.cache_write.unwrap_or(0.0),
        }),
      );
      // A limit the definition leaves out is the limit of the
      // built-in catalog model the id names, else the default.
      let reference =
        super::reference::limits(&definition.id).unwrap_or(super::reference::ReferenceLimits {
          context_window: 128_000,
          max_tokens: 16_384,
        });
      object.insert(
        "contextWindow".to_owned(),
        json!(definition
          .context_window
          .unwrap_or(reference.context_window)),
      );
      object.insert(
        "maxTokens".to_owned(),
        json!(definition.max_tokens.unwrap_or(reference.max_tokens)),
      );
      set_field(
        &mut object,
        "headers",
        definition.headers.as_ref().filter(|h| !h.is_empty()),
      );
      merge_compat(&mut object, self.compat.as_ref());
      let model = model_from(object)?;
      if let Some(existing) = models.iter_mut().find(|entry| entry.id == model.id) {
        *existing = model;
      } else {
        models.push(model);
      }
    }
    Ok(models)
  }

  /// The configured `apiKey`, resolved (`!command`, environment variable
  /// name, or literal). Blocking: a command key runs the command.
  pub(crate) fn configured_api_key(&self) -> Option<String> {
    self.api_key.as_deref().and_then(resolve_config_value)
  }

  /// Whether the configured headers alone authenticate the provider:
  /// non-empty headers, and no `authHeader` (which needs a key).
  pub(crate) fn authenticates_with_headers(&self) -> bool {
    self
      .headers
      .as_ref()
      .is_some_and(|headers| !headers.is_empty())
      && !self.auth_header.unwrap_or(false)
  }

  /// The models.json request auth of the provider: the configured `apiKey`
  /// or the configured headers alone.
  pub(crate) fn has_request_auth(&self) -> bool {
    self.authenticates_with_headers() || self.configured_api_key().is_some()
  }

  /// Under `authHeader`, the `Authorization: Bearer <api_key>` header.
  ///
  /// # Errors
  ///
  /// `authHeader` is set and no API key resolved.
  pub(crate) fn bearer_header(
    &self,
    provider_id: &str,
    api_key: Option<&str>,
  ) -> Result<Option<(String, String)>, MissingBearerKey> {
    if !self.auth_header.unwrap_or(false) {
      return Ok(None);
    }
    let Some(api_key) = api_key else {
      return Err(MissingBearerKey {
        provider: provider_id.to_owned(),
      });
    };
    Ok(Some((
      "Authorization".to_owned(),
      format!("Bearer {api_key}"),
    )))
  }

  /// The model-level request headers models.json configures for
  /// `model_id`: its definition's, else its override's.
  pub(crate) fn model_headers(&self, model_id: &str) -> Option<&BTreeMap<String, String>> {
    if let Some(definition) = self.definition(model_id) {
      definition.headers.as_ref()
    } else {
      self.model_override(model_id)?.headers.as_ref()
    }
  }
}

impl ModelOverride {
  /// TS `applyModelOverride` over a model's wire JSON: scalar fields
  /// replace, the thinking-level map, cost, compat, and headers merge.
  fn apply(&self, object: &mut Map<String, Value>) {
    set_field(object, "name", self.name.as_ref());
    set_field(object, "reasoning", self.reasoning.as_ref());
    merge_fields(object, "thinkingLevelMap", self.thinking_level_map.as_ref());
    if let Some(input) = &self.input {
      object.insert("input".to_owned(), inputs(Some(input.as_slice())));
    }
    set_field(object, "contextWindow", self.context_window.as_ref());
    set_field(object, "maxTokens", self.max_tokens.as_ref());
    if let (Some(cost), Some(Value::Object(base))) = (&self.cost, object.get_mut("cost")) {
      for (field, value) in [
        ("input", cost.input),
        ("output", cost.output),
        ("cacheRead", cost.cache_read),
        ("cacheWrite", cost.cache_write),
      ] {
        set_field(base, field, value.as_ref());
      }
    }
    merge_compat(object, self.compat.as_ref());
    merge_fields(object, "headers", self.headers.as_ref());
  }
}

/// An omitted field leaves the original wire value untouched.
fn set_field<T: Serialize>(object: &mut Map<String, Value>, key: &str, value: Option<&T>) {
  if let Some(value) = value {
    object.insert(key.to_owned(), json!(value));
  }
}

fn merge_fields<T: Serialize>(
  object: &mut Map<String, Value>,
  key: &str,
  fields: Option<&BTreeMap<String, T>>,
) {
  if let Some(fields) = fields {
    merge_at(object, key, |merged| {
      merged.extend(
        fields
          .iter()
          .map(|(name, value)| (name.clone(), json!(value))),
      );
    });
  }
}

/// `object[key]` merged by `merge`, a missing or non-object value starting
/// from `{}`.
fn merge_at(
  object: &mut Map<String, Value>,
  key: &str,
  merge: impl FnOnce(&mut Map<String, Value>),
) {
  let mut merged = if let Some(Value::Object(existing)) = object.remove(key) {
    existing
  } else {
    Map::new()
  };
  merge(&mut merged);
  object.insert(key.to_owned(), Value::Object(merged));
}

/// TS `mergeCompat`: override fields win and the routing sub-objects merge.
/// A non-object override changes nothing.
fn merge_compat(object: &mut Map<String, Value>, over: Option<&Value>) {
  let Some(Value::Object(over)) = over else {
    return;
  };
  merge_at(object, "compat", |compat| {
    for (key, value) in over {
      let extended = matches!(key.as_str(), "openRouterRouting" | "vercelGatewayRouting")
        .then(|| {
          let (Some(Value::Object(existing)), Value::Object(incoming)) =
            (compat.get_mut(key), value)
          else {
            return false;
          };
          existing.extend(incoming.clone());
          true
        })
        .unwrap_or(false);
      if !extended {
        compat.insert(key.clone(), value.clone());
      }
    }
  });
}

/// The input modalities: anything but "image" is text; unset is text only.
fn inputs(values: Option<&[String]>) -> Value {
  values.map_or_else(
    || json!(["text"]),
    |items| {
      items
        .iter()
        .map(|item| json!(if item == "image" { "image" } else { "text" }))
        .collect()
    },
  )
}

fn model_from(object: Map<String, Value>) -> Result<Model, ModelBuildError> {
  let label = |key: &str| {
    object
      .get(key)
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_owned()
  };
  let (provider, id) = (label("provider"), label("id"));
  serde_json::from_value(Value::Object(object)).map_err(|source| ModelBuildError::InvalidModel {
    provider,
    id,
    source,
  })
}

/// Strip `//` line comments and trailing commas, leaving strings intact.
fn strip_json_comments(input: &str) -> String {
  let chars: Vec<char> = input.chars().collect();
  let uncommented = retain_outside_strings(&chars, |rest| {
    if rest.starts_with(&['/', '/']) {
      rest.iter().position(|&c| c == '\n').unwrap_or(rest.len())
    } else {
      0
    }
  });
  retain_outside_strings(&uncommented, |rest| {
    usize::from(
      rest[0] == ','
        && rest[1..]
          .iter()
          .find(|c| !c.is_whitespace())
          .is_some_and(|c| matches!(c, '}' | ']')),
    )
  })
  .into_iter()
  .collect()
}

/// `chars` without the runs `skip` marks outside JSON string literals: at
/// each position outside a string, `skip(rest)` is how many chars to drop.
fn retain_outside_strings(chars: &[char], skip: impl Fn(&[char]) -> usize) -> Vec<char> {
  let mut out = Vec::with_capacity(chars.len());
  let (mut index, mut in_string, mut escaped) = (0, false, false);
  while let Some(&c) = chars.get(index) {
    if in_string {
      in_string = escaped || c != '"';
      escaped = !escaped && c == '\\';
    } else {
      let dropped = skip(&chars[index..]);
      if dropped > 0 {
        index += dropped;
        continue;
      }
      in_string = c == '"';
    }
    out.push(c);
    index += 1;
  }
  out
}

#[cfg(test)]
#[path = "custom_tests.rs"]
mod tests;
