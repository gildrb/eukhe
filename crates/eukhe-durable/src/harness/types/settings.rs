use std::fmt;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::models::Models;
use eukhe_ai::types::DeferredRequest;
use eukhe_chord::context::Context;
use eukhe_types::pi_ai::{CacheRetention, IndexMap, JsonObject as PiJsonObject, Transport};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

use super::agent::EnvTarget;
use super::extension::Extension;
use super::registry::RegistryReader;
use crate::env::ExecutionEnv;
use crate::session::{SessionError, SessionResult, Tx};
use crate::types::ConversationRecord;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolExecutionMode {
  Parallel,
  Sequential,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum QueueMode {
  #[serde(rename = "all")]
  All,
  #[serde(rename = "one-at-a-time")]
  OneAtATime,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationStreamOptions {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub transport: Option<Transport>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "eukhe_types::pi_ai::js_number::option::serialize"
  )]
  pub timeout_ms: Option<f64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_retries: Option<u32>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "eukhe_types::pi_ai::js_number::option::serialize"
  )]
  pub max_retry_delay_ms: Option<f64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "eukhe_types::pi_ai::js_number::option::serialize"
  )]
  pub stream_idle_timeout_ms: Option<f64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub stream_repeat_limit: Option<u32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub headers: Option<IndexMap<String, String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub metadata: Option<PiJsonObject>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cache_retention: Option<CacheRetention>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    with = "deferred_serde"
  )]
  pub deferred: Option<DeferredRequest>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub force_tool: Option<ForcedTool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForcedTool {
  pub tool: String,
  pub retries: u32,
}

mod deferred_serde {
  use eukhe_ai::types::{DeferredRequest, DeferredWindow};
  use serde::{Deserialize, Deserializer, Serialize, Serializer};

  #[derive(Serialize, Deserialize)]
  #[serde(untagged)]
  enum Wire {
    Flag(bool),
    Window {
      #[serde(default, skip_serializing_if = "Option::is_none")]
      window: Option<DeferredWindow>,
    },
  }

  #[expect(
    clippy::ref_option,
    clippy::trivially_copy_pass_by_ref,
    reason = "serde `with` passes the field by reference"
  )]
  pub(super) fn serialize<S: Serializer>(
    value: &Option<DeferredRequest>,
    serializer: S,
  ) -> Result<S::Ok, S::Error> {
    value
      .map(|value| match value {
        DeferredRequest::Flag(flag) => Wire::Flag(flag),
        DeferredRequest::Window(window) => Wire::Window { window },
      })
      .serialize(serializer)
  }

  pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
  ) -> Result<Option<DeferredRequest>, D::Error> {
    Ok(
      Option::<Wire>::deserialize(deserializer)?.map(|wire| match wire {
        Wire::Flag(flag) => DeferredRequest::Flag(flag),
        Wire::Window { window } => DeferredRequest::Window(window),
      }),
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationRetryPolicy {
  pub enabled: bool,
  pub max_retries: u32,
  #[serde(serialize_with = "eukhe_types::pi_ai::js_number::serialize")]
  pub base_delay_ms: f64,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "eukhe_types::pi_ai::js_number::option::serialize"
  )]
  pub max_agent_delay_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PartialRetryPolicy {
  pub enabled: Option<bool>,
  pub max_retries: Option<u32>,
  pub base_delay_ms: Option<f64>,
  pub max_agent_delay_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionPolicy {
  pub enabled: bool,
  #[serde(serialize_with = "eukhe_types::pi_ai::js_number::serialize")]
  pub reserve_tokens: f64,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "eukhe_types::pi_ai::js_number::option::serialize"
  )]
  pub trigger_tokens: Option<f64>,
  #[serde(serialize_with = "eukhe_types::pi_ai::js_number::serialize")]
  pub keep_recent_tokens: f64,
  pub background: BackgroundMargin,
  #[serde(default)]
  pub token_count: ThresholdTokens,
  #[serde(
    default = "default_max_request_ms",
    serialize_with = "eukhe_types::pi_ai::js_number::serialize"
  )]
  pub max_request_ms: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThresholdTokens {
  #[default]
  #[serde(rename = "estimate")]
  Local,
  Provider,
}

