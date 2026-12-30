use super::*;
use serde_json::json;
use std::sync::Arc;

async fn created_worker() -> Arc<Worker> {
  let dir = std::env::temp_dir().join(format!("pa-worker-pause-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let config = crate::worker::WorkerConfig {
    socket_path: dir.join("worker.sock"),
    supervisor_socket_path: std::path::PathBuf::new(),
    token: "token".to_string(),
    worker_instance_id: String::new(),
    active_session_id: "pause-session".to_string(),
    agent_dir: dir.join("agent"),
    recovery_journal_path: dir.join("recovery.jsonl"),
    script: Some(json!({ "responses": ["ack"] })),
  };
  let worker = Arc::new(Worker::new(config, None));
  let created = worker
    .dispatch(
      "create",
      &json!({ "noSession": true, "cwd": "/tmp", "name": "pauses" }),
    )
    .await;
  assert!(created.success, "create failed: {created:?}");
  worker
}

/// Wire shape: acquire answers `{ pauseId }`, the same lease
/// deduplicates to the same id, a different lease mints a new one.
#[tokio::test]
async fn acquire_dedupes_on_the_lease_key() {
  let worker = created_worker().await;
  let first = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({
          "activeSessionId": "pause-session",
          "leaseKey": "[\"conn-1\",\"owner\",\"lease-1\"]",
          "clientId": "conn-1",
      }),
    )
    .await;
  assert!(first.success, "{first:?}");
  let pause_id = first.data.unwrap()["pauseId"].clone();
  assert!(pause_id.as_str().is_some_and(|id| !id.is_empty()));

  let again = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({
          "activeSessionId": "pause-session",
          "leaseKey": "[\"conn-1\",\"owner\",\"lease-1\"]",
          "clientId": "conn-1",
      }),
    )
    .await;
  assert_eq!(again.data.unwrap()["pauseId"], pause_id);

  let other = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({
          "activeSessionId": "pause-session",
          "leaseKey": "[\"conn-1\",\"owner\",\"lease-2\"]",
          "clientId": "conn-1",
      }),
    )
    .await;
  assert_ne!(other.data.unwrap()["pauseId"], pause_id);
}

/// Wire shape: release answers the plain TS success for an unknown
/// id, the ownership error for a foreign client, and lifts the gate
/// for the owner.
#[tokio::test]
async fn release_answers_the_ts_outcome_ladder() {
  let worker = created_worker().await;
  let acquire = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
    )
    .await;
  let pause_id = acquire.data.unwrap()["pauseId"]
    .as_str()
    .unwrap()
    .to_string();
  assert!(worker.input_pauses.paused());

  // Unknown id: the plain TS success.
  let unknown = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "pauseId": "ghost", "clientId": "conn-1" }),
    )
    .await;
  assert!(unknown.success);
  assert_eq!(unknown.data, None);

  // Foreign owner: the TS ownership error.
  let foreign = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "pauseId": pause_id, "clientId": "conn-2" }),
    )
    .await;
  assert!(!foreign.success);
  assert_eq!(
    foreign.error.as_deref(),
    Some(format!("Session input pause is owned by another client: {pause_id}").as_str())
  );

  // Owner release lifts the gate.
  let released = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "pauseId": pause_id, "clientId": "conn-1" }),
    )
    .await;
  assert!(released.success);
  assert!(!worker.input_pauses.paused());
}

/// The admission gate: held pauses keep queued input queued, a release
/// admits it again.
#[tokio::test]
async fn the_gate_holds_queued_input_until_released() {
  let worker = created_worker().await;
  worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
    )
    .await;
  assert!(worker.input_pauses.paused());
  worker
    .release_input_pauses_for_detach("conn-1")
    .await
    .expect("owner detach");
  assert!(!worker.input_pauses.paused());
  // A foreign client's detach release does not lift the gate.
  worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
    )
    .await;
  worker
    .release_input_pauses_for_detach("conn-2")
    .await
    .expect("foreign detach");
  assert!(worker.input_pauses.paused());
}

async fn acquire(worker: &Worker, client: &str) -> Value {
  let pause = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "leaseKey": "pause", "clientId": client }),
    )
    .await;
  assert!(pause.success, "{pause:?}");
  pause.data.expect("pause id")["pauseId"].clone()
}

