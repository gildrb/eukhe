use eukhe_types::pi_ai::{
  KnownApi, Model, ModelThinkingLevel, SamplingParams, ThinkingBudgets, ThinkingLevel,
  TranscriptContext,
};

use eukhe_bend::wire::{read_nat, Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::Entry;

use crate::api::openai_completions::compat::id_has_prefix;
use crate::models::clamp_thinking_level;
use crate::quirks::{LevelBudgets, Quirks, Rulebook};
use crate::types::{SimpleStreamOptions, StreamOptions};
use crate::utils::context_tokens::{model_tokenizer, output_cap_prompt_tokens};

const CONTEXT_SAFETY_TOKENS: u64 = 64;
const MIN_MAX_TOKENS: u64 = 1024;
pub const OUTPUT_FALLBACK_BUFFER: u64 = 4000;
pub const OPENAI_MAX_OUTPUT_TOKENS: u64 = 64_000;

#[must_use]
pub fn maps_forced_tool_choice(model: &Model, reasoning: Option<ThinkingLevel>) -> bool {
  match KnownApi::parse(model.api.as_str()) {
    Some(KnownApi::AnthropicMessages) => {
      !crate::api::anthropic_messages::manual_thinking(model, reasoning)
        && crate::quirks::Quirks::of(model).tool_choice_native() != Some(false)
    }
    Some(KnownApi::BedrockConverseStream) => {
      crate::api::bedrock_converse_stream::keeps_forced_tool_choice(model, reasoning)
    }
    Some(
      KnownApi::OpenAICompletions
      | KnownApi::MistralConversations
      | KnownApi::OpenAIResponses
      | KnownApi::AzureOpenAIResponses
      | KnownApi::OpenAICodexResponses
      | KnownApi::GoogleGenerativeAI
      | KnownApi::GoogleVertex,
    ) => true,
    Some(KnownApi::PiMessages) | None => false,
  }
}

fn write_window(writer: &mut Writer, model: &Model, context: &TranscriptContext) {
  let prompt = output_cap_prompt_tokens(&model_tokenizer(model), context.messages());
  writer
    .nat(saturated(model.context_window))
    .nat(saturated(prompt))
    .nat(CONTEXT_SAFETY_TOKENS)
    .nat(MIN_MAX_TOKENS)
    .bool(Quirks::of(model).stops_output_at_window().unwrap_or(false));
}

#[must_use]
pub(crate) fn clamps_output_to_model_max(model: &Model) -> bool {
  let quirks = Quirks::of(model);
  id_has_prefix(model, quirks.clamp_output_to_model_max_prefixes())
    || quirks.clamp_output_to_model_max().unwrap_or_else(|| {
      let host = url::Url::parse(&model.base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_lowercase))
        .unwrap_or_default();
      let host = host.strip_suffix('.').unwrap_or(&host);
      let private_172 = host
        .strip_prefix("172.")
        .and_then(|rest| rest.split_once('.'))
        .and_then(|(second, _)| second.parse::<u8>().ok())
        .is_some_and(|second| (16..=31).contains(&second));
      ["llama.cpp", "lm-studio", "vllm", "ollama"].contains(&model.provider.as_str())
        || ["localhost", "127.0.0.1", "0.0.0.0", "::1", "[::1]"].contains(&host)
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || private_172
        || host
          .rsplit_once('.')
          .is_some_and(|(_, last)| last == "local")
    })
}

#[must_use]
pub(crate) fn openai_output_cap(model: &Model, cap: u64, clamp_to_model_max: bool) -> u64 {
  let cap = cap.min(model.max_tokens);
  if clamp_to_model_max {
    cap
  } else {
    cap.min(OPENAI_MAX_OUTPUT_TOKENS)
  }
}

#[must_use]
pub fn resolve_sampling_params(
  model: &Model,
  thinking_level: ModelThinkingLevel,
  request_params: Option<&SamplingParams>,
) -> Option<SamplingParams> {
  let effective = clamp_thinking_level(model, thinking_level);
  let thinking_level_params = model
    .sampling_params_by_thinking_level
    .as_ref()
    .and_then(|by_level| by_level.get(&effective));
  let sources = [
    model.sampling_params.as_ref(),
    thinking_level_params,
    request_params,
  ];
  let mut merged = SamplingParams::new();
  let mut present = false;
  for source in sources.into_iter().flatten() {
    present = true;
    for (key, value) in source {
      merged.insert(key.clone(), value.clone());
    }
  }
  present.then_some(merged)
}

