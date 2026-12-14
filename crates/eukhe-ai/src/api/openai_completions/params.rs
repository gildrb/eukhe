//! Request body construction (TS `buildParams` and its helpers).

use crate::types::IndexMap;
use crate::utils::js::js_truthy;
use serde_json::json;

use super::compat::{is_custom_qwen_template_model, model_compat, ResolvedCompat};
use super::convert::{
    convert_tools, convert_transcript, ConvertCompletionsMessagesOptions, ConvertedTranscript,
};
use super::tags::PartType;
use super::OpenAICompletionsOptions;
use crate::api::cache_breakpoints::placed_marks;
use crate::api::openai_prompt_cache::clamp_openai_prompt_cache_key;
use crate::api::simple_options::{
    clamp_thinking_budget_to_answer_room, openai_output_cap, resolve_sampling_params,
    thinking_budget_for_level,
};
use crate::models::{get_supported_thinking_levels, thinking_level_map};
use crate::types::{
    AssistantContentBlock, CacheControlFormat, CacheRetention, ChatTemplateKwargValue,
    ChatTemplateVar, JsonObject, JsonValue, Message, Model, ModelThinkingLevel,
    ReasoningDisableMode, ThinkingFormat, ThinkingLevel, ThinkingTokenBudgetField,
    TranscriptContext,
};
use crate::utils::diagnostics::Thrown;
use crate::utils::wire_type::wire_type;

/// Check if conversation messages contain tool calls or tool results:
/// Anthropic (via proxy) requires the tools param when they do.
fn has_tool_history(messages: &[Message]) -> bool {
    messages.iter().any(|message| match message {
        Message::ToolResult(_) => true,
        Message::Assistant(assistant) => assistant
            .content
            .iter()
            .any(|block| matches!(block, AssistantContentBlock::ToolCall(_))),
        Message::System(_) | Message::User(_) => false,
    })
}

/// `thinkingLevelMap?.[level]` of the map the model uses
/// ([`thinking_level_map`]): `None` when the key is missing, `Some(None)`
/// for an explicit `null`.
// Mirrors TS `undefined` (missing key) vs `null` (unsupported level) of `ThinkingLevelMap`.
#[allow(clippy::option_option)]
fn level_map(model: &Model, level: ModelThinkingLevel) -> Option<Option<&str>> {
    thinking_level_map(model)?.get(&level).map(Option::as_deref)
}

/// An enabled effort falls back to its own spelling, even for an explicit null.
fn mapped_effort_or_default(model: &Model, effort: ThinkingLevel) -> &str {
    level_map(model, effort.into())
        .flatten()
        .unwrap_or_else(|| effort.as_str())
}

/// Templates and Z.AI honor explicit nulls. Only a missing entry gets a default.
fn template_effort(model: &Model, effort: Option<ThinkingLevel>) -> Option<&str> {
    let level = effort.map_or(ModelThinkingLevel::Off, ModelThinkingLevel::from);
    level_map(model, level).unwrap_or_else(|| effort.map(ThinkingLevel::as_str))
}

fn insert(params: &mut JsonObject, key: &str, value: JsonValue) {
    params.insert(key.to_owned(), value);
}

