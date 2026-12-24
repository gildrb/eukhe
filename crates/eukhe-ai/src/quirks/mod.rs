use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{LazyLock, Mutex, PoisonError};

use eukhe_bend::rules::model_facts;
use eukhe_bend::rules::model_name::{self, NameRule};
use eukhe_bend::rules::quirks as compiled;
use eukhe_bend::wire::WireError;
use eukhe_bend::{expect_core, Entry};
use serde::Deserialize;
use serde_json::Value as JsonValue;

use crate::capabilities::{Capability, Dialect};
use crate::types::{
  MaxTokensField, Model, ModelThinkingLevel, SessionAffinityFormat, ThinkingFormat,
  ThinkingLevelMap,
};

mod name_rules;
mod prices;
mod provider_defaults;
mod revision;
mod tiers;

pub use prices::{cache_write_1h_multiplier, service_tier_multiplier};
pub use provider_defaults::{provider_default_model, provider_defaults};
pub use revision::RevisionRangeError;
pub use tiers::{service_tiers, supports_service_tier};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
  Family,
  Model,
  Host,
}

impl Layer {
  const fn definition(self) -> (&'static str, compiled::Layer) {
    match self {
      Self::Family => ("family", compiled::Layer::Family),
      Self::Model => ("model", compiled::Layer::Model),
      Self::Host => ("host", compiled::Layer::Host),
    }
  }
}

impl fmt::Display for Layer {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.definition().0)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Directive {
  Store,
  DeveloperRole,
  DeveloperRolePrefixes,
  ReasoningEffort,
  MaxTokensField,
  ReasoningContentOnAssistant,
  ThinkingFormat,
  AnthropicCacheControlPrefixes,
  SessionAffinityHeaders,
  SessionAffinityFormat,
  LongCacheRetention,
  StrictTools,
  StrictCap,
  GoogleValidatedTools,
  QwenChatTemplate,
  AdaptiveThinking,
  ThinkingBlockBinding,
  ThinkingDisplay,
  BudgetEffort,
  BetweenToolsThinking,
  DisabledThinking,
  PromptCaching,
  ExplicitCacheBreakpoints,
  GoogleThinkingLevel,
  ThinkingBudgets,
  ToolChoiceNative,
  ToolChoiceFree,
  PromptProgress,
  ThinkingLadder,
  GoogleToolCallIds,
  GoogleMultimodalFunctionResponse,
  BedrockReasoning,
  ToolCallIdLimit,
  CompoundToolCallIds,
  ServiceTierField,
  ReasoningOffField,
  EncryptedReasoning,
  ReasoningContentSignature,
  StopsOutputAtWindow,
  ReasoningSummary,
  ReasoningOffNone,
  DefaultOutputCap,
  DefaultOutputCapPrefixes,
  ClampOutputToModelMax,
  ClampOutputToModelMaxPrefixes,
  Endpoint(Capability),
}

