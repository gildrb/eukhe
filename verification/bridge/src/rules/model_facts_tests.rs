use super::*;

/// The reasoning fields of each shape come from the compiled core:
/// GPT's map string first, its own xhigh; Claude and no shape the
/// thinking block.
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

/// Each decision comes from the compiled core.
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
