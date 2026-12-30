use super::*;
use crate::durable_test_support::{created_worker, worker_rows};
use eukhe_core::orchestration::jobs::JobEnd;
use serde_json::json;
use std::time::{Duration, Instant};

const SESSION: &str = "bash-session";

async fn bash_rows(worker: &Worker) -> Vec<Value> {
  worker_rows(worker, "eukhe.bash").await
}

async fn bash_running(worker: &Worker) -> bool {
  let state = worker
    .dispatch(
      "get_connection_state",
      &json!({ "activeSessionId": SESSION }),
    )
    .await;
  state.data.expect("state data")["isBashRunning"] == json!(true)
}

/// Poll the connection state until the bash flag reads `running`.
async fn wait_bash_running(worker: &Worker, running: bool) {
  let deadline = Instant::now() + Duration::from_secs(10);
  while bash_running(worker).await != running {
    assert!(
      Instant::now() < deadline,
      "isBashRunning never became {running}"
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
}

/// `execute_bash_and_wait` answers the TS `BashResult` wire shape and
/// records the durable `eukhe.bash` row (rendered `bashExecution`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn execute_bash_and_wait_matches_the_ts_result_shape() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let response = worker
    .dispatch(
      "execute_bash_and_wait",
      &json!({ "activeSessionId": SESSION, "command": "echo hello" }),
    )
    .await;
  assert!(response.success, "failed: {response:?}");
  let data = response.data.expect("data");
  assert_eq!(
    data,
    json!({ "output": "hello\n", "exitCode": 0, "cancelled": false })
  );

  let rows = bash_rows(&worker).await;
  assert_eq!(rows.len(), 1);
  assert_eq!(rows[0]["role"], json!("bashExecution"));
  assert_eq!(rows[0]["command"], json!("echo hello"));
  assert_eq!(rows[0]["output"], json!("hello\n"));
  assert_eq!(rows[0]["exitCode"], json!(0));
  assert!(rows[0].get("excludeFromContext").is_none());

  // Failures carry the exit status and the merged stderr.
  let response = worker
    .dispatch(
      "execute_bash_and_wait",
      &json!({ "activeSessionId": SESSION, "command": "echo boom >&2; exit 3" }),
    )
    .await;
  assert!(response.success);
  let data = response.data.expect("data");
  assert_eq!(data["exitCode"], json!(3));
  assert_eq!(data["output"], json!("boom\n"));

  let response = worker
    .dispatch(
      "execute_bash_and_wait",
      &json!({ "activeSessionId": SESSION }),
    )
    .await;
  assert!(!response.success);
  assert_eq!(
    response.error.as_deref(),
    Some("execute_bash_and_wait requires a command")
  );
}

/// A long run is bounded once, by the shared owner: the end of the
/// output survives, the typed `omitted` names the middle, and the
/// artifact holds every line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_run_keeps_its_end_and_names_the_artifact() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let response = worker
    .dispatch(
      "execute_bash_and_wait",
      &json!({ "activeSessionId": SESSION, "command": "seq 1 5000" }),
    )
    .await;
  assert!(response.success, "failed: {response:?}");
  let data = response.data.expect("data");
  let lines =
    |range: std::ops::RangeInclusive<u32>| range.map(|n| n.to_string() + "\n").collect::<String>();
  let (all, head, tail) = (lines(1..=5000), lines(1..=1000), lines(4001..=5000));
  assert_eq!(data["output"], json!(format!("{head}{tail}")));
  assert_eq!(
    data["omitted"],
    json!({
        "bytes": all.len() - head.len() - tail.len(),
        "lines": 3000,
        "at": { "afterLine": 1000 },
    })
  );
  let artifact = Path::new(data["artifact"].as_str().expect("artifact path"));
  let hosted = worker.session.get().expect("hosted session");
  let storage_dir = hosted.storage_dir().expect("storage dir");
  assert!(
    artifact.starts_with(storage_dir.join("tool-output")),
    "{artifact:?} is in the session"
  );
  assert_eq!(std::fs::read_to_string(artifact).expect("artifact"), all);
}

/// A run's row is a write submission keyed by its `runId`: a retried
/// run with the same id never records a second row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_run_id_records_one_row() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  for _ in 0..2 {
    let response = worker
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION, "command": "echo once", "runId": "run-1" }),
      )
      .await;
    assert!(response.success, "failed: {response:?}");
  }
  assert_eq!(bash_rows(&worker).await.len(), 1);
}

