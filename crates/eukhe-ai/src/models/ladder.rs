//! The thinking ladder of a model (S10; model
//! `bend/infer.bend` section 6 and `bend/effort.bend`): the levels a model
//! offers and their wire values. Every ladder is data:
//!
//! 1. The chosen ladder is the model's explicit `thinkingLevelMap`; else,
//!    for a reasoning model of a custom provider (not a built-in one), the
//!    ladder that the quirks rulebook gives it (`thinking_ladder`, S6.1);
//!    else none. Built-in providers keep the ladders of their catalog.
//! 2. A reasoning model offers each level whose entry in the chosen ladder
//!    is a wire string, and each level that the chosen ladder does not name
//!    and the rulebook's default ladder (`thinking_defaults.reasoning`)
//!    lists. A `null` entry removes the level. A model without reasoning
//!    offers the levels of `thinking_defaults.plain`. A registry model also
//!    reasons when its explicit map gives a level a wire string (#2858).
//! 3. A request sends a level's wire string from the chosen ladder; a level
//!    with no string goes out in the wire API's own form.
//!
//! The rule of 2 and the S10 clamp and cycle over the offered levels are
//! one pure function of [`LadderFacts`] ([`offered`], [`clamp`],
//! [`cycle`]); this module only projects a model onto those facts. The
//! code holds no ladder and no wire value of a model.

use eukhe_types::daemon::CycleDirection;
use eukhe_types::pi_ai::{KnownProvider, Model, ModelThinkingLevel, ThinkingLevelMap};

use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::Entry;

use crate::quirks::{Quirks, Rulebook};

/// The Bend wire has seven rungs, in `ModelThinkingLevel` declaration order.
const RUNGS: u32 = 7;
const _: () = assert!(ModelThinkingLevel::ALL.len() == RUNGS as usize);

/// A level's rung is its index in [`ModelThinkingLevel::ALL`].
const fn rung(level: ModelThinkingLevel) -> usize {
    level as usize
}

/// The entry of one level in a ladder map (model `Ef.Ent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MapEntry {
    /// The map names no entry for the level.
    Missing,
    /// The entry is `null`: the model does not take the level.
    Null,
    /// The entry is a wire string.
    Wire,
}

impl MapEntry {
    /// The entry's tag on the wire (`bend/ffi_effort.bend`).
    const fn tag(self) -> u32 {
        match self {
            Self::Missing => 0,
            Self::Null => 1,
            Self::Wire => 2,
        }
    }
}

type Entries = [MapEntry; RUNGS as usize];

/// Whether a model reasons (model `If.lad.reasons`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reasons {
    /// The model's reasoning flag alone.
    ByFlag(bool),
    /// The flag, or an explicit map that gives a level a wire string
    /// (registry models, #2858).
    ByFlagOrMap(bool),
}

/// Everything the ladder rule reads of a model (model `If.lad.model`):
/// whether it reasons, its explicit map and the rulebook's ladder for it
/// (each entry projected to [`MapEntry`]), and the rulebook's default
/// ladders.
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

    /// The facts on the wire (`bend/ffi_effort.bend` `Facts`).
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