impl Directive {
  pub const ALL: &'static [Self] = &[
    Self::Store,
    Self::DeveloperRole,
    Self::DeveloperRolePrefixes,
    Self::ReasoningEffort,
    Self::MaxTokensField,
    Self::ReasoningContentOnAssistant,
    Self::ThinkingFormat,
    Self::AnthropicCacheControlPrefixes,
    Self::SessionAffinityHeaders,
    Self::SessionAffinityFormat,
    Self::LongCacheRetention,
    Self::StrictTools,
    Self::StrictCap,
    Self::GoogleValidatedTools,
    Self::QwenChatTemplate,
    Self::AdaptiveThinking,
    Self::ThinkingBlockBinding,
    Self::ThinkingDisplay,
    Self::BudgetEffort,
    Self::BetweenToolsThinking,
    Self::DisabledThinking,
    Self::PromptCaching,
    Self::ExplicitCacheBreakpoints,
    Self::GoogleThinkingLevel,
    Self::ThinkingBudgets,
    Self::ToolChoiceNative,
    Self::ToolChoiceFree,
    Self::PromptProgress,
    Self::ThinkingLadder,
    Self::GoogleToolCallIds,
    Self::GoogleMultimodalFunctionResponse,
    Self::BedrockReasoning,
    Self::ToolCallIdLimit,
    Self::CompoundToolCallIds,
    Self::ServiceTierField,
    Self::ReasoningOffField,
    Self::EncryptedReasoning,
    Self::ReasoningContentSignature,
    Self::StopsOutputAtWindow,
    Self::ReasoningSummary,
    Self::ReasoningOffNone,
    Self::DefaultOutputCap,
    Self::DefaultOutputCapPrefixes,
    Self::ClampOutputToModelMax,
    Self::ClampOutputToModelMaxPrefixes,
    Self::Endpoint(Capability::CountTokens),
    Self::Endpoint(Capability::ListModels),
    Self::Endpoint(Capability::Embed),
    Self::Endpoint(Capability::GenerateImage),
    Self::Endpoint(Capability::Tokenize),
    Self::Endpoint(Capability::Usage),
    Self::Endpoint(Capability::WebSearch),
    Self::Endpoint(Capability::Compact),
  ];

  #[must_use]
  pub const fn as_str(self) -> &'static str {
    self.definition().0
  }

  #[must_use]
  pub const fn kind(self) -> ValueKind {
    self.definition().1
  }

  const fn definition(self) -> (&'static str, ValueKind) {
    use ValueKind::{Bool, Count, Prefixes};

    match self {
      Self::Store => ("store", Bool),
      Self::DeveloperRole => ("developer_role", Bool),
      Self::DeveloperRolePrefixes => ("developer_role_prefixes", Prefixes),
      Self::ReasoningEffort => ("reasoning_effort", Bool),
      Self::MaxTokensField => ("max_tokens_field", ValueKind::MaxTokensField),
      Self::ReasoningContentOnAssistant => ("reasoning_content_on_assistant", Bool),
      Self::ThinkingFormat => ("thinking_format", ValueKind::ThinkingFormat),
      Self::AnthropicCacheControlPrefixes => ("anthropic_cache_control_prefixes", Prefixes),
      Self::SessionAffinityHeaders => ("session_affinity_headers", Bool),
      Self::SessionAffinityFormat => ("session_affinity_format", ValueKind::SessionAffinityFormat),
      Self::LongCacheRetention => ("long_cache_retention", Bool),
      Self::StrictTools => ("strict_tools", Bool),
      Self::StrictCap => ("strict_cap", Count),
      Self::GoogleValidatedTools => ("google_validated_tools", Bool),
      Self::QwenChatTemplate => ("qwen_chat_template", Bool),
      Self::AdaptiveThinking => ("adaptive_thinking", Bool),
      Self::ThinkingBlockBinding => ("thinking_block_binding", Bool),
      Self::ThinkingDisplay => ("thinking_display", Bool),
      Self::BudgetEffort => ("budget_effort", Bool),
      Self::BetweenToolsThinking => ("between_tools_thinking", Bool),
      Self::DisabledThinking => ("disabled_thinking", Bool),
      Self::PromptCaching => ("prompt_caching", Bool),
      Self::ExplicitCacheBreakpoints => ("explicit_cache_breakpoints", Bool),
      Self::GoogleThinkingLevel => ("google_thinking_level", Bool),
      Self::ThinkingBudgets => ("thinking_budgets", ValueKind::ThinkingBudgets),
      Self::ToolChoiceNative => ("tool_choice_native", Bool),
      Self::ToolChoiceFree => ("tool_choice_free", Bool),
      Self::PromptProgress => ("prompt_progress", Bool),
      Self::ThinkingLadder => ("thinking_ladder", ValueKind::ThinkingLadder),
      Self::GoogleToolCallIds => ("google_tool_call_ids", Bool),
      Self::GoogleMultimodalFunctionResponse => ("google_multimodal_function_response", Bool),
      Self::BedrockReasoning => ("bedrock_reasoning", ValueKind::BedrockReasoning),
      Self::ToolCallIdLimit => ("tool_call_id_limit", Count),
      Self::CompoundToolCallIds => ("compound_tool_call_ids", Bool),
      Self::ServiceTierField => ("service_tier_field", Bool),
      Self::ReasoningOffField => ("reasoning_off_field", Bool),
      Self::EncryptedReasoning => ("encrypted_reasoning", Bool),
      Self::ReasoningContentSignature => ("reasoning_content_signature", Bool),
      Self::StopsOutputAtWindow => ("stops_output_at_window", Bool),
      Self::ReasoningSummary => ("reasoning_summary", Bool),
      Self::ReasoningOffNone => ("reasoning_off_none", Bool),
      Self::DefaultOutputCap => ("default_output_cap", Bool),
      Self::DefaultOutputCapPrefixes => ("default_output_cap_prefixes", Prefixes),
      Self::ClampOutputToModelMax => ("clamp_output_to_model_max", Bool),
      Self::ClampOutputToModelMaxPrefixes => ("clamp_output_to_model_max_prefixes", Prefixes),
      Self::Endpoint(capability) => (capability.as_str(), ValueKind::Endpoint(capability)),
    }
  }

  fn id(self) -> u64 {
    Self::ALL
      .iter()
      .position(|directive| *directive == self)
      .and_then(|index| u64::try_from(index).ok())
      .unwrap_or(u64::MAX)
  }

  #[must_use]
  pub fn parse(name: &str) -> Option<Self> {
    Self::named(name).map(|(_, directive)| directive)
  }

  fn named(name: &str) -> Option<(usize, Self)> {
    Self::ALL
      .iter()
      .copied()
      .enumerate()
      .find(|(_, directive)| directive.as_str() == name)
  }

  #[must_use]
  pub const fn capability(self) -> Option<Capability> {
    let Self::Endpoint(capability) = self else {
      return None;
    };
    Some(capability)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
  Bool,
  Count,
  Prefixes,
  MaxTokensField,
  ThinkingFormat,
  SessionAffinityFormat,
  ThinkingLadder,
  ThinkingBudgets,
  BedrockReasoning,
  Endpoint(Capability),
}

impl ValueKind {
  fn parse_wire<T>(
    raw: &JsonValue,
    parse: fn(&str) -> Option<T>,
    wrap: fn(T) -> Value,
  ) -> Option<Value> {
    parse(raw.as_str()?).map(wrap)
  }