/// The awaited-run bracket releases its count on drop even when the
/// run's future never completes (a task teardown mid-await must not
/// leave `isBashRunning` stuck on).
#[test]
fn an_abandoned_awaited_run_releases_the_flag() {
  let user_bash = UserBash::new();
  assert!(!user_bash.is_running());
  {
    let _awaited = user_bash.begin_awaited();
    assert!(user_bash.is_running());
  }
  assert!(
    !user_bash.is_running(),
    "the dropped bracket left the awaited count stuck on"
  );
}

/// The awaited run counts toward the session's `isBashRunning` (TS's
/// `executeBash` registers an abort controller for the run's
/// duration): the flag reads true while it runs and false once it
/// settles — without claiming the exclusive user slot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_awaited_bash_run_reports_running_to_the_connection_state() {
  let (dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let gate = dir.path().join("gate");
  let command = format!("while [ ! -f {} ]; do sleep 0.01; done", gate.display());
  let runner = Arc::clone(&worker);
  let run = tokio::spawn(async move {
    runner
      .dispatch(
        "execute_bash_and_wait",
        &json!({ "activeSessionId": SESSION, "command": command }),
      )
      .await
  });
  wait_bash_running(&worker, true).await;
  std::fs::write(&gate, "").expect("open the gate");
  let response = run.await.expect("the awaited run task panicked");
  assert!(response.success, "failed: {response:?}");
  assert!(
    !bash_running(&worker).await,
    "the settled run left the flag on"
  );
}

/// Past the session's blocking budget an awaited run answers detached
/// with its job and the output so far; the run goes on as a job (still
/// `isBashRunning`), and its end records its row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_awaited_run_past_the_budget_answers_detached_and_its_end_records_its_row() {
  let (dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  std::fs::write(
    dir.path().join("agent").join("settings.json"),
    r#"{"toolBlockingBudgetMs":300}"#,
  )
  .expect("settings");
  let gate = dir.path().join("gate");
  let command = format!(
    "echo started; while [ ! -f {} ]; do sleep 0.01; done; echo done",
    gate.display()
  );
  let response = worker
    .dispatch(
      "execute_bash_and_wait",
      &json!({ "activeSessionId": SESSION, "command": command }),
    )
    .await;
  assert!(response.success, "failed: {response:?}");
  let data = response.data.expect("data");
  let job = data["detached"]["job"].clone();
  assert_eq!(
    data,
    json!({
        "output": "started\n",
        "cancelled": false,
        "detached": { "job": job, "budgetMs": 300 },
    })
  );
  let hosted = worker.session.get().expect("hosted session");
  let running = hosted
    .deps()
    .jobs
    .get(job.as_str().expect("job id"))
    .expect("the run's job");
  assert!(running.is_running() && bash_running(&worker).await);
  assert_eq!(bash_rows(&worker).await.len(), 0);

  std::fs::write(&gate, "").expect("open the gate");
  assert_eq!(
    tokio::time::timeout(Duration::from_secs(10), running.ended())
      .await
      .expect("the run ends"),
    JobEnd::Exited(0)
  );
  let deadline = Instant::now() + Duration::from_secs(10);
  let rows = loop {
    let rows = bash_rows(&worker).await;
    if !rows.is_empty() {
      break rows;
    }
    assert!(Instant::now() < deadline, "the detached run never recorded");
    tokio::time::sleep(Duration::from_millis(10)).await;
  };
  assert_eq!(
    (
      rows.len(),
      rows[0]["output"].clone(),
      rows[0]["exitCode"].clone()
    ),
    (1, json!("started\ndone\n"), json!(0))
  );
  wait_bash_running(&worker, false).await;
}

/// `execute_bash` responds before completion (no data), claims the
/// slot (a second command answers the TS already-running refusal),
/// `abort_bash` kills the run, and the excluded row carries the
/// `excludeFromContext` flag.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn execute_bash_claims_the_slot_and_aborts() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let response = worker
    .dispatch(
      "execute_bash",
      &json!({
          "activeSessionId": SESSION,
          "command": "sleep 30",
          "excludeFromContext": true,
      }),
    )
    .await;
  assert!(response.success, "failed: {response:?}");
  assert!(response.data.is_none(), "responds before completion");

  // The slot is claimed while the command runs.
  assert!(bash_running(&worker).await);
  let refusal = worker
    .dispatch(
      "execute_bash",
      &json!({ "activeSessionId": SESSION, "command": "echo nope" }),
    )
    .await;
  assert!(!refusal.success);
  assert_eq!(
    refusal.error.as_deref(),
    Some("A bash command is already running")
  );

  // Abort settles the run; the durable row records the cancelled
  // outcome with the context-exclusion flag.
  let aborted = worker
    .dispatch("abort_bash", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(aborted.success, "failed: {aborted:?}");
  wait_bash_running(&worker, false).await;
  let rows = bash_rows(&worker).await;
  assert_eq!(rows.len(), 1, "the cancelled run still records");
  assert_eq!(rows[0]["cancelled"], json!(true));
  assert_eq!(rows[0]["excludeFromContext"], json!(true));
  assert!(
    rows[0].get("exitCode").is_none(),
    "killed runs carry no exit code"
  );
}

