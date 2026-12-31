use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::execution::rlm::{kernel_background_jobs, kernel_job_progress};
use eukhe_core::orchestration::children::{
  items_account, unsettled_children, RlmChildOutcome, RlmChildRunState, RlmChildVerdict,
  RLM_CHILD_ANSWER_MAX_BYTES,
};
use eukhe_core::orchestration::workflow::unsettled_runs;
use eukhe_durable::types::SubmissionId;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{
  AssistantMessage, ContentBlockText, DiagnosticKind, StopReason, StreamFailureKind,
};
use serde_json::Value;

use super::session_core::SessionCore;
use super::summary::{last_assistant, queued_inputs};
use super::{lock_core, CommandResult, HostedSession, Worker};
use crate::rlm_children::{ChildReceipt, RLM_CONFIRM, RLM_SUBMISSION};

const PROVIDER_STREAM_FAILURE: &str = "provider_stream_failure";

impl Worker {
  pub(super) fn confirmed_child(
    &self,
    hosted: &HostedSession,
    id: SubmissionId,
  ) -> Option<ChildReceipt> {
    let _gate = self.replacement_gate.try_lock().ok()?;
    if hosted.deps().jobs.pending_work()
      || hosted.binding.wakes.in_flight() != 0
      || hosted.deps().run_pause.view().paused
    {
      return None;
    }
    let core = lock_core(&self.core);
    let view = core.view.as_ref()?;
    let (answer, message) = last_assistant(&core)?;
    let current = core.run_gate.child_submission() == Some(id)
      && view.translator.answered == Some((id, answer))
      && message.stop_reason == StopReason::Stop
      && !core.shutdown_requested
      && !core.run_gate.admitted()
      && !core.is_busy()
      && !core.is_compacting()
      && queued_inputs(&core) == 0
      && !self.prompt_admissions.has_other_than(id)
      && self.agent_messages.deliveries.in_flight() == 0
      && hosted.binding.current().is_some();
    current.then(|| ChildReceipt {
      generation: core.generation.clone(),
      submission: id,
      answer,
    })
  }