/// TS `buildParams`.
///
/// # Errors
///
/// Fails on invalid constrained-sampling configs or unreplayable grammar
/// tool calls.
// One linear body mirroring the TS request construction order.
#[allow(clippy::too_many_lines)]
pub(crate) fn build_params(
    model: &Model,
    context: &TranscriptContext,
    options: &OpenAICompletionsOptions,
    compat: &ResolvedCompat,
    cache_retention: CacheRetention,
    grammar_tool_input_properties: &IndexMap<String, String>,
) -> Result<JsonObject, Thrown> {
    let stream_options = &options.stream;
    let cache_control = get_compat_cache_control(compat, cache_retention);
    let ConvertedTranscript {
        mut messages,
        request_tools,
        strict_plan,
    } = convert_transcript(
        model,
        context,
        compat,
        &ConvertCompletionsMessagesOptions {
            grammar_tool_input_properties: Some(grammar_tool_input_properties),
            cache_control: cache_control.as_ref(),
            system_cache_breakpoint: stream_options.system_cache_breakpoint.as_deref(),
        },
    )?;
    let mut tools = convert_tools(&request_tools, compat, &strict_plan)?;
    if let Some(mark) = &cache_control {
        apply_anthropic_cache_control(&mut messages, &mut tools, mark);
    }

    let long_retention =
        cache_retention == CacheRetention::Long && compat.supports_long_cache_retention;
    let mut params = JsonObject::new();
    insert(&mut params, "model", json!(model.id));
    insert(&mut params, "messages", JsonValue::Array(messages));
    insert(&mut params, "stream", json!(true));
    if (model.base_url.contains("api.openai.com") && cache_retention != CacheRetention::None)
        || long_retention
    {
        if let Some(key) = clamp_openai_prompt_cache_key(stream_options.session_id.as_deref()) {
            insert(&mut params, "prompt_cache_key", json!(key));
        }
    }
    if long_retention {
        insert(&mut params, "prompt_cache_retention", json!("24h"));
    }

    if compat.supports_usage_in_streaming {
        insert(
            &mut params,
            "stream_options",
            json!({ "include_usage": true }),
        );
    }
    // eukhe addition: llama.cpp `llama-server` streams `prompt_progress`
    // chunks while it processes the prompt.
    if compat.supports_prompt_progress {
        insert(&mut params, "return_progress", json!(true));
    }
    if compat.supports_store {
        insert(&mut params, "store", json!(false));
    }

    let output_cap = stream_options
        .max_tokens
        .filter(|tokens| *tokens != 0)
        .map(|tokens| openai_output_cap(model, tokens, compat.clamp_output_to_model_max));
    if let Some(cap) = output_cap {
        insert(&mut params, compat.max_tokens_field.as_str(), json!(cap));
    }

    if let Some(temperature) = stream_options.temperature {
        insert(
            &mut params,
            "temperature",
            crate::utils::js::js_number_value(temperature),
        );
    }

    // Anthropic proxies require even an empty tools array after tool use.
    // Z.AI streams tools only when declarations accompany the request.
    let stream_tools = compat.zai_tool_stream && !tools.is_empty();
    if !tools.is_empty() || has_tool_history(context.messages()) {
        insert(&mut params, "tools", JsonValue::Array(tools));
    }
    if stream_tools {
        insert(&mut params, "tool_stream", json!(true));
    }

    if let Some(tool_choice) = options
        .tool_choice
        .as_ref()
        .filter(|choice| js_truthy(choice))
    {
        insert(&mut params, "tool_choice", tool_choice.clone());
    }

    if let Some(priority) = compat.vllm_priority {
        insert(
            &mut params,
            "priority",
            crate::utils::js::js_number_value(priority),
        );
    }

    if model.reasoning {
        let ceiling = output_cap.unwrap_or(model.max_tokens);
        let thinking_budget = options
            .reasoning_effort
            .map(|effort| {
                clamp_thinking_budget_to_answer_room(
                    thinking_budget_for_level(effort, options.thinking_budgets.as_ref()),
                    ceiling,
                )
            })
            .filter(|budget| *budget > 0);
        apply_thinking_format(model, options, compat, thinking_budget, &mut params);

        // A top-level budget can accompany any format. Reasoning and the answer
        // share the cap, so reserve answer room before projecting either field.
        let field = compat.thinking_token_budget_field.or_else(|| {
            (compat.supports_thinking_token_budget == Some(true))
                .then_some(ThinkingTokenBudgetField::ThinkingTokenBudget)
        });
        if let (Some(field), Some(budget)) = (field, thinking_budget) {
            insert(&mut params, field.as_str(), json!(budget));
        }
    }

    // eukhe addition: a provider with a service tier table entry for this
    // wire API (the quirks rulebook) gets the
    // top-level service_tier when it honors the tier. Other
    // OpenAI-compatible gateways may reject unknown fields, so they never
    // receive it.
    if let Some(service_tier) = stream_options.service_tier {
        let honored = crate::quirks::service_tiers(model.into());
        let requested = eukhe_types::ai::ServiceTier::ALL
            .iter()
            .copied()
            .find(|tier| tier.as_str() == service_tier.as_str());
        if honored.len() > 1 && requested.is_some_and(|tier| honored.contains(&tier)) {
            insert(&mut params, "service_tier", json!(service_tier.as_str()));
        }
    }

    // OpenRouter provider routing preferences.
    let routing = model_compat(model);
    if let Some(routing) = routing.and_then(|compat| compat.open_router_routing.as_ref()) {
        insert(
            &mut params,
            "provider",
            serde_json::to_value(routing).map_err(crate::utils::diagnostics::thrown)?,
        );
    }

    // Vercel AI Gateway provider routing preferences.
    if let Some(gateway) = routing
        .and_then(|compat| compat.vercel_gateway_routing.as_ref())
        .filter(|gateway| gateway.only.is_some() || gateway.order.is_some())
    {
        insert(
            &mut params,
            "providerOptions",
            json!({ "gateway": gateway }),
        );
    }

    // Last so model and request sampling parameters override named request fields.
    let thinking_level = options
        .reasoning_effort
        .map_or(ModelThinkingLevel::Off, ModelThinkingLevel::from);
    if let Some(sampling_params) = resolve_sampling_params(
        model,
        thinking_level,
        stream_options.sampling_params.as_ref(),
    ) {
        for (key, value) in sampling_params {
            params.insert(key, value);
        }
    }

    Ok(params)
}

