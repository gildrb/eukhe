use std::sync::Arc;

use indexmap::IndexMap;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use super::compat::ModelCompat;
use super::settings::{
  ModelPromptCache, SamplingParams, SamplingParamsByThinkingLevel, ThinkingLevelMap,
};
use super::string_enum::string_enum;
use super::{Api, ClassifierApi, ImageApi, JsonValue, ProviderId};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCostRates {
  #[serde(serialize_with = "super::js_number::serialize")]
  pub input: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub output: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_read: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_write: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCostTier {
  #[serde(serialize_with = "super::js_number::serialize")]
  pub input: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub output: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_read: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_write: f64,
  pub input_tokens_above: u64,
}

impl ModelCostTier {
  #[must_use]
  pub const fn rates(&self) -> ModelCostRates {
    ModelCostRates {
      input: self.input,
      output: self.output,
      cache_read: self.cache_read,
      cache_write: self.cache_write,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCost {
  #[serde(serialize_with = "super::js_number::serialize")]
  pub input: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub output: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_read: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_write: f64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tiers: Option<Vec<ModelCostTier>>,
}

impl ModelCost {
  #[must_use]
  pub const fn rates(&self) -> ModelCostRates {
    ModelCostRates {
      input: self.input,
      output: self.output,
      cache_read: self.cache_read,
      cache_write: self.cache_write,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelImageResizeOptions {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_width: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_height: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_bytes: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub jpeg_quality: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelImageInputLimits {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub resize: Option<ModelImageResizeOptions>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_per_message: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_per_request: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInputLimits {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_request_bytes: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub images: Option<ModelImageInputLimits>,
}

string_enum! {
    pub enum Modality {
        Text => "text",
        Image => "image",
    }
}

string_enum! {
    pub enum ChatModelType {
        Chat => "chat",
    }
}

string_enum! {
    pub enum ModelType {
        Chat => "chat",
        Image => "image",
        Classifier => "classifier",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "ModelWire")]
pub struct Model {
  pub id: Arc<str>,
  pub name: Arc<str>,
  pub api: Api,
  pub provider: ProviderId,
  pub base_url: String,
  pub input: Vec<Modality>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input_limits: Option<ModelInputLimits>,
  pub cost: ModelCost,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub headers: Option<IndexMap<String, String>>,
  #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
  pub model_type: Option<ChatModelType>,
  pub reasoning: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_level_map: Option<ThinkingLevelMap>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub prompt_cache: Option<ModelPromptCache>,
  pub context_window: u64,
  pub max_tokens: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sampling_params: Option<SamplingParams>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sampling_params_by_thinking_level: Option<SamplingParamsByThinkingLevel>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub compat: Option<ModelCompat>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub featured: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelWire {
  id: String,
  name: String,
  api: Api,
  provider: ProviderId,
  base_url: String,
  input: Vec<Modality>,
  #[serde(default)]
  input_limits: Option<ModelInputLimits>,
  cost: ModelCost,
  #[serde(default)]
  headers: Option<IndexMap<String, String>>,
  #[serde(rename = "type", default)]
  model_type: Option<ChatModelType>,
  reasoning: bool,
  #[serde(default)]
  thinking_level_map: Option<ThinkingLevelMap>,
  #[serde(default)]
  prompt_cache: Option<ModelPromptCache>,
  context_window: u64,
  max_tokens: u64,
  #[serde(default)]
  sampling_params: Option<SamplingParams>,
  #[serde(default)]
  sampling_params_by_thinking_level: Option<SamplingParamsByThinkingLevel>,
  #[serde(default)]
  compat: Option<JsonValue>,
  #[serde(default)]
  featured: Option<bool>,
}

impl TryFrom<ModelWire> for Model {
  type Error = serde_json::Error;

  fn try_from(wire: ModelWire) -> Result<Self, Self::Error> {
    let compat = wire
      .compat
      .map(|value| ModelCompat::from_json(wire.api.as_str(), value))
      .transpose()?;
    Ok(Self {
      id: wire.id.into(),
      name: wire.name.into(),
      api: wire.api,
      provider: wire.provider,
      base_url: wire.base_url,
      input: wire.input,
      input_limits: wire.input_limits,
      cost: wire.cost,
      headers: wire.headers,
      model_type: wire.model_type,
      reasoning: wire.reasoning,
      thinking_level_map: wire.thinking_level_map,
      prompt_cache: wire.prompt_cache,
      context_window: wire.context_window,
      max_tokens: wire.max_tokens,
      sampling_params: wire.sampling_params,
      sampling_params_by_thinking_level: wire.sampling_params_by_thinking_level,
      compat,
      featured: wire.featured,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "image", rename_all = "camelCase")]
pub struct ImageModel {
  pub id: Arc<str>,
  pub name: Arc<str>,
  pub api: ImageApi,
  pub provider: ProviderId,
  pub base_url: String,
  pub input: Vec<Modality>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input_limits: Option<ModelInputLimits>,
  pub cost: ModelCost,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub headers: Option<IndexMap<String, String>>,
  pub output: Vec<Modality>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "classifier", rename_all = "camelCase")]
pub struct ClassifierModel {
  pub id: Arc<str>,
  pub name: Arc<str>,
  pub api: ClassifierApi,
  pub provider: ProviderId,
  pub base_url: String,
  pub input: Vec<Modality>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input_limits: Option<ModelInputLimits>,
  pub cost: ModelCost,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub headers: Option<IndexMap<String, String>>,
  pub context_window: u64,
}

// Mirrors the TS `AnyModel` union by value; chat models dominate catalogs.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum AnyModel {
  Chat(Model),
  Image(ImageModel),
  Classifier(ClassifierModel),
}

impl<'de> Deserialize<'de> for AnyModel {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let value = JsonValue::deserialize(deserializer)?;
    let model_type = match value.get("type") {
      None | Some(JsonValue::Null) => ModelType::Chat,
      Some(JsonValue::String(name)) => ModelType::parse(name)
        .ok_or_else(|| D::Error::custom(format!("unknown model type {name:?}")))?,
      Some(other) => return Err(D::Error::custom(format!("invalid model type {other}"))),
    };
    match model_type {
      ModelType::Chat => serde_json::from_value(value).map(Self::Chat),
      ModelType::Image => serde_json::from_value(value).map(Self::Image),
      ModelType::Classifier => serde_json::from_value(value).map(Self::Classifier),
    }
    .map_err(D::Error::custom)
  }
}

trait ModelRecord {
  fn id(&self) -> &str;
  fn name(&self) -> &str;
  fn api(&self) -> &str;
  fn provider(&self) -> &str;
  fn base_url(&self) -> &str;
  fn base_url_mut(&mut self) -> &mut String;
  fn input(&self) -> &[Modality];
  fn input_limits(&self) -> Option<&ModelInputLimits>;
  fn cost(&self) -> &ModelCost;
  fn headers(&self) -> Option<&IndexMap<String, String>>;
}

impl ModelRecord for Model {
  fn id(&self) -> &str {
    &self.id
  }
  fn name(&self) -> &str {
    &self.name
  }
  fn api(&self) -> &str {
    self.api.as_str()
  }
  fn provider(&self) -> &str {
    self.provider.as_str()
  }
  fn base_url(&self) -> &str {
    &self.base_url
  }
  fn base_url_mut(&mut self) -> &mut String {
    &mut self.base_url
  }
  fn input(&self) -> &[Modality] {
    &self.input
  }
  fn input_limits(&self) -> Option<&ModelInputLimits> {
    self.input_limits.as_ref()
  }
  fn cost(&self) -> &ModelCost {
    &self.cost
  }
  fn headers(&self) -> Option<&IndexMap<String, String>> {
    self.headers.as_ref()
  }
}

impl ModelRecord for ImageModel {
  fn id(&self) -> &str {
    &self.id
  }
  fn name(&self) -> &str {
    &self.name
  }
  fn api(&self) -> &str {
    self.api.as_str()
  }
  fn provider(&self) -> &str {
    self.provider.as_str()
  }
  fn base_url(&self) -> &str {
    &self.base_url
  }
  fn base_url_mut(&mut self) -> &mut String {
    &mut self.base_url
  }
  fn input(&self) -> &[Modality] {
    &self.input
  }
  fn input_limits(&self) -> Option<&ModelInputLimits> {
    self.input_limits.as_ref()
  }
  fn cost(&self) -> &ModelCost {
    &self.cost
  }
  fn headers(&self) -> Option<&IndexMap<String, String>> {
    self.headers.as_ref()
  }
}

impl ModelRecord for ClassifierModel {
  fn id(&self) -> &str {
    &self.id
  }
  fn name(&self) -> &str {
    &self.name
  }
  fn api(&self) -> &str {
    self.api.as_str()
  }
  fn provider(&self) -> &str {
    self.provider.as_str()
  }
  fn base_url(&self) -> &str {
    &self.base_url
  }
  fn base_url_mut(&mut self) -> &mut String {
    &mut self.base_url
  }
  fn input(&self) -> &[Modality] {
    &self.input
  }
  fn input_limits(&self) -> Option<&ModelInputLimits> {
    self.input_limits.as_ref()
  }
  fn cost(&self) -> &ModelCost {
    &self.cost
  }
  fn headers(&self) -> Option<&IndexMap<String, String>> {
    self.headers.as_ref()
  }
}

impl AnyModel {
  fn record(&self) -> &dyn ModelRecord {
    match self {
      Self::Chat(model) => model,
      Self::Image(model) => model,
      Self::Classifier(model) => model,
    }
  }

  fn record_mut(&mut self) -> &mut dyn ModelRecord {
    match self {
      Self::Chat(model) => model,
      Self::Image(model) => model,
      Self::Classifier(model) => model,
    }
  }

  #[must_use]
  pub const fn model_type(&self) -> ModelType {
    match self {
      Self::Chat(_) => ModelType::Chat,
      Self::Image(_) => ModelType::Image,
      Self::Classifier(_) => ModelType::Classifier,
    }
  }

  #[must_use]
  pub fn id(&self) -> &str {
    self.record().id()
  }

  #[must_use]
  pub fn name(&self) -> &str {
    self.record().name()
  }

  #[must_use]
  pub fn api(&self) -> &str {
    self.record().api()
  }

  #[must_use]
  pub fn provider(&self) -> &str {
    self.record().provider()
  }

  #[must_use]
  pub fn base_url(&self) -> &str {
    self.record().base_url()
  }

  pub fn set_base_url(&mut self, base_url: String) {
    *self.record_mut().base_url_mut() = base_url;
  }

  #[must_use]
  pub fn input(&self) -> &[Modality] {
    self.record().input()
  }

  #[must_use]
  pub fn input_limits(&self) -> Option<&ModelInputLimits> {
    self.record().input_limits()
  }

  #[must_use]
  pub fn cost(&self) -> &ModelCost {
    self.record().cost()
  }

  #[must_use]
  pub fn headers(&self) -> Option<&IndexMap<String, String>> {
    self.record().headers()
  }
}

impl From<Model> for AnyModel {
  fn from(model: Model) -> Self {
    Self::Chat(model)
  }
}

impl From<ImageModel> for AnyModel {
  fn from(model: ImageModel) -> Self {
    Self::Image(model)
  }
}

impl From<ClassifierModel> for AnyModel {
  fn from(model: ClassifierModel) -> Self {
    Self::Classifier(model)
  }
}
