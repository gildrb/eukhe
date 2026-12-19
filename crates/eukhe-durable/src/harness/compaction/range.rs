//! Range selection and context size (spec §8.3, §8.7): pure functions of a
//! [`ContextView`] shared by the compaction task and generation's threshold
//! and overflow checks. The compiled core decides where a compaction cuts
//! and which threshold a context compacts at
//! (`eukhe_bend::rules::infer_threshold`, laws `infer_threshold_plan_exact`,
//! `infer_threshold_cut_within_target`, `infer_threshold_target_under`);
//! this module counts the tokens and finds the places a cut may keep from.

use std::collections::HashSet;
use std::sync::Arc;

use eukhe_ai::utils::context_tokens::{calculate_context_tokens, message_tokens};
use eukhe_bend::rules::infer_threshold::{whole, Compaction, Over, Range};
use eukhe_tokens::Tokenizer;
use eukhe_types::pi_ai::{AssistantMessage, Message};

use crate::harness::context::order_tool_results;
use crate::harness::types::{CompactionPolicy, ContextView};

/// What a compaction of a view does: the threshold its request compacts at
/// and the index in `view.entries` of the first entry a summary keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
  /// Blocking for a request past the window, else the threshold the
  /// context of the last turn is over; kept only when a cut exists, and
  /// the background one only when the cut brings the request down to
  /// the target (half the size at which compaction starts).
  pub(crate) over: Over,
  /// The first kept entry; `None` when there is nothing to compact.
  pub(crate) cut: Option<usize>,
}

/// Index in `view.entries` of the first entry a summary keeps, or `None`
/// when there is nothing to compact (spec §8.7): the cut of [`plan`] for
/// the view's own context size ([`context_tokens`]) under the reading
/// model's `tokenizer`.
#[must_use]
pub fn select_cut(
  view: &ContextView,
  policy: &CompactionPolicy,
  context_window: u64,
  tokenizer: &Tokenizer,
) -> Option<usize> {
  let tokens = context_tokens(view, &[], tokenizer);
  // The cut reads no threshold, so no turn's count.
  plan(view, policy, context_window, tokens, 0, tokenizer).cut
}

/// The plan for a request over `view` of `tokens` tokens after a turn that
/// reached `last` tokens ([`last_turn_tokens`]; 0: no turn to read) (spec
/// §8.3, §8.7). A compaction runs once the context actually crossed a
/// threshold: the thresholds read `last`; the request itself only has to
/// stay within the window (laws `infer_threshold_turn_under`,
/// `infer_threshold_past_window_blocks`).
/// The compiled core keeps the most of the newest entries whose tokens stay
/// within `keepRecentTokens` and, with a known window, leave the context at
/// most at the target; when no cut does, the newest cut. A cut starts at an
/// entry whose contribution starts with a user or assistant message, never
/// a tool result, and never a user entry that a result of the preceding
/// assistant's calls still follows; it leaves at least one entry with a
/// message before it. Entries count their messages' tokens under
/// `tokenizer`, their system messages none: a compaction writes the system
/// prompt again.
#[expect(
  clippy::cast_precision_loss,
  reason = "a percentage margin is a share of the window in f64 tokens"
)]
pub(crate) fn plan(
  view: &ContextView,
  policy: &CompactionPolicy,
  context_window: u64,
  tokens: u64,
  last: u64,
  tokenizer: &Tokenizer,
) -> Plan {
  let contributions = &view.contributions;
  let start = usize::from(view.head.is_some());
  let len = contributions.len();
  // Newest first: position k keeps the k newest entries.
  let sizes: Vec<u64> = contributions[start..]
    .iter()
    .rev()
    .map(|contribution| {
      contribution
        .iter()
        .filter(|message| !matches!(message.as_ref(), Message::System(_)))
        .map(|message| message_tokens(tokenizer, message))
        .sum()
    })
    .collect();
  let cuts = candidate_cuts(contributions, start);
  let full = (start..len)
    .find(|&index| !contributions[index].is_empty())
    .map_or(0, |index| (len - index) as u64);
  let reserve = threshold_reserve(policy, context_window);
  let compaction = Compaction {
    enabled: policy.enabled,
    window: context_window,
    reserve: whole(reserve),
    margin: whole(policy.background.tokens(context_window as f64)),
    keep: u64::try_from(whole(policy.keep_recent_tokens)).unwrap_or(0),
  };
  let decided = compaction.plan(&Range {
    tokens,
    last,
    sizes: &sizes,
    cuts: &cuts,
    full,
  });
  Plan {
    over: decided.over,
    // The core keeps k of the newest entries, a cut it was given
    // (law `infer_threshold_plan_exact`): 1 <= k <= len - start.
    cut: decided
      .cut
      .and_then(|kept| usize::try_from(kept).ok())
      .and_then(|kept| len.checked_sub(kept)),
  }
}

/// The reserve used for threshold and cut selection. An absolute trigger
/// is clamped to the known window; a legacy policy keeps its reserve.
fn threshold_reserve(policy: &CompactionPolicy, context_window: u64) -> f64 {
  match policy.trigger_tokens {
    Some(trigger) if context_window != 0 => (js_number(context_window) - trigger).max(0.0),
    _ => policy.reserve_tokens,
  }
}