impl BackgroundMargin {
  #[must_use]
  pub fn tokens(self, window: f64) -> f64 {
    match self {
      Self::Tokens(margin) => margin,
      Self::WindowPercent(percent) => window * percent / 100.0,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundMargin {
  Tokens(f64),
  WindowPercent(f64),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PartialCompactionPolicy {
  pub enabled: Option<bool>,
  pub reserve_tokens: Option<f64>,
  pub trigger_tokens: Option<f64>,
  pub keep_recent_tokens: Option<f64>,
  pub background: Option<BackgroundMargin>,
  pub token_count: Option<ThresholdTokens>,
  pub max_request_ms: Option<f64>,
}

pub const DEFAULT_TRIGGER_TOKENS: f64 = 150_000.0;
pub const DEFAULT_MAX_REQUEST_MS: f64 = 300_000.0;

#[must_use]
pub fn default_max_request_ms() -> f64 {
  DEFAULT_MAX_REQUEST_MS
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressPolicy {
  #[serde(serialize_with = "eukhe_types::pi_ai::js_number::serialize")]
  pub partial_interval_ms: f64,
  #[serde(serialize_with = "eukhe_types::pi_ai::js_number::serialize")]
  pub output_interval_ms: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PartialProgressPolicy {
  pub partial_interval_ms: Option<f64>,
  pub output_interval_ms: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct HarnessSettings {
  pub extensions: Option<Vec<Arc<Extension>>>,
  pub stream: Option<ConversationStreamOptions>,
  pub retry: Option<PartialRetryPolicy>,
  pub stream_retries: Option<u32>,
  pub compaction: Option<PartialCompactionPolicy>,
  pub progress: Option<PartialProgressPolicy>,
  pub tool_execution: Option<ToolExecutionMode>,
  pub steering_mode: Option<QueueMode>,
  pub follow_up_mode: Option<QueueMode>,
  pub context_retention_ms: Option<f64>,
  pub document_retention_ms: Option<f64>,
  pub max_tool_rounds: Option<u32>,
  pub request_resends: Option<u32>,
  pub privacy_anonymize_remote: Option<bool>,
  pub privacy_terms: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct Settings {
  pub extensions: Option<Vec<Arc<Extension>>>,
  pub stream: ConversationStreamOptions,
  pub retry: ConversationRetryPolicy,
  pub stream_retries: u32,
  pub compaction: CompactionPolicy,
  pub progress: ProgressPolicy,
  pub tool_execution: ToolExecutionMode,
  pub steering_mode: QueueMode,
  pub follow_up_mode: QueueMode,
  pub context_retention_ms: f64,
  pub document_retention_ms: f64,
  pub max_tool_rounds: NonZeroU32,
  pub request_resends: u32,
  pub privacy_anonymize_remote: bool,
  pub privacy_terms: Vec<String>,
}

pub trait HarnessSettingsSource: Send + Sync {
  fn current(&self) -> Arc<HarnessSettings>;
}

#[derive(Debug, Default)]
pub struct LiveSettings {
  current: Mutex<Arc<HarnessSettings>>,
}

impl LiveSettings {
  #[must_use]
  pub fn new(settings: HarnessSettings) -> Self {
    Self {
      current: Mutex::new(Arc::new(settings)),
    }
  }

  pub fn set(&self, settings: HarnessSettings) {
    *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(settings);
  }

  pub fn update(&self, edit: impl FnOnce(&mut HarnessSettings)) {
    let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
    edit(Arc::make_mut(&mut current));
  }
}

impl HarnessSettingsSource for LiveSettings {
  fn current(&self) -> Arc<HarnessSettings> {
    Arc::clone(&self.current.lock().unwrap_or_else(PoisonError::into_inner))
  }
}

pub type EnvFactory = Arc<
  dyn Fn(EnvTarget, &Context) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ExecutionEnv>>>>
    + Send
    + Sync,
>;

pub type ConversationCreated =
  Arc<dyn Fn(Tx, ConversationRecord) -> BoxFuture<'static, SessionResult<()>> + Send + Sync>;

pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

pub type ReportFn = Arc<dyn Fn(SessionError) + Send + Sync>;

pub type LostRequestCost = Arc<dyn Fn(&str) -> Option<u64> + Send + Sync>;

#[derive(Clone)]
pub struct HarnessOptions {
  pub models: Models,
  pub registry: Arc<dyn RegistryReader>,
  pub settings: Option<Arc<dyn HarnessSettingsSource>>,
  pub env: Option<EnvFactory>,
  pub conversation_created: Option<ConversationCreated>,
  pub now: Option<Clock>,
  pub on_report: Option<ReportFn>,
  pub lost_request_cost: Option<LostRequestCost>,
}

impl HarnessOptions {
  #[must_use]
  pub fn new(models: Models, registry: Arc<dyn RegistryReader>) -> Self {
    Self {
      models,
      registry,
      settings: None,
      env: None,
      conversation_created: None,
      now: None,
      on_report: None,
      lost_request_cost: None,
    }
  }
}

impl fmt::Debug for HarnessOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("HarnessOptions")
      .field(
        "settings",
        &self.settings.as_ref().map(|settings| settings.current()),
      )
      .field("env", &self.env.is_some())
      .field("conversation_created", &self.conversation_created.is_some())
      .field("now", &self.now.is_some())
      .field("on_report", &self.on_report.is_some())
      .field("lost_request_cost", &self.lost_request_cost.is_some())
      .finish_non_exhaustive()
  }
}

impl ConversationStreamOptions {
  pub(crate) fn simple_stream_options(&self) -> eukhe_ai::types::SimpleStreamOptions {
    let mut options = eukhe_ai::types::SimpleStreamOptions::default();
    let stream = &mut options.stream;
    stream.transport = self.transport;
    stream.request.timeout_ms = self.timeout_ms;
    stream.request.max_retries = self.max_retries;
    stream.request.max_retry_delay_ms = self.max_retry_delay_ms;
    stream.request.stream_idle_timeout_ms = self.stream_idle_timeout_ms;
    stream.request.stream_repeat_limit = self.stream_repeat_limit;
    stream.request.headers = self.headers.as_ref().map(|headers| {
      headers
        .iter()
        .map(|(name, value)| (name.clone(), Some(value.clone())))
        .collect()
    });
    stream.metadata.clone_from(&self.metadata);
    stream.cache_retention = self.cache_retention;
    options.deferred = self.deferred;
    options
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn old_policy_without_trigger_tokens_deserializes_as_legacy() {
    let policy = crate::harness::agent::DEFAULT_COMPACTION_POLICY;
    let mut value = serde_json::to_value(policy).expect("policy serializes");
    value
      .as_object_mut()
      .expect("policy object")
      .remove("triggerTokens");
    let restored: CompactionPolicy =
      serde_json::from_value(value).expect("old policy deserializes");
    assert_eq!(restored.trigger_tokens, None);
    assert_eq!(restored.reserve_tokens, policy.reserve_tokens);
  }
}