  #[must_use]
  pub fn parse(self, raw: &JsonValue) -> Option<Value> {
    match self {
      Self::Bool => raw.as_bool().map(Value::Bool),
      Self::Count => u32::try_from(raw.as_u64()?).ok().map(Value::Count),
      Self::Prefixes => raw
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()
        .map(Value::Prefixes),
      Self::MaxTokensField => Self::parse_wire(raw, MaxTokensField::parse, Value::MaxTokensField),
      Self::ThinkingFormat => Self::parse_wire(raw, ThinkingFormat::parse, Value::ThinkingFormat),
      Self::SessionAffinityFormat => Self::parse_wire(
        raw,
        SessionAffinityFormat::parse,
        Value::SessionAffinityFormat,
      ),
      Self::ThinkingLadder => ThinkingLevelMap::deserialize(raw)
        .ok()
        .map(Value::ThinkingLadder),
      Self::ThinkingBudgets => LevelBudgets::deserialize(raw)
        .ok()
        .filter(|budgets| [budgets.minimal, budgets.low, budgets.medium, budgets.high].is_sorted())
        .map(Value::ThinkingBudgets),
      Self::BedrockReasoning => match raw.as_str()? {
        "claude" => Some(Value::BedrockReasoning(model_facts::Shape::Claude)),
        "gpt" => Some(Value::BedrockReasoning(model_facts::Shape::Gpt)),
        _ => None,
      },
      Self::Endpoint(capability) => {
        if raw.as_bool() == Some(false) {
          return Some(Value::Endpoint(None));
        }
        Dialect::parse(raw.as_str()?)
          .filter(|dialect| dialect.endpoint(capability).is_some())
          .map(|dialect| Value::Endpoint(Some(dialect)))
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
  Bool(bool),
  Count(u32),
  BedrockReasoning(model_facts::Shape),
  Prefixes(Vec<String>),
  MaxTokensField(MaxTokensField),
  ThinkingFormat(ThinkingFormat),
  SessionAffinityFormat(SessionAffinityFormat),
  ThinkingLadder(ThinkingLevelMap),
  ThinkingBudgets(LevelBudgets),
  Endpoint(Option<Dialect>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelBudgets {
  pub minimal: u64,
  pub low: u64,
  pub medium: u64,
  pub high: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer<'a> {
  Known(&'a Value),
  Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawRule {
  pub layer: Layer,
  pub target: String,
  pub directive: String,
  pub value: JsonValue,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum QuirksError {
  #[error("the {layer} rule for `{target}` sets the unknown directive `{directive}`")]
  UnknownDirective {
    layer: Layer,
    target: String,
    directive: String,
  },
  #[error(
    "the {layer} rule for `{target}` sets `{directive}` to {value}, which is not a {kind:?}"
  )]
  BadValue {
    layer: Layer,
    target: String,
    directive: String,
    value: JsonValue,
    kind: ValueKind,
  },
  #[error("two {layer} rules for `{target}` set `{directive}` to {first} and {second}")]
  Clash {
    layer: Layer,
    target: String,
    directive: String,
    first: JsonValue,
    second: JsonValue,
  },
  #[error("the rulebook is not valid: {0}")]
  Format(String),
  #[error("family `{family}` has a bad rule: {reason}")]
  BadRule { family: String, reason: String },
  #[error("family `{family}` has a bad revision range: {source}")]
  BadRevision {
    family: String,
    #[source]
    source: RevisionRangeError,
  },
  #[error("two {layer} definitions have the id `{id}`")]
  DuplicateId { layer: Layer, id: String },
  #[error("`{key}` names two hosts: `{first}` and `{second}`")]
  SharedKey {
    key: String,
    first: String,
    second: String,
  },
  #[error("a {layer} rule targets `{target}`, which no {layer} definition names")]
  UndefinedTarget { layer: Layer, target: String },
  #[error("a service tier entry names the family `{family}`, which no family definition names")]
  UndefinedTierFamily { family: String },
  #[error("host `{host}` serves capability lookups only, but its rule sets `{directive}`")]
  WireDirectiveOnCapabilityHost { host: String, directive: String },
  #[error("family `{family}` is outside `{outside}`, which no family definition names")]
  UndefinedOutside { family: String, outside: String },
  #[error("family `{family}` is outside `{outside}`, which is itself outside other families")]
  NestedOutside { family: String, outside: String },
  #[error(transparent)]
  FamilyOverlap(#[from] FamilyOverlap),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
  Wire,
  Capabilities,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum HostScope {
  #[default]
  All,
  Capabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("model `{model}` matches two families: `{first}` and `{second}`")]
pub struct FamilyOverlap {
  pub model: String,
  pub first: String,
  pub second: String,
}

#[derive(Debug)]
pub struct Rules {
  book: Mutex<compiled::Book>,
  targets: [HashMap<String, u64>; 3],
  values: Vec<Value>,
}

fn value_id(values: &mut Vec<Value>, value: Value) -> u64 {
  let index = values
    .iter()
    .position(|known| *known == value)
    .unwrap_or_else(|| {
      values.push(value);
      values.len() - 1
    });
  u64::try_from(index).unwrap_or(u64::MAX)
}

fn ok_or_errors<T>(value: Option<T>, errors: Vec<QuirksError>) -> Result<T, Vec<QuirksError>> {
  value.filter(|_| errors.is_empty()).ok_or(errors)
}

/// # Errors
pub fn compile(rules: &[RawRule]) -> Result<Rules, Vec<QuirksError>> {
  let mut targets: [HashMap<String, u64>; 3] = Default::default();
  let mut unknown: HashMap<&str, u64> = HashMap::new();
  let mut values = Vec::new();
  let mut facts = Vec::with_capacity(rules.len());
  let mut sources = Vec::with_capacity(rules.len());
  let mut errors: Vec<(usize, QuirksError)> = Vec::new();
  let known_count = Directive::ALL.len() as u64;
  for (index, rule) in rules.iter().enumerate() {
    let (directive, value) = if let Some((id, directive)) = Directive::named(&rule.directive) {
      let kind = directive.kind();
      let Some(value) = kind.parse(&rule.value) else {
        errors.push((
          index,
          QuirksError::BadValue {
            layer: rule.layer,
            target: rule.target.clone(),
            directive: rule.directive.clone(),
            value: rule.value.clone(),
            kind,
          },
        ));
        continue;
      };
      (id as u64, value_id(&mut values, value))
    } else {
      let next = known_count + unknown.len() as u64;
      (*unknown.entry(&rule.directive).or_insert(next), 0)
    };
    let ids = &mut targets[rule.layer as usize];
    let next = ids.len() as u64 + 1;
    let target = *ids.entry(rule.target.clone()).or_insert(next);
    facts.push(compiled::Rule {
      layer: rule.layer.definition().1,
      target,
      directive,
      value,
    });
    sources.push(index);
  }
  let known: Vec<u64> = (0..known_count).collect();
  let (book, verdicts) = expect_core(Entry::Quirks, compiled::Book::open(&known, &facts));
  for (verdict, &index) in verdicts.into_iter().zip(&sources) {
    let rule = &rules[index];
    match verdict {
      compiled::Verdict::Fine => {}
      compiled::Verdict::UnknownDirective => errors.push((
        index,
        QuirksError::UnknownDirective {
          layer: rule.layer,
          target: rule.target.clone(),
          directive: rule.directive.clone(),
        },
      )),
      compiled::Verdict::ClashesWith(other) => {
        let other = expect_core(
          Entry::Quirks,
          sources.get(other).ok_or(WireError::Malformed {
            at: 0,
            expected: "the index of a rule",
          }),
        );
        errors.push((
          index,
          QuirksError::Clash {
            layer: rule.layer,
            target: rule.target.clone(),
            directive: rule.directive.clone(),
            first: rule.value.clone(),
            second: rules[*other].value.clone(),
          },
        ));
      }
    }
  }
  errors.sort_by_key(|(index, _)| *index);
  ok_or_errors(
    book.map(|book| Rules {
      book: Mutex::new(book),
      targets,
      values,
    }),
    errors.into_iter().map(|(_, error)| error).collect(),
  )
}

impl Rules {
  #[must_use]
  pub fn lookup(&self, query: &Query<'_>, directive: Directive) -> Answer<'_> {
    let id = |layer: Layer, target: Option<&str>| {
      target
        .and_then(|target| self.targets[layer as usize].get(target))
        .copied()
        .unwrap_or(0)
    };
    let query = compiled::Query {
      family: id(Layer::Family, query.family),
      model: id(Layer::Model, Some(query.model)),
      host: id(Layer::Host, query.host),
    };
    let value = expect_core(
      Entry::Quirks,
      self
        .book
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .lookup(query, directive.id()),
    );
    value.map_or(Answer::Unknown, |value| {
      Answer::Known(expect_core(
        Entry::Quirks,
        usize::try_from(value)
          .ok()
          .and_then(|value| self.values.get(value))
          .ok_or(WireError::Malformed {
            at: 0,
            expected: "a value id of the rulebook",
          }),
      ))
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query<'a> {
  pub family: Option<&'a str>,
  pub model: &'a str,
  pub host: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelKey<'a> {
  pub id: &'a str,
  pub name: &'a str,
  pub api: &'a str,
  pub provider: &'a str,
  pub base_url: &'a str,
}

impl<'a> From<&'a Model> for ModelKey<'a> {
  fn from(model: &'a Model) -> Self {
    Self {
      id: &model.id,
      name: &model.name,
      api: model.api.as_str(),
      provider: model.provider.as_str(),
      base_url: &model.base_url,
    }
  }
}

impl<'a> From<&'a eukhe_types::ai::Model> for ModelKey<'a> {
  fn from(model: &'a eukhe_types::ai::Model) -> Self {
    Self {
      id: &model.id,
      name: &model.name,
      api: model.api.as_str(),
      provider: model.provider.as_str(),
      base_url: &model.base_url,
    }
  }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThinkingDefaults {
  pub reasoning: Vec<ModelThinkingLevel>,
  pub plain: Vec<ModelThinkingLevel>,
  #[serde(default)]
  pub budgets: LevelBudgets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum MatchOn {
  Id,
  Names,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionEntry {
  prefix: String,
  range: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FamilyEntry {
  id: String,
  on: MatchOn,
  #[serde(rename = "match")]
  rules: Vec<name_rules::NameRuleEntry>,
  revision: Option<RevisionEntry>,
  #[serde(default)]
  except: Vec<name_rules::NameRuleEntry>,
  #[serde(default)]
  outside: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HostEntry {
  id: String,
  #[serde(default)]
  apis: Vec<String>,
  #[serde(default)]
  providers: Vec<String>,
  #[serde(default)]
  urls: Vec<String>,
  #[serde(default)]
  scope: HostScope,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleEntry {
  layer: Layer,
  target: String,
  set: serde_json::Map<String, JsonValue>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulebookEntry {
  families: Vec<FamilyEntry>,
  hosts: Vec<HostEntry>,
  rules: Vec<RuleEntry>,
  #[serde(default)]
  service_tiers: Vec<tiers::TierEntry>,
  #[serde(default)]
  thinking_defaults: ThinkingDefaults,
  #[serde(default)]
  service_tier_prices: prices::TierPrices,
  #[serde(default)]
  cache_write_1h_prices: prices::LongWritePrices,
  #[serde(default)]
  provider_defaults: provider_defaults::ProviderDefaults,
}

#[derive(Debug)]
struct Family {
  id: String,
  on: MatchOn,
  rules: Vec<NameRule>,
  except: Vec<NameRule>,
  revision: Option<(String, revision::Range)>,
  outside: Vec<usize>,
}

impl RevisionEntry {
  fn compile(self) -> Result<(String, revision::Range), RevisionRangeError> {
    revision::Range::parse(&self.range).map(|range| (self.prefix.to_lowercase(), range))
  }
}

#[derive(Debug)]
pub struct Rulebook {
  families: Vec<Family>,
  by_api: HashMap<String, String>,
  by_provider: HashMap<String, String>,
  by_url: Vec<(String, String)>,
  capability_hosts: HashSet<String>,
  rules: Rules,
  service_tiers: Vec<tiers::TierEntry>,
  thinking_defaults: ThinkingDefaults,
  service_tier_prices: prices::TierPrices,
  cache_write_1h_prices: prices::LongWritePrices,
  provider_defaults: provider_defaults::ProviderDefaults,
}

#[cfg(test)]
pub(crate) fn match_candidates(model_id: &str, model_name: &str) -> Vec<String> {
  match_candidates_of(&[(model_id, model_name)]).swap_remove(0)
}

fn match_candidates_of(keys: &[(&str, &str)]) -> Vec<Vec<String>> {
  let lower: Vec<Vec<String>> = keys
    .iter()
    .map(|(id, name)| {
      let mut names = vec![id.to_lowercase()];
      names.extend((!name.is_empty()).then_some(name.to_lowercase()));
      names
    })
    .collect();
  let flat: Vec<&str> = lower.iter().flatten().map(String::as_str).collect();
  let mut dashed = model_name::dash(&flat).into_iter();
  lower
    .into_iter()
    .map(|names| {
      names
        .into_iter()
        .zip(dashed.by_ref())
        .flat_map(|(lower, dashed)| [lower, dashed])
        .collect()
    })
    .collect()
}

fn claim(
  map: &mut HashMap<String, String>,
  key: String,
  host: &str,
  errors: &mut Vec<QuirksError>,
) {
  if let Some(first) = map.get(&key) {
    errors.push(QuirksError::SharedKey {
      key,
      first: first.clone(),
      second: host.to_owned(),
    });
  } else {
    map.insert(key, host.to_owned());
  }
}

static SHIPPED: LazyLock<Rulebook> = LazyLock::new(|| {
  Rulebook::from_json(include_str!("rulebook.json")).unwrap_or_else(|errors| {
    let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
    panic!(
      "the shipped quirks rulebook does not compile: {}",
      errors.join("; ")
    )
  })
});

static REPORTED_OVERLAPS: LazyLock<Mutex<HashSet<String>>> =
  LazyLock::new(|| Mutex::new(HashSet::new()));

impl Rulebook {
  /// # Panics
  #[must_use]
  pub fn shipped() -> &'static Self {
    &SHIPPED
  }

  /// # Errors
  #[allow(clippy::too_many_lines)] // one parse-and-check pass; each check is a short loop
  pub fn from_json(text: &str) -> Result<Self, Vec<QuirksError>> {
    let entry: RulebookEntry =
      serde_json::from_str(text).map_err(|error| vec![QuirksError::Format(error.to_string())])?;
    let mut errors = Vec::new();
    let mut pending: Vec<(Family, Vec<String>)> = Vec::new();
    for family in entry.families {
      if pending.iter().any(|(known, _)| known.id == family.id) {
        errors.push(QuirksError::DuplicateId {
          layer: Layer::Family,
          id: family.id,
        });
        continue;
      }
      let revision = match family.revision.map(RevisionEntry::compile).transpose() {
        Ok(revision) => revision,
        Err(source) => {
          errors.push(QuirksError::BadRevision {
            family: family.id,
            source,
          });
          continue;
        }
      };
      match (
        name_rules::rules(family.rules),
        name_rules::rules(family.except),
      ) {
        (Ok(rules), Ok(except)) => {
          let compiled = Family {
            id: family.id,
            on: family.on,
            rules,
            except,
            revision,
            outside: Vec::new(),
          };
          pending.push((compiled, family.outside));
        }
        (Err(reason), _) | (Ok(_), Err(reason)) => errors.push(QuirksError::BadRule {
          family: family.id,
          reason,
        }),
      }
    }
    pending.sort_unstable_by(|(left, _), (right, _)| left.id.cmp(&right.id));
    let (mut families, outside_names): (Vec<_>, Vec<_>) = pending.into_iter().unzip();
    for (index, names) in outside_names.iter().enumerate() {
      for name in names {
        match families.binary_search_by(|family| family.id.cmp(name)) {
          Err(_) => errors.push(QuirksError::UndefinedOutside {
            family: families[index].id.clone(),
            outside: name.clone(),
          }),
          Ok(other) if !outside_names[other].is_empty() => {
            errors.push(QuirksError::NestedOutside {
              family: families[index].id.clone(),
              outside: name.clone(),
            });
          }
          Ok(other) => families[index].outside.push(other),
        }
      }
    }
    let mut host_ids = HashSet::new();
    let mut by_api = HashMap::new();
    let mut by_provider = HashMap::new();
    let mut by_url = Vec::new();
    let mut capability_hosts = HashSet::new();
    for host in entry.hosts {
      if host_ids.contains(&host.id) {
        errors.push(QuirksError::DuplicateId {
          layer: Layer::Host,
          id: host.id,
        });
        continue;
      }
      if host.scope == HostScope::Capabilities {
        capability_hosts.insert(host.id.clone());
      }
      for api in host.apis {
        claim(&mut by_api, api, &host.id, &mut errors);
      }
      for provider in host.providers {
        claim(&mut by_provider, provider, &host.id, &mut errors);
      }
      by_url.extend(
        host
          .urls
          .iter()
          .map(|url| (url.to_lowercase(), host.id.clone())),
      );
      host_ids.insert(host.id);
    }
    by_url.sort_unstable_by(|(left, left_host), (right, right_host)| {
      right
        .len()
        .cmp(&left.len())
        .then_with(|| left_host.cmp(right_host))
    });
    let raw: Vec<RawRule> = entry
      .rules
      .into_iter()
      .flat_map(|RuleEntry { layer, target, set }| {
        set.into_iter().map(move |(directive, value)| RawRule {
          layer,
          target: target.clone(),
          directive,
          value,
        })
      })
      .collect();
    let family_exists = |id: &str| {
      families
        .binary_search_by(|family| family.id.as_str().cmp(id))
        .is_ok()
    };
    let rules = match compile(&raw) {
      Ok(rules) => {
        let mut undefined = HashSet::new();
        let mut wire_on_capabilities = HashSet::new();
        for rule in &raw {
          let defined = match rule.layer {
            Layer::Family => family_exists(&rule.target),
            Layer::Model => true,
            Layer::Host => host_ids.contains(&rule.target),
          };
          if !defined && undefined.insert((rule.layer, rule.target.as_str())) {
            errors.push(QuirksError::UndefinedTarget {
              layer: rule.layer,
              target: rule.target.clone(),
            });
          }
          if rule.layer == Layer::Host
            && capability_hosts.contains(&rule.target)
            && !matches!(
              Directive::parse(&rule.directive),
              Some(Directive::Endpoint(_) | Directive::PromptProgress)
            )
            && wire_on_capabilities.insert((rule.target.as_str(), rule.directive.as_str()))
          {
            errors.push(QuirksError::WireDirectiveOnCapabilityHost {
              host: rule.target.clone(),
              directive: rule.directive.clone(),
            });
          }
        }
        Some(rules)
      }
      Err(compile_errors) => {
        errors.extend(compile_errors);
        None
      }
    };
    errors.extend(
      entry
        .service_tiers
        .iter()
        .filter_map(|tier| tier.family.as_ref())
        .filter(|target| !family_exists(target))
        .map(|target| QuirksError::UndefinedTierFamily {
          family: target.clone(),
        }),
    );
    ok_or_errors(
      rules.map(|rules| Self {
        families,
        by_api,
        by_provider,
        by_url,
        capability_hosts,
        rules,
        service_tiers: entry.service_tiers,
        thinking_defaults: entry.thinking_defaults,
        service_tier_prices: entry.service_tier_prices,
        cache_write_1h_prices: entry.cache_write_1h_prices,
        provider_defaults: entry.provider_defaults,
      }),
      errors,
    )
  }

  /// # Errors
  pub fn query<'a>(&'a self, model: &'a Model, lookup: Lookup) -> Result<Query<'a>, FamilyOverlap> {
    self
      .family(&model.id, &model.name)
      .map(|family| self.targets(model.into(), family, lookup))
  }

  fn targets<'a>(
    &'a self,
    model: ModelKey<'a>,
    family: Option<&'a str>,
    lookup: Lookup,
  ) -> Query<'a> {
    Query {
      family,
      model: model.id,
      host: self.host(model, lookup),
    }
  }

  /// # Errors
  pub fn family(&self, id: &str, name: &str) -> Result<Option<&str>, FamilyOverlap> {
    self.families(&[(id, name)]).swap_remove(0)
  }

  fn families(&self, keys: &[(&str, &str)]) -> Vec<Result<Option<&str>, FamilyOverlap>> {
    let candidates = match_candidates_of(keys);
    let sets: Vec<&[NameRule]> = self
      .families
      .iter()
      .flat_map(|family| [family.rules.as_slice(), family.except.as_slice()])
      .collect();
    let groups: Vec<&[String]> = candidates
      .iter()
      .flat_map(|names| [&names[..1], names.as_slice()])
      .collect();
    let verdicts = model_name::holds(&sets, &groups);
    let width = sets.len();
    keys
      .iter()
      .enumerate()
      .map(|(key, (id, _))| {
        let on_id = &verdicts[2 * key * width..(2 * key + 1) * width];
        let on_names = &verdicts[(2 * key + 1) * width..(2 * key + 2) * width];
        let own: Vec<bool> = self
          .families
          .iter()
          .enumerate()
          .map(|(index, family)| {
            let verdicts = match family.on {
              MatchOn::Id => on_id,
              MatchOn::Names => on_names,
            };
            verdicts[2 * index]
              && !verdicts[2 * index + 1]
              && family.revision.as_ref().is_none_or(|(prefix, range)| {
                range.holds(revision::of(id, prefix).unwrap_or_default())
              })
          })
          .collect();
        let mut matching = self
          .families
          .iter()
          .zip(&own)
          .filter(|(family, own_match)| {
            **own_match && !family.outside.iter().any(|index| own[*index])
          })
          .map(|(family, _)| family);
        let family = matching.next();
        if let (Some(first), Some(second)) = (family, matching.next()) {
          return Err(FamilyOverlap {
            model: (*id).to_owned(),
            first: first.id.clone(),
            second: second.id.clone(),
          });
        }
        Ok(family.map(|family| family.id.as_str()))
      })
      .collect()
  }

  fn host(&self, model: ModelKey<'_>, lookup: Lookup) -> Option<&str> {
    let serves = |host: &&String| match lookup {
      Lookup::Capabilities => true,
      Lookup::Wire => !self.capability_hosts.contains(host.as_str()),
    };
    self
      .by_api
      .get(model.api)
      .filter(serves)
      .or_else(|| self.by_provider.get(model.provider).filter(serves))
      .or_else(|| {
        let base_url = model.base_url.to_lowercase();
        self
          .by_url
          .iter()
          .find(|(fragment, host)| base_url.contains(fragment.as_str()) && serves(&host))
          .map(|(_, host)| host)
      })
      .map(String::as_str)
  }

  /// # Errors
  pub fn check_catalog<'m>(
    &self,
    models: impl IntoIterator<Item = &'m Model>,
  ) -> Result<(), Vec<QuirksError>> {
    let keys: Vec<(&str, &str)> = models
      .into_iter()
      .map(|model| (model.id.as_ref(), model.name.as_ref()))
      .collect();
    let errors: Vec<QuirksError> = self
      .families(&keys)
      .into_iter()
      .filter_map(|family| family.err().map(QuirksError::from))
      .collect();
    ok_or_errors(Some(()), errors)
  }

  #[must_use]
  pub fn lookup(&self, query: &Query<'_>, directive: Directive) -> Answer<'_> {
    self.rules.lookup(query, directive)
  }

  #[must_use]
  pub const fn thinking_defaults(&self) -> &ThinkingDefaults {
    &self.thinking_defaults
  }
}

fn shipped_family(id: &str, name: &str) -> Option<&'static str> {
  Rulebook::shipped()
    .family(id, name)
    .unwrap_or_else(|error| {
      let first_report = REPORTED_OVERLAPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id.to_owned());
      if first_report {
        tracing::error!(%error, "quirks: the model names no family");
      }
      None
    })
}

#[derive(Debug, Clone, Copy)]
pub struct Quirks<'a> {
  query: Query<'a>,
}

impl<'a> Quirks<'a> {
  #[must_use]
  pub fn of(model: impl Into<ModelKey<'a>>) -> Self {
    Self::for_lookup(model, Lookup::Wire)
  }

  #[must_use]
  pub fn for_lookup(model: impl Into<ModelKey<'a>>, lookup: Lookup) -> Self {
    let model = model.into();
    let family = shipped_family(model.id, model.name);
    Self {
      query: Rulebook::shipped().targets(model, family, lookup),
    }
  }

  #[must_use]
  pub const fn query(&self) -> Query<'a> {
    self.query
  }

  fn answer(&self, directive: Directive) -> Answer<'static> {
    Rulebook::shipped().lookup(&self.query, directive)
  }

  fn flag(&self, directive: Directive) -> Option<bool> {
    let Answer::Known(Value::Bool(flag)) = self.answer(directive) else {
      return None;
    };
    Some(*flag)
  }

  fn prefixes(&self, directive: Directive) -> Option<&'static [String]> {
    let Answer::Known(Value::Prefixes(prefixes)) = self.answer(directive) else {
      return None;
    };
    Some(prefixes)
  }

  #[must_use]
  pub fn store(&self) -> Option<bool> {
    self.flag(Directive::Store)
  }

  #[must_use]
  pub fn developer_role(&self) -> Option<bool> {
    self.flag(Directive::DeveloperRole)
  }

  #[must_use]
  pub fn developer_role_prefixes(&self) -> Option<&'static [String]> {
    self.prefixes(Directive::DeveloperRolePrefixes)
  }

  #[must_use]
  pub fn reasoning_effort(&self) -> Option<bool> {
    self.flag(Directive::ReasoningEffort)
  }

  #[must_use]
  pub fn max_tokens_field(&self) -> Option<MaxTokensField> {
    let Answer::Known(Value::MaxTokensField(field)) = self.answer(Directive::MaxTokensField) else {
      return None;
    };
    Some(*field)
  }

  #[must_use]
  pub fn reasoning_content_on_assistant(&self) -> Option<bool> {
    self.flag(Directive::ReasoningContentOnAssistant)
  }

  #[must_use]
  pub fn thinking_format(&self) -> Option<ThinkingFormat> {
    let Answer::Known(Value::ThinkingFormat(format)) = self.answer(Directive::ThinkingFormat)
    else {
      return None;
    };
    Some(*format)
  }

  #[must_use]
  pub fn anthropic_cache_control_prefixes(&self) -> Option<&'static [String]> {
    self.prefixes(Directive::AnthropicCacheControlPrefixes)
  }

  #[must_use]
  pub fn session_affinity_headers(&self) -> Option<bool> {
    self.flag(Directive::SessionAffinityHeaders)
  }

  #[must_use]
  pub fn session_affinity_format(&self) -> Option<SessionAffinityFormat> {
    let Answer::Known(Value::SessionAffinityFormat(format)) =
      self.answer(Directive::SessionAffinityFormat)
    else {
      return None;
    };
    Some(*format)
  }

  #[must_use]
  pub fn long_cache_retention(&self) -> Option<bool> {
    self.flag(Directive::LongCacheRetention)
  }

  #[must_use]
  pub fn strict_tools(&self) -> Option<bool> {
    self.flag(Directive::StrictTools)
  }

  #[must_use]
  pub fn strict_cap(&self) -> Option<u32> {
    self.count(Directive::StrictCap)
  }

  #[must_use]
  pub fn tool_call_id_limit(&self) -> Option<u32> {
    self.count(Directive::ToolCallIdLimit)
  }

  fn count(&self, directive: Directive) -> Option<u32> {
    let Answer::Known(Value::Count(count)) = self.answer(directive) else {
      return None;
    };
    Some(*count)
  }

  #[must_use]
  pub fn endpoint(&self, capability: Capability) -> Option<Dialect> {
    let Answer::Known(Value::Endpoint(dialect)) = self.answer(Directive::Endpoint(capability))
    else {
      return None;
    };
    *dialect
  }

  #[must_use]
  pub fn google_validated_tools(&self) -> Option<bool> {
    self.flag(Directive::GoogleValidatedTools)
  }

  #[must_use]
  pub fn qwen_chat_template(&self) -> Option<bool> {
    self.flag(Directive::QwenChatTemplate)
  }

  #[must_use]
  pub fn adaptive_thinking(&self) -> Option<bool> {
    self.flag(Directive::AdaptiveThinking)
  }

  #[must_use]
  pub fn stops_output_at_window(&self) -> Option<bool> {
    self.flag(Directive::StopsOutputAtWindow)
  }

  #[must_use]
  pub fn default_output_cap(&self) -> Option<bool> {
    self.flag(Directive::DefaultOutputCap)
  }

  #[must_use]
  pub fn default_output_cap_prefixes(&self) -> Option<&'static [String]> {
    self.prefixes(Directive::DefaultOutputCapPrefixes)
  }

  #[must_use]
  pub fn clamp_output_to_model_max(&self) -> Option<bool> {
    self.flag(Directive::ClampOutputToModelMax)
  }

  #[must_use]
  pub fn clamp_output_to_model_max_prefixes(&self) -> Option<&'static [String]> {
    self.prefixes(Directive::ClampOutputToModelMaxPrefixes)
  }

  #[must_use]
  pub fn thinking_block_binding(&self) -> Option<bool> {
    self.flag(Directive::ThinkingBlockBinding)
  }

  #[must_use]
  pub fn thinking_display(&self) -> Option<bool> {
    self.flag(Directive::ThinkingDisplay)
  }

  #[must_use]
  pub fn budget_effort(&self) -> Option<bool> {
    self.flag(Directive::BudgetEffort)
  }

  #[must_use]
  pub fn between_tools_thinking(&self) -> Option<bool> {
    self.flag(Directive::BetweenToolsThinking)
  }

  #[must_use]
  pub fn disabled_thinking(&self) -> Option<bool> {
    self.flag(Directive::DisabledThinking)
  }

  #[must_use]
  pub fn prompt_caching(&self) -> Option<bool> {
    self.flag(Directive::PromptCaching)
  }

  #[must_use]
  pub fn explicit_cache_breakpoints(&self) -> Option<bool> {
    self.flag(Directive::ExplicitCacheBreakpoints)
  }

  #[must_use]
  pub fn google_thinking_level(&self) -> Option<bool> {
    self.flag(Directive::GoogleThinkingLevel)
  }

  #[must_use]
  pub fn thinking_budgets(&self) -> Option<&'static LevelBudgets> {
    let Answer::Known(Value::ThinkingBudgets(budgets)) = self.answer(Directive::ThinkingBudgets)
    else {
      return None;
    };
    Some(budgets)
  }

  #[must_use]
  pub fn tool_choice_native(&self) -> Option<bool> {
    self.flag(Directive::ToolChoiceNative)
  }

  #[must_use]
  pub fn tool_choice_free(&self) -> Option<bool> {
    self.flag(Directive::ToolChoiceFree)
  }

  #[must_use]
  pub fn prompt_progress(&self) -> Option<bool> {
    self.flag(Directive::PromptProgress)
  }

  #[must_use]
  pub fn thinking_ladder(&self) -> Option<&'static ThinkingLevelMap> {
    let Answer::Known(Value::ThinkingLadder(ladder)) = self.answer(Directive::ThinkingLadder)
    else {
      return None;
    };
    Some(ladder)
  }

  #[must_use]
  pub fn google_tool_call_ids(&self) -> Option<bool> {
    self.flag(Directive::GoogleToolCallIds)
  }

  #[must_use]
  pub fn google_multimodal_function_response(&self) -> Option<bool> {
    self.flag(Directive::GoogleMultimodalFunctionResponse)
  }

  #[must_use]
  pub fn bedrock_reasoning(&self) -> Option<model_facts::Shape> {
    let Answer::Known(Value::BedrockReasoning(shape)) = self.answer(Directive::BedrockReasoning)
    else {
      return None;
    };
    Some(*shape)
  }

  #[must_use]
  pub fn compound_tool_call_ids(&self) -> Option<bool> {
    self.flag(Directive::CompoundToolCallIds)
  }

  #[must_use]
  pub fn service_tier_field(&self) -> Option<bool> {
    self.flag(Directive::ServiceTierField)
  }

  #[must_use]
  pub fn reasoning_off_field(&self) -> Option<bool> {
    self.flag(Directive::ReasoningOffField)
  }

  #[must_use]
  pub fn encrypted_reasoning(&self) -> Option<bool> {
    self.flag(Directive::EncryptedReasoning)
  }

  #[must_use]
  pub fn reasoning_summary(&self) -> Option<bool> {
    self.flag(Directive::ReasoningSummary)
  }

  #[must_use]
  pub fn reasoning_off_none(&self) -> Option<bool> {
    self.flag(Directive::ReasoningOffNone)
  }

  #[must_use]
  pub fn reasoning_content_signature(&self) -> Option<bool> {
    self.flag(Directive::ReasoningContentSignature)
  }
}
