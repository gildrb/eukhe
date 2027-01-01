use eukhe_ai::utils::text::MessageContent;
use std::sync::{Mutex, PoisonError};

use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_chord::context::Context;
use eukhe_durable::harness::{Continuation, Conversation};
use eukhe_types::pi_ai::{
  AssistantContentBlock, CacheBreakpoint, Message, TextContent, UserContent, UserContentBlock,
  UserMessage,
};
use futures::FutureExt;

use crate::execution::rlm::refine::{
  completed, remember_session_facts, AutoRefineGates, AUTO_REFINE_COMPACT_REASON,
};
use crate::orchestration::autonomous::config::now_millis;
use crate::orchestration::refinement::executor::{
  review_auto_refine, AutoRefineReviewContext, ReviewFn,
};
use crate::orchestration::refinement::{load_harness_state, HarnessScope};
use crate::session::HostDeps;

use super::CompactionRuntime;

#[derive(Default)]
pub(crate) struct AutoRefineState {
  inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
  refine: Refine,
  last_review_at: Option<u64>,
  settled_turns_since_review: u64,
}

#[derive(Default)]
enum Refine {
  #[default]
  Dormant,
  Armed,
  Running,
}

impl Inner {
  fn ready(&self, gates: &AutoRefineGates, now: u64) -> bool {
    matches!(self.refine, Refine::Armed)
      && self.settled_turns_since_review >= gates.turn_interval
      && self
        .last_review_at
        .is_none_or(|last| now.saturating_sub(last) >= gates.cooldown_ms)
  }
}

impl AutoRefineState {
  pub(crate) fn note_settled_turn(&self) {
    let mut inner = lock(self);
    inner.settled_turns_since_review = inner.settled_turns_since_review.saturating_add(1);
  }

  pub(crate) fn arm(&self) {
    let mut inner = lock(self);
    if matches!(inner.refine, Refine::Dormant) {
      inner.refine = Refine::Armed;
    }
  }
}

struct RestoreArmed<'a> {
  state: &'a AutoRefineState,
}

impl Drop for RestoreArmed<'_> {
  fn drop(&mut self) {
    let mut inner = lock(self.state);
    if matches!(inner.refine, Refine::Running) {
      inner.refine = Refine::Armed;
    }
  }
}

fn lock(state: &AutoRefineState) -> std::sync::MutexGuard<'_, Inner> {
  state.inner.lock().unwrap_or_else(PoisonError::into_inner)
}

fn review_dir(deps: &HostDeps, gates: &AutoRefineGates) -> Option<std::path::PathBuf> {
  if !gates.enabled || !gates.compact {
    return None;
  }
  crate::execution::rlm::refine_harness_dir(deps)
}

