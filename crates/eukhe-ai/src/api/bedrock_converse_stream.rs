#![allow(clippy::result_large_err)]

mod client;
mod client_config;
pub(crate) mod convert;
mod credentials;
mod event_stream_codec;
mod events;
mod retry;
mod shape_codec;
mod sigv4;
mod smithy_schema;

use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageEvent, DiagnosticKind, DoneReason, JsonObject, JsonValue,
  Model, StopReason, ThinkingBudgets, ThinkingLevel, ToolChoice, TranscriptContext,
};
use serde::Deserialize;

pub use client_config::{AwsCredentials, BedrockClientConfig, BedrockRequestHandler};
pub use convert::{map_thinking_level_to_effort, supports_prompt_caching};
pub(crate) use credentials::js_date_parse;

use self::client::{BedrockFailure, SendRequest, StreamItem, StreamValue};
use self::events::{handle_metadata, StreamBlocks};
use super::cache_breakpoints::{excess_breakpoints_error, placed_marks};
use super::lazy::lazy_stream;
use super::simple_options::{adjust_max_tokens_for_thinking, build_base_options, clamp_reasoning};
use super::ProviderStreams;
use crate::quirks::Quirks;
use crate::types::{ProviderStreamOptions, SimpleStreamOptions, StreamOptions};
use crate::utils::diagnostics::{
  append_assistant_message_diagnostic, error_name, type_error, AssistantMessageDiagnostic,
  ErrorObject, Thrown, ThrownValue,
};
use crate::utils::error_body::provider_error_display;
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::headers::provider_headers_to_record;
use crate::utils::js::{js_to_string, js_trim, js_truthy, json_stringify, utf16_len};
use crate::utils::stream_failure::{
  stream_failure_from_stop_reason, ProviderError, ProviderHttpError,
};
use crate::utils::text::split_system_prompt;
use crate::utils::transcript::{
  collapse_system_messages, get_current_tools, get_initial_system_message,
};
use crate::utils::wire_type::{parse_tag, wire_tag};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum StreamMember {
  MessageStart,
  ContentBlockStart,
  ContentBlockDelta,
  ContentBlockStop,
  MessageStop,
  Metadata,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum Role {
  User,
  Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BedrockThinkingDisplay {
  Summarized,
  Omitted,
}

impl BedrockThinkingDisplay {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Summarized => "summarized",
      Self::Omitted => "omitted",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BedrockToolChoice {
  Auto,
  Any,
  None,
  Tool { name: String },
}

impl<'de> Deserialize<'de> for BedrockToolChoice {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Wire {
      Mode(String),
      Tool {
        #[serde(rename = "type")]
        kind: String,
        name: String,
      },
    }
    match Wire::deserialize(deserializer)? {
      Wire::Mode(mode) => match mode.as_str() {
        "auto" => Ok(Self::Auto),
        "any" => Ok(Self::Any),
        "none" => Ok(Self::None),
        other => Err(serde::de::Error::custom(format!(
          "unknown tool choice \"{other}\""
        ))),
      },
      Wire::Tool { kind, name } if kind == "tool" => Ok(Self::Tool { name }),
      Wire::Tool { kind, .. } => Err(serde::de::Error::custom(format!(
        "unknown tool choice type \"{kind}\""
      ))),
    }
  }
}

#[derive(Clone, Default)]
pub(crate) struct BedrockOptions {
  pub(crate) stream: StreamOptions,
  pub(crate) region: Option<String>,
  pub(crate) profile: Option<String>,
  pub(crate) tool_choice: Option<BedrockToolChoice>,
  pub(crate) reasoning: Option<ThinkingLevel>,
  pub(crate) thinking_budgets: Option<ThinkingBudgets>,
  pub(crate) interleaved_thinking: Option<bool>,
  pub(crate) thinking_display: Option<BedrockThinkingDisplay>,
  pub(crate) request_metadata: Option<JsonValue>,
  pub(crate) bearer_token: Option<String>,
}

fn extra_option<T: for<'de> Deserialize<'de>>(
  extra: &mut JsonObject,
  key: &str,
) -> Result<Option<T>, Thrown> {
  match extra.remove(key) {
    None | Some(JsonValue::Null) => Ok(None),
    Some(value) => serde_json::from_value(value)
      .map(Some)
      .map_err(|error| type_error(format!("Invalid Bedrock option \"{key}\": {error}"))),
  }
}

fn insert_if_some(map: &mut JsonObject, key: &str, value: Option<impl Into<JsonValue>>) {
  if let Some(value) = value {
    map.insert(key.to_owned(), value.into());
  }
}

impl BedrockOptions {
  fn from_provider_options(options: ProviderStreamOptions) -> Result<Self, Thrown> {
    let ProviderStreamOptions { stream, mut extra } = options;
    let reasoning: Option<String> = extra_option(&mut extra, "reasoning")?;
    let reasoning = match reasoning.as_deref() {
      None | Some("") => None,
      Some(level) => Some(
        serde_json::from_value(JsonValue::String(level.to_owned()))
          .map_err(|error| type_error(format!("Invalid Bedrock option \"reasoning\": {error}")))?,
      ),
    };
    Ok(Self {
      stream,
      region: extra_option(&mut extra, "region")?,
      profile: extra_option(&mut extra, "profile")?,
      tool_choice: extra_option(&mut extra, "toolChoice")?,
      reasoning,
      thinking_budgets: extra_option(&mut extra, "thinkingBudgets")?,
      interleaved_thinking: extra_option(&mut extra, "interleavedThinking")?,
      thinking_display: extra_option(&mut extra, "thinkingDisplay")?,
      request_metadata: extra_option(&mut extra, "requestMetadata")?,
      bearer_token: extra_option(&mut extra, "bearerToken")?,
    })
  }
}

/// # Errors
pub fn client_config(
  model: &Model,
  options: &ProviderStreamOptions,
) -> Result<BedrockClientConfig, Thrown> {
  let options = BedrockOptions::from_provider_options(options.clone())?;
  client_config::resolve_client_config(model, &options)
    .map_err(|error| ErrorObject::new(error.to_string()).thrown())
}

fn bedrock_error_prefix(name: &str) -> &str {
  match name {
    "InternalServerException" => "Internal server error",
    "ModelStreamErrorException" => "Model stream error",
    "ValidationException" => "Validation error",
    "ThrottlingException" => "Throttling error",
    "ServiceUnavailableException" => "Service unavailable",
    other => other,
  }
}

const BEDROCK_DATA_RETENTION_DOCS_URL: &str =
  "https://docs.aws.amazon.com/bedrock/latest/userguide/data-retention.html";

const MAX_BEDROCK_DIAGNOSTIC_VALUE_CHARS: usize = 200;

fn format_bedrock_error(failure: &BedrockFailure) -> String {
  let (error, service_exception) = match failure {
    BedrockFailure::Sdk(error) => (
      error.to_error_object().thrown(),
      error.service_exception.then_some(error.name.as_str()),
    ),
    BedrockFailure::Thrown(thrown) => (thrown.clone(), None),
  };
  let core = provider_error_display(&error, None);
  let data_retention_hint = if core.to_lowercase().contains("data retention mode") {
    format!(" See {BEDROCK_DATA_RETENTION_DOCS_URL} for supported data retention modes.")
  } else {
    String::new()
  };
  match service_exception {
    Some(name) => format!(
      "{}: {core}{data_retention_hint}",
      bedrock_error_prefix(name)
    ),
    None => format!("{core}{data_retention_hint}"),
  }
}

fn normalize_diagnostic_value(value: Option<&str>) -> Option<String> {
  let trimmed = js_trim(value?);
  let length = utf16_len(trimmed);
  (length > 0 && length <= MAX_BEDROCK_DIAGNOSTIC_VALUE_CHARS).then(|| trimmed.to_owned())
}

fn append_bedrock_failure_diagnostic(
  output: &mut AssistantMessage,
  failure: &BedrockFailure,
  fallback_request_id: Option<&str>,
) {
  let (status, name, request_id) = match failure {
    BedrockFailure::Sdk(error) => {
      let metadata = error.metadata.as_ref();
      (
        metadata.and_then(|metadata| metadata.http_status_code),
        Some(error.name.clone()),
        metadata.and_then(|metadata| metadata.request_id.clone()),
      )
    }
    BedrockFailure::Thrown(thrown) => {
      let status = thrown
        .downcast_ref::<ErrorObject>()
        .and_then(|error| error.metadata_http_status_code.as_ref())
        .and_then(JsonValue::as_u64)
        .and_then(|status| u16::try_from(status).ok());
      let name = (!thrown.is::<ThrownValue>()).then(|| error_name(thrown.as_ref()));
      (status, name, None)
    }
  };
  let mut details = JsonObject::new();
  insert_if_some(&mut details, "status", status);
  insert_if_some(
    &mut details,
    "errorCode",
    name
      .filter(|name| name.ends_with("Exception"))
      .and_then(|name| normalize_diagnostic_value(Some(&name))),
  );
  insert_if_some(
    &mut details,
    "requestId",
    normalize_diagnostic_value(request_id.as_deref())
      .or_else(|| fallback_request_id.map(str::to_owned)),
  );
  if details.is_empty() {
    return;
  }
  append_assistant_message_diagnostic(
    output,
    AssistantMessageDiagnostic {
      kind: DiagnosticKind::BedrockResponseFailure,
      error: None,
      details: Some(details),
    },
  );
}

fn provider_error(
  failure: &BedrockFailure,
  error_message: &str,
  stop_reason_failure: Option<&str>,
  request_id: Option<&str>,
) -> ProviderError {
  match failure {
    BedrockFailure::Sdk(error) if error.service_exception => {
      ProviderError::Http(ProviderHttpError {
        message: error_message.to_owned(),
        status: None,
        body: None,
        headers: std::collections::HashMap::new(),
        request_id: error
          .metadata
          .as_ref()
          .and_then(|metadata| metadata.request_id.clone())
          .or_else(|| request_id.map(str::to_owned)),
        sdk_name: Some(error.name.clone()),
        retry_after_ms: None,
        provider_error_type: None,
      })
    }
    BedrockFailure::Thrown(_) if stop_reason_failure.is_some() => ProviderError::StreamFailure(
      stream_failure_from_stop_reason(stop_reason_failure, request_id),
    ),
    BedrockFailure::Sdk(_) | BedrockFailure::Thrown(_) => {
      ProviderError::Message(error_message.to_owned())
    }
  }
}

fn error(message: impl Into<String>) -> BedrockFailure {
  BedrockFailure::Thrown(ErrorObject::new(message).thrown())
}

fn build_command_input(
  model: &Model,
  context: &TranscriptContext,
  options: &BedrockOptions,
) -> Result<JsonObject, BedrockFailure> {
  let quirks = Quirks::of(model);
  let env = options.stream.request.env.as_ref();
  let supports_strict_mode = model
    .compat
    .as_ref()
    .and_then(|compat| compat.as_bedrock())
    .and_then(|compat| compat.supports_strict_mode)
    .unwrap_or_else(|| quirks.strict_tools().unwrap_or(false));
  let cache_retention = super::resolve_cache_retention(options.stream.cache_retention, env);
  let inference_max_tokens = options
    .stream
    .max_tokens
    .or_else(|| convert::is_anthropic_claude_model(model).then_some(model.max_tokens));
  let messages = context.messages();
  let (system_prefix, system_tail) = split_system_prompt(
    get_initial_system_message(messages),
    options.stream.system_cache_breakpoint.as_deref(),
  );
  let converted = convert::convert_messages(messages, model, cache_retention, env)?;
  let system = convert::build_system_prompt(
    &system_prefix,
    &system_tail,
    model,
    cache_retention,
    env,
    placed_marks(&converted, "cachePoint"),
  );
  let mut inference_config = JsonObject::new();
  insert_if_some(&mut inference_config, "maxTokens", inference_max_tokens);
  insert_if_some(
    &mut inference_config,
    "temperature",
    options.stream.temperature,
  );
  let mut tool_config = convert::convert_tool_config(
    &get_current_tools(messages),
    options.tool_choice.as_ref(),
    crate::api::constrained_sampling::StrictSupport {
      supported: supports_strict_mode,
      cap: quirks.strict_cap(),
    },
  )
  .map_err(|error| BedrockFailure::Thrown(error.into()))?;
  let mut fields = convert::build_additional_model_request_fields(model, options);
  if let Some(config) = tool_config.as_mut().and_then(JsonValue::as_object_mut) {
    let forced = options.tool_choice.as_ref().is_some_and(|choice| {
      matches!(
        choice,
        BedrockToolChoice::Any | BedrockToolChoice::Tool { .. }
      )
    });
    if forced && !thinking_disabled(&quirks, model, options.reasoning) {
      if prefix_bound(&quirks) {
        config.insert("toolChoice".to_owned(), serde_json::json!({ "auto": {} }));
      } else {
        fields = None;
      }
    }
  }

  let mut input = JsonObject::new();
  input.insert("modelId".to_owned(), model.id.as_ref().into());
  input.insert("messages".to_owned(), JsonValue::Array(converted));
  insert_if_some(&mut input, "system", system.map(JsonValue::Array));
  input.insert(
    "inferenceConfig".to_owned(),
    JsonValue::Object(inference_config),
  );
  insert_if_some(&mut input, "toolConfig", tool_config);
  insert_if_some(&mut input, "additionalModelRequestFields", fields);
  insert_if_some(
    &mut input,
    "requestMetadata",
    options.request_metadata.clone(),
  );
  Ok(input)
}

struct StreamRun<'a> {
  model: &'a Model,
  options: &'a BedrockOptions,
  output: AssistantMessage,
  blocks: StreamBlocks,
  target: &'a AssistantMessageEventStream,
  response_request_id: Option<String>,
}

impl StreamRun<'_> {
  async fn run(&mut self, context: &TranscriptContext) -> Result<DoneReason, BedrockFailure> {
    let config = client_config::resolve_client_config(self.model, self.options)
      .map_err(|proxy_error| error(proxy_error.to_string()))?;
    let custom_headers =
      provider_headers_to_record(&[self.options.stream.request.headers.as_ref()]);
    let command_input = JsonValue::Object(build_command_input(self.model, context, self.options)?);
    let command_input = self
      .options
      .stream
      .request
      .apply_payload(self.model, command_input)
      .await?;
    let empty = JsonObject::new();
    let input = command_input.as_object().unwrap_or(&empty);
    let model_id = match input.get("modelId") {
      None | Some(JsonValue::Null) => {
        return Err(error("No value provided for input HTTP label: modelId."));
      }
      Some(model_id) => js_to_string(model_id),
    };
    let body = json_stringify(&JsonValue::Object(shape_codec::serialize_struct(
      smithy_schema::REQUEST,
      false,
      input,
    )));

    let mut response = client::send(SendRequest {
      model: self.model,
      model_id,
      config: &config,
      body,
      custom_headers: custom_headers.as_ref(),
      on_response: self.options.stream.request.on_response.as_ref(),
      signal: self.options.stream.request.signal.as_ref(),
      max_retries: self.options.stream.request.max_retries,
    })
    .await?;
    self.response_request_id = normalize_diagnostic_value(response.request_id.as_deref());

    let mut next = response.first;
    while let Some(item) = next {
      if let Some(on_event) = &self.options.stream.on_provider_stream_event {
        on_event(&item.to_json(), self.model).await?;
      }
      self.apply_event(item)?;
      next = response.tail.read_item().await?;
    }

    super::finish_checks(
      &self.output,
      self.options.stream.request.aborted(),
      "Bedrock stream ended without a stop reason",
    )
    .map_err(BedrockFailure::Thrown)
  }

  fn apply_event(&mut self, item: StreamItem) -> Result<(), BedrockFailure> {
    let data = match item.value {
      StreamValue::Exception(error, _) => return Err(BedrockFailure::Sdk(error)),
      StreamValue::Data(data) => data,
    };
    if !js_truthy(&data) {
      return Ok(());
    }
    let empty = JsonObject::new();
    let event = data.as_object().unwrap_or(&empty);
    match parse_tag(&item.member) {
      Some(StreamMember::MessageStart) => {
        if wire_tag(&data, "role") != Some(Role::Assistant) {
          return Err(error(
            "Unexpected assistant message start but got user message start instead",
          ));
        }
        self
          .target
          .push_partial(&self.output, |partial| AssistantMessageEvent::Start {
            partial,
          });
      }
      Some(StreamMember::ContentBlockStart) => {
        self
          .blocks
          .handle_content_block_start(event, &mut self.output, self.target);
      }
      Some(StreamMember::ContentBlockDelta) => {
        self
          .blocks
          .handle_content_block_delta(event, &mut self.output, self.target);
      }
      Some(StreamMember::ContentBlockStop) => {
        self
          .blocks
          .handle_content_block_stop(event, &mut self.output, self.target);
      }
      Some(StreamMember::MessageStop) => {
        let raw = event
          .get("stopReason")
          .filter(|reason| !reason.is_null())
          .map(js_to_string);
        let (stop_reason, error_message) = convert::map_stop_reason(raw.as_deref());
        self.output.raw_stop_reason = raw;
        self.output.stop_reason = stop_reason;
        if let Some(message) = error_message {
          self.output.error_message = Some(message);
        }
      }
      Some(StreamMember::Metadata) => {
        handle_metadata(event, self.model, &mut self.output);
      }
      None => {}
    }
    Ok(())
  }
}

