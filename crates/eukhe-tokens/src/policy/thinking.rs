use super::ModelRef;
use super::cascade::{Selector, Target, resolve_axis};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThinkingReplayTokens {
  Output,
  Signature,
}

static RULES: &[(Selector, ThinkingReplayTokens)] = &[(
  Selector {
    class: Some("anthropic"),
    ..Selector::ANY
  },
  ThinkingReplayTokens::Output,
)];

#[must_use]
pub fn resolve_thinking_replay_tokens(model: ModelRef<'_>) -> ThinkingReplayTokens {
  thinking_rule(&Target::new(model))
}

pub(super) fn thinking_rule(target: &Target<'_>) -> ThinkingReplayTokens {
  resolve_axis(RULES, target)
    .copied()
    .unwrap_or(ThinkingReplayTokens::Signature)
}

#[cfg(test)]
#[path = "thinking_tests.rs"]
mod tests;
