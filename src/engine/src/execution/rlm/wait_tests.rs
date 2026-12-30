use eukhe_ai::providers::faux::FauxResponseStep;
use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_durable::harness::{InboxItem, Truncation, INBOX_DOC};
use eukhe_types::input_origin::{ChildExit, InputOrigin, Report};
use eukhe_types::job::{CellStatus, JobId};

use super::super::query::QueryLedger;
use super::*;
use crate::execution::kernel::cancellation::AbortSignal;
use crate::orchestration::jobs::{JobEvent, JobKind, JobResult, JobSpec};

async fn gated_target_wait(cancel: bool) {
  let fixture = super::super::tests::Fixture::new();
  let session = fixture.open_configured(|_| {}).await;
  let runtime = Arc::new(RlmRuntime {
    deps: Arc::clone(session.deps()),
    kernels: Arc::new(super::super::KernelPool::new(session.deps())),
    queries: QueryLedger::default(),
    waits: Waits::default(),
  });
  let conversation = runtime.deps.harness.root().expect("root").id();
  let (resolving_tx, resolving_rx) = tokio::sync::oneshot::channel();
  let (release_tx, release_rx) = tokio::sync::oneshot::channel();
  let registered = Registered::new(&runtime.waits, Some("early".to_owned()));
  let waiting = {
    let runtime = Arc::clone(&runtime);
    tokio::spawn(async move {
      let target = async move {
        resolving_tx.send(()).expect("target observer");
        release_rx.await.expect("release target");
        conversation
      };
      let Some(conversation) = registered.resolve(target).await else {
        return Ok(Ended::Cancelled);
      };
      wait_registered(
        &runtime,
        conversation,
        Ask {
          named: Some(Vec::new()),
          local: vec![Target::Running],
          timeout_secs: Some(60),
        },
        registered,
        std::future::pending(),
      )
      .await
    })
  };
  let bound = Duration::from_secs(1);
  tokio::time::timeout(bound, resolving_rx)
    .await
    .expect("target began")
    .expect("target");
  runtime.waits.event("early", (!cancel).then_some(0), cancel);
  if !cancel {
    release_tx.send(()).expect("release target");
  }
  // Cancellation must not need target resolution to finish.
  let ended = tokio::time::timeout(bound, waiting)
    .await
    .expect("one early event settles the wait promptly")
    .expect("wait task")
    .expect("wait");
  assert!(matches!(
    (&ended, cancel),
    (Ended::Local(0), false) | (Ended::Cancelled, true)
  ));
  assert!(
    runtime.waits.open().is_empty(),
    "settlement withdrew registration"
  );
  session
    .close(&super::super::background())
    .await
    .expect("close");
}

#[tokio::test]
async fn completion_during_target_resolution_is_retained_without_a_second_event() {
  gated_target_wait(false).await;
}

#[tokio::test]
async fn cancellation_interrupts_gated_target_resolution_and_withdraws_registration() {
  gated_target_wait(true).await;
}

#[tokio::test]
async fn registrations_are_withdrawn_on_unpolled_drop_and_resolution_failure() {
  let waits = Waits::default();
  let registered = Registered::new(&waits, Some("unpolled".to_owned()));
  let unpolled = async move { registered.resolve(std::future::pending::<()>()).await };
  drop(unpolled);
  assert!(waits.open().is_empty());

  let registered = Registered::new(&waits, Some("failed".to_owned()));
  let failed = async move {
    registered
      .resolve(async { Err::<(), _>("target failed") })
      .await
  };
  assert_eq!(failed.await, Some(Err("target failed")));
  assert!(waits.open().is_empty());
}

