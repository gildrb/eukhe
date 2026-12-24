use std::collections::HashSet;
use std::sync::Arc;

use eukhe_ai::utils::context_tokens::{calculate_context_tokens, message_tokens};
use eukhe_bend::rules::infer_threshold::{whole, Compaction, Over, Range};
use eukhe_tokens::Tokenizer;
use eukhe_types::pi_ai::{AssistantMessage, Message};

use crate::harness::context::order_tool_results;
use crate::harness::types::{CompactionPolicy, ContextView};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
  pub(crate) over: Over,
  pub(crate) cut: Option<usize>,
}

#[must_use]
pub fn select_cut(
  view: &ContextView,
  policy: &CompactionPolicy,
  context_window: u64,
  tokenizer: &Tokenizer,
) -> Option<usize> {
  let tokens = context_tokens(view, &[], tokenizer);
  plan(view, policy, context_window, tokens, 0, tokenizer).cut
}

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
    cut: decided
      .cut
      .and_then(|kept| usize::try_from(kept).ok())
      .and_then(|kept| len.checked_sub(kept)),
  }
}

fn threshold_reserve(policy: &CompactionPolicy, context_window: u64) -> f64 {
  match policy.trigger_tokens {
    Some(trigger) if context_window != 0 => (js_number(context_window) - trigger).max(0.0),
    _ => policy.reserve_tokens,
  }
}

#[expect(
  clippy::cast_precision_loss,
  reason = "token sums are far below 2^53, where the conversion is exact"
)]
pub(super) fn js_number(tokens: u64) -> f64 {
  tokens as f64
}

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

#[must_use]
pub fn context_tokens(view: &ContextView, extra: &[Message], tokenizer: &Tokenizer) -> u64 {
  measured_context(view, extra.iter(), tokenizer).0
}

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

pub(crate) fn last_turn_tokens(view: &ContextView) -> u64 {
  last_turn(view).map_or(0, |(_, tokens)| tokens)
}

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
