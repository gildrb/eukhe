use crate::wire::{WireError, Writer};
use crate::Entry;

#[must_use]
pub fn flag(answer: Option<bool>, default: bool) -> bool {
  let mut request = Writer::new();
  request.tag(0);
  put_answer(&mut request, answer);
  request.bool(default);
  Entry::ModelFacts.evaluate(&mut request, crate::wire::read_bool)
}

fn put_answer(request: &mut Writer, answer: Option<bool>) {
  match answer {
    Some(value) => request.tag(0).nat(u64::from(value)),
    None => request.tag(1),
  };
}

#[must_use]
pub fn adaptive(compat: Option<bool>, answer: Option<bool>) -> bool {
  let mut request = Writer::new();
  request.tag(1);
  request.optional(compat, |request, flag| request.bool(flag));
  put_answer(&mut request, answer);
  Entry::ModelFacts.evaluate(&mut request, crate::wire::read_bool)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapEntry {
  Missing,
  Null,
  Wire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
  Minimal,
  Low,
  Medium,
  High,
  Xhigh,
  Max,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort {
  Mapped,
  Low,
  Medium,
  High,
}

#[must_use]
pub fn effort(map: [MapEntry; 6], level: Level) -> Effort {
  let mut request = Writer::new();
  request.tag(2);
  for entry in map {
    put_entry(&mut request, entry);
  }
  request.tag(level_tag(level));
  Entry::ModelFacts.evaluate(&mut request, |reader| match reader.nat()? {
    0 => Ok(Effort::Mapped),
    2 => Ok(Effort::Low),
    3 => Ok(Effort::Medium),
    4 => Ok(Effort::High),
    _ => Err(WireError::malformed("a Bedrock effort")),
  })
}

fn put_entry(request: &mut Writer, entry: MapEntry) {
  match entry {
    MapEntry::Missing => request.tag(0),
    MapEntry::Null => request.tag(1).tag(0),
    MapEntry::Wire => request.tag(1).tag(1).nat(0),
  };
}

const fn level_tag(level: Level) -> u32 {
  level as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
  Claude,
  Gpt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GptEffort {
  Mapped,
  Low,
  Medium,
  High,
  Xhigh,
  Max,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasoningFields {
  Thinking,
  Nested(GptEffort),
}

#[must_use]
pub fn reasoning(shape: Option<Shape>, entry: MapEntry, level: Level) -> ReasoningFields {
  let mut request = Writer::new();
  request.tag(4).tag(match shape {
    None => 0,
    Some(Shape::Claude) => 1,
    Some(Shape::Gpt) => 2,
  });
  put_entry(&mut request, entry);
  request.tag(level_tag(level));
  Entry::ModelFacts.evaluate(&mut request, |reader| match reader.nat()? {
    1 => Ok(ReasoningFields::Thinking),
    2 => gpt_effort(reader.nat()?).map(ReasoningFields::Nested),
    _ => Err(WireError::malformed("Bedrock reasoning fields")),
  })
}

fn gpt_effort(code: u64) -> Result<GptEffort, WireError> {
  match code {
    0 => Ok(GptEffort::Mapped),
    2 => Ok(GptEffort::Low),
    3 => Ok(GptEffort::Medium),
    4 => Ok(GptEffort::High),
    5 => Ok(GptEffort::Xhigh),
    6 => Ok(GptEffort::Max),
    _ => Err(WireError::malformed("a GPT effort")),
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TierRow {
  pub model: Option<bool>,
  pub tier: bool,
}

#[must_use]
pub fn tier_row(rows: &[TierRow]) -> Option<usize> {
  let mut request = Writer::new();
  request.tag(3).count(rows.len());
  for (index, row) in rows.iter().enumerate() {
    request.optional(row.model.map(|this| u64::from(!this)), Writer::nat);
    request
      .nat(u64::from(!row.tier))
      .nat(u64::try_from(index).unwrap_or(u64::MAX));
  }
  request.nat(0).nat(0);
  Entry::ModelFacts.evaluate(&mut request, |reader| {
    reader.optional(|reader| {
      usize::try_from(reader.nat()?).map_err(|_| WireError::malformed("a row index"))
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_bedrock_reasoning_fields_come_from_the_compiled_core() {
    use MapEntry::{Missing, Null, Wire};
    assert_eq!(
      [
        reasoning(None, Wire, Level::High),
        reasoning(Some(Shape::Claude), Missing, Level::Max),
        reasoning(Some(Shape::Gpt), Wire, Level::Minimal),
        reasoning(Some(Shape::Gpt), Null, Level::Xhigh),
      ],
      [
        ReasoningFields::Thinking,
        ReasoningFields::Thinking,
        ReasoningFields::Nested(GptEffort::Mapped),
        ReasoningFields::Nested(GptEffort::Xhigh),
      ]
    );
  }

  #[test]
  fn the_model_fact_decisions_come_from_the_compiled_core() {
    use MapEntry::{Missing, Null, Wire};
    assert_eq!(
      (
        flag(None, true),
        flag(Some(false), true),
        adaptive(Some(false), Some(true)),
        adaptive(None, Some(true)),
        effort(
          [Missing, Missing, Missing, Wire, Missing, Missing],
          Level::High
        ),
        effort(
          [Missing, Missing, Null, Missing, Missing, Missing],
          Level::Medium
        ),
        effort([Missing; 6], Level::Max),
        tier_row(&[
          TierRow {
            model: None,
            tier: true
          },
          TierRow {
            model: Some(true),
            tier: true
          },
        ]),
        tier_row(&[TierRow {
          model: Some(false),
          tier: true
        }]),
      ),
      (
        true,
        false,
        false,
        true,
        Effort::Mapped,
        Effort::Medium,
        Effort::High,
        Some(1),
        None
      )
    );
  }
}
