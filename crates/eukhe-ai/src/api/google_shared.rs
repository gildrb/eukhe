#[cfg(test)]
mod facts_tests;
pub(crate) mod genai;
mod messages;
mod options;
mod stream;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::future::Future;
use std::sync::Arc;

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{
  JsonObject, JsonValue, Model, ModelThinkingLevel, StopReason, ThinkingLevel, Tool,
};
use serde_json::json;

use super::constrained_sampling::StrictPlan;
use crate::models::{clamp_thinking_level, thinking_level_map};
use crate::quirks::Quirks;
use crate::utils::diagnostics::{ErrorObject, Thrown};
use crate::utils::provider_retry::{retry_provider_request, ProviderRetryOptions};

pub use messages::convert_messages;
pub use options::google_thinking_budget;
pub(crate) use options::{pi_headers, simple_request_options, GoogleRequestOptions};
pub(crate) use stream::{run_google_stream, GENERATIVE_AI, VERTEX};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GoogleApiThinkingLevel {
  #[serde(rename = "THINKING_LEVEL_UNSPECIFIED")]
  ThinkingLevelUnspecified,
  #[serde(rename = "MINIMAL")]
  Minimal,
  #[serde(rename = "LOW")]
  Low,
  #[serde(rename = "MEDIUM")]
  Medium,
  #[serde(rename = "HIGH")]
  High,
}

impl GoogleApiThinkingLevel {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::ThinkingLevelUnspecified => "THINKING_LEVEL_UNSPECIFIED",
      Self::Minimal => "MINIMAL",
      Self::Low => "LOW",
      Self::Medium => "MEDIUM",
      Self::High => "HIGH",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedGoogleThinkingLevel {
  Minimal = 0,
  Low = 1,
  Medium = 2,
  High = 3,
}

impl ResolvedGoogleThinkingLevel {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Minimal => "minimal",
      Self::Low => "low",
      Self::Medium => "medium",
      Self::High => "high",
    }
  }
}

/// # Errors
pub fn resolve_google_thinking_level(
  model: &Model,
  level: ThinkingLevel,
) -> Result<ResolvedGoogleThinkingLevel, Thrown> {
  let default = Cow::Borrowed(level.as_str());
  let (resolved, mapped) = match thinking_level_map(model)
    .and_then(|map| map.get(&ModelThinkingLevel::from(level)))
    .map(Option::as_deref)
  {
    Some(Some(value)) => (Cow::Owned(value.to_lowercase()), value),
    Some(None) => (default, "null"),
    None => (default, "undefined"),
  };
  match resolved.as_ref() {
    "minimal" => Ok(ResolvedGoogleThinkingLevel::Minimal),
    "low" => Ok(ResolvedGoogleThinkingLevel::Low),
    "medium" => Ok(ResolvedGoogleThinkingLevel::Medium),
    "high" => Ok(ResolvedGoogleThinkingLevel::High),
    _ => Err(
      ErrorObject::new(format!(
        "Unsupported Google thinking level mapping for {}/{}: {} -> {mapped}",
        model.provider,
        model.id,
        level.as_str()
      ))
      .thrown(),
    ),
  }
}

#[must_use]
pub fn uses_google_thinking_level(model: &Model) -> bool {
  eukhe_bend::rules::model_facts::flag(Quirks::of(model).google_thinking_level(), false)
}

#[must_use]
pub const fn to_google_thinking_level(
  level: ResolvedGoogleThinkingLevel,
) -> GoogleApiThinkingLevel {
  match level {
    ResolvedGoogleThinkingLevel::Minimal => GoogleApiThinkingLevel::Minimal,
    ResolvedGoogleThinkingLevel::Low => GoogleApiThinkingLevel::Low,
    ResolvedGoogleThinkingLevel::Medium => GoogleApiThinkingLevel::Medium,
    ResolvedGoogleThinkingLevel::High => GoogleApiThinkingLevel::High,
  }
}

