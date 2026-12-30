use eukhe_ai::utils::text::MessageContent;
use std::sync::{Mutex, PoisonError, Weak};

use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_chord::context::Context;
use eukhe_durable::harness::{Continuation, Conversation};
use eukhe_types::pi_ai::{
  AssistantContentBlock, CacheBreakpoint, Message, TextContent, UserContent, UserContentBlock,
  UserMessage,
};
use futures::FutureExt;

use crate::execution::rlm::refine::{
  auto_refine_instructions, completed, AutoRefineGates, RefinementSource,
  AUTO_REFINE_COMPACT_REASON,
};
use crate::orchestration::autonomous::config::now_millis;
use crate::orchestration::refinement::executor::{
  review_auto_refine, AutoRefineReviewContext, ReviewFn,
};
use crate::orchestration::refinement::{
  load_global_refinement_history, load_harness_state, merge_harness_states,
  merge_refinement_history, HarnessScope,
};
use crate::session::HostDeps;

use super::CompactionRuntime;

#[derive(Default)]
pub(crate) struct AutoRefineState {
  inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
  pending: bool,
  last_review_at: Option<u64>,
  settled_turns_since_review: u32,
  in_flight: bool,
}

impl AutoRefineState {
  pub(crate) fn note_settled_turn(&self) {
    let mut inner = lock(self);
    inner.settled_turns_since_review = inner.settled_turns_since_review.saturating_add(1);
  }

  pub(crate) fn arm(&self) {
    lock(self).pending = true;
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
    if !inner.pending {
      return Ok(Consumed::Settled);
    }
    let Some(local_dir) = review_dir(deps, &gates) else {
      inner.pending = false;
      return Ok(Consumed::Settled);
    };
    if inner
      .last_review_at
      .is_some_and(|last| now_millis().saturating_sub(last) < gates.cooldown_ms)
      || inner.in_flight
    {
      return Ok(Consumed::Settled);
    }
    inner.in_flight = true;
    (inner.settled_turns_since_review, local_dir)
  };
  let outcome = deps
    .closing
    .admit(|| run_round(deps, conversation, &local_dir, settled_turns, cx))
    .await;
  let mut inner = lock(&runtime.autorefine);
  inner.in_flight = false;
  let Some(outcome) = outcome else {
    return Ok(Consumed::Settled);
  };
  if let Ok(Consumed::Busy) = outcome {
    return Ok(Consumed::Busy);
  }
  inner.last_review_at = Some(now_millis());
  inner.settled_turns_since_review = 0;
  if outcome.is_ok() {
    inner.pending = false;
  }
  drop(inner);
  outcome
}

async fn commit_refinement(
  deps: &HostDeps,
  conversation: &Conversation,
  review: &crate::orchestration::refinement::executor::AutoRefineReview,
  cx: &Context,
) -> anyhow::Result<()> {
  let request = crate::execution::rlm::refine::RefineRequest {
    instructions: Some(auto_refine_instructions(AUTO_REFINE_COMPACT_REASON, review)),
    global: false,
    rollback_id: None,
  };
  let result = crate::execution::rlm::refine::refine(deps, conversation, request, cx).await?;
  let drafts = crate::execution::rlm::refine::outcome_drafts(&result, RefinementSource::Auto)
    .map_err(|error| anyhow::anyhow!("{error}"))?;
  let conversation_id = conversation.id();
  conversation
    .commit(
      move |tx| async move {
        for draft in drafts {
          tx.append_entry(conversation_id, draft).await?;
        }
        Ok(())
      },
      cx,
    )
    .await
    .map_err(|error| anyhow::anyhow!("{error}"))?;
  Ok(())
}

async fn run_round(
  deps: &HostDeps,
  conversation: &Conversation,
  local_dir: &std::path::Path,
  settled_turns: u32,
  cx: &Context,
) -> anyhow::Result<Consumed> {
  let global_dir = crate::orchestration::refinement::get_global_harness_state_dir(&deps.agent_dir);
  let local_state = load_harness_state(local_dir, HarnessScope::Local);
  let global_state = load_harness_state(&global_dir, HarnessScope::Global);
  let merged = merge_harness_states(&global_state, Some(&local_state));
  let global_history = load_global_refinement_history(&global_dir);
  let session_history =
    crate::execution::rlm::refine::session_refinement_history(conversation, cx).await?;
  let history = merge_refinement_history(&global_history, &session_history);
  let Some(Continuation {
    model,
    messages,
    options,
  }) = conversation.continuation(cx).await?
  else {
    return Ok(Consumed::Settled);
  };
  let mut messages = if let Some(chat) = deps.optchat.get().and_then(Weak::upgrade) {
    chat.side_request(conversation.id(), messages, cx).await?
  } else {
    messages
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
  let review = review_auto_refine(
    &merged,
    &history,
    &AutoRefineReviewContext {
      reason: AUTO_REFINE_COMPACT_REASON.to_owned(),
      turns_since_last_review: settled_turns,
    },
    call,
  )
  .await?;
  if review.should_refine {
    commit_refinement(deps, conversation, &review, cx).await?;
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