async fn release(worker: &Worker, client: &str, pause: &Value) {
  let released = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "pauseId": pause, "clientId": client }),
    )
    .await;
  assert!(released.success, "{released:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn final_release_during_prompt_preparation_admits_the_prepared_input_once() {
  use eukhe_core::session::submission::hosted::Placement;
  use eukhe_core::session::submission::{HostedPrompt, PromptReply};
  use eukhe_durable::harness::types::InputSubmissionDraft;

  let worker = created_worker().await;
  let pause = acquire(&worker, "owner").await;
  let hosted = worker.ready_session().expect("ready");
  let session = hosted.session().expect("session");
  let inputs = WorkerInputs::new(&hosted, &worker.core, &worker.events).expect("input store");
  let (prepared, ready) = tokio::sync::oneshot::channel();
  let (resume, suspended) = std::sync::mpsc::channel();
  let prompt = HostedPrompt {
    input: InputSubmissionDraft::new("/b calls=9 once"),
    preceding: None,
    reply: PromptReply::Wait,
    title: Box::new(move |text| {
      assert_eq!(text, "once");
      prepared.send(()).expect("signal preparation");
      suspended
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("release must not wait on title preparation");
    }),
  };
  let submitted = session.submit_hosted(
    prompt,
    inputs,
    |placement| {
      assert!(matches!(placement, Placement::Admitted(_)));
      None::<()>
    },
    std::future::ready(()),
    hosted.events_delivered(),
  );
  ready.await.expect("prompt prepared");
  release(&worker, "owner", &pause).await;
  resume.send(()).expect("finish preparation");
  submitted.await.expect("admission").expect("answer");
  release(&worker, "owner", &pause).await;
  let rows = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 1, "{rows:?}");
  assert!(rows[0].to_string().contains("once"));
  assert!(!rows[0].to_string().contains("/b calls"));
  assert_eq!(crate::worker::lock_core(&worker.core).held, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn detach_and_release_serialize_with_a_new_lease_and_abort_send() {
  let worker = created_worker().await;
  let first = acquire(&worker, "one").await;
  acquire(&worker, "two").await;
  let parked = worker
    .dispatch("follow_up", &json!({"message":"once"}))
    .await;
  assert!(parked.success, "{parked:?}");
  let hosted = worker.ready_session().expect("ready");
  let inputs = WorkerInputs::new(&hosted, &worker.core, &worker.events).expect("input store");
  let turn = InputTurn::enter(&inputs).await;
  let release_first = release(&worker, "one", &first);
  let acquire_third = acquire(&worker, "three");
  let detach = worker.release_input_pauses_for_detach("two");
  tokio::pin!(release_first, acquire_third, detach);
  assert!(futures::poll!(&mut release_first).is_pending());
  assert!(futures::poll!(&mut acquire_third).is_pending());
  assert!(futures::poll!(&mut detach).is_pending());
  drop(turn);
  let ((), third, detached) = tokio::join!(release_first, acquire_third, detach);
  detached.expect("detach");
  let send = worker.dispatch("abort_and_send_queued", &json!({})).await;
  assert!(send.success, "{send:?}");
  assert_eq!(
    crate::durable_test_support::worker_rows(&worker, "pi.user").await,
    [] as [serde_json::Value; 0]
  );
  assert_eq!(crate::worker::lock_core(&worker.core).held.len(), 1);
  release(&worker, "three", &third).await;
  assert!(worker.dispatch("wait_for_idle", &json!({})).await.success);
  let rows = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 1, "{rows:?}");
  assert!(rows[0].to_string().contains("once"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retry_after_partial_drain_never_delivers_a_request_twice() {
  use eukhe_durable::harness::types::{InputEntry, InputSubmissionDraft};

  let (_dir, worker) =
    crate::durable_test_support::created_worker("retry-drain", json!(["first", "last"])).await;
  let pause = acquire(&worker, "owner").await;
  let hosted = worker.ready_session().expect("ready");
  let inputs = WorkerInputs::new(&hosted, &worker.core, &worker.events).expect("input store");
  let turn = InputTurn::enter(&inputs).await;
  for request in ["first", "invalid", "last"] {
    let input = InputSubmissionDraft {
      request_id: Some(request.to_owned()),
      entry: (request == "invalid").then(|| InputEntry {
        kind: "pi.invalid".to_owned(),
        data: None,
      }),
      ..InputSubmissionDraft::new(request)
    };
    assert!(turn.submit(input).await.expect("park").is_none());
  }
  drop(turn);
  let failed = worker
    .dispatch(
      "release_session_input_pause",
      &json!({"pauseId":pause,"clientId":"owner"}),
    )
    .await;
  assert!(!failed.success, "{failed:?}");
  assert!(worker.input_pauses.paused());
  assert!(worker.dispatch("wait_for_idle", &json!({})).await.success);
  assert_eq!(
    crate::durable_test_support::worker_rows(&worker, "pi.user")
      .await
      .len(),
    1
  );
  assert!(InputTurn::enter(&inputs)
    .await
    .cancel("invalid")
    .await
    .expect("remove rejected input"));
  release(&worker, "owner", &pause).await;
  assert!(worker.dispatch("wait_for_idle", &json!({})).await.success);
  let rows = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 2, "{rows:?}");
  assert!(rows[0].to_string().contains("first"));
  assert!(rows[1].to_string().contains("last"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_detach_releases_the_lease_and_keeps_unsubmitted_input_for_resume() {
  use eukhe_durable::harness::types::{InputEntry, InputSubmissionDraft};

  let worker = created_worker().await;
  acquire(&worker, "leaving").await;
  let hosted = worker.ready_session().expect("ready");
  let inputs = WorkerInputs::new(&hosted, &worker.core, &worker.events).expect("input store");
  let turn = InputTurn::enter(&inputs).await;
  let invalid = InputSubmissionDraft {
    request_id: Some("invalid".to_owned()),
    entry: Some(InputEntry {
      kind: "pi.invalid".to_owned(),
      data: None,
    }),
    ..InputSubmissionDraft::new("remove")
  };
  assert!(turn.submit(invalid).await.expect("park").is_none());
  assert!(turn
    .submit(InputSubmissionDraft::new("keep"))
    .await
    .expect("park")
    .is_none());
  drop(turn);
  assert!(worker
    .release_input_pauses_for_detach("leaving")
    .await
    .is_err());
  assert!(!worker.input_pauses.paused());
  assert!(InputTurn::enter(&inputs)
    .await
    .cancel("invalid")
    .await
    .expect("remove rejected input"));
  let response = worker.dispatch("resume_queue", &json!({})).await;
  assert!(response.success, "{response:?}");
  assert!(worker.dispatch("wait_for_idle", &json!({})).await.success);
  let rows = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 1);
  assert!(rows[0].to_string().contains("keep"));
}

#[tokio::test]
async fn releasing_an_empty_lease_does_not_wait_for_a_run_permit() {
  let worker = created_worker().await;
  let id = acquire(&worker, "owner").await;
  assert!(worker.dispatch("worker_quiesce", &json!({})).await.success);
  let released = release(&worker, "owner", &id);
  tokio::pin!(released);
  assert!(futures::poll!(&mut released).is_ready());
  assert!(worker.dispatch("worker_release", &json!({})).await.success);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_queued_behind_a_suspending_abort_cannot_send_or_lose_the_prompt() {
  use eukhe_core::session::submission::withdrawn::AbortQueue;

  let worker = created_worker().await;
  let id = acquire(&worker, "owner").await;
  let parked = worker
    .dispatch("prompt", &json!({"message":"wait for resume"}))
    .await;
  assert!(parked.success, "{parked:?}");
  let hosted = worker.ready_session().expect("ready");
  let inputs = WorkerInputs::new(&hosted, &worker.core, &worker.events).expect("input store");
  let turn = InputTurn::enter(&inputs).await;
  let inbox = inputs.inbox().await.expect("snapshot");
  let released = release(&worker, "owner", &id);
  tokio::pin!(released);
  assert!(futures::poll!(&mut released).is_pending());
  let (aborted, ()) = tokio::join!(turn.abort(AbortQueue::Suspend, inbox), released);
  assert!(aborted.expect("suspend").is_none());
  assert_eq!(
    crate::durable_test_support::worker_rows(&worker, "pi.user").await,
    [] as [serde_json::Value; 0]
  );
  let resumed = worker.dispatch("resume_queue", &json!({})).await;
  assert!(resumed.success, "{resumed:?}");
  assert!(worker.dispatch("wait_for_idle", &json!({})).await.success);
  let rows = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 1);
  assert!(rows[0].to_string().contains("wait for resume"));
}