/// # Errors
pub fn get_disabled_google_thinking_config(model: &Model) -> Result<JsonValue, Thrown> {
  if let Some(fallback) = uses_google_thinking_level(model)
    .then(|| clamp_thinking_level(model, ModelThinkingLevel::Off).reasoning())
    .flatten()
  {
    let resolved = resolve_google_thinking_level(model, fallback)?;
    return Ok(json!({ "thinkingLevel": to_google_thinking_level(resolved) }));
  }
  Ok(json!({ "includeThoughts": false, "thinkingBudget": 0 }))
}

#[must_use]
pub fn is_thinking_part(thought: Option<&JsonValue>, _thought_signature: Option<&str>) -> bool {
  thought == Some(&JsonValue::Bool(true))
}

#[must_use]
pub fn retain_thought_signature(
  existing: Option<String>,
  incoming: Option<&str>,
) -> Option<String> {
  incoming
    .filter(|value| !value.is_empty())
    .map(str::to_owned)
    .or(existing)
}

fn is_valid_thought_signature(signature: &str) -> bool {
  let body = signature.trim_end_matches('=');
  let padding = signature.len() - body.len();
  !body.is_empty()
    && signature.len().is_multiple_of(4)
    && padding <= 2
    && body
      .bytes()
      .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
}

#[must_use]
pub fn requires_tool_call_id(model: &Model) -> bool {
  eukhe_bend::rules::model_facts::flag(Quirks::of(model).google_tool_call_ids(), false)
}

fn supports_multimodal_function_response(model: &Model) -> bool {
  eukhe_bend::rules::model_facts::flag(
    Quirks::of(model).google_multimodal_function_response(),
    true,
  )
}

const JSON_SCHEMA_META_DECLARATIONS: [&str; 8] = [
  "$schema",
  "$id",
  "$anchor",
  "$dynamicAnchor",
  "$vocabulary",
  "$comment",
  "$defs",
  "definitions",
];