#[must_use]
pub fn stream(
  model: &Model,
  context: &TranscriptContext,
  options: ProviderStreamOptions,
) -> AssistantMessageEventStream {
  let options = match BedrockOptions::from_provider_options(options) {
    Ok(options) => options,
    Err(thrown) => return lazy_stream(model, async move { Err(thrown) }),
  };
  let normalized_context = collapse_system_messages(context.clone());
  if convert::supports_prompt_caching(model, options.stream.request.env.as_ref()) {
    if let Some(error_stream) = excess_breakpoints_error(model, normalized_context.messages()) {
      return error_stream;
    }
  }
  let target = AssistantMessageEventStream::new();
  let model = model.clone();
  let events = target.clone();
  tokio::spawn(async move {
    let mut run = StreamRun {
      model: &model,
      options: &options,
      output: crate::api::pending_message(&model, "bedrock-converse-stream".into()),
      blocks: StreamBlocks::default(),
      target: &events,
      response_request_id: None,
    };
    let result = run.run(&normalized_context).await;
    let StreamRun {
      mut output,
      blocks,
      response_request_id,
      ..
    } = run;
    blocks.finalize(&mut output);
    let result = result.map_err(|failure| {
      super::RequestFailure::new(
        options.stream.request.aborted(),
        format_bedrock_error(&failure),
        |message| {
          append_bedrock_failure_diagnostic(&mut output, &failure, response_request_id.as_deref());
          let stop_reason_failure = output
            .raw_stop_reason
            .as_deref()
            .filter(|_| output.stop_reason == StopReason::Error);
          provider_error(
            &failure,
            message,
            stop_reason_failure,
            response_request_id.as_deref(),
          )
        },
      )
    });
    events.settle(
      &model,
      model.api.as_str(),
      output,
      result,
      super::StreamEnd::EventOnly,
    );
  });
  target
}