  pub(crate) async fn handle_get_run_outcome(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let requested = payload
      .get(RLM_CONFIRM)
      .and_then(Value::as_str)
      .filter(|session| *session == hosted.session_id())
      .and_then(|_| lock_core(&self.core).run_gate.child_submission());
    let session = hosted.session()?;
    let main = session.main();
    let children = unsettled_children(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    let runs = unsettled_runs(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    let pending_jobs =
      children.count + runs.count + kernel_background_jobs(hosted.deps(), main.id());
    let job_progress = kernel_job_progress(hosted.deps(), main.id()).await;
    let (state, progress, answer, paused) = {
      let mut core = lock_core(&self.core);
      let busy = core.is_busy() || core.is_compacting() || queued_inputs(&core) > 0;
      let work = work_progress(&mut core);
      let last = last_assistant(&core).map(|(_, message)| message);
      let state = run_outcome(busy, u32::try_from(pending_jobs).unwrap_or(u32::MAX), last);
      let answer = match &state {
        RlmChildRunState::Answered { .. } => last.and_then(full_answer),
        RlmChildRunState::Running
        | RlmChildRunState::Idle { .. }
        | RlmChildRunState::Failed { .. } => None,
      };
      (
        state,
        Some(
          work
            .wrapping_add(children.progress)
            .wrapping_add(runs.progress)
            .wrapping_add(job_progress),
        ),
        answer,
        hosted.deps().run_pause.view().paused,
      )
    };
    let outcome = match state {
      RlmChildRunState::Running => RlmChildOutcome::Running { progress, paused },
      RlmChildRunState::Idle { pending_jobs } => RlmChildOutcome::Idle {
        pending_jobs,
        progress,
        paused,
      },
      RlmChildRunState::Answered { answer_preview } => RlmChildOutcome::Answered {
        answer_preview,
        progress,
        answer,
        paused,
        acceptance: None,
        items: None,
      },
      RlmChildRunState::Failed { failure, error } => RlmChildOutcome::Failed {
        failure,
        error,
        progress,
        paused,
        acceptance: None,
        items: None,
      },
    };
    let outcome = if matches!(
      &outcome,
      RlmChildOutcome::Answered { .. } | RlmChildOutcome::Failed { .. }
    ) {
      let acceptance = session.acceptance_state(&main, &BACKGROUND_CONTEXT).await?;
      let verdict = RlmChildVerdict::of(&acceptance);
      let items = items_account(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
      outcome.settle(verdict, items)
    } else {
      outcome
    };
    let mut data = serde_json::to_value(&outcome)?;
    if let (
      Some(id),
      RlmChildOutcome::Answered {
        answer: Some(_),
        paused: false,
        ..
      },
    ) = (requested, &outcome)
    {
      if let Some(receipt) = self.confirmed_child(&hosted, id) {
        data[RLM_SUBMISSION] = serde_json::to_value(receipt)?;
      }
    }
    Ok(Some(data))
  }
}

fn work_progress(core: &mut SessionCore) -> u64 {
  if let Some(view) = &core.view {
    core
      .work_ledger
      .read_entries(&view.translator.mirror().entries);
  }
  if let Some(note) = &core.progress_note {
    core.work_ledger.read_note(&note.text);
  }
  core.work_ledger.count()
}

fn text_blocks(message: &AssistantMessage) -> impl Iterator<Item = &str> + Clone {
  message
    .content
    .iter()
    .filter_map(ContentBlockText::text_block)
}

fn answer_preview(message: &AssistantMessage) -> Option<String> {
  let mut blocks = text_blocks(message);
  let first = blocks.next()?;
  let Some(second) = blocks.next() else {
    return (!first.is_empty()).then(|| crate::rlm_child_model::compact_rlm_text(first));
  };
  Some(crate::types::compact_preview(
    [first, second].into_iter().chain(blocks),
    crate::rlm_child_model::ANSWER_PREVIEW_MAX_CHARS,
  ))
}

fn full_answer(message: &AssistantMessage) -> Option<String> {
  let mut blocks = text_blocks(message);
  if !blocks.clone().any(|block| !block.trim_start().is_empty()) {
    return None;
  }
  let first = blocks.next()?;
  let parts = std::iter::once(first).chain(blocks.flat_map(|block| ["\n\n", block]));
  let mut capacity = 0;
  for part in parts.clone() {
    capacity += part.len();
    if capacity >= RLM_CHILD_ANSWER_MAX_BYTES {
      capacity = RLM_CHILD_ANSWER_MAX_BYTES;
      break;
    }
  }
  let mut answer = String::with_capacity(capacity);
  for part in parts {
    let remaining = capacity - answer.len();
    if part.len() >= remaining {
      answer.push_str(&part[..part.floor_char_boundary(remaining)]);
      break;
    }
    answer.push_str(part);
  }
  Some(answer)
}

fn run_outcome(busy: bool, pending_jobs: u32, last: Option<&AssistantMessage>) -> RlmChildRunState {
  if busy {
    return RlmChildRunState::Running;
  }
  let settled = || {
    if pending_jobs > 0 {
      return RlmChildRunState::Idle { pending_jobs };
    }
    RlmChildRunState::Answered {
      answer_preview: last.and_then(answer_preview),
    }
  };
  let Some(message) = last else {
    return settled();
  };
  let failed = |failure: ChildFailure| RlmChildRunState::Failed {
    failure,
    error: message
      .error_message
      .clone()
      .filter(|error| !error.is_empty())
      .unwrap_or_else(|| format!("The child's run failed ({failure})")),
  };
  match message.stop_reason {
    StopReason::Error => {
      let kind = message
        .diagnostics
        .as_deref()
        .unwrap_or_default()
        .iter()
        .rev()
        .filter(|diagnostic| diagnostic.kind == DiagnosticKind::parse(PROVIDER_STREAM_FAILURE))
        .find_map(|diagnostic| {
          StreamFailureKind::parse(diagnostic.details.as_ref()?.get("kind")?.as_str()?)
        })
        .unwrap_or(StreamFailureKind::Unknown);
      failed(ChildFailure::Provider { kind })
    }
    StopReason::Aborted => failed(ChildFailure::Aborted),
    StopReason::Stop
    | StopReason::Length
    | StopReason::ToolUse
    | StopReason::Pending
    | StopReason::Deferred => settled(),
  }
}

#[cfg(test)]
#[path = "run_outcome_tests.rs"]
mod tests;
