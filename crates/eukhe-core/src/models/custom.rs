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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RequestDedupConfig {
  Lasting,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ModelsConfig {
  pub providers: BTreeMap<String, ProviderConfig>,
}

#[derive(Debug, Default)]
pub(crate) struct ModelsJsonLoad {
  pub config: ModelsConfig,
  pub diagnostics: Vec<ModelsJsonError>,
}

impl ModelsJsonLoad {
  fn failed(diagnostic: ModelsJsonError) -> Self {
    Self {
      config: ModelsConfig::default(),
      diagnostics: vec![diagnostic],
    }
  }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ModelsJsonError {
  #[error("models.json could not be read ({}): {source}", path.display())]
  Unreadable {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("models.json is not valid JSON: {0}")]
  InvalidJson(#[source] serde_json::Error),
  #[error("models.json is not a JSON object")]
  NotAnObject,
  #[error("models.json \"providers\" is not a JSON object")]
  ProvidersNotAnObject,
  #[error("models.json providers.{id}: {source}")]
  Provider {
    id: String,
    #[source]
    source: ProviderError,
  },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ProviderError {
  #[error("{0}")]
  Schema(#[source] serde_json::Error),
  #[error(
        "must specify \"baseUrl\", \"headers\", \"compat\", \"modelOverrides\", \"models\", or \"requestDedup\"."
    )]
  NothingConfigured,
  #[error("\"baseUrl\" is required when defining custom models.")]
  MissingBaseUrl,
  #[error("\"apiKey\" is required when defining custom models.")]
  MissingApiKey,
  #[error("model {model}: no \"api\" specified. Set at provider or model level.")]
  MissingApi { model: String },
  #[error("model missing \"id\"")]
  MissingModelId,
  #[error("model {model}: invalid contextWindow")]
  InvalidContextWindow { model: String },
  #[error("model {model}: invalid maxTokens")]
  InvalidMaxTokens { model: String },
  #[error(transparent)]
  Model(#[from] ModelBuildError),
  #[error(transparent)]
  RegistryForm(#[from] ConversionError),
  #[error(transparent)]
  BaseModels(Thrown),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ModelBuildError {
  #[error("{0}")]
  BuiltInUnserializable(#[source] serde_json::Error),
  #[error("a built-in model did not serialize to an object")]
  BuiltInNotAnObject,
  #[error("Provider {provider}, model {id}: {source}")]
  InvalidModel {
    provider: String,
    id: String,
    #[source]
    source: serde_json::Error,
  },
}

#[derive(Debug, thiserror::Error)]
#[error("No API key found for \"{provider}\"")]
pub(crate) struct MissingBearerKey {
  pub provider: String,
}

impl ModelsConfig {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderOrigin {
  BuiltIn,
  Custom,
}

impl ProviderConfig {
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

  pub(crate) fn rewrites(&self, model_id: &str) -> bool {
    self.base_url.is_some() || self.compat.is_some() || self.model_override(model_id).is_some()
  }

  fn model_override(&self, model_id: &str) -> Option<&ModelOverride> {
    self.model_overrides.as_ref()?.get(model_id)
  }

  pub(crate) fn configures_max_tokens(&self, model_id: &str) -> bool {
    match self.definition(model_id) {
      Some(definition) => definition.max_tokens.is_some(),
      None => self
        .model_override(model_id)
        .is_some_and(|over| over.max_tokens.is_some()),
    }
  }

  pub(crate) fn definition(&self, model_id: &str) -> Option<&ModelDefinition> {
    self
      .models
      .iter()
      .flatten()
      .rev()
      .find(|definition| definition.id == model_id)
  }

  /// # Errors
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

  /// # Errors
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

  pub(crate) fn configured_api_key(&self) -> Option<String> {
    self.api_key.as_deref().and_then(resolve_config_value)
  }

  pub(crate) fn authenticates_with_headers(&self) -> bool {
    self
      .headers
      .as_ref()
      .is_some_and(|headers| !headers.is_empty())
      && !self.auth_header.unwrap_or(false)
  }

  pub(crate) fn has_request_auth(&self) -> bool {
    self.authenticates_with_headers() || self.configured_api_key().is_some()
  }

  /// # Errors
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

  pub(crate) fn model_headers(&self, model_id: &str) -> Option<&BTreeMap<String, String>> {
    match self.definition(model_id) {
      Some(definition) => definition.headers.as_ref(),
      None => self.model_override(model_id)?.headers.as_ref(),
    }
  }
}

impl ModelOverride {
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
mod tests {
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
    assert_eq!(
      kept(ModelsConfig::parse(document, &|p| p == "custom")),
      (vec!["custom".to_owned()], Vec::new())
    );
  }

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
          "models.json providers.bad: \"apiKey\" is required when defining custom models."
            .to_owned(),
          "models.json providers.typed: invalid type: string \"not a list\", expected a sequence"
            .to_owned(),
        ]
      )
    );
  }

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

  #[test]
  fn a_custom_model_takes_the_limits_it_leaves_out_from_the_catalog_model_of_its_id() {
    let catalog = crate::models::ModelRegistry::built_in_catalog_models()
      .iter()
      .find(|model| !model.id.starts_with('@'))
      .unwrap();
    let reference = crate::models::reference::limits(&catalog.id).unwrap();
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
    assert_eq!(
      merged
        .thinking_level_map
        .unwrap()
        .get(&ModelThinkingLevel::Xhigh),
      Some(&Some("xhigh".to_owned()))
    );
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
}