fn prefix_bound(quirks: &Quirks<'_>) -> bool {
  quirks.thinking_block_binding() == Some(true)
}

pub(crate) fn thinking_disabled(
  quirks: &Quirks<'_>,
  model: &Model,
  reasoning: Option<ThinkingLevel>,
) -> bool {
  model.reasoning && reasoning.is_none() && quirks.disabled_thinking() == Some(true)
}

pub(crate) fn keeps_forced_tool_choice(model: &Model, reasoning: Option<ThinkingLevel>) -> bool {
  let quirks = Quirks::of(model);
  !prefix_bound(&quirks) || thinking_disabled(&quirks, model, reasoning)
}

#[must_use]
// The by-value options are the `StreamSimpleFn` signature.
#[allow(clippy::needless_pass_by_value)]
pub fn stream_simple(
  model: &Model,
  context: &TranscriptContext,
  options: SimpleStreamOptions,
) -> AssistantMessageEventStream {
  let mut base = build_base_options(model, context, Some(&options), None);
  let mut extra = JsonObject::new();
  let tool_choice = options.tool_choice.as_ref().map(|choice| match choice {
    ToolChoice::Auto => JsonValue::from("auto"),
    ToolChoice::None => JsonValue::from("none"),
    ToolChoice::Required => JsonValue::from("any"),
    ToolChoice::Tool(name) => serde_json::json!({ "type": "tool", "name": name }),
  });
  insert_if_some(&mut extra, "toolChoice", tool_choice);
  let Some(reasoning) = options.reasoning else {
    return stream(
      model,
      context,
      ProviderStreamOptions {
        stream: base,
        extra,
      },
    );
  };
  extra.insert(
    "reasoning".to_owned(),
    serde_json::to_value(reasoning).unwrap_or(JsonValue::Null),
  );

  let mut thinking_budgets = options.thinking_budgets.clone();
  if convert::budget_thinking(model) {
    let adjusted = adjust_max_tokens_for_thinking(
      model,
      context,
      options.stream.max_tokens,
      reasoning,
      options.thinking_budgets.as_ref(),
    );
    base.max_tokens = Some(adjusted.max_tokens);
    let budget = adjusted.thinking_budget;
    if budget == 0 {
      extra.remove("reasoning");
    }
    let mut budgets = thinking_budgets.take().unwrap_or_default();
    match clamp_reasoning(Some(reasoning)) {
      Some(ThinkingLevel::Minimal) => budgets.minimal = Some(budget),
      Some(ThinkingLevel::Low) => budgets.low = Some(budget),
      Some(ThinkingLevel::Medium) => budgets.medium = Some(budget),
      Some(ThinkingLevel::High | ThinkingLevel::Xhigh | ThinkingLevel::Max) | None => {
        budgets.high = Some(budget);
      }
    }
    thinking_budgets = Some(budgets);
  }
  insert_if_some(
    &mut extra,
    "thinkingBudgets",
    thinking_budgets.map(|budgets| serde_json::to_value(budgets).unwrap_or(JsonValue::Null)),
  );
  stream(
    model,
    context,
    ProviderStreamOptions {
      stream: base,
      extra,
    },
  )
}