/// One call of the compiled ladder rule (`bend/ffi_effort.bend`): the
/// request `tag` with the facts and `write`'s fields, the reply by `read`.
fn ladder_call<T>(
    tag: u32,
    facts: &LadderFacts,
    write: impl FnOnce(&mut Writer),
    read: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> T {
    let answer = || -> Result<T, eukhe_bend::Error> {
        let mut writer = Writer::new();
        writer.tag(tag);
        facts.write(&mut writer);
        write(&mut writer);
        let reply = eukhe_bend::call(Entry::Effort, &writer.finish()?)?;
        let mut reader = Reader::reply(&reply)?;
        let value = read(&mut reader)?;
        reader.end()?;
        Ok(value)
    };
    eukhe_bend::expect_core(Entry::Effort, answer())
}

/// A rung on the wire.
fn read_level(reader: &mut Reader<'_>) -> Result<ModelThinkingLevel, WireError> {
    let tag = reader.tag_of(RUNGS, "a ladder level")?;
    Ok(ModelThinkingLevel::ALL[tag as usize])
}

/// The rungs a model offers, in ladder order (the module docs, rule 2;
/// `laws/effort/ladder.bend` `quirk_ladder_offered_exact`, `quirk_ladder_plain_exact`;
/// `laws/infer.bend` `quirk_ladder_explicit_decides`, `quirk_ladder_rule_decides`,
/// `quirk_ladder_default_decides`, `quirk_ladder_flag_reasons`,
/// `quirk_ladder_map_reasons`, `quirk_ladder_reasons_only_so`).
fn offered(facts: &LadderFacts) -> Vec<ModelThinkingLevel> {
    ladder_call(
        0,
        facts,
        |_| {},
        |reader| (0..reader.count()?).map(|_| read_level(reader)).collect(),
    )
}

/// The offered rung `level` clamps to: `level` itself, else the lowest
/// offered rung up the ladder from it, else the highest one down; rung 0
/// (`off`) when the model offers none (`laws/effort/depth.bend` S10
/// `effort_clamp_up_first`, `effort_clamp_none`).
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

/// The rung one cycle step moves to (TS `cycleThinkingLevel`): from the
/// clamp of `level`, the next offered rung `Forward` or the previous one
/// `Backward`, wrapping at the ends; `None` when fewer than two rungs are
/// offered (`laws/effort/depth.bend` S10 `effort_cycle_moves`,
/// `effort_cycle_from_clamp`, `effort_cycle_next`, `effort_cycle_prev`).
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

/// The rule ladder of a model (the module docs, rule 1): the rulebook's
/// ladder for a reasoning model of a custom provider.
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

/// Project either ordered map into ladder order, keeping null distinct from missing.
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

/// The chosen ladder that the requests of `model` use (the module docs,
/// rule 1): the explicit `thinkingLevelMap`, else the rulebook's ladder
/// for a reasoning model of a custom provider. `None`: every level goes
/// out in the wire API's own form.
#[must_use]
pub fn thinking_level_map(model: &Model) -> Option<&ThinkingLevelMap> {
    model
        .thinking_level_map
        .as_ref()
        .or_else(|| rule_ladder(model, model.provider.as_str(), model.reasoning))
}

/// The ladder facts of a pi-ai model.
fn facts(model: &Model) -> LadderFacts {
    LadderFacts::new(
        Reasons::ByFlag(model.reasoning),
        model.thinking_level_map.as_ref().map(entries),
        rule_ladder(model, model.provider.as_str(), model.reasoning).map(entries),
    )
}

/// The ladder facts of a registry model. Its rule ladder is read with the
/// flag alone: an explicit map, the only other source of reasoning, wins
/// over the rule ladder anyway.
fn registry_facts(model: &eukhe_types::ai::Model) -> LadderFacts {
    LadderFacts::new(
        Reasons::ByFlagOrMap(model.reasoning),
        model.thinking_level_map.as_ref().map(entries),
        rule_ladder(model, &model.provider, model.reasoning).map(entries),
    )
}

/// The thinking levels `model` offers, in ladder order (the module docs,
/// rule 2).
#[must_use]
pub fn get_supported_thinking_levels(model: &Model) -> Vec<ModelThinkingLevel> {
    offered(&facts(model))
}

/// The offered level closest to `level`: the requested one, else the next
/// higher offered level, else the next lower one; `off` when the model
/// offers none.
#[must_use]
pub fn clamp_thinking_level(model: &Model, level: ModelThinkingLevel) -> ModelThinkingLevel {
    clamp(&facts(model), level)
}

/// The level one cycle step moves to (TS `cycleThinkingLevel`): from the
/// level the model runs `current` at (its clamp), the next level of the
/// offered ladder `Forward` or the previous one `Backward`, wrapping at
/// the ends. `None` when the ladder offers fewer than two levels: no step
/// changes anything.
#[must_use]
pub fn cycle_thinking_level(
    model: &Model,
    current: ModelThinkingLevel,
    direction: CycleDirection,
) -> Option<ModelThinkingLevel> {
    cycle(&facts(model), current, direction)
}

/// The thinking levels a registry model (`eukhe_types::ai::Model`)
/// offers, in ladder order: the rule of [`get_supported_thinking_levels`].
#[must_use]
pub fn registry_thinking_levels(model: &eukhe_types::ai::Model) -> Vec<ModelThinkingLevel> {
    offered(&registry_facts(model))
}

/// [`clamp_thinking_level`] over a registry model.
#[must_use]
pub fn registry_clamp_thinking_level(
    model: &eukhe_types::ai::Model,
    level: ModelThinkingLevel,
) -> ModelThinkingLevel {
    clamp(&registry_facts(model), level)
}

/// The quirks rulebook's thinking ladder of a registry model (the rule of
/// its host, model id or family), in catalog key order. Unlike
/// the chosen ladder (the module docs, rule 1), it does not look at the
/// provider or the reasoning flag: the caller decides where it applies.
/// `None`: no rule gives a ladder.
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

    /// The ladder of each source: the family rule of a custom provider
    /// (Qwen 3.8 and before 3.8), the default ladder (a built-in provider,
    /// no family), the plain default (no reasoning).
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

    /// The registry model type reads the same sources; its map makes it
    /// reason even with the flag off (#2858).
    #[test]
    fn a_registry_model_offers_the_same_ladder() {
        use ModelThinkingLevel::{High, Low, Medium, Minimal, Off, Xhigh};
        let registry = |provider: &str, id: &str, reasoning: bool, map: Option<Value>| {
            serde_json::from_value::<eukhe_types::ai::Model>(json_model(
                provider, id, reasoning, map,
            ))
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