fn gates(deps: &HostDeps) -> AutoRefineGates {
  AutoRefineGates::from_settings(Some(&deps.settings.manager().get_auto_refine()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Consumed {
  Settled,
  Busy,
}

pub(crate) async fn consume(
  runtime: &std::sync::Arc<CompactionRuntime>,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<Consumed> {
  let deps = &runtime.deps;
  let gates = gates(deps);
  let (settled_turns, local_dir) = {
    let mut inner = lock(&runtime.autorefine);
    if !inner.ready(&gates, now_millis()) {
      return Ok(Consumed::Settled);
    }
    let Some(local_dir) = review_dir(deps, &gates) else {
      inner.refine = Refine::Dormant;
      return Ok(Consumed::Settled);
    };
    inner.refine = Refine::Running;
    (inner.settled_turns_since_review, local_dir)
  };
  let guard = RestoreArmed {
    state: &runtime.autorefine,
  };
  let outcome = run_round(deps, conversation, local_dir, settled_turns, cx).await;
  let mut inner = lock(&runtime.autorefine);
  if let Ok(Consumed::Busy) = outcome {
    inner.refine = Refine::Armed;
  } else {
    inner.last_review_at = Some(now_millis());
    inner.settled_turns_since_review = inner
      .settled_turns_since_review
      .saturating_sub(settled_turns);
    inner.refine = if outcome.is_ok() {
      Refine::Dormant
    } else {
      Refine::Armed
    };
  }
  drop(inner);
  drop(guard);
  outcome
}

async fn run_round(
  deps: &HostDeps,
  conversation: &Conversation,
  local_dir: std::path::PathBuf,
  settled_turns: u64,
  cx: &Context,
) -> anyhow::Result<Consumed> {
  let local_state = load_harness_state(&local_dir, HarnessScope::Local);
  let Some(Continuation {
    model,
    mut messages,
    options,
  }) = conversation.continuation(cx).await?
  else {
    return Ok(Consumed::Settled);
  };
  mark_prefix_end(&mut messages);
  if conversation.wait_for_idle(cx).now_or_never().is_none() {
    return Ok(Consumed::Busy);
  }
  let models = deps.models.clone();
  let call: ReviewFn = Box::new(move |prompt| {
    Box::pin(async move {
      messages.push(Message::User(UserMessage {
        content: UserContent::Text(prompt),
        timestamp: now_millis(),
      }));
      let context = eukhe_types::pi_ai::Context {
        system_prompt: None,
        messages,
        tools: None,
      };
      let reply = completed(
        models
          .complete_simple(&model, context, ModelsSimpleStreamOptions::from(options))
          .await,
      )?;
      Ok(reply.content.content_text("\n").into_owned())
    })
  });
  let trigger = AutoRefineReviewContext {
    reason: AUTO_REFINE_COMPACT_REASON.to_owned(),
    turns_since_last_review: settled_turns,
  };
  let review = deps
    .closing
    .admit(|| review_auto_refine(&local_state, &trigger, call))
    .await
    .transpose()?;
  if let Some(review) = review.filter(|review| review.should_refine) {
    conversation.wait_for_idle(cx).await?;
    remember_session_facts(deps, conversation, local_dir, local_state, &review, cx).await?;
  }
  Ok(Consumed::Settled)
}

fn mark_prefix_end(messages: &mut [Message]) {
  let block = match messages.last_mut() {
    Some(Message::Assistant(assistant)) => {
      assistant
        .content
        .iter_mut()
        .rev()
        .find_map(|block| match block {
          AssistantContentBlock::Text(text) => Some(text),
          AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => None,
        })
    }
    Some(Message::User(user)) => {
      if let UserContent::Text(text) = &mut user.content {
        user.content = UserContent::Blocks(vec![UserContentBlock::Text(TextContent::new(
          std::mem::take(text),
        ))]);
      }
      match &mut user.content {
        UserContent::Blocks(blocks) => blocks.iter_mut().rev().find_map(|block| match block {
          UserContentBlock::Text(text) => Some(text),
          UserContentBlock::Image(_) => None,
        }),
        UserContent::Text(_) => None,
      }
    }
    Some(Message::ToolResult(_) | Message::System(_)) | None => None,
  };
  if let Some(block) = block {
    block.cache_breakpoint = Some(CacheBreakpoint::Ephemeral);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn auto_refine_compaction_requires_both_turn_interval_and_cooldown() {
    let gates = AutoRefineGates {
      turn_interval: 2,
      cooldown_ms: 10,
      ..AutoRefineGates::default()
    };
    let state = AutoRefineState::default();
    lock(&state).last_review_at = Some(50);
    state.arm();
    state.note_settled_turn();
    assert!(!lock(&state).ready(&gates, 60));
    state.note_settled_turn();
    assert!(!lock(&state).ready(&gates, 59));
    assert!(lock(&state).ready(&gates, 60));
  }

  #[test]
  fn refine_running_is_restored_to_armed_when_a_review_unwinds() {
    let state = AutoRefineState::default();
    assert!(matches!(lock(&state).refine, Refine::Dormant));
    state.arm();
    assert!(matches!(lock(&state).refine, Refine::Armed));
    lock(&state).refine = Refine::Running;
    state.arm();
    assert!(matches!(lock(&state).refine, Refine::Running));
    drop(RestoreArmed { state: &state });
    assert!(matches!(lock(&state).refine, Refine::Armed));
    lock(&state).refine = Refine::Dormant;
    drop(RestoreArmed { state: &state });
    assert!(matches!(lock(&state).refine, Refine::Dormant));
  }
}
