use eukhe_types::daemon::CycleDirection;
use eukhe_types::pi_ai::{KnownProvider, Model, ModelThinkingLevel, ThinkingLevelMap};

use crate::quirks::{Quirks, Rulebook};
use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::Entry;

const RUNGS: u32 = 7;
const _: () = assert!(ModelThinkingLevel::ALL.len() == RUNGS as usize);

const fn rung(level: ModelThinkingLevel) -> usize {
  level as usize
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MapEntry {
  Missing,
  Null,
  Wire,
}

impl MapEntry {
  const fn tag(self) -> u32 {
    match self {
      Self::Missing => 0,
      Self::Null => 1,
      Self::Wire => 2,
    }
  }
}

type Entries = [MapEntry; RUNGS as usize];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reasons {
  ByFlag(bool),
  ByFlagOrMap(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LadderFacts {
  reasons: Reasons,
  explicit: Option<Entries>,
  rule: Option<Entries>,
  defaults_reasoning: &'static [ModelThinkingLevel],
  defaults_plain: &'static [ModelThinkingLevel],
}

impl LadderFacts {
  fn new(reasons: Reasons, explicit: Option<Entries>, rule: Option<Entries>) -> Self {
    let defaults = Rulebook::shipped().thinking_defaults();
    Self {
      reasons,
      explicit,
      rule,
      defaults_reasoning: &defaults.reasoning,
      defaults_plain: &defaults.plain,
    }
  }

  fn write(&self, writer: &mut Writer) {
    let (flag, by_map) = match self.reasons {
      Reasons::ByFlag(flag) => (flag, false),
      Reasons::ByFlagOrMap(flag) => (flag, true),
    };
    writer.bool(flag).bool(by_map);
    for map in [&self.explicit, &self.rule] {
      match map {
        None => {
          writer.none();
        }
        Some(entries) => {
          writer.some();
          for entry in entries {
            writer.tag(entry.tag());
          }
        }
      }
    }
    for levels in [self.defaults_reasoning, self.defaults_plain] {
      writer.count(levels.len());
      for &level in levels {
        writer.count(rung(level));
      }
    }
  }
}

fn ladder_call<T>(
  tag: u32,
  facts: &LadderFacts,
  write: impl FnOnce(&mut Writer),
  read: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> T {
  eukhe_bend::decide(
    Entry::Effort,
    |writer| {
      writer.tag(tag);
      facts.write(writer);
      write(writer);
    },
    read,
  )
}

fn read_level(reader: &mut Reader<'_>) -> Result<ModelThinkingLevel, WireError> {
  let tag = reader.tag_of(RUNGS, "a ladder level")?;
  Ok(ModelThinkingLevel::ALL[tag as usize])
}

fn offered(facts: &LadderFacts) -> Vec<ModelThinkingLevel> {
  ladder_call(
    0,
    facts,
    |_| {},
    |reader| (0..reader.count()?).map(|_| read_level(reader)).collect(),
  )
}

fn clamp(facts: &LadderFacts, level: ModelThinkingLevel) -> ModelThinkingLevel {
  ladder_call(
    1,
    facts,
    |writer| {
      writer.count(rung(level));
    },
    read_level,
  )
}

fn cycle(
  facts: &LadderFacts,
  level: ModelThinkingLevel,
  direction: CycleDirection,
) -> Option<ModelThinkingLevel> {
  ladder_call(
    2,
    facts,
    |writer| {
      writer.count(rung(level)).tag(match direction {
        CycleDirection::Forward => 0,
        CycleDirection::Backward => 1,
      });
    },
    |reader| {
      if reader.maybe()? {
        read_level(reader).map(Some)
      } else {
        Ok(None)
      }
    },
  )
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

fn entries<'a>(
  map: impl IntoIterator<Item = (&'a ModelThinkingLevel, &'a Option<String>)>,
) -> Entries {
  let mut entries = [MapEntry::Missing; RUNGS as usize];
  for (&level, value) in map {
    entries[rung(level)] = match value {
      None => MapEntry::Null,
      Some(_) => MapEntry::Wire,
    };
  }
  entries
}

#[must_use]
pub fn thinking_level_map(model: &Model) -> Option<&ThinkingLevelMap> {
  model
    .thinking_level_map
    .as_ref()
    .or_else(|| rule_ladder(model, model.provider.as_str(), model.reasoning))
}

fn facts(model: &Model) -> LadderFacts {
  LadderFacts::new(
    Reasons::ByFlag(model.reasoning),
    model.thinking_level_map.as_ref().map(entries),
    rule_ladder(model, model.provider.as_str(), model.reasoning).map(entries),
  )
}

fn registry_facts(model: &eukhe_types::ai::Model) -> LadderFacts {
  LadderFacts::new(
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
mod tests {
  use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
  use serde_json::{json, Value};

  use super::{
    clamp_thinking_level, get_supported_thinking_levels, registry_clamp_thinking_level,
    registry_thinking_levels,
  };

  fn json_model(provider: &str, id: &str, reasoning: bool, map: Option<Value>) -> Value {
    let mut value = json!({
        "id": id, "name": id, "api": "openai-completions", "provider": provider,
        "baseUrl": "http://10.0.0.7:18020/v1", "reasoning": reasoning, "input": ["text"],
        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
        "contextWindow": 128_000, "maxTokens": 4096,
    });
    if let Some(map) = map {
      value["thinkingLevelMap"] = map;
    }
    value
  }

  fn model(provider: &str, id: &str, reasoning: bool, map: Option<Value>) -> Model {
    serde_json::from_value(json_model(provider, id, reasoning, map)).unwrap()
  }

  #[test]
  fn a_model_offers_the_ladder_of_its_highest_source() {
    use ModelThinkingLevel::{High, Low, Medium, Minimal, Off, Xhigh};
    let models = [
      model("local", "qwen3.8-27b", true, None),
      model("local", "qwen3-32b", true, None),
      model("groq", "qwen3.8-27b", true, None),
      model("local", "llama-4", true, None),
      model("local", "qwen3.8-27b", false, None),
      model(
        "local",
        "qwen3.8-27b",
        true,
        Some(json!({ "high": null, "max": "max" })),
      ),
    ];
    assert_eq!(
      models.each_ref().map(get_supported_thinking_levels),
      [
        vec![Off, Low, Medium, Xhigh],
        vec![Off, High],
        vec![Off, Minimal, Low, Medium, High],
        vec![Off, Minimal, Low, Medium, High],
        vec![Off],
        vec![Off, Minimal, Low, Medium, ModelThinkingLevel::Max],
      ]
    );
    let local_model = &models[0];
    assert_eq!(
      [Minimal, High, ModelThinkingLevel::Max]
        .map(|level| clamp_thinking_level(local_model, level)),
      [Low, Xhigh, Xhigh]
    );
  }

  #[test]
  fn a_registry_model_offers_the_same_ladder() {
    use ModelThinkingLevel::{High, Low, Medium, Minimal, Off, Xhigh};
    let registry = |provider: &str, id: &str, reasoning: bool, map: Option<Value>| {
      serde_json::from_value::<eukhe_types::ai::Model>(json_model(provider, id, reasoning, map))
        .unwrap()
    };
    let local_model = registry("local", "qwen3.8-27b", true, None);
    let addressed = registry(
      "openai",
      "gpt-5.3-chat-latest",
      false,
      Some(json!({ "xhigh": "xhigh" })),
    );
    assert_eq!(
      (
        registry_thinking_levels(&local_model),
        registry_thinking_levels(&addressed),
        registry_clamp_thinking_level(&local_model, High),
      ),
      (
        vec![Off, Low, Medium, Xhigh],
        vec![Off, Minimal, Low, Medium, High, Xhigh],
        Xhigh,
      )
    );
  }
}
