use super::*;
use crate::durable_test_support::{created_worker, wait_busy, worker_inbox, worker_rows};
use serde_json::json;

const SESSION: &str = "notice-session";
const NOTICE: &str =
  "[bash-done pid:4321 exit:0]\n\nResume your work using the result below.\n\nCommand: \"sleep 1\"";

fn completion() -> JobSettled {
  JobSettled::Bash {
    pid: 4321,
    command: "sleep 1".to_owned(),
    exit_code: 0,
    stopped_by: None,
  }
}

fn consumed() -> BashConsumedNotice<'static> {
  BashConsumedNotice {
    pid: 4321,
    command: "sleep 1",
  }
}

fn notices_for(worker: &Worker) -> JobNotices {
  JobNotices::new(worker, &worker.session.get().expect("installed").binding)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retired_jobs_callback_cannot_steer_the_replacement_session() -> anyhow::Result<()> {
  let (_dir, worker) = created_worker(SESSION, json!(["woken"])).await;
  let previous = worker.session.get().expect("first session");
  let retired = notices_for(&worker);
  let changed = worker.dispatch("new_session", &json!({})).await;
  assert!(changed.success, "{changed:?}");
  retired.deliver(completion()).await?;
  let idle = worker.dispatch("wait_for_idle", &json!({})).await;
  assert!(idle.success, "{idle:?}");
  for kind in ["eukhe.custom", "pi.assistant"] {
    assert_eq!(
      worker_rows(&worker, kind).await,
      Vec::<serde_json::Value>::new()
    );
  }
  let active = notices_for(&worker);
  active.deliver(completion()).await?;
  let idle = worker.dispatch("wait_for_idle", &json!({})).await;
  assert!(idle.success, "{idle:?}");
  assert_eq!(
    worker_rows(&worker, "eukhe.custom").await[0]["details"]["pid"],
    4321
  );
  assert_eq!(worker_rows(&worker, "pi.assistant").await.len(), 1);
  drop(previous);
  Ok(())
}

/// A busy session queues the notice (a steer placed as its card); the
/// kernel's read withdraws exactly one queued notice, and a read for
/// another command withdraws nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_notice_is_withdrawn_by_its_read() {
  let (_dir, worker) =
    created_worker(SESSION, json!([{ "text": "held", "delayMs": 600_000 }])).await;
  let prompt = worker
    .dispatch(
      "prompt",
      &json!({ "activeSessionId": SESSION, "message": "work" }),
    )
    .await;
  assert!(prompt.success, "{prompt:?}");
  wait_busy(&worker, true).await;
  let notices = notices_for(&worker);
  notices.deliver(completion()).await.expect("first notice");
  notices.deliver(completion()).await.expect("second notice");
  let queued = |count: usize| vec![("steer".to_owned(), NOTICE.to_owned()); count];
  assert_eq!(worker_inbox(&worker).await, queued(2));

  notices
    .withdraw(BashConsumedNotice {
      pid: 4321,
      command: "other",
    })
    .await
    .expect("foreign read");
  assert_eq!(worker_inbox(&worker).await, queued(2));
  notices.withdraw(consumed()).await.expect("read");
  assert_eq!(
    worker_inbox(&worker).await,
    queued(1),
    "one read, one notice"
  );
  let aborted = worker
    .dispatch("abort", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(aborted.success, "{aborted:?}");
}

/// An idle session wakes into the turn whose input is placed as the
/// `async_bash_completion` row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_session_wakes_on_the_notice() {
  let (_dir, worker) = created_worker(SESSION, json!(["woken"])).await;
  let notices = notices_for(&worker);
  notices.deliver(completion()).await.expect("notice");
  let waited = worker
    .dispatch("wait_for_idle", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(waited.success, "{waited:?}");
  let rows = worker_rows(&worker, "eukhe.custom").await;
  assert_eq!(rows.len(), 1);
  assert_eq!(rows[0]["customType"], json!("async_bash_completion"));
  assert_eq!(
    rows[0]["details"],
    json!({ "pid": 4321, "command": "sleep 1", "exitCode": 0 })
  );
  let users = worker_rows(&worker, "pi.user").await;
  assert_eq!(users.len(), 0, "the notice row is the input's entry");
  let answers = worker_rows(&worker, "pi.assistant").await;
  assert_eq!(answers.len(), 1);
}

/// The drill's dev server, stopped by the agent's own `kill()` after
/// its final answer: an idle session stays idle, with no row; no turn
/// repeats the answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_stopped_command_does_not_wake_an_idle_session() {
  let (_dir, worker) = created_worker(SESSION, json!(["repeated report"])).await;
  let notices = notices_for(&worker);
  notices
    .deliver(JobSettled::Bash {
      pid: 4321,
      command: "npm run dev".to_owned(),
      exit_code: -15,
      stopped_by: Some(BashStopper::Agent),
    })
    .await
    .expect("notice");
  let waited = worker
    .dispatch("wait_for_idle", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(waited.success, "{waited:?}");
  assert_eq!(
    (
      worker_rows(&worker, "eukhe.custom").await,
      worker_rows(&worker, "pi.assistant").await,
      worker_inbox(&worker).await,
    ),
    (Vec::new(), Vec::new(), Vec::new())
  );
}

/// A busy session gets nothing queued for the agent's own stop: no
/// steer into its turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_stopped_command_never_steers_a_busy_turn() {
  let (_dir, worker) =
    created_worker(SESSION, json!([{ "text": "held", "delayMs": 600_000 }])).await;
  let prompt = worker
    .dispatch(
      "prompt",
      &json!({ "activeSessionId": SESSION, "message": "work" }),
    )
    .await;
  assert!(prompt.success, "{prompt:?}");
  wait_busy(&worker, true).await;
  let notices = notices_for(&worker);
  notices
    .deliver(JobSettled::Bash {
      pid: 4321,
      command: "npm run dev".to_owned(),
      exit_code: -15,
      stopped_by: Some(BashStopper::Agent),
    })
    .await
    .expect("notice");
  assert_eq!(worker_inbox(&worker).await, Vec::new());
  let aborted = worker
    .dispatch("abort", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(aborted.success, "{aborted:?}");
}

/// A command the user stopped from the bash view, or an interrupt
/// stopped, is news to the agent: each notice queues as a steer into
/// the busy turn (a natural end wakes too: the tests above).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_externally_stopped_command_steers_a_busy_turn() {
  let (_dir, worker) =
    created_worker(SESSION, json!([{ "text": "held", "delayMs": 600_000 }])).await;
  let prompt = worker
    .dispatch(
      "prompt",
      &json!({ "activeSessionId": SESSION, "message": "work" }),
    )
    .await;
  assert!(prompt.success, "{prompt:?}");
  wait_busy(&worker, true).await;
  let notices = notices_for(&worker);
  for stopper in [BashStopper::User, BashStopper::Interrupt] {
    notices
      .deliver(JobSettled::Bash {
        pid: 4321,
        command: "npm run dev".to_owned(),
        exit_code: -15,
        stopped_by: Some(stopper),
      })
      .await
      .expect("notice");
  }
  let steer = |by: &str| {
    (
                "steer".to_owned(),
                format!(
                    "[bash-done pid:4321 exit:-15 stopped-by:{by}]\n\nResume your work using the result below.\n\nCommand: \"npm run dev\""
                ),
            )
  };
  assert_eq!(
    worker_inbox(&worker).await,
    vec![steer("user"), steer("interrupt")]
  );
  let aborted = worker
    .dispatch("abort", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(aborted.success, "{aborted:?}");
}

#[test]
fn completion_validation_matches_the_ts_contract() {
  assert!(validate_completion(&serde_json::json!({
      "pid": 4321,
      "command": "sleep 1",
      "exitCode": 0,
  }))
  .is_ok());
  assert_eq!(
    validate_completion(&serde_json::json!({
        "pid": 4321,
        "command": "sleep 30",
        "exitCode": -15,
        "stoppedBy": "agent",
    }))
    .expect("a stopped completion"),
    JobSettled::Bash {
      pid: 4321,
      command: "sleep 30".to_owned(),
      exit_code: -15,
      stopped_by: Some(BashStopper::Agent),
    }
  );
  assert!(validate_completion(&serde_json::json!({
      "pid": 4321,
      "command": "sleep 30",
      "exitCode": -15,
      "stoppedBy": "someone",
  }))
  .is_err());
  assert!(validate_completion(&serde_json::json!({
      "pid": 0,
      "command": "sleep 1",
      "exitCode": 0,
  }))
  .is_err());
  assert!(validate_completion(&serde_json::json!({
      "pid": 4321,
      "command": "",
      "exitCode": 0,
  }))
  .is_err());
  assert!(validate_completion(&serde_json::json!({
      "pid": 4321,
      "command": "sleep 1",
      "exitCode": "0",
  }))
  .is_err());
}