/// Each dialect emits its own fields, then the optional top-level effort.
fn apply_thinking_format(
    model: &Model,
    options: &OpenAICompletionsOptions,
    compat: &ResolvedCompat,
    thinking_budget: Option<u64>,
    params: &mut JsonObject,
) {
    let effort = options.reasoning_effort;
    let supported = effort.filter(|_| compat.supports_reasoning_effort);
    let wire_effort = match compat.thinking_format {
        ThinkingFormat::Zai | ThinkingFormat::Deepseek => {
            let zai = compat.thinking_format == ThinkingFormat::Zai;
            if effort.is_some() {
                let mut thinking = json!({ "type": "enabled" });
                if let Some(keep) = &compat.thinking_keep {
                    thinking["keep"] = json!(keep);
                }
                insert(params, "thinking", thinking);
            } else if zai || level_map(model, ModelThinkingLevel::Off) != Some(None) {
                insert(params, "thinking", json!({ "type": "disabled" }));
            }
            supported.and_then(|level| {
                if zai {
                    template_effort(model, Some(level))
                } else {
                    Some(mapped_effort_or_default(model, level))
                }
            })
        }
        ThinkingFormat::Qwen => {
            // The Qwen dialect's level is the toggle alone: no
            // `reasoning_effort` rides along (its template reads none).
            insert(params, "enable_thinking", json!(effort.is_some()));
            None
        }
        ThinkingFormat::QwenChatTemplate => {
            insert(
                params,
                "chat_template_kwargs",
                json!({ "enable_thinking": effort.is_some(), "preserve_thinking": true }),
            );
            None
        }
        ThinkingFormat::ChatTemplate | ThinkingFormat::Baseten => {
            let baseten = compat.thinking_format == ThinkingFormat::Baseten;
            let (field, template) = if baseten {
                ("chat_template_args", &compat.chat_template_args)
            } else {
                ("chat_template_kwargs", &compat.chat_template_kwargs)
            };
            let mapped = template_effort(model, effort);
            let mut values = JsonObject::new();
            for (key, value) in template {
                if let Some(value) = template_value(value, effort, mapped, thinking_budget) {
                    values.insert(key.clone(), value);
                }
            }
            if !values.is_empty() {
                insert(params, field, JsonValue::Object(values));
            }
            mapped.filter(|_| baseten && compat.supports_reasoning_effort)
        }
        ThinkingFormat::OpenRouter | ThinkingFormat::StringThinking => {
            let value = match effort {
                Some(level) => Some(mapped_effort_or_default(model, level)),
                None => level_map(model, ModelThinkingLevel::Off).unwrap_or(Some("none")),
            };
            if let Some(value) = value {
                if compat.thinking_format == ThinkingFormat::OpenRouter {
                    insert(params, "reasoning", json!({ "effort": value }));
                } else {
                    insert(params, "thinking", json!(value));
                }
            }
            None
        }
        ThinkingFormat::AntLing => {
            if let Some(level) = effort {
                if let Some(Some(mapped)) = level_map(model, level.into()) {
                    insert(params, "reasoning", json!({ "effort": mapped }));
                }
                None
            } else {
                openai_effort(model, options, compat, params)
            }
        }
        ThinkingFormat::Together => {
            insert(params, "reasoning", json!({ "enabled": effort.is_some() }));
            supported.map(|level| mapped_effort_or_default(model, level))
        }
        ThinkingFormat::OpenAI => {
            // eukhe addition: a self-hosted Qwen template thinks by default,
            // so state the level explicitly unless `off` is mapped.
            let template_toggle = level_map(model, ModelThinkingLevel::Off).is_none()
                && is_custom_qwen_template_model(model);
            if template_toggle {
                insert(
                    params,
                    "chat_template_kwargs",
                    json!({ "enable_thinking": effort.is_some() }),
                );
            }
            // The template toggle is that model's off control (the qwen
            // dialect: off sends the toggle and no effort).
            if template_toggle && effort.is_none() {
                return;
            }
            openai_effort(model, options, compat, params)
        }
    };
    if let Some(value) = wire_effort {
        insert(params, "reasoning_effort", json!(value));
    }
}

/// Explicit disable takes precedence over the lowest-effort fallback.
fn openai_effort<'a>(
    model: &'a Model,
    options: &OpenAICompletionsOptions,
    compat: &ResolvedCompat,
    params: &mut JsonObject,
) -> Option<&'a str> {
    if let Some(level) = options.reasoning_effort {
        return compat
            .supports_reasoning_effort
            .then(|| mapped_effort_or_default(model, level));
    }
    if !options.disable_reasoning {
        return None;
    }
    if compat.reasoning_disable_mode == Some(ReasoningDisableMode::OpenRouterEnabledFalse) {
        insert(params, "reasoning", json!({ "enabled": false }));
        return None;
    }
    if !compat.supports_reasoning_effort {
        return None;
    }
    level_map(model, ModelThinkingLevel::Off).unwrap_or_else(|| {
        get_supported_thinking_levels(model)
            .into_iter()
            .find_map(ModelThinkingLevel::reasoning)
            .map(|level| mapped_effort_or_default(model, level))
    })
}

