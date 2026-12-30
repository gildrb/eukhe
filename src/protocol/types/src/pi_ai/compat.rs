use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::model::ModelCost;
use super::routing::{OpenRouterRouting, VercelGatewayRouting};
use super::settings::{ChatTemplateKwargValue, SessionAffinityFormat, ThinkingTokenBudgetField};
use super::string_enum::string_enum;
use super::{JsonValue, ProviderId};

string_enum! {
    pub enum MaxTokensField {
        MaxCompletionTokens => "max_completion_tokens",
        MaxTokens => "max_tokens",
    }
}

string_enum! {
    pub enum ThinkingFormat {
        OpenAI => "openai",
        OpenRouter => "openrouter",
        Deepseek => "deepseek",
        Together => "together",
        Baseten => "baseten",
        Zai => "zai",
        Qwen => "qwen",
        ChatTemplate => "chat-template",
        QwenChatTemplate => "qwen-chat-template",
        StringThinking => "string-thinking",
        AntLing => "ant-ling",
    }
}

string_enum! {
    pub enum CacheControlFormat {
        Anthropic => "anthropic",
    }
}

string_enum! {
    pub enum ReasoningDisableMode {
        OpenRouterEnabledFalse => "openrouter-enabled-false",
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAICompletionsCompat {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_store: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_developer_role: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_reasoning_effort: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_usage_in_streaming: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_finish_reason: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_tokens_field: Option<MaxTokensField>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub clamp_output_to_model_max: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub requires_tool_result_name: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub requires_assistant_after_tool_result: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub requires_thinking_as_text: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub requires_reasoning_content_on_assistant_messages: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_format: Option<ThinkingFormat>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub chat_template_kwargs: Option<IndexMap<String, ChatTemplateKwargValue>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub chat_template_args: Option<IndexMap<String, ChatTemplateKwargValue>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub open_router_routing: Option<OpenRouterRouting>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub vercel_gateway_routing: Option<VercelGatewayRouting>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub zai_tool_stream: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_keep: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reasoning_disable_mode: Option<ReasoningDisableMode>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_token_budget_field: Option<ThinkingTokenBudgetField>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_thinking_token_budget: Option<bool>,
  #[serde(
    default,
    rename = "supportsOpenAIGrammarTools",
    skip_serializing_if = "Option::is_none"
  )]
  pub supports_openai_grammar_tools: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_mid_convo_system_messages: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_mid_convo_tool_additions: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_strict_mode: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cache_control_format: Option<CacheControlFormat>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub send_session_affinity_headers: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_affinity_format: Option<SessionAffinityFormat>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_long_cache_retention: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_prompt_progress: Option<bool>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub vllm_priority: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAIResponsesCompat {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_developer_role: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_mid_convo_system_messages: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_affinity_format: Option<SessionAffinityFormat>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_long_cache_retention: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_strict_mode: Option<bool>,
  #[serde(
    default,
    rename = "supportsOpenAIGrammarTools",
    skip_serializing_if = "Option::is_none"
  )]
  pub supports_openai_grammar_tools: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_additional_tools: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_tool_search: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_explicit_prompt_cache_mode: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_max_output_tokens: Option<bool>,
}

string_enum! {
    pub enum AnthropicSessionAffinityFormat {
        OpenRouter => "openrouter",
    }
}

string_enum! {
    pub enum AnthropicDisabledThinking {
        Disabled => "disabled",
        BetweenTools => "between-tools",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnthropicAllowedFallbackModel {
  pub provider: ProviderId,
  pub model: String,
  pub cost: ModelCost,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnthropicMessagesCompat {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_eager_tool_input_streaming: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_long_cache_retention: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub send_session_affinity_headers: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_affinity_format: Option<AnthropicSessionAffinityFormat>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_cache_control_on_tools: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_temperature: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub force_adaptive_thinking: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub allow_empty_signature: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_strict_tools: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_mid_convo_effort: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_thinking_binding_controls: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub disabled_thinking: Option<AnthropicDisabledThinking>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_mid_convo_system_messages: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_mid_convo_tool_changes: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub allowed_fallback_models: Option<Vec<AnthropicAllowedFallbackModel>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub default_server_side_fallback: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BedrockCompat {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_strict_mode: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MistralConversationsCompat {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub supports_mid_convo_system_messages: Option<bool>,
}

// Mirrors the TS union by value; compat blocks are read in place, not moved.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ModelCompat {
  OpenAICompletions(OpenAICompletionsCompat),
  OpenAIResponses(OpenAIResponsesCompat),
  AnthropicMessages(AnthropicMessagesCompat),
  Bedrock(BedrockCompat),
  MistralConversations(MistralConversationsCompat),
  Other(JsonValue),
}

impl ModelCompat {
  /// # Errors
  pub fn from_json(api: &str, value: JsonValue) -> Result<Self, serde_json::Error> {
    Ok(match api {
      "openai-completions" => Self::OpenAICompletions(serde_json::from_value(value)?),
      "openai-responses" | "azure-openai-responses" | "openai-codex-responses" => {
        Self::OpenAIResponses(serde_json::from_value(value)?)
      }
      "anthropic-messages" => Self::AnthropicMessages(serde_json::from_value(value)?),
      "bedrock-converse-stream" => Self::Bedrock(serde_json::from_value(value)?),
      "mistral-conversations" => Self::MistralConversations(serde_json::from_value(value)?),
      _ => Self::Other(value),
    })
  }

  #[must_use]
  pub const fn as_openai_completions(&self) -> Option<&OpenAICompletionsCompat> {
    match self {
      Self::OpenAICompletions(compat) => Some(compat),
      Self::OpenAIResponses(_)
      | Self::AnthropicMessages(_)
      | Self::Bedrock(_)
      | Self::MistralConversations(_)
      | Self::Other(_) => None,
    }
  }

  #[must_use]
  pub const fn as_openai_responses(&self) -> Option<&OpenAIResponsesCompat> {
    match self {
      Self::OpenAIResponses(compat) => Some(compat),
      Self::OpenAICompletions(_)
      | Self::AnthropicMessages(_)
      | Self::Bedrock(_)
      | Self::MistralConversations(_)
      | Self::Other(_) => None,
    }
  }

  #[must_use]
  pub const fn as_anthropic_messages(&self) -> Option<&AnthropicMessagesCompat> {
    match self {
      Self::AnthropicMessages(compat) => Some(compat),
      Self::OpenAICompletions(_)
      | Self::OpenAIResponses(_)
      | Self::Bedrock(_)
      | Self::MistralConversations(_)
      | Self::Other(_) => None,
    }
  }

  #[must_use]
  pub const fn as_bedrock(&self) -> Option<&BedrockCompat> {
    match self {
      Self::Bedrock(compat) => Some(compat),
      Self::OpenAICompletions(_)
      | Self::OpenAIResponses(_)
      | Self::AnthropicMessages(_)
      | Self::MistralConversations(_)
      | Self::Other(_) => None,
    }
  }

  #[must_use]
  pub const fn as_mistral_conversations(&self) -> Option<&MistralConversationsCompat> {
    match self {
      Self::MistralConversations(compat) => Some(compat),
      Self::OpenAICompletions(_)
      | Self::OpenAIResponses(_)
      | Self::AnthropicMessages(_)
      | Self::Bedrock(_)
      | Self::Other(_) => None,
    }
  }
}
