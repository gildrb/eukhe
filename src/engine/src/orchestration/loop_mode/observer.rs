use std::sync::Arc;

use eukhe_bend::rules::loop_mode::TurnOutcome;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::{Harness, LIVE_DOC};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{
  CommitChange, CommitPublication, ConversationId, InputSubmission, SubmissionState,
};
use futures::FutureExt;

use super::docs::LoopDoc;
use super::drive::{turn_request_id, Input, LoopHost, Mode, Turn};
use super::pending_loop;
use crate::orchestration::autonomous::read_doc;
use crate::session::deps::SessionClosing;
use crate::session::{HostDeps, OpenedSession, ServiceStop};

struct EndedRun {
  conversation_id: ConversationId,
  aborted: bool,
  request_ids: Vec<String>,
}

fn ended_run(publication: &CommitPublication) -> Option<EndedRun> {
  let mut unanswered = publication.changes.iter().filter_map(|change| {
    let CommitChange::Submission(record) = change else {
      return None;
    };
    let SubmissionState::Input(InputSubmission::Unanswered { reason, .. }) = &record.state else {
      return None;
    };
    Some((record, reason.as_str()))
  });
  let (first, reason) = unanswered.next()?;
  let mut request_ids = Vec::new();
  for (record, reason) in std::iter::once((first, reason)).chain(unanswered) {
    if record.conversation_id != first.conversation_id {
      continue;
    }
    if !matches!(reason, "aborted" | "reset") {
      return Some(EndedRun {
        conversation_id: first.conversation_id,
        aborted: false,
        request_ids: Vec::new(),
      });
    }
    if let Some(id) = &record.request_id {
      request_ids.push(id.clone());
    }
  }
  Some(EndedRun {
    conversation_id: first.conversation_id,
    aborted: true,
    request_ids,
  })
}

pub(super) fn install(deps: &Arc<HostDeps>, host: &LoopHost) {
  let host = host.clone();
  let closing = deps.closing.clone();
  deps.add_service(Box::new(move |opened| start(opened, host, closing)));
}

fn start(
  opened: OpenedSession,
  host: LoopHost,
  closing: SessionClosing,
) -> futures::future::BoxFuture<'static, SessionResult<Option<ServiceStop>>> {
  async move {
    let (events, mut event_rx) = tokio::sync::mpsc::unbounded_channel::<EndedRun>();
    let commits = opened.harness.subscribe_commits(Arc::new(
      move |publication: &CommitPublication, _cx: &Context| {
        if let Some(run) = ended_run(publication) {
          let _ = events.send(run);
        }
      },
    ))?;
    let harness = opened.harness.clone();
    let main = opened.main.id();
    crate::session::service_task::start(&opened.harness, [commits], move |task_close| async move {
      tokio::select! {
        () = task_close.notified() => {}
        () = async {
          take_up(&host, &harness, main).await;
          while let Some(run) = event_rx.recv().await {
            run_ended(&host, &closing, &harness, run).await;
          }
        } => {}
      }
    })
  }
  .boxed()
}

async fn stranded(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Option<LoopDoc>> {
  let Some(doc) = pending_loop(harness, conversation_id, cx).await? else {
    return Ok(None);
  };
  let running = read_doc(harness, &LIVE_DOC, conversation_id, cx)
    .await?
    .is_some_and(|live| live.run.is_some());
  Ok((!running).then_some(doc))
}

fn cut_turn(doc: &LoopDoc, run: &EndedRun) -> bool {
  (0..doc.resends).any(|resends| {
    let cut = turn_request_id(doc, doc.state.iteration, resends);
    run.request_ids.contains(&cut)
  })
}

async fn run_ended(host: &LoopHost, closing: &SessionClosing, harness: &Harness, run: EndedRun) {
  let cx = BACKGROUND_CONTEXT.clone();
  let handled = async {
    if closing.begun().await {
      return Ok(());
    }
    let Some(doc) = stranded(harness, run.conversation_id, &cx).await? else {
      return Ok(());
    };
    if run.aborted && (doc.held || cut_turn(&doc, &run)) {
      return Ok(());
    }
    let conversation = host.conversation(run.conversation_id, &cx).await?;
    let failed = Input::TurnSettled(Turn::from(&doc), TurnOutcome::Errored);
    host
      .drive(&conversation, failed, Mode::Idle, None, &cx)
      .await?;
    Ok(())
  };
  let result: SessionResult<()> = handled.await;
  if let Err(error) = result {
    tracing::warn!(target: "eukhe.loop", "the loop's run-end step failed: {error}");
  }
}

async fn take_up(host: &LoopHost, harness: &Harness, conversation_id: ConversationId) {
  let cx = BACKGROUND_CONTEXT.clone();
  let handled = async {
    let Some(doc) = stranded(harness, conversation_id, &cx).await? else {
      return Ok(());
    };
    let conversation = host.conversation(conversation_id, &cx).await?;
    host
      .drive(
        &conversation,
        Input::Restart(Turn::from(&doc)),
        Mode::Idle,
        None,
        &cx,
      )
      .await?;
    Ok(())
  };
  let result: SessionResult<()> = handled.await;
  if let Err(error) = result {
    tracing::warn!(target: "eukhe.loop", "taking the loop up at open failed: {error}");
  }
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;
