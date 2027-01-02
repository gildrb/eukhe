use eukhe_bend::rules::model_facts;
use serde_json::json;

use super::constrained_sampling::create_grammar_tool_input_properties;
use super::insert_if_some;
use super::openai_prompt_cache::clamp_openai_prompt_cache_key;
use super::openai_responses_shared::{
  apply_reasoning_context, convert_responses_messages, convert_responses_tools,
  process_responses_stream, responses_tool_choice, ConvertResponsesMessagesOptions,
  ConvertResponsesToolsOptions, GrammarToolInputProperties, OpenAIResponsesStreamOptions,
};
use super::openai_sdk::{stream_failure_of, ChatEndpoint, OpenAiClient};
use super::simple_options::{
  build_base_options, clamps_output_to_model_max, openai_output_cap, resolve_sampling_params,
};
use super::ProviderStreams;
use crate::api::lazy::lazy_stream;
use crate::models::{clamp_thinking_level, get_supported_thinking_levels, thinking_level_map};
use crate::quirks::Quirks;
use crate::types::{
  AssistantMessage, AssistantMessageEvent, CacheRetention, JsonObject, JsonValue, Model,
  ModelThinkingLevel, ProviderHeaders, ProviderStreamOptions, SessionAffinityFormat,
  SimpleStreamOptions, ThinkingFormat, ThinkingLevel, Tool, TranscriptContext,
};
use crate::utils::diagnostics::Thrown;
use crate::utils::error_body::provider_error_display;
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::headers::has_nonblank_header;
use crate::utils::transcript::{get_declared_tools, resolve_transcript, resolve_transcript_tools};

const OPENAI_RESPONSES_MIN_OUTPUT_TOKENS: u64 = 16;
const CHATGPT_USAGE_URL: &str = "https://chatgpt.com/settings/usage";

fn is_chatgpt_sign_in(model: &Model, api_key: Option<&str>) -> bool {
  model.provider.as_str() == "openai"
    && model.base_url == "https://api.openai.com/v1"
    && api_key.is_some_and(|key| !key.starts_with("sk-"))
}

pub(crate) fn get_client_api_key(
  provider: &str,
  api_key: Option<&str>,
  headers: Option<&ProviderHeaders>,
) -> Result<String, Thrown> {
  if let Some(api_key) = api_key.filter(|key| !key.is_empty()) {
    return Ok(api_key.to_owned());
  }
  if has_nonblank_header(headers, &["authorization", "cf-aig-authorization"]) {
    return Ok("unused".to_owned());
  }
  Err(super::no_api_key_error(provider))
}

#[derive(Clone, Copy)]
pub(super) enum ResponsesTarget<'a> {
  OpenAI,
  Azure { deployment: &'a str },
}

#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // Mirrors the TS compat record.
pub(crate) struct ResolvedCompat {
  pub(crate) supports_mid_convo_system_messages: bool,
  session_affinity_format: SessionAffinityFormat,
  supports_long_cache_retention: bool,
  pub(crate) supports_strict_mode: bool,
  pub(crate) supports_openai_grammar_tools: bool,
  pub(crate) supports_additional_tools: bool,
  pub(crate) supports_tool_search: bool,
  supports_explicit_prompt_cache_mode: bool,
  supports_max_output_tokens: bool,
}

pub(crate) fn get_compat(model: &Model) -> ResolvedCompat {
  let quirks = crate::quirks::Quirks::of(model);
  let compat = model
    .compat
    .as_ref()
    .and_then(crate::types::ModelCompat::as_openai_responses);
  let flag = |read: fn(&crate::types::OpenAIResponsesCompat) -> Option<bool>, default: bool| {
    compat.and_then(read).unwrap_or(default)
  };
  let session_affinity_fallback = quirks.session_affinity_format();
  let session_affinity_format = compat
    .and_then(|compat| compat.session_affinity_format)
    .or(session_affinity_fallback)
    .unwrap_or(crate::types::SessionAffinityFormat::OpenAI);
  ResolvedCompat {
    supports_mid_convo_system_messages: flag(
      |compat| compat.supports_mid_convo_system_messages,
      false,
    ),
    session_affinity_format,
    supports_long_cache_retention: flag(|compat| compat.supports_long_cache_retention, true),
    supports_strict_mode: flag(
      |compat| compat.supports_strict_mode,
      quirks.strict_tools().unwrap_or(false),
    ),
    supports_openai_grammar_tools: flag(|compat| compat.supports_openai_grammar_tools, false),
    supports_additional_tools: flag(|compat| compat.supports_additional_tools, false),
    supports_tool_search: flag(|compat| compat.supports_tool_search, false),
    supports_explicit_prompt_cache_mode: flag(
      |compat| compat.supports_explicit_prompt_cache_mode,
      false,
    ),
    supports_max_output_tokens: flag(|compat| compat.supports_max_output_tokens, true),
  }
}

