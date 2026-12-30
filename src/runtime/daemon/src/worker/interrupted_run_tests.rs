use std::sync::Arc;

use eukhe_ai::providers::faux::FauxResponseStep;
use eukhe_core::session::{open_session, StoredWork};
use eukhe_durable::harness::types::InputSubmissionDraft;
use eukhe_durable::types::{EntryData, SubmissionStatus};

use super::*;
use crate::durable_test_support::{answer, ask, cx, entries, Fixture, SESSION_ID};
use crate::worker::durable_host::wire_messages::entry_wire_message;

const CAUSE: &str = "The session worker stopped responding for 60s";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupted_turn_continues_three_times_then_ends() {
  let fixture = Fixture::new();
  let session = fixture.open(SESSION_ID).await;
  let main = session.main();
  ask(&fixture, &main, "build it", "started").await;
  fixture
    .faux
    .append_responses(vec![answer("one"), answer("two"), answer("three")]);
  let mut outcomes = Vec::new();
  for reopen in 0..4 {
    let interrupted = Interrupted {
      cause: CAUSE.to_owned(),
      declared_at: format!("declared-{reopen}"),
    };
    outcomes.push(resume(&main, &interrupted, cx()).await.expect("resumed"));
    main.wait_for_idle(cx()).await.expect("idle");
  }
  ask(&fixture, &main, "next task", "on it").await;
  let interrupted = Interrupted {
    cause: CAUSE.to_owned(),
    declared_at: "declared-next".to_owned(),
  };
  fixture.faux.append_responses(vec![answer("again")]);
  outcomes.push(resume(&main, &interrupted, cx()).await.expect("resumed"));
  main.wait_for_idle(cx()).await.expect("idle");

  let transcript = entries(&main).await;
  let inputs: Vec<InputOrigin> = transcript
    .iter()
    .filter(|entry| entry.kind == USER_ENTRY.kind())
    .map(|entry| {
      UserData::decode(entry.data.as_ref())
        .expect("a user entry")
        .origin
    })
    .collect();
  let rows: Vec<serde_json::Value> = transcript
    .iter()
    .filter_map(entry_wire_message)
    .filter(|row| row["customType"] == eukhe_types::custom_type::WORKER_RESTART_NOTICE_CUSTOM_TYPE)
    .map(|row| row["content"].clone())
    .collect();
  assert_eq!(
    outcomes,
    [
      Reopened::Continue { n: 1 },
      Reopened::Continue { n: 2 },
      Reopened::Continue { n: 3 },
      Reopened::End { n: 3 },
      Reopened::Continue { n: 1 },
    ]
  );
  assert_eq!(
    inputs,
    [
      InputOrigin::User,
      InputOrigin::RestartResume,
      InputOrigin::RestartResume,
      InputOrigin::RestartResume,
      InputOrigin::User,
      InputOrigin::RestartResume,
    ]
  );
  assert_eq!(
    rows,
    [
      notice(CAUSE, Reopened::Continue { n: 1 }),
      notice(CAUSE, Reopened::Continue { n: 2 }),
      notice(CAUSE, Reopened::Continue { n: 3 }),
      notice(CAUSE, Reopened::End { n: 3 }),
      notice(CAUSE, Reopened::Continue { n: 1 }),
    ]
    .map(serde_json::Value::from)
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replayed_declaration_continues_once() {
  let fixture = Fixture::new();
  let session = fixture.open(SESSION_ID).await;
  let main = session.main();
  ask(&fixture, &main, "build it", "started").await;
  fixture.faux.append_responses(vec![answer("one")]);
  let interrupted = Interrupted {
    cause: CAUSE.to_owned(),
    declared_at: "declared".to_owned(),
  };
  resume(&main, &interrupted, cx()).await.expect("resumed");
  main.wait_for_idle(cx()).await.expect("idle");
  resume(&main, &interrupted, cx()).await.expect("replayed");
  main.wait_for_idle(cx()).await.expect("idle");

  let kinds: Vec<String> = entries(&main)
    .await
    .iter()
    .filter_map(entry_wire_message)
    .filter_map(|row| row["customType"].as_str().map(str::to_owned))
    .collect();
  assert_eq!(
    kinds,
    [
      eukhe_types::custom_type::WORKER_RESTART_NOTICE_CUSTOM_TYPE,
      "restart_resume"
    ]
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_keeps_follow_ups_after_the_continuation_and_at_the_cap() {
  for previous in [0, 3] {
    let fixture = Fixture::new();
    let session = fixture.open(SESSION_ID).await;
    let main = session.main();
    let started = Arc::new(tokio::sync::Notify::new());
    let reached = Arc::clone(&started);
    let stuck = FauxResponseStep::Factory(Arc::new(move |_, options, _, _| {
      reached.notify_one();
      let signal = options.and_then(|options| options.stream.request.signal.clone());
      Box::pin(async move { Err(signal.expect("request signal").cancelled().await) })
    }));
    let interruption = |n| Interrupted {
      cause: CAUSE.to_owned(),
      declared_at: format!("restart-{n}"),
    };
    if previous == 0 {
      fixture.faux.append_responses(vec![stuck]);
      main
        .submit(InputSubmissionDraft::new("start"), cx())
        .await
        .expect("start");
    } else {
      ask(&fixture, &main, "start", "started").await;
      fixture
        .faux
        .append_responses(vec![answer("one"), answer("two"), stuck]);
      for n in 0..previous {
        resume(&main, &interruption(n), cx())
          .await
          .expect("continued");
        if n + 1 < previous {
          main.wait_for_idle(cx()).await.expect("idle");
        }
      }
    }
    started.notified().await;
    let queued = main
      .submit(InputSubmissionDraft::new("later"), cx())
      .await
      .expect("queued")
      .id();
    let discarded = main
      .submit(InputSubmissionDraft::new("discard"), cx())
      .await
      .expect("queued");
    discarded.abort(cx()).await.expect("withdrawn");
    drop(discarded);
    session.close(cx()).await.expect("closed");
    drop(main);
    drop(session);

    let mut config = fixture.config(SESSION_ID);
    config.stored_work = StoredWork::Stop;
    let reopened = open_session(config, cx()).await.expect("reopened");
    let main = reopened.main();
    let pending = reopened
      .harness()
      .submission(queued, cx())
      .await
      .expect("read")
      .expect("pending");
    assert_eq!(
      pending.status(cx()).await.expect("status").state.status(),
      SubmissionStatus::Queued
    );
    let before = entries(&main).await.len();
    let expected = if previous == 0 {
      fixture
        .faux
        .append_responses(vec![answer("continued"), answer("later")]);
      vec![InputOrigin::RestartResume, InputOrigin::User]
    } else {
      fixture.faux.append_responses(vec![answer("later")]);
      vec![InputOrigin::User]
    };
    let declaration = interruption(previous);
    resume(&main, &declaration, cx()).await.expect("recovered");
    main.wait_for_idle(cx()).await.expect("idle");
    resume(&main, &declaration, cx()).await.expect("replayed");
    main.wait_for_idle(cx()).await.expect("idle");
    let transcript = entries(&main).await;
    let origins: Vec<_> = transcript[before..]
      .iter()
      .filter(|entry| entry.kind == USER_ENTRY.kind())
      .map(|entry| UserData::decode(entry.data.as_ref()).expect("user").origin)
      .collect();
    assert_eq!(origins, expected);
    assert_eq!(
      pending.status(cx()).await.expect("status").state.status(),
      SubmissionStatus::Done
    );
    reopened.close(cx()).await.expect("closed");
  }
}