/// Literal values already serialize in wire form. A variable can be omitted
/// even when present in the template.
fn template_value(
    value: &ChatTemplateKwargValue,
    effort: Option<ThinkingLevel>,
    mapped: Option<&str>,
    budget: Option<u64>,
) -> Option<JsonValue> {
    let ChatTemplateKwargValue::Var(var) = value else {
        return Some(json!(value));
    };
    if effort.is_none() && var.omit_when_off == Some(true) {
        return None;
    }
    match var.var {
        ChatTemplateVar::ThinkingEnabled => Some(json!(effort.is_some())),
        ChatTemplateVar::ThinkingBudget => budget.map(JsonValue::from),
        ChatTemplateVar::ThinkingEffort => mapped.map(JsonValue::from),
    }
}

/// TS `getCompatCacheControl`: the `cache_control` mark, when the compat
/// uses Anthropic-format marks and caching is on.
pub(crate) fn get_compat_cache_control(
    compat: &ResolvedCompat,
    cache_retention: CacheRetention,
) -> Option<JsonValue> {
    if compat.cache_control_format != Some(CacheControlFormat::Anthropic)
        || cache_retention == CacheRetention::None
    {
        return None;
    }
    if cache_retention == CacheRetention::Long && compat.supports_long_cache_retention {
        return Some(json!({ "type": "ephemeral", "ttl": "1h" }));
    }
    Some(json!({ "type": "ephemeral" }))
}

/// TS `applyAnthropicCacheControl`: marks on the system prompt, the last
/// tool, and the last conversation message's text.
///
/// eukhe addition: the end mark is placed first and the system and tool
/// marks only take the slots `eukhe_bend::rules::cache_marks::grant` leaves after the
/// explicitly marked text blocks. Without marked blocks every mark fits and
/// the result equals the TS output. A system prompt sent as its shared
/// prefix and the session's tail (two text parts) marks the prefix first,
/// then the tool, then the tail.
fn apply_anthropic_cache_control(
    messages: &mut [JsonValue],
    tools: &mut [JsonValue],
    cache_control: &JsonValue,
) {
    add_cache_control_to_last_conversation_message(messages, cache_control);
    let placed = placed_marks(messages, "cache_control");
    let system = messages
        .iter_mut()
        .find(|message| matches!(role(message), Some("system" | "developer")));
    let split = system
        .as_ref()
        .and_then(|system| system.get("content"))
        .and_then(JsonValue::as_array)
        .is_some_and(|parts| parts.len() > 1);
    let last_tool = tools.last_mut();
    let [system_mark, tool_mark, tail_mark] = eukhe_bend::rules::cache_marks::grant(
        placed,
        [system.is_some(), last_tool.is_some(), split],
    );
    if let Some(system) = system {
        match system.get_mut("content").and_then(JsonValue::as_array_mut) {
            Some(parts) if split => {
                let len = parts.len();
                for (at, marked) in [(0, system_mark), (len - 1, tail_mark)] {
                    if marked {
                        parts[at]["cache_control"] = cache_control.clone();
                    }
                }
            }
            _ if system_mark => {
                add_cache_control_to_text_content(system, cache_control);
            }
            _ => {}
        }
    }
    if let Some(last_tool) = last_tool.filter(|_| tool_mark) {
        last_tool["cache_control"] = cache_control.clone();
    }
}

fn role(message: &JsonValue) -> Option<&str> {
    message.get("role").and_then(JsonValue::as_str)
}

fn add_cache_control_to_last_conversation_message(
    messages: &mut [JsonValue],
    cache_control: &JsonValue,
) {
    for message in messages.iter_mut().rev() {
        if matches!(role(message), Some("user" | "assistant" | "tool"))
            && add_cache_control_to_text_content(message, cache_control)
        {
            return;
        }
    }
}

fn add_cache_control_to_text_content(message: &mut JsonValue, cache_control: &JsonValue) -> bool {
    match message.get_mut("content") {
        Some(JsonValue::String(content)) if !content.is_empty() => {
            let text = std::mem::take(content);
            message["content"] =
                json!([{ "type": "text", "text": text, "cache_control": cache_control }]);
            true
        }
        Some(JsonValue::Array(parts)) => {
            let Some(part) = parts
                .iter_mut()
                .rev()
                .find(|part| wire_type(part) == Some(PartType::Text))
            else {
                return false;
            };
            part["cache_control"] = cache_control.clone();
            true
        }
        _ => false,
    }
}