fn prompt_cache_field(
  compat: &ResolvedCompat,
  cache_retention: CacheRetention,
) -> Option<(&'static str, JsonValue)> {
  match (cache_retention, compat.supports_explicit_prompt_cache_mode) {
    (CacheRetention::None, true) => Some(("prompt_cache_options", json!({ "mode": "explicit" }))),
    (CacheRetention::Long, explicit) if compat.supports_long_cache_retention => {
      if explicit {
        Some(("prompt_cache_options", json!({ "ttl": "30m" })))
      } else {
        Some(("prompt_cache_retention", json!("24h")))
      }
    }
    (CacheRetention::None | CacheRetention::Short | CacheRetention::Long, _) => None,
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenAIResponsesOptions {
  pub reasoning_effort: Option<ThinkingLevel>,
  pub disable_reasoning: bool,
  pub reasoning_summary: Option<String>,
  pub service_tier: Option<JsonValue>,
  pub tool_choice: Option<JsonValue>,
}

impl OpenAIResponsesOptions {
  #[must_use]
  pub fn from_extra(extra: &JsonObject) -> Self {
    Self {
      reasoning_effort: extra
        .get("reasoningEffort")
        .and_then(|value| serde_json::from_value(value.clone()).ok()),
      disable_reasoning: extra
        .get("disableReasoning")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false),
      reasoning_summary: extra
        .get("reasoningSummary")
        .and_then(JsonValue::as_str)
        .map(str::to_owned),
      service_tier: extra.get("serviceTier").cloned(),
      tool_choice: extra.get("toolChoice").cloned(),
    }
  }
}

fn effective_service_tier(
  model: &Model,
  options: &ProviderStreamOptions,
  api: &OpenAIResponsesOptions,
) -> Option<JsonValue> {
  let tier_fallback = options
    .stream
    .service_tier
    .filter(|_| model_facts::flag(Quirks::of(model).service_tier_field(), true))
    .map(|tier| json!(tier.as_str()));
  api.service_tier.clone().or(tier_fallback)
}

#[derive(Clone, Copy)]
pub(super) enum InputFormat {
  InlineSystem,
  SeparateInstructions,
}

pub(super) struct RequestTools {
  tools: Vec<Tool>,
  options: ConvertResponsesToolsOptions,
}

impl RequestTools {
  pub(super) fn insert_into(&self, params: &mut JsonObject) -> Result<(), Thrown> {
    if !self.tools.is_empty() {
      let tools = convert_responses_tools(&self.tools, &self.options)?;
      params.insert("tools".to_owned(), JsonValue::Array(tools));
    }
    Ok(())
  }
}

pub(super) fn request_input(
  model: &Model,
  context: &TranscriptContext,
  compat: &ResolvedCompat,
  grammar: &GrammarToolInputProperties,
  format: InputFormat,
) -> Result<(Vec<JsonValue>, RequestTools), Thrown> {
  let (include_system_prompt, strict) = match format {
    InputFormat::InlineSystem => (true, None),
    InputFormat::SeparateInstructions => (false, Some(None)),
  };
  let transcript_tools = resolve_transcript_tools(
    context.messages(),
    compat.supports_additional_tools || compat.supports_tool_search,
  );
  let tool_options = ConvertResponsesToolsOptions {
    strict,
    supports_strict_mode: Some(compat.supports_strict_mode),
    supports_openai_grammar_tools: Some(compat.supports_openai_grammar_tools),
    tool_search_result: None,
    strict_cap: Quirks::of(model).strict_cap(),
  };
  let messages = convert_responses_messages(
    model,
    context,
    &ConvertResponsesMessagesOptions {
      include_system_prompt: Some(include_system_prompt),
      grammar_tool_input_properties: Some(grammar.clone()),
      supports_mid_convo_system_messages: Some(compat.supports_mid_convo_system_messages),
      supports_additional_tools: Some(compat.supports_additional_tools),
      supports_tool_search: Some(compat.supports_tool_search),
      tool_options: Some(tool_options),
      explicit_cache_breakpoints: include_system_prompt,
    },
  )?;
  Ok((
    messages,
    RequestTools {
      tools: transcript_tools.request_tools,
      options: tool_options,
    },
  ))
}

pub(super) fn build_params(
  model: &Model,
  context: &TranscriptContext,
  options: &ProviderStreamOptions,
  api: &OpenAIResponsesOptions,
  compat: &ResolvedCompat,
  grammar: &GrammarToolInputProperties,
  target: ResponsesTarget<'_>,
) -> Result<JsonValue, Thrown> {
  let (messages, tools) =
    request_input(model, context, compat, grammar, InputFormat::InlineSystem)?;

  let stream_options = &options.stream;
  let (name, cache_retention, omit_unsupported_fields) = match target {
    ResponsesTarget::OpenAI => (
      model.id.as_ref(),
      super::resolve_cache_retention(
        stream_options.cache_retention,
        stream_options.request.env.as_ref(),
      ),
      is_chatgpt_sign_in(model, stream_options.request.api_key.as_deref()),
    ),
    ResponsesTarget::Azure { deployment } => (deployment, CacheRetention::Short, false),
  };
  let openai = matches!(target, ResponsesTarget::OpenAI);
  let mut params = JsonObject::new();
  params.insert("model".to_owned(), json!(name));
  params.insert("input".to_owned(), JsonValue::Array(messages));
  params.insert("stream".to_owned(), json!(true));
  if cache_retention != CacheRetention::None {
    insert_if_some(
      &mut params,
      "prompt_cache_key",
      clamp_openai_prompt_cache_key(stream_options.session_id.as_deref()).map(|key| json!(key)),
    );
  }
  if !omit_unsupported_fields {
    if let Some((field, value)) = prompt_cache_field(compat, cache_retention) {
      params.insert(field.to_owned(), value);
    }
  }
  params.insert("store".to_owned(), json!(false));
  if openai {
    insert_anthropic_cache_control(model, cache_retention, &mut params);
  }

  if !omit_unsupported_fields {
    insert_if_some(
      &mut params,
      "max_output_tokens",
      stream_options
        .max_tokens
        .filter(|tokens| *tokens != 0 && (!openai || compat.supports_max_output_tokens))
        .map(|max_tokens| {
          let max_tokens = openai_output_cap(model, max_tokens, clamps_output_to_model_max(model));
          json!(max_tokens.max(OPENAI_RESPONSES_MIN_OUTPUT_TOKENS))
        }),
    );
    insert_if_some(
      &mut params,
      "temperature",
      stream_options
        .temperature
        .map(|temperature| json!(temperature)),
    );
  }
  if openai {
    insert_if_some(
      &mut params,
      "service_tier",
      effective_service_tier(model, options, api),
    );
  }
  tools.insert_into(&mut params)?;
  insert_if_some(&mut params, "tool_choice", api.tool_choice.clone());

  let reasoning_effort = reasoning_effort_of(api);
  if model.reasoning {
    let quirks = Quirks::of(model);
    if let Some((effort, explicit)) = reasoning_effort {
      insert_reasoning(model, api, effort, explicit, &mut params);
    } else if api.disable_reasoning {
      insert_reasoning_off(model, &mut params);
    }
    if openai && model_facts::flag(quirks.encrypted_reasoning(), false) {
      params.insert("include".to_owned(), json!(["reasoning.encrypted_content"]));
    }
  }

  let sampling_level = reasoning_effort.map_or(ModelThinkingLevel::Off, |(effort, _)| {
    ModelThinkingLevel::from(effort)
  });
  if let Some(sampling_params) = resolve_sampling_params(
    model,
    sampling_level,
    stream_options.sampling_params.as_ref(),
  ) {
    params.extend(sampling_params);
  }
  apply_reasoning_context(model, &mut params);

  Ok(JsonValue::Object(params))
}

fn reasoning_effort_of(api: &OpenAIResponsesOptions) -> Option<(ThinkingLevel, bool)> {
  let fallback = api
    .reasoning_summary
    .as_deref()
    .filter(|summary| !summary.is_empty())
    .map(|_| (ThinkingLevel::Medium, false));
  api
    .reasoning_effort
    .map(|effort| (effort, true))
    .or(fallback)
}

fn insert_reasoning(
  model: &Model,
  api: &OpenAIResponsesOptions,
  effort: ThinkingLevel,
  explicit: bool,
  params: &mut JsonObject,
) {
  let effort = if explicit {
    thinking_level_map(model)
      .and_then(|map| map.get(&ModelThinkingLevel::from(effort)))
      .and_then(Option::as_deref)
      .unwrap_or(effort.as_str())
      .to_owned()
  } else {
    effort.as_str().to_owned()
  };
  let reasoning = if model_facts::flag(Quirks::of(model).reasoning_summary(), true) {
    let summary = api
      .reasoning_summary
      .as_deref()
      .filter(|summary| !summary.is_empty())
      .unwrap_or("auto");
    json!({ "effort": effort, "summary": summary })
  } else {
    json!({ "effort": effort })
  };
  params.insert("reasoning".to_owned(), reasoning);
  params.insert("include".to_owned(), json!(["reasoning.encrypted_content"]));
}

pub(crate) fn reasoning_off_effort(model: &Model) -> Option<&str> {
  let map = thinking_level_map(model);
  let off = match map.and_then(|map| map.get(&ModelThinkingLevel::Off)) {
    Some(None) => return None,
    Some(Some(value)) => value.as_str(),
    None => "none",
  };
  if off != "none" || model_facts::flag(Quirks::of(model).reasoning_off_none(), false) {
    return Some(off);
  }
  let Some(lowest) = get_supported_thinking_levels(model)
    .into_iter()
    .find(|level| *level != ModelThinkingLevel::Off)
  else {
    return Some(off);
  };
  Some(
    map
      .and_then(|map| map.get(&lowest))
      .and_then(Option::as_deref)
      .unwrap_or(lowest.as_str()),
  )
}

fn insert_reasoning_off(model: &Model, params: &mut JsonObject) {
  let Some(effort) = reasoning_off_effort(model) else {
    return;
  };
  let quirks = Quirks::of(model);
  if quirks.thinking_format() == Some(ThinkingFormat::OpenRouter) {
    params.insert("reasoning".to_owned(), json!({ "enabled": false }));
    return;
  }
  if effort == "none" && !model_facts::flag(quirks.reasoning_off_field(), true) {
    return;
  }
  params.insert("reasoning".to_owned(), json!({ "effort": effort }));
}

fn insert_anthropic_cache_control(
  model: &Model,
  cache_retention: CacheRetention,
  params: &mut JsonObject,
) {
  if cache_retention == CacheRetention::None {
    return;
  }
  let anthropic = Quirks::of(model)
    .anthropic_cache_control_prefixes()
    .is_some_and(|prefixes| {
      prefixes
        .iter()
        .any(|prefix| model.id.starts_with(prefix.as_str()))
    });
  if !anthropic {
    return;
  }
  let cache_control = if cache_retention == CacheRetention::Long {
    json!({ "type": "ephemeral", "ttl": "1h" })
  } else {
    json!({ "type": "ephemeral" })
  };
  params.insert("cache_control".to_owned(), cache_control);
}

pub(super) struct ResponsesRequest {
  pub(super) client: OpenAiClient,
  pub(super) params: JsonValue,
  pub(super) grammar: GrammarToolInputProperties,
  pub(super) service_tier: Option<String>,
  pub(super) missing_stop: &'static str,
}

async fn run(
  model: &Model,
  context: &TranscriptContext,
  options: &ProviderStreamOptions,
  output: &mut AssistantMessage,
  stream: &AssistantMessageEventStream,
  request_id: &mut Option<String>,
) -> Result<crate::types::DoneReason, Thrown> {
  let request = &options.stream.request;
  let api = OpenAIResponsesOptions::from_extra(&options.extra);
  let api_key = get_client_api_key(
    model.provider.as_str(),
    request.api_key.as_deref(),
    request.headers.as_ref(),
  )?;
  let cache_retention =
    super::resolve_cache_retention(options.stream.cache_retention, request.env.as_ref());
  let compat = get_compat(model);
  let grammar = create_grammar_tool_input_properties(
    Some(&get_declared_tools(context.messages())),
    compat.supports_openai_grammar_tools,
  )?;
  let session = options
    .stream
    .session_id
    .as_deref()
    .filter(|_| cache_retention != CacheRetention::None)
    .map(|id| (id, compat.session_affinity_format));
  let client = ChatEndpoint::Responses.client(model, context, api_key, request, session);
  let prepared = ResponsesRequest {
    client,
    params: build_params(
      model,
      context,
      options,
      &api,
      &compat,
      &grammar,
      ResponsesTarget::OpenAI,
    )?,
    grammar,
    service_tier: effective_service_tier(model, options, &api)
      .and_then(|tier| tier.as_str().map(str::to_owned)),
    missing_stop: "OpenAI Responses stream ended without a stop reason",
  };
  send_responses(prepared, model, options, output, stream, request_id).await
}

pub(super) async fn send_responses(
  prepared: ResponsesRequest,
  model: &Model,
  options: &ProviderStreamOptions,
  output: &mut AssistantMessage,
  stream: &AssistantMessageEventStream,
  request_id: &mut Option<String>,
) -> Result<crate::types::DoneReason, Thrown> {
  let ResponsesRequest {
    client,
    params,
    grammar,
    service_tier,
    missing_stop,
  } = prepared;
  let request = &options.stream.request;
  let response = ChatEndpoint::Responses
    .send(&client, model, request, params)
    .await?;
  *request_id = response
    .headers
    .get("x-request-id")
    .and_then(|value| value.to_str().ok())
    .map(str::to_owned);
  request
    .notify_response(model, response.status, &response.headers)
    .await?;
  stream.push_partial(output, |partial| AssistantMessageEvent::Start { partial });

  let stream_options = OpenAIResponsesStreamOptions {
    on_provider_stream_event: options.stream.on_provider_stream_event.clone(),
    service_tier,
    grammar_tool_input_properties: Some(grammar),
    resolve_service_tier: None,
  };
  process_responses_stream(response.events, output, stream, model, &stream_options).await?;

  super::finish_checks(output, request.aborted(), missing_stop)
}

#[must_use]
pub fn stream(
  model: &Model,
  context: &TranscriptContext,
  options: ProviderStreamOptions,
) -> AssistantMessageEventStream {
  let stream = AssistantMessageEventStream::new();
  let normalized_context = resolve_transcript(
    context.clone(),
    Some(get_compat(model).supports_mid_convo_system_messages),
  );
  let model = model.clone();
  let target = stream.clone();
  tokio::spawn(async move {
    let mut output = crate::api::pending_message(&model, model.api.clone());
    let mut request_id = None;
    let result = run(
      &model,
      &normalized_context,
      &options,
      &mut output,
      &target,
      &mut request_id,
    )
    .await
    .map_err(|error| {
      let aborted = options.stream.request.aborted();
      let prefix = if model.provider.as_str() == "openai" {
        "OpenAI API error".to_owned()
      } else {
        format!("{} API error", model.provider)
      };
      let error_message = provider_error_display(&error, Some(&prefix));
      let error_message = if error_message.contains("subscription_sharing_usage_limit_exceeded") {
        format!("{error_message}\nCheck your ChatGPT usage: {CHATGPT_USAGE_URL}")
      } else {
        error_message
      };
      super::RequestFailure::new(aborted, error_message, |_| {
        super::record_credential_failure(&mut output, &error);
        stream_failure_of(
          &error,
          output.raw_stop_reason.as_deref(),
          request_id.as_deref(),
        )
      })
    });
    target.settle(
      &model,
      model.api.as_str(),
      output,
      result,
      super::StreamEnd::WithResult,
    );
  });
  stream
}

#[must_use]
#[allow(clippy::needless_pass_by_value)] // Signature fixed by `StreamSimpleFn`.
pub fn stream_simple(
  model: &Model,
  context: &TranscriptContext,
  options: SimpleStreamOptions,
) -> AssistantMessageEventStream {
  if let Err(error) = get_client_api_key(
    model.provider.as_str(),
    options.stream.request.api_key.as_deref(),
    options.stream.request.headers.as_ref(),
  ) {
    return lazy_stream(model, async move { Err(error) });
  }
  stream(model, context, simple_options(model, context, &options))
}

pub(super) fn simple_options(
  model: &Model,
  context: &TranscriptContext,
  options: &SimpleStreamOptions,
) -> ProviderStreamOptions {
  let base = build_base_options(
    model,
    context,
    Some(options),
    options.stream.request.api_key.as_deref(),
  );
  ProviderStreamOptions {
    stream: base,
    extra: simple_extra(model, options),
  }
}

pub(super) fn simple_extra(model: &Model, options: &SimpleStreamOptions) -> JsonObject {
  let mut extra = JsonObject::new();
  insert_if_some(
    &mut extra,
    "toolChoice",
    options.tool_choice.as_ref().map(responses_tool_choice),
  );
  if let Some(reasoning) = options.reasoning {
    let clamped = clamp_thinking_level(model, ModelThinkingLevel::from(reasoning));
    if clamped != ModelThinkingLevel::Off {
      extra.insert("reasoningEffort".to_owned(), json!(clamped.as_str()));
    }
  }
  if options.disable_reasoning {
    extra.insert("disableReasoning".to_owned(), json!(true));
  }
  extra
}

#[must_use]
pub fn streams() -> ProviderStreams {
  ProviderStreams::immediate(stream, stream_simple)
}
