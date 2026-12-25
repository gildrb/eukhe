use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::acceptance::acceptance_state;
use eukhe_core::durable::children::{
  items_account, unsettled_children, RlmChildOutcome, RlmChildRunState, RlmChildVerdict,
  RLM_CHILD_ANSWER_MAX_BYTES,
};
use eukhe_core::durable::rlm::{kernel_background_jobs, kernel_job_progress};
use eukhe_core::durable::workflow::unsettled_runs;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{
  AssistantMessage, ContentBlockText, DiagnosticKind, StopReason, StreamFailureKind,
};

use super::session_core::SessionCore;
use super::summary::{last_assistant, queued_inputs};
use super::{lock_core, CommandResult, Worker};

/// The diagnostic a terminal provider stream failure records; its
/// `details.kind` is the [`StreamFailureKind`].
const PROVIDER_STREAM_FAILURE: &str = "provider_stream_failure";

impl Worker {
  /// `get_run_outcome`: the main conversation's [`RlmChildOutcome`].
  pub(crate) async fn handle_get_run_outcome(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let main = hosted.main()?;
    let children = unsettled_children(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    let runs = unsettled_runs(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    let pending_jobs =
      children.count + runs.count + kernel_background_jobs(hosted.deps(), main.id());
    let job_progress = kernel_job_progress(hosted.deps(), main.id()).await;
    let mut state = {
      let mut core = lock_core(&self.core);
      let busy = core.is_busy() || core.is_compacting() || queued_inputs(&core) > 0;
      let work = work_progress(&mut core);
      let last = last_assistant(&core);
      let state = run_outcome(busy, u32::try_from(pending_jobs).unwrap_or(u32::MAX), last);
      let answer = match &state {
        RlmChildRunState::Answered { .. } => last.and_then(full_answer),
        RlmChildRunState::Running
        | RlmChildRunState::Idle { .. }
        | RlmChildRunState::Failed { .. } => None,
      };
      RlmChildOutcome {
        state,
        progress: Some(
          work
            .wrapping_add(children.progress)
            .wrapping_add(runs.progress)
            .wrapping_add(job_progress),
        ),
        answer,
        paused: hosted.deps().run_pause.view().paused,
        acceptance: None,
        items: None,
      }
    };
    if matches!(
      state.state,
      RlmChildRunState::Answered { .. } | RlmChildRunState::Failed { .. }
    ) {
      let acceptance = acceptance_state(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
      state.acceptance = RlmChildVerdict::of(&acceptance);
      state.items = items_account(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    }
    Ok(Some(serde_json::to_value(&state)?))
  }
}

/// The session's own work ([`eukhe_core::durable::children::WorkLedger`]):
/// the ledger reads the entries of the shown conversation it did not read
/// yet and the latest accepted progress note.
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

/// The text blocks of `message` joined by blank lines, capped at
/// [`RLM_CHILD_ANSWER_MAX_BYTES`] on a char boundary; `None` when it has
/// no text.
fn full_answer(message: &AssistantMessage) -> Option<String> {
  let text = message.content.content_text("\n\n").into_owned();
  if text.trim().is_empty() {
    return None;
  }
  if text.len() <= RLM_CHILD_ANSWER_MAX_BYTES {
    return Some(text);
  }
  let mut end = RLM_CHILD_ANSWER_MAX_BYTES;
  while !text.is_char_boundary(end) {
    end -= 1;
  }
  Some(text[..end].to_owned())
}

/// The run outcome of a session `busy` or not, owning `pending_jobs`
/// background jobs, whose last assistant entry is `last`.
fn run_outcome(busy: bool, pending_jobs: u32, last: Option<&AssistantMessage>) -> RlmChildRunState {
  if busy {
    return RlmChildRunState::Running;
  }
  let settled = || {
    if pending_jobs > 0 {
      return RlmChildRunState::Idle { pending_jobs };
    }
    RlmChildRunState::Answered {
      answer_preview: last
        .map(|message| {
          message
            .content
            .iter()
            .filter_map(ContentBlockText::text_block)
            .collect::<Vec<_>>()
            .join(" ")
        })
        .filter(|text| !text.is_empty())
        .map(|text| crate::rlm_child_model::compact_rlm_text(&text)),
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
