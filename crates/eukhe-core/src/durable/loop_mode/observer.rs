use std::sync::Arc;

use eukhe_bend::rules::loop_mode::TurnOutcome;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::{Harness, LIVE_DOC};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{CommitChange, CommitPublication, ConversationId};
use futures::FutureExt;

use super::docs::LoopDoc;
use super::drive::{turn_request_id, Input, LoopHost, Mode};
use super::pending_loop;
use crate::durable::autonomous::read_doc;
use crate::durable::deps::SessionClosing;
use crate::durable::{HostDeps, OpenedSession, ServiceStop};

struct EndedRun {
  conversation_id: ConversationId,
  aborted: bool,
  request_ids: Vec<String>,
}

fn aborted(reason: &str) -> bool {
  match reason {
    "model_error" | "no_model" | "faulted" | "run_limit" | "forced_tool" => false,
    // "aborted", "reset", "stale" and any reason added later.
    _ => true,
  }
}

fn ended_run(publication: &CommitPublication) -> Option<EndedRun> {
  let mut unanswered = publication.changes.iter().filter_map(|change| {
    let CommitChange::Submission(record) = change else {
      return None;
    };
    let reason = record.state.reason()?;
    Some((record, reason))
  });
  let (first, reason) = unanswered.next()?;
  let request_ids = std::iter::once(first)
    .chain(unanswered.map(|(record, _)| record))
    .filter_map(|record| record.request_id.clone())
    .collect();
  Some(EndedRun {
    conversation_id: first.conversation_id,
    aborted: aborted(reason),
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
    crate::durable::service_task::start(&opened.harness, [commits], move |task_close| async move {
      take_up(&host, &harness, main).await;
      loop {
        tokio::select! {
            run = event_rx.recv() => {
                let Some(run) = run else { break };
                run_ended(&host, &closing, &harness, run).await;
            }
            () = task_close.notified() => break,
        }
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
    let failed = Input::TurnSettled(TurnOutcome::Errored);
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
    if stranded(harness, conversation_id, &cx).await?.is_none() {
      return Ok(());
    }
    let conversation = host.conversation(conversation_id, &cx).await?;
    host
      .drive(&conversation, Input::TakeUp, Mode::Idle, None, &cx)
      .await?;
    Ok(())
  };
  let result: SessionResult<()> = handled.await;
  if let Err(error) = result {
    tracing::warn!(target: "eukhe.loop", "taking the loop up at open failed: {error}");
  }
}

#[cfg(test)]
mod tests {
  use eukhe_durable::types::ROOT_CONVERSATION_ID;

  use super::{cut_turn, EndedRun, LoopDoc};

  fn ended(request_ids: &[&str]) -> EndedRun {
    EndedRun {
      conversation_id: ROOT_CONVERSATION_ID,
      aborted: true,
      request_ids: request_ids.iter().map(|id| (*id).to_owned()).collect(),
    }
  }

  #[test]
  fn a_cut_turn_is_known_by_an_earlier_request_id() {
    let mut doc = LoopDoc {
      loop_id: Some("a1".to_owned()),
      resends: 1,
      ..LoopDoc::default()
    };
    doc.state.iteration = 2;
    assert!(cut_turn(&doc, &ended(&["loop:a1:2"])));
    assert!(cut_turn(&doc, &ended(&["user", "loop:a1:2"])));
    assert!(!cut_turn(&doc, &ended(&["loop:a1:2:1"])));
    assert!(!cut_turn(&doc, &ended(&["loop:a1:1"])));
    assert!(!cut_turn(&doc, &ended(&["loop:b2:2"])));
    assert!(!cut_turn(&doc, &ended(&[])));
    doc.resends = 0;
    assert!(!cut_turn(&doc, &ended(&["loop:a1:2"])));
  }
}
