use super::ModelRef;
use super::cascade::{Selector, Target, resolve_axis};

/// What a replayed thinking block costs the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThinkingReplayTokens {
  /// The reasoning the signature carries, at the size its turn billed as
  /// output; the signature's own bytes are free.
  Output,
  /// The signature's bytes stand in for that reasoning.
  Signature,
}

/// The `thinking-replay-tokens` rules at reference commit c28b3e3.
static RULES: &[(Selector, ThinkingReplayTokens)] = &[
  // classes/anthropic.kdl:26 — every Claude line, on every host.
  (
    Selector {
      class: Some("anthropic"),
      ..Selector::ANY
    },
    ThinkingReplayTokens::Output,
  ),
];

/// How `model` bills replayed thinking: `Signature` unless its lineage
/// declares otherwise.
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