#[must_use]
pub fn build_base_options(
  model: &Model,
  context: &TranscriptContext,
  options: Option<&SimpleStreamOptions>,
  api_key: Option<&str>,
) -> StreamOptions {
  let mut base = options.map_or_default(|options| options.stream.clone());
  let reasoning = options
    .and_then(|options| options.reasoning)
    .map_or(ModelThinkingLevel::Off, ModelThinkingLevel::from);
  base.sampling_params = resolve_sampling_params(model, reasoning, base.sampling_params.as_ref());
  let quirks = Quirks::of(model);
  let needs = quirks.default_output_cap().unwrap_or(true)
    || id_has_prefix(model, quirks.default_output_cap_prefixes())
    || match KnownApi::parse(model.api.as_str()) {
      Some(KnownApi::AnthropicMessages) => true,
      Some(KnownApi::BedrockConverseStream) => {
        crate::api::bedrock_converse_stream::convert::is_anthropic_claude_model(model)
      }
      Some(
        KnownApi::OpenAICompletions
        | KnownApi::MistralConversations
        | KnownApi::OpenAIResponses
        | KnownApi::AzureOpenAIResponses
        | KnownApi::OpenAICodexResponses
        | KnownApi::GoogleGenerativeAI
        | KnownApi::GoogleVertex
        | KnownApi::PiMessages,
      )
      | None => false,
    };
  let cap = budgets_call(
    5,
    |writer| {
      writer.optional(base.max_tokens.map(saturated), Writer::nat);
      writer.nat(saturated(model.max_tokens)).bool(needs);
      write_window(writer, model, context);
    },
    |reader| reader.optional(read_nat),
  );
  base.max_tokens = eukhe_bend::expect_core(Entry::Facts, cap);
  if let Some(api_key) = api_key.filter(|key| !key.is_empty()) {
    base.request.api_key = Some(api_key.to_owned());
  }
  base
}

pub const MIN_ANSWER_TOKENS: u64 = 1024;

#[must_use]
pub fn clamp_reasoning(effort: Option<ThinkingLevel>) -> Option<ThinkingLevel> {
  effort.map(|level| {
    if matches!(level, ThinkingLevel::Xhigh | ThinkingLevel::Max) {
      ThinkingLevel::High
    } else {
      level
    }
  })
}

fn saturated(n: u64) -> u64 {
  n.min(NAT_MAX)
}

const fn level_tag(level: ThinkingLevel) -> u32 {
  match level {
    ThinkingLevel::Minimal => 0,
    ThinkingLevel::Low => 1,
    ThinkingLevel::Medium => 2,
    ThinkingLevel::High => 3,
    ThinkingLevel::Xhigh => 4,
    ThinkingLevel::Max => 5,
  }
}

pub(crate) fn write_customs(writer: &mut Writer, custom: Option<&ThinkingBudgets>) {
  let levels = custom.map_or([None; 4], |budgets| {
    [budgets.minimal, budgets.low, budgets.medium, budgets.high]
  });
  for budget in levels {
    writer.optional(budget.map(saturated), Writer::nat);
  }
}

pub(crate) fn write_budgets(writer: &mut Writer, budgets: &LevelBudgets) {
  for budget in [budgets.minimal, budgets.low, budgets.medium, budgets.high] {
    writer.nat(saturated(budget));
  }
}

pub(crate) fn budgets_call<T>(
  tag: u32,
  write: impl FnOnce(&mut Writer),
  read: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> Result<T, eukhe_bend::Error> {
  let mut writer = Writer::new();
  writer.tag(tag);
  write(&mut writer);
  Entry::Facts.query(&mut writer, read)
}

#[must_use]
pub fn thinking_budget_for_level(
  reasoning_level: ThinkingLevel,
  custom_budgets: Option<&ThinkingBudgets>,
) -> u64 {
  let defaults = Rulebook::shipped().thinking_defaults().budgets;
  let budget = budgets_call(
    0,
    |writer| {
      writer.tag(level_tag(reasoning_level));
      write_customs(writer, custom_budgets);
      write_budgets(writer, &defaults);
    },
    read_nat,
  );
  eukhe_bend::expect_core(Entry::Facts, budget)
}

#[must_use]
pub fn clamp_thinking_budget_to_answer_room(thinking_budget: u64, ceiling: u64) -> u64 {
  let budget = budgets_call(
    1,
    |writer| {
      writer
        .nat(saturated(thinking_budget))
        .nat(saturated(ceiling))
        .nat(MIN_ANSWER_TOKENS);
    },
    read_nat,
  );
  eukhe_bend::expect_core(Entry::Facts, budget)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThinkingTokens {
  pub max_tokens: u64,
  pub thinking_budget: u64,
}

#[must_use]
pub fn adjust_max_tokens_for_thinking(
  model: &Model,
  context: &TranscriptContext,
  base_max_tokens: Option<u64>,
  reasoning_level: ThinkingLevel,
  custom_budgets: Option<&ThinkingBudgets>,
) -> ThinkingTokens {
  let defaults = Rulebook::shipped().thinking_defaults().budgets;
  let fit = budgets_call(
    2,
    |writer| {
      writer.optional(base_max_tokens.map(saturated), Writer::nat);
      writer
        .nat(saturated(model.max_tokens))
        .tag(level_tag(reasoning_level));
      write_customs(writer, custom_budgets);
      write_budgets(writer, &defaults);
      writer.nat(OUTPUT_FALLBACK_BUFFER);
      write_window(writer, model, context);
    },
    |reader| {
      Ok(ThinkingTokens {
        max_tokens: reader.nat()?,
        thinking_budget: reader.nat()?,
      })
    },
  );
  eukhe_bend::expect_core(Entry::Facts, fit)
}

#[must_use]
pub fn aux_output_cap(custom_budgets: Option<&ThinkingBudgets>) -> u64 {
  let defaults = Rulebook::shipped().thinking_defaults().budgets;
  let cap = budgets_call(
    4,
    |writer| {
      write_customs(writer, custom_budgets);
      write_budgets(writer, &defaults);
      writer.nat(MIN_ANSWER_TOKENS).nat(NAT_MAX);
    },
    read_nat,
  );
  eukhe_bend::expect_core(Entry::Facts, cap)
}
