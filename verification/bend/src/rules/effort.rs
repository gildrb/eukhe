use crate::wire::{Reader, WireError, Writer};
use crate::Entry;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::daemon::CycleDirection;

const RUNGS: u32 = 7;
const _: () = assert!(ModelThinkingLevel::ALL.len() == RUNGS as usize);

const fn rung(level: ModelThinkingLevel) -> usize {
  level as usize
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapEntry {
  Missing,
  Null,
  Wire,
}

impl MapEntry {
  const fn tag(self) -> u32 {
    self as u32
  }
}

pub type Entries = [MapEntry; RUNGS as usize];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reasons {
  ByFlag(bool),
  ByFlagOrMap(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LadderFacts<'a> {
  pub reasons: Reasons,
  pub explicit: Option<Entries>,
  pub rule: Option<Entries>,
  pub defaults_reasoning: &'a [ModelThinkingLevel],
  pub defaults_plain: &'a [ModelThinkingLevel],
}

impl<'a> LadderFacts<'a> {
  #[must_use]
  pub fn from_levels(levels: &'a [ModelThinkingLevel]) -> Self {
    Self {
      reasons: Reasons::ByFlag(true),
      explicit: None,
      rule: None,
      defaults_reasoning: levels,
      defaults_plain: &[],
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
  facts: &LadderFacts<'_>,
  write: impl FnOnce(&mut Writer),
  read: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> T {
  crate::decide(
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

#[must_use]
pub fn offered(facts: &LadderFacts<'_>) -> Vec<ModelThinkingLevel> {
  ladder_call(
    0,
    facts,
    |_| {},
    |reader| (0..reader.count()?).map(|_| read_level(reader)).collect(),
  )
}

#[must_use]
pub fn clamp(facts: &LadderFacts<'_>, level: ModelThinkingLevel) -> ModelThinkingLevel {
  ladder_call(
    1,
    facts,
    |writer| {
      writer.count(rung(level));
    },
    read_level,
  )
}

#[must_use]
pub fn cycle(
  facts: &LadderFacts<'_>,
  level: ModelThinkingLevel,
  direction: CycleDirection,
) -> Option<ModelThinkingLevel> {
  ladder_call(
    2,
    facts,
    |writer| {
      writer
        .count(rung(level))
        .tag(u32::from(!matches!(direction, CycleDirection::Forward)));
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

#[must_use]
pub fn entries<'a>(
  map: impl IntoIterator<Item = (&'a ModelThinkingLevel, &'a Option<String>)>,
) -> Entries {
  let mut entries = [MapEntry::Missing; RUNGS as usize];
  for (&level, value) in map {
    entries[rung(level)] = if value.is_some() {
      MapEntry::Wire
    } else {
      MapEntry::Null
    };
  }
  entries
}
