use eukhe_types::daemon::CycleDirection;
use eukhe_types::pi_ai::{KnownProvider, Model, ModelThinkingLevel, ThinkingLevelMap};

use crate::quirks::{Quirks, Rulebook};
use eukhe_bend::rules::effort::{clamp, cycle, entries, offered, Entries, LadderFacts, Reasons};

fn ladder_facts(
  reasons: Reasons,
  explicit: Option<Entries>,
  rule: Option<Entries>,
) -> LadderFacts<'static> {
  let defaults = Rulebook::shipped().thinking_defaults();
  LadderFacts {
    reasons,
    explicit,
    rule,
    defaults_reasoning: &defaults.reasoning,
    defaults_plain: &defaults.plain,
  }
}

fn rule_ladder<'a>(
  model: impl Into<crate::quirks::ModelKey<'a>>,
  provider: &str,
  reasoning: bool,
) -> Option<&'static ThinkingLevelMap> {
  if reasoning && KnownProvider::parse(provider).is_none() {
    Quirks::of(model).thinking_ladder()
  } else {
    None
  }
}

#[must_use]
pub fn thinking_level_map(model: &Model) -> Option<&ThinkingLevelMap> {
  model
    .thinking_level_map
    .as_ref()
    .or_else(|| rule_ladder(model, model.provider.as_str(), model.reasoning))
}

fn facts(model: &Model) -> LadderFacts<'static> {
  ladder_facts(
    Reasons::ByFlag(model.reasoning),
    model.thinking_level_map.as_ref().map(entries),
    rule_ladder(model, model.provider.as_str(), model.reasoning).map(entries),
  )
}

fn registry_facts(model: &eukhe_types::ai::Model) -> LadderFacts<'static> {
  ladder_facts(
    Reasons::ByFlagOrMap(model.reasoning),
    model.thinking_level_map.as_ref().map(entries),
    rule_ladder(model, &model.provider, model.reasoning).map(entries),
  )
}

#[must_use]
pub fn get_supported_thinking_levels(model: &Model) -> Vec<ModelThinkingLevel> {
  offered(&facts(model))
}

#[must_use]
pub fn clamp_thinking_level(model: &Model, level: ModelThinkingLevel) -> ModelThinkingLevel {
  clamp(&facts(model), level)
}

#[must_use]
pub fn cycle_thinking_level(
  model: &Model,
  current: ModelThinkingLevel,
  direction: CycleDirection,
) -> Option<ModelThinkingLevel> {
  cycle(&facts(model), current, direction)
}

#[must_use]
pub fn registry_thinking_levels(model: &eukhe_types::ai::Model) -> Vec<ModelThinkingLevel> {
  offered(&registry_facts(model))
}

#[must_use]
pub fn registry_clamp_thinking_level(
  model: &eukhe_types::ai::Model,
  level: ModelThinkingLevel,
) -> ModelThinkingLevel {
  clamp(&registry_facts(model), level)
}

#[must_use]
pub fn registry_rule_ladder(
  model: &eukhe_types::ai::Model,
) -> Option<eukhe_types::ai::ThinkingLevelMap> {
  Quirks::of(model).thinking_ladder().map(|ladder| {
    ladder
      .iter()
      .map(|(&level, value)| (level, value.clone()))
      .collect()
  })
}

#[cfg(test)]
#[path = "ladder_tests.rs"]
mod tests;