#[tokio::test]
async fn the_real_host_handler_owns_events_before_its_first_poll_and_cleans_up_every_exit() {
  let fixture = super::super::tests::Fixture::new();
  let session = fixture.open_configured(|_| {}).await;
  let runtime = Arc::new(RlmRuntime {
    deps: Arc::clone(session.deps()),
    kernels: Arc::new(super::super::KernelPool::new(session.deps())),
    queries: QueryLedger::default(),
    waits: Waits::default(),
  });
  super::super::jobs::register(&runtime);
  let handler = runtime
    .deps
    .host_requests
    .get("jobs.wait")
    .expect("wait handler");
  let call = || crate::session::HostCall {
    data: json!({ "wait_id": "early", "targets": [], "local": ["running"], "timeout_s": 60 }),
    cell_source_code: None,
    call: None,
    signal: None,
  };

  let unpolled = handler(call());
  drop(unpolled);
  assert!(
    runtime.waits.open().is_empty(),
    "never-polled host future owns its guard"
  );

  let waiting = handler(call());
  runtime.waits.event("early", Some(0), false);
  let reply = tokio::time::timeout(Duration::from_secs(1), waiting)
    .await
    .expect("one event before the first poll settles the wait")
    .expect("wait result");
  assert_eq!(reply, json!({ "end": "local", "index": 0 }));
  assert!(runtime.waits.open().is_empty());

  let mut interrupted = call();
  interrupted.signal = Some(AbortSignal::aborted());
  let reply = handler(interrupted).await.expect("cancelled host wait");
  assert_eq!(reply, json!({ "end": "cancelled" }));
  assert!(runtime.waits.open().is_empty());

  session
    .close(&super::super::background())
    .await
    .expect("close");
  let failed = handler(call())
    .await
    .expect_err("closed session cannot resolve the target");
  assert_eq!(failed.to_string(), "the session is closed");
  assert!(
    runtime.waits.open().is_empty(),
    "target error withdrew registration"
  );
}

fn ask(named: Option<&[&str]>, timeout_secs: Option<u64>) -> Ask {
  Ask {
    named: named.map(|ids| ids.iter().map(|id| (*id).to_owned()).collect()),
    local: Vec::new(),
    timeout_secs,
  }
}

async fn busy_session() -> (
  crate::session::EukheSession,
  super::super::tests::Fixture,
  RlmRuntime,
  Job,
) {
  let fixture = super::super::tests::Fixture::new();
  let hold = FauxResponseStep::Factory(Arc::new(|_, _, _, _| Box::pin(std::future::pending())));
  fixture.faux.set_responses(vec![hold]);
  let session = fixture.open_configured(|_| {}).await;
  super::super::tests::submit(&session, "go").await;
  let runtime = RlmRuntime {
    deps: Arc::clone(session.deps()),
    kernels: Arc::new(super::super::KernelPool::new(session.deps())),
    queries: QueryLedger::default(),
    waits: Waits::default(),
  };
  let jobs = &runtime.deps.jobs;
  let start = jobs
    .record_start(
      JobId::new("cell-1").expect("job id"),
      JobKind::Cell,
      "make".to_owned(),
    )
    .await
    .expect("record job");
  let holder = jobs.start(
    start,
    JobSpec {
      truncation: Truncation::On(eukhe_durable::harness::OutputLimits::default()),
      written: 0,
      kill: Box::new(|job| job.record(JobEvent::Killed)),
    },
  );
  (session, fixture, runtime, holder)
}

fn deferred(origin: InputOrigin) -> InputSubmissionDraft {
  InputSubmissionDraft {
    when_busy: Some(WhenBusy::FollowUp),
    origin,
    ..InputSubmissionDraft::new("queued")
  }
}

fn child_notice() -> InputSubmissionDraft {
  deferred(InputOrigin::Report {
    report: Report::ChildExited {
      child: "worker".to_owned(),
      exit: ChildExit::NoReply,
    },
  })
}

#[tokio::test]
async fn deferred_reports_cannot_starve_a_named_wait_of_steering_cancellation_or_completion() {
  let (session, _fixture, runtime, holder) = busy_session().await;
  let cx = &super::super::background();
  let root = session.root();
  for _ in 0..3 {
    root.submit(child_notice(), cx).await.expect("child report");
  }
  root
    .submit(deferred(InputOrigin::Director), cx)
    .await
    .expect("internal prompt");
  let named = |seconds| {
    wait(
      &runtime,
      root.id(),
      ask(Some(&["cell-1"]), Some(seconds)),
      None,
      std::future::pending(),
    )
  };
  for _ in 0..2 {
    assert!(matches!(named(0).await, Ok(Ended::TimedOut)));
  }
  let cancelled = wait(
    &runtime,
    root.id(),
    served("await jobs.wait('cell-1')").expect("served by host"),
    None,
    std::future::ready(()),
  );
  assert!(matches!(cancelled.await, Ok(Ended::Cancelled)));

  let steering = named(60);
  tokio::pin!(steering);
  assert!(futures::poll!(&mut steering).is_pending());
  let steer = root
    .submit(
      InputSubmissionDraft {
        when_busy: Some(WhenBusy::Steer),
        ..InputSubmissionDraft::new("use the other target")
      },
      cx,
    )
    .await
    .expect("steer");
  let result = tokio::time::timeout(Duration::from_secs(2), steering)
    .await
    .expect("steering interrupts the named wait");
  assert!(matches!(result, Ok(Ended::Message(WaitMessage::Incoming))));
  assert!(matches!(named(0).await, Ok(Ended::TimedOut)));
  steer.abort(cx).await.expect("withdraw steer");

  let waiting = named(60);
  tokio::pin!(waiting);
  assert!(futures::poll!(&mut waiting).is_pending());
  holder.settle(
    JobResult {
      status: CellStatus::Ok,
      output: "build passed".to_owned(),
    },
    None,
  );
  holder.record(JobEvent::Exited(0));
  let result = tokio::time::timeout(Duration::from_secs(2), waiting)
    .await
    .expect("job completion wakes the waiter")
    .expect("named result");
  assert!(served_text(&result, &holder).ends_with("build passed"));
  session.close(cx).await.expect("close");
}

