use std::sync::{Arc, Mutex};

use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_types::daemon::{CompactionReason, CompactionResult, ErrorSeverity, SessionEvent};
use serde_json::Value;

use crate::worker::durable_host::bridge::resubmit_queued;
use crate::worker::durable_host::translator::ManualSettle;
use crate::worker::{
  emit_worker_event_with, CommandResult, EventPump, RunAdmission, SessionCore, SessionSlot, Worker,
};
use durable::{
  abort_compactions, interrupt_turn, resumes_interrupted_turn, run_manual_compaction,
  submit_auto_continue, ManualCompactionError,
};

fn cx() -> &'static Context {
  &BACKGROUND_CONTEXT
}

#[derive(Clone)]
pub(crate) struct CompactionManager {
  session: SessionSlot,
  events: Arc<EventPump>,
  core: Arc<Mutex<SessionCore>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunningTurn {
  Interrupt,
  Keep,
}

impl CompactionManager {
  pub(crate) fn new(
    session: SessionSlot,
    events: Arc<EventPump>,
    core: Arc<Mutex<SessionCore>>,
  ) -> Self {
    CompactionManager {
      session,
      events,
      core,
    }
  }

  pub(crate) async fn run(
    &self,
    custom_instructions: Option<String>,
    admission: &RunAdmission,
  ) -> CommandResult {
    let result = self
      .compact(custom_instructions, RunningTurn::Interrupt, admission)
      .await?;
    Ok(Some(serde_json::to_value(result)?))
  }

  pub(crate) async fn compact(
    &self,
    custom_instructions: Option<String>,
    running_turn: RunningTurn,
    _admission: &RunAdmission,
  ) -> Result<CompactionResult, ManualCompactionError> {
    let Some(hosted) = self.session.get() else {
      return Err(ManualCompactionError::Failed(
        "Session is still initializing".to_string(),
      ));
    };
    let main = hosted
      .main()
      .map_err(|error| ManualCompactionError::Failed(error.to_string()))?;
    let busy = self.core.lock().unwrap().is_busy();
    let interrupted = if busy && running_turn == RunningTurn::Interrupt {
      let held = eukhe_core::orchestration::loop_mode::hold_loop_for_compaction(
        hosted.harness(),
        &main,
        cx(),
      )
      .await
      .map_err(|error| ManualCompactionError::Failed(error.to_string()))?;
      match interrupt_turn(hosted.harness(), &main, cx()).await {
        Ok(queued) => Some((queued, held)),
        Err(error) => {
          resume_loop(&hosted, &main).await;
          return Err(ManualCompactionError::Failed(error.to_string()));
        }
      }
    } else {
      None
    };
    if let Some(view) = self.core.lock().unwrap().view.as_mut() {
      view
        .translator
        .claim_manual_compaction(custom_instructions.clone());
    }
    let outcome = run_manual_compaction(
      hosted.harness(),
      hosted.deps(),
      &main,
      custom_instructions.clone(),
      cx(),
    )
    .await;
    match &outcome {
      Ok(result) => {
        self.settle(
          SessionEvent::CompactionEnd {
            reason: CompactionReason::Manual,
            result: Some(result.clone()),
            aborted: false,
            will_retry: false,
            error_message: None,
            error_severity: None,
            custom_instructions: custom_instructions.clone(),
          },
          true,
        );
      }
      Err(ManualCompactionError::Skipped(message)) => {
        let end = compaction_end_unsuccessful(
          CompactionReason::Manual,
          false,
          Some((*message).to_owned()),
          Some(ErrorSeverity::Warning),
          custom_instructions.clone(),
        );
        if !self.settle(end.clone(), false) {
          emit_worker_event_with(
            &self.core,
            &self.events,
            SessionEvent::CompactionStart {
              reason: CompactionReason::Manual,
              custom_instructions,
            },
          );
          emit_worker_event_with(&self.core, &self.events, end);
        }
      }
      Err(ManualCompactionError::Aborted) => {
        self.settle(
          compaction_end_unsuccessful(
            CompactionReason::Manual,
            true,
            None,
            Some(ErrorSeverity::Error),
            custom_instructions,
          ),
          true,
        );
      }
      Err(ManualCompactionError::Failed(error)) => {
        self.settle(
          compaction_end_unsuccessful(
            CompactionReason::Manual,
            false,
            Some(error.clone()),
            Some(ErrorSeverity::Error),
            custom_instructions,
          ),
          false,
        );
      }
    }
    let loop_on = resume_loop(&hosted, &main).await;
    let resume = interrupted.is_some() && resumes_interrupted_turn(&outcome);
    let (mut queued, held) = interrupted.unwrap_or_default();
    if held {
      queued.retain(|input| {
        !matches!(
          input.origin,
          eukhe_types::input_origin::InputOrigin::Loop { .. }
        )
      });
    }
    let restored = !queued.is_empty();
    if restored {
      if let Err(error) = resubmit_queued(&main, queued, cx()).await {
        eprintln!(
          "eukhe-daemon: the inputs queued behind the compacted turn failed to resubmit: {error}"
        );
      }
    }
    if resume && !restored && !loop_on {
      if let Err(error) = submit_auto_continue(&main, cx()).await {
        eprintln!("eukhe-daemon: the post-compaction turn resume failed: {error}");
      }
    }
    outcome
  }

  fn settle(&self, end: SessionEvent, task_started: bool) -> bool {
    let settled = if let Some(view) = self.core.lock().unwrap().view.as_mut() {
      view.translator.settle_manual_compaction(end, task_started)
    } else {
      ManualSettle::NoTask
    };
    match settled {
      ManualSettle::Emit(frame) => {
        emit_worker_event_with(&self.core, &self.events, *frame);
        true
      }
      ManualSettle::Deferred => true,
      ManualSettle::NoTask => false,
    }
  }

  pub(crate) async fn abort(&self) -> CommandResult {
    if let Some(hosted) = self.session.get() {
      let main = hosted.main()?;
      abort_compactions(hosted.harness(), &main, cx()).await?;
    }
    Ok(None)
  }
}

async fn resume_loop(
  hosted: &crate::worker::HostedSession,
  main: &eukhe_durable::harness::Conversation,
) -> bool {
  if let Err(error) =
    eukhe_core::orchestration::loop_mode::resume_loop_after_compaction(hosted.deps(), main, cx())
      .await
  {
    eprintln!("eukhe-daemon: resuming the loop after the compaction failed: {error}");
  }
  (eukhe_core::orchestration::loop_mode::loop_status(hosted.harness(), main.id(), cx()).await)
    .map_or_else(
      |error| {
        eprintln!("eukhe-daemon: reading the loop after the compaction failed: {error}");
        false
      },
      |status| status.state.phase.is_on(),
    )
}

impl Worker {
  pub(crate) async fn handle_compaction(&self, payload: &Value) -> CommandResult {
    self.ready_session()?;
    let custom_instructions = payload
      .get("customInstructions")
      .and_then(Value::as_str)
      .map(str::to_string);
    let admission = RunAdmission::enter(&self.core).await;
    self.compaction.run(custom_instructions, &admission).await
  }
}

pub(crate) fn compaction_end_unsuccessful(
  reason: CompactionReason,
  aborted: bool,
  error_message: Option<String>,
  error_severity: Option<ErrorSeverity>,
  custom_instructions: Option<String>,
) -> SessionEvent {
  SessionEvent::CompactionEnd {
    reason,
    result: None,
    aborted,
    will_retry: false,
    error_message,
    error_severity,
    custom_instructions,
  }
}

pub(crate) mod durable;

#[cfg(test)]
#[path = "compaction_tests.rs"]
mod tests;
