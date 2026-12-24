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
      let held =
        eukhe_core::durable::loop_mode::hold_loop_for_compaction(hosted.harness(), &main, cx())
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
    let settled = match self.core.lock().unwrap().view.as_mut() {
      Some(view) => view.translator.settle_manual_compaction(end, task_started),
      None => ManualSettle::NoTask,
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
    eukhe_core::durable::loop_mode::resume_loop_after_compaction(hosted.deps(), main, cx()).await
  {
    eprintln!("eukhe-daemon: resuming the loop after the compaction failed: {error}");
  }
  match eukhe_core::durable::loop_mode::loop_status(hosted.harness(), main.id(), cx()).await {
    Ok(status) => status.state.phase.is_on(),
    Err(error) => {
      eprintln!("eukhe-daemon: reading the loop after the compaction failed: {error}");
      false
    }
  }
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
mod tests {
  use super::*;
  use crate::durable_test_support::{answer, ask, hosted, kinds, Fixture};
  use crate::protocol::result_response;
  use serde_json::json;

  fn manager(slot: &SessionSlot) -> (CompactionManager, Arc<EventPump>) {
    let pump = Arc::new(EventPump::new());
    let core = Arc::new(Mutex::new(SessionCore::test_core("/tmp".to_string())));
    (
      CompactionManager::new(slot.clone(), Arc::clone(&pump), core),
      pump,
    )
  }

  fn session_events(
    receiver: &mut tokio::sync::broadcast::Receiver<Arc<crate::worker::OutboundFrame>>,
  ) -> Vec<Value> {
    let mut events = Vec::new();
    while let Ok(frame) = receiver.try_recv() {
      let payload: Value = serde_json::from_slice(&frame.payload).expect("frame json");
      events.push(payload["event"].clone());
    }
    events
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_skipped_compaction_fails_with_its_frame_pair() {
    let fixture = Fixture::new();
    let slot = SessionSlot::default();
    slot.replace(hosted(&fixture).await);
    let (manager, pump) = manager(&slot);
    let mut receiver = pump.subscribe();

    let admission = RunAdmission::enter(&manager.core).await;
    let result = manager.run(Some("focus".to_string()), &admission).await;
    let response = result_response(None, "compact", result);
    assert!(!response.success);
    assert_eq!(
      response.error.as_deref(),
      Some(durable::TOO_SHORT_TO_COMPACT)
    );
    assert_eq!(
      session_events(&mut receiver),
      [
        json!({ "type": "compaction_start", "reason": "manual", "customInstructions": "focus" }),
        json!({
            "type": "compaction_end", "reason": "manual", "aborted": false,
            "willRetry": false, "errorMessage": durable::TOO_SHORT_TO_COMPACT,
            "errorSeverity": "warning", "customInstructions": "focus",
        }),
      ]
    );
    close(&slot).await;
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn compact_answers_the_compaction_result() {
    let fixture = Fixture::new();
    fixture.settings(&json!({ "compaction": { "keepRecentTokens": 1 } }));
    let slot = SessionSlot::default();
    let session = hosted(&fixture).await;
    slot.replace(Arc::clone(&session));
    let main = session.main().expect("main");
    ask(&fixture, &main, "first", "one").await;
    ask(&fixture, &main, "second", "two").await;
    fixture.faux.append_responses(vec![answer("SUMMARY")]);
    let (manager, _pump) = manager(&slot);

    let admission = RunAdmission::enter(&manager.core).await;
    let response = result_response(None, "compact", manager.run(None, &admission).await);
    assert!(response.success, "{response:?}");
    let data = response.data.expect("result");
    assert_eq!(data["summary"], json!("SUMMARY"));
    assert!(data["tokensBefore"]
      .as_u64()
      .is_some_and(|tokens| tokens > 0));
    assert!(kinds(&main)
      .await
      .iter()
      .any(|kind| kind == "pi.compaction"));
    close(&slot).await;
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn abort_without_a_live_compaction_succeeds() {
    let slot = SessionSlot::default();
    let (manager, _pump) = manager(&slot);
    assert!(result_response(None, "abort_compaction", manager.abort().await).success);

    let fixture = Fixture::new();
    slot.replace(hosted(&fixture).await);
    assert!(result_response(None, "abort_compaction", manager.abort().await).success);
    close(&slot).await;
  }

  async fn close(slot: &SessionSlot) {
    if let Some(session) = slot.take() {
      session.close(cx()).await.expect("close");
    }
  }
}