fn sanitize_for_open_api(schema: &JsonValue) -> JsonValue {
  let JsonValue::Object(object) = schema else {
    return schema.clone();
  };
  JsonValue::Object(
    object
      .iter()
      .filter(|(key, _)| !JSON_SCHEMA_META_DECLARATIONS.contains(&key.as_str()))
      .map(|(key, value)| (key.clone(), sanitize_for_open_api(value)))
      .collect(),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSchemaField {
  ParametersJsonSchema,
  Parameters,
}

/// # Errors
pub fn convert_tools(
  tools: &[Tool],
  field: ToolSchemaField,
  strict_plan: &StrictPlan,
) -> Result<Option<Vec<JsonValue>>, Thrown> {
  Ok(google_tools(tools, field, strict_plan)?.map(|(tools, _)| tools))
}

fn google_tools(
  tools: &[Tool],
  field: ToolSchemaField,
  strict_plan: &StrictPlan,
) -> Result<Option<(Vec<JsonValue>, bool)>, Thrown> {
  if tools.is_empty() {
    return Ok(None);
  }
  let mut any_strict = false;
  let mut declarations = Vec::with_capacity(tools.len());
  for tool in tools {
    let (strict, parameters) = strict_plan.parameters(tool)?;
    any_strict |= strict;
    let mut declaration = JsonObject::new();
    declaration.insert("name".into(), tool.name.clone().into());
    declaration.insert("description".into(), tool.description.clone().into());
    match field {
      ToolSchemaField::Parameters => {
        declaration.insert("parameters".into(), sanitize_for_open_api(&parameters));
      }
      ToolSchemaField::ParametersJsonSchema => {
        declaration.insert("parametersJsonSchema".into(), parameters);
      }
    }
    declarations.push(JsonValue::Object(declaration));
  }
  let mut group = JsonObject::new();
  group.insert(
    "functionDeclarations".into(),
    JsonValue::Array(declarations),
  );
  Ok(Some((vec![JsonValue::Object(group)], any_strict)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionCallingConfigMode {
  Auto,
  None,
  Any,
  Validated,
}

impl FunctionCallingConfigMode {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Auto => "AUTO",
      Self::None => "NONE",
      Self::Any => "ANY",
      Self::Validated => "VALIDATED",
    }
  }
}

#[must_use]
pub fn map_tool_choice(choice: &str) -> FunctionCallingConfigMode {
  match choice {
    "none" => FunctionCallingConfigMode::None,
    "any" => FunctionCallingConfigMode::Any,
    _ => FunctionCallingConfigMode::Auto,
  }
}

/// # Errors
pub fn resolve_google_function_calling_mode(
  tools: &[Tool],
  tool_choice: Option<&str>,
  strict_plan: &StrictPlan,
) -> Result<Option<FunctionCallingConfigMode>, Thrown> {
  let mut use_strict_mode = false;
  for tool in tools {
    if strict_plan.resolve(tool, None)? == Some(true) {
      use_strict_mode = true;
      break;
    }
  }
  Ok(function_calling_mode(tool_choice, use_strict_mode))
}

fn function_calling_mode(
  tool_choice: Option<&str>,
  use_strict_mode: bool,
) -> Option<FunctionCallingConfigMode> {
  let choice = tool_choice
    .filter(|choice| !choice.is_empty())
    .map(map_tool_choice);
  if use_strict_mode && matches!(choice, None | Some(FunctionCallingConfigMode::Auto)) {
    return Some(FunctionCallingConfigMode::Validated);
  }
  choice
}

/// # Errors
pub fn map_stop_reason(reason: &str) -> Result<StopReason, Thrown> {
  match reason {
    "STOP" => Ok(StopReason::Stop),
    "MAX_TOKENS" => Ok(StopReason::Length),
    "BLOCKLIST"
    | "PROHIBITED_CONTENT"
    | "SPII"
    | "SAFETY"
    | "IMAGE_SAFETY"
    | "IMAGE_PROHIBITED_CONTENT"
    | "IMAGE_RECITATION"
    | "IMAGE_OTHER"
    | "RECITATION"
    | "FINISH_REASON_UNSPECIFIED"
    | "OTHER"
    | "LANGUAGE"
    | "MALFORMED_FUNCTION_CALL"
    | "UNEXPECTED_TOOL_CALL"
    | "TOO_MANY_TOOL_CALLS"
    | "NO_IMAGE" => Ok(StopReason::Error),
    other => Err(ErrorObject::new(format!("Unhandled stop reason: {other}")).thrown()),
  }
}

#[derive(Debug, Clone, Default)]
pub struct GoogleRetryOptions {
  pub max_retries: Option<u32>,
  pub max_retry_delay_ms: Option<f64>,
  pub signal: Option<AbortSignal>,
}

/// # Errors
pub async fn retry_google_request<T, F, Fut>(
  mut request: F,
  options: Option<&GoogleRetryOptions>,
) -> Result<T, Thrown>
where
  F: FnMut() -> Fut,
  Fut: Future<Output = Result<T, Thrown>>,
{
  let retry_options = ProviderRetryOptions {
    max_retries: options.and_then(|options| options.max_retries),
    max_retry_delay_ms: options.and_then(|options| options.max_retry_delay_ms),
    signal: options.and_then(|options| options.signal.clone()),
    no_retry_statuses: Vec::new(),
  };
  retry_provider_request(
    || {
      let attempt = request();
      async move { attempt.await.map_err(add_missing_headers) }
    },
    &retry_options,
  )
  .await
}

fn add_missing_headers(error: Thrown) -> Thrown {
  match error.downcast_ref::<ErrorObject>() {
    Some(object) if object.status.is_some() && object.headers.is_none() => {
      let mut object = object.clone();
      object.headers = Some(None);
      Arc::new(object)
    }
    Some(_) | None => error,
  }
}