#[must_use]
pub fn streams() -> ProviderStreams {
  ProviderStreams::immediate(stream, stream_simple)
}

#[cfg(test)]
mod tests {
  use super::client::SdkError;
  use super::*;

  #[test]
  fn formats_service_exceptions_with_prefixes() {
    let mut error = SdkError::plain("ValidationException", "bad");
    error.service_exception = true;
    assert_eq!(
      format_bedrock_error(&BedrockFailure::Sdk(error)),
      "Validation error: bad"
    );
    let mut error = SdkError::plain("FooException", "data retention mode 'x'");
    error.service_exception = true;
    assert_eq!(
            format_bedrock_error(&BedrockFailure::Sdk(error)),
            format!("FooException: data retention mode 'x' See {BEDROCK_DATA_RETENTION_DOCS_URL} for supported data retention modes.")
        );
    assert_eq!(
      format_bedrock_error(&BedrockFailure::Sdk(SdkError::plain(
        "Error",
        "socket hang up"
      ))),
      "socket hang up"
    );
  }

  #[test]
  fn normalizes_diagnostic_values() {
    assert_eq!(
      normalize_diagnostic_value(Some("  id ")),
      Some("id".to_owned())
    );
    assert_eq!(normalize_diagnostic_value(Some("   ")), None);
    assert_eq!(normalize_diagnostic_value(Some(&"R".repeat(201))), None);
  }
}