/// `abort_bash` kills a command that closed its stdout and stderr: the
/// pipes end at once, but the process runs until the kill.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abort_bash_kills_a_command_that_closed_its_pipes() {
  let (dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let closed = dir.path().join("closed");
  let command = format!(
    "touch {}; exec >/dev/null 2>&1; sleep 1e6",
    closed.display()
  );
  let response = worker
    .dispatch(
      "execute_bash",
      &json!({ "activeSessionId": SESSION, "command": command }),
    )
    .await;
  assert!(response.success, "failed: {response:?}");
  let deadline = Instant::now() + Duration::from_secs(10);
  while !closed.exists() {
    assert!(Instant::now() < deadline, "the command never ran");
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  // Let the pumps see the closed pipes.
  tokio::time::sleep(Duration::from_millis(200)).await;
  assert!(bash_running(&worker).await);

  let aborted = worker
    .dispatch("abort_bash", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(aborted.success, "failed: {aborted:?}");
  wait_bash_running(&worker, false).await;
  let rows = bash_rows(&worker).await;
  assert_eq!((rows.len(), rows[0]["cancelled"].clone()), (1, json!(true)));
}

/// Transient runs stay unrecorded (they live only in their pane).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transient_execute_bash_records_nothing() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let response = worker
    .dispatch(
      "execute_bash",
      &json!({
          "activeSessionId": SESSION,
          "command": "echo transient",
          "transient": true,
      }),
    )
    .await;
  assert!(response.success, "failed: {response:?}");
  wait_bash_running(&worker, false).await;
  assert_eq!(
    bash_rows(&worker).await.len(),
    0,
    "transient runs record nothing"
  );
}

/// A missing cwd answers the TS local-operations refusal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn execute_bash_and_wait_refuses_a_missing_cwd() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  lock(&worker.core).cwd = "/nonexistent-bash-cwd".to_string();
  let response = worker
    .dispatch(
      "execute_bash_and_wait",
      &json!({ "activeSessionId": SESSION, "command": "pwd" }),
    )
    .await;
  assert!(!response.success);
  assert_eq!(
    response.error.as_deref(),
    Some("Working directory does not exist: /nonexistent-bash-cwd\nCannot execute bash commands.")
  );
}

/// The kernel bash lane never boots a kernel: before any cell ran it
/// answers the definitive refusal; a malformed request fails first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kernel_bash_activity_answers_not_running_before_a_kernel_boots() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let listed = worker
    .dispatch("list_kernel_bash", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(!listed.success);
  assert_eq!(listed.error.as_deref(), Some("Kernel is not running"));
  let missing = worker
    .dispatch("tail_kernel_bash", &json!({ "activeSessionId": SESSION }))
    .await;
  assert_eq!(missing.error.as_deref(), Some("activityId is required"));
  let lines = worker
    .dispatch(
      "tail_kernel_bash",
      &json!({ "activeSessionId": SESSION, "activityId": "a", "lines": 0 }),
    )
    .await;
  assert_eq!(
    lines.error.as_deref(),
    Some("lines must be between 1 and 200")
  );
}

/// The sanitizer matches the TS chain: ANSI escapes, control
/// characters, and carriage returns drop; tab and newline stay.
#[test]
fn sanitize_output_matches_the_ts_chain() {
  assert_eq!(sanitize_output("clean\r\noutput"), "clean\noutput");
  assert_eq!(
    sanitize_output("\u{1b}[32mgreen\u{1b}[0m plain"),
    "green plain"
  );
  assert_eq!(
    sanitize_output("keep\ttab\nand\x00drop"),
    "keep\ttab\nanddrop"
  );
  assert_eq!(sanitize_output("format\u{fff9}gone"), "formatgone");
}