/// A token count as the JS number TS compares it as.
#[expect(
  clippy::cast_precision_loss,
  reason = "token sums are far below 2^53, where the conversion is exact"
)]
pub(super) fn js_number(tokens: u64) -> f64 {
  tokens as f64
}

// Only user cuts since the preceding assistant can split a call from its
// result. Index the calls only if a result follows such a cut.
fn candidate_cuts(contributions: &[Arc<[Arc<Message>]>], start: usize) -> Vec<u64> {
  let mut cuts = Vec::new();
  let mut settled = 0;
  let mut preceding = None;
  let mut calls = HashSet::new();
  for (index, contribution) in contributions.iter().enumerate() {
    if index >= start
      && matches!(
        contribution.first().map(AsRef::as_ref),
        Some(Message::Assistant(_) | Message::User(_))
      )
    {
      cuts.push((contributions.len() - index) as u64);
    }
    for message in contribution.iter() {
      match message.as_ref() {
        Message::Assistant(assistant) => {
          preceding = Some(assistant);
          settled = cuts.len();
        }
        Message::ToolResult(result) if cuts.len() > settled => {
          if let Some(assistant) = preceding.take() {
            calls = assistant
              .tool_calls()
              .map(|call| call.id.as_str())
              .collect();
          }
          if calls.contains(result.tool_call_id.as_str()) {
            cuts.truncate(settled);
          }
        }
        Message::System(_) | Message::User(_) | Message::ToolResult(_) => {}
      }
    }
  }
  cuts
}

/// Model messages of the entries before `cut`: the head marker first,
/// ordered like model context (spec §2.1).
#[must_use]
pub fn summarized_messages(view: &ContextView, cut: usize) -> Vec<Message> {
  let flat: Vec<Arc<Message>> = view.contributions[..cut]
    .iter()
    .flat_map(|contribution| contribution.iter().cloned())
    .collect();
  order_tool_results(&flat)
    .into_iter()
    .map(Arc::unwrap_or_clone)
    .collect()
}

/// Size of a request over `view` followed by `extra` (spec §8.3): the usage
/// of the newest assistant appended after the head marker, whose request
/// included the marker, plus the counted tokens of the messages after it
/// under the reading model's `tokenizer`; without one, the counted tokens
/// of every message.
///
/// TS locates the measured message in `view.messages` by object identity
/// (`lastIndexOf`); the last equal message is taken, which is the same
/// message: an assistant carries its own usage and timestamp.
#[must_use]
pub fn context_tokens(view: &ContextView, extra: &[Message], tokenizer: &Tokenizer) -> u64 {
  measured_context(view, extra.iter(), tokenizer).0
}

/// Returns total tokens and the newest provider-counted turn's tokens;
/// trailing view messages precede `extra`, matching model context order.
pub(crate) fn measured_context<'a>(
  view: &'a ContextView,
  extra: impl Iterator<Item = &'a Message>,
  tokenizer: &Tokenizer,
) -> (u64, u64) {
  let (counted, trailing) =
    last_turn(view).map_or((0, view.messages.as_slice()), |(measured, tokens)| {
      let from = view
        .messages
        .iter()
        .rposition(|message| message.as_assistant() == Some(measured))
        .map_or(0, |index| index + 1);
      (tokens, &view.messages[from..])
    });
  let tokens = trailing
    .iter()
    .map(AsRef::as_ref)
    .chain(extra)
    .map(|message| message_tokens(tokenizer, message))
    .fold(counted, u64::saturating_add);
  (tokens, counted)
}

/// The tokens the provider counted for the newest answer appended after the
/// head marker (its request and answer): the context the last turn
/// reached; 0 when no answer since the head was counted.
pub(crate) fn last_turn_tokens(view: &ContextView) -> u64 {
  last_turn(view).map_or(0, |(_, tokens)| tokens)
}

/// The newest assistant appended after the head marker that the provider
/// counted: its request included the marker.
fn last_turn(view: &ContextView) -> Option<(&AssistantMessage, u64)> {
  let after = view.head.as_ref().map(|head| head.id);
  view
    .entries
    .iter()
    .zip(&view.contributions)
    .rev()
    .filter(|(entry, _)| after.is_none_or(|after| entry.id > after))
    .flat_map(|(_, contribution)| contribution.iter().rev())
    .filter_map(|message| message.as_assistant())
    .find_map(|assistant| {
      let tokens = calculate_context_tokens(&assistant.usage);
      (tokens > 0).then_some((assistant, tokens))
    })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn policy(trigger_tokens: Option<f64>) -> CompactionPolicy {
    CompactionPolicy {
      trigger_tokens,
      ..crate::harness::agent::DEFAULT_COMPACTION_POLICY
    }
  }

  #[test]
  fn absolute_trigger_converts_only_within_the_window() {
    assert_eq!(
      threshold_reserve(&policy(Some(150_000.0)), 200_000),
      50_000.0
    );
    assert_eq!(threshold_reserve(&policy(Some(150_000.0)), 80_000), 0.0);
    assert_eq!(threshold_reserve(&policy(Some(150_000.0)), 0), 16_384.0);
  }

  #[test]
  fn legacy_policy_keeps_its_reserve() {
    let policy = CompactionPolicy {
      reserve_tokens: 400.0,
      trigger_tokens: None,
      ..crate::harness::agent::DEFAULT_COMPACTION_POLICY
    };
    assert_eq!(threshold_reserve(&policy, 1_000), 400.0);
  }
}