#[tokio::test]
async fn any_wait_exposes_a_child_report_but_never_promotes_a_user_or_internal_follow_up() {
  let (session, _fixture, runtime, holder) = busy_session().await;
  let cx = &super::super::background();
  let root = session.root();
  let any = || {
    wait(
      &runtime,
      root.id(),
      ask(None, Some(0)),
      None,
      std::future::pending(),
    )
  };
  root
    .submit(deferred(InputOrigin::Director), cx)
    .await
    .expect("internal prompt");
  assert!(matches!(any().await, Ok(Ended::TimedOut)));
  root
    .submit(InputSubmissionDraft::new("later"), cx)
    .await
    .expect("user follow-up");
  assert!(matches!(
    any().await,
    Ok(Ended::Message(WaitMessage::FollowUp))
  ));
  assert!(matches!(any().await, Ok(Ended::TimedOut)));
  let report = root.submit(child_notice(), cx).await.expect("child report");
  let aborted = wait(
    &runtime,
    root.id(),
    ask(None, Some(60)),
    None,
    std::future::ready(()),
  );
  assert!(matches!(aborted.await, Ok(Ended::Cancelled)));
  assert!(matches!(
    any().await,
    Ok(Ended::Message(WaitMessage::Incoming))
  ));
  assert!(matches!(any().await, Ok(Ended::TimedOut)));
  let inbox =
    crate::orchestration::autonomous::read_doc(session.harness(), &INBOX_DOC, root.id(), cx)
      .await
      .expect("read inbox")
      .expect("queued inputs");
  assert!(matches!(
    inbox.items.as_slice(),
    [
      InboxItem::FollowUp { .. },
      InboxItem::FollowUp { .. },
      InboxItem::Steer { id, .. }
    ]
      if *id == report.id()
  ));
  report.abort(cx).await.expect("withdraw child report");
  assert!(matches!(any().await, Ok(Ended::TimedOut)));
  let steer = root
    .submit(
      InputSubmissionDraft {
        when_busy: Some(WhenBusy::Steer),
        ..InputSubmissionDraft::new("stop the build")
      },
      cx,
    )
    .await
    .expect("steer");
  assert!(matches!(
    any().await,
    Ok(Ended::Message(WaitMessage::Incoming))
  ));
  steer.abort(cx).await.expect("withdraw steer");
  holder.settle(
    JobResult {
      status: CellStatus::Ok,
      output: "build passed".to_owned(),
    },
    None,
  );
  holder.record(JobEvent::Exited(0));
  assert!(matches!(
    any().await,
    Ok(Ended::Job(job)) if job.id() == holder.id()
  ));
  session.close(cx).await.expect("close");
}

/// Only a lone wait with literal arguments runs without the kernel.
#[test]
fn a_lone_literal_wait_is_served() {
  assert_eq!(
    [
      served("await jobs.wait()"),
      served("# wait\nawait rlm.jobs.wait('cell-1')\n"),
      served("print(await jobs.wait([\"cell-1\", 'shell-2'], timeout_s=90.5))"),
      served("await jobs.wait(targets=('cell-1',))"),
      served("await jobs.wait(None, timeout_s=0)"),
      served("job = await jobs.wait()"),
      served("await jobs.wait(h)"),
      served("await jobs.wait()\nprint(1)"),
      served("await jobs.wait('a\\'b')"),
      served("await jobs.wait(timeout_s=-1)"),
    ],
    [
      Some(ask(None, None)),
      Some(ask(Some(&["cell-1"]), None)),
      Some(ask(Some(&["cell-1", "shell-2"]), Some(91))),
      Some(ask(Some(&["cell-1"]), None)),
      Some(ask(None, Some(0))),
      None,
      None,
      None,
      None,
      None,
    ]
  );
}
