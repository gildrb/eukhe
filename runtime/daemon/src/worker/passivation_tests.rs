use super::*;

/// A fabricated core: `test_core` plus the gates' fields.
fn core(attached: usize, rlm_depth: u32) -> std::sync::Mutex<SessionCore> {
  let mut core = SessionCore::test_core("/tmp".to_string());
  core.attached_client_ids = vec!["client".to_string(); attached];
  core.rlm_depth = rlm_depth;
  core.last_activity_ms = 10_000;
  std::sync::Mutex::new(core)
}

fn gates(attached: usize, rlm_depth: u32, paused: bool, bash: bool) -> ParkGates {
  let core = core(attached, rlm_depth);
  let guard = crate::worker::lock_core(&core);
  ParkGates::of(&guard, paused, bash)
}

/// The settled-child release needs the park state plus the
/// parent-owned identity; a held pause defers (the release would
/// race the pause's own delivery).
#[test]
fn the_child_release_needs_the_park_state() {
  assert!(child_release_due(gates(0, 1, false, false), RunPark::Free));
  assert!(
    !child_release_due(gates(0, 0, false, false), RunPark::Free),
    "a root never releases"
  );
  assert!(
    !child_release_due(gates(1, 1, false, false), RunPark::Free),
    "an attached client holds it"
  );
  assert!(
    !child_release_due(gates(0, 1, true, false), RunPark::Free),
    "a pause defers it"
  );
  assert!(
    !child_release_due(gates(0, 1, false, true), RunPark::Free),
    "a live bash holds it"
  );
}

/// A busy, compacting, shutting-down, or queued park never releases.
#[test]
fn a_live_park_never_releases() {
  let core = core(0, 1);
  {
    let mut locked = crate::worker::lock_core(&core);
    locked.shutdown_requested = true;
  }
  let gates = ParkGates::of(&crate::worker::lock_core(&core), false, false);
  assert!(!child_release_due(gates, RunPark::Free));
  assert!(!child_release_due(gates, RunPark::Held));
}

/// A paused worker counts as idle for the kernel release: its run is
/// live and its kept messages are queued, but the run waits at its
/// held boundary and starts nothing. Running, the same gates hold the
/// kernel; an attached client or a live bash still holds it.
#[test]
fn a_held_paused_run_counts_as_idle_for_the_release() {
  let paused_worker = ParkGates {
    busy: true,
    queued: true,
    ..gates(0, 1, false, false)
  };
  assert_eq!(
    (
      child_release_due(paused_worker, RunPark::Held),
      child_release_due(paused_worker, RunPark::Free),
      child_release_due(
        ParkGates {
          attached: true,
          ..paused_worker
        },
        RunPark::Held
      ),
      child_release_due(
        ParkGates {
          bash: true,
          ..paused_worker
        },
        RunPark::Held
      ),
    ),
    (true, false, false, false)
  );
}

/// The idle window arms for a parked session, root or child, under a
/// live threshold, and measures from the last activity.
#[test]
fn the_idle_window_arms_for_a_parked_session() {
  let parked = gates(0, 0, false, false);
  let active = |last_ms| Activity {
    last_ms,
    left_ms: None,
  };
  assert_eq!(
    idle_window(
      parked,
      active(10_000),
      10_000 + 60_000,
      IdleEviction::Minutes(5)
    ),
    Some(Duration::from_mins(4)),
    "four minutes remain of the five"
  );
  assert_eq!(
    idle_window(parked, active(10_000), 10_000 + 60_000, IdleEviction::Off),
    None,
    "an off threshold never arms"
  );
  assert_eq!(
    idle_window(parked, active(10_000), 10_000, IdleEviction::Minutes(5)),
    Some(Duration::from_mins(5)),
    "a fresh park arms the whole window"
  );
  // A settled child waits at most SETTLED_CHILD_GRACE; a pause or an
  // attached client stays parked without a timer.
  assert_eq!(
    idle_window(
      gates(0, 1, false, false),
      active(10_000),
      10_000,
      IdleEviction::Minutes(5)
    ),
    Some(SETTLED_CHILD_GRACE)
  );
  assert_eq!(
    idle_window(
      gates(0, 1, false, false),
      active(10_000),
      10_000 + 30_000,
      IdleEviction::Minutes(5)
    ),
    Some(Duration::ZERO)
  );
  assert_eq!(
    idle_window(
      gates(0, 0, true, false),
      active(0),
      0,
      IdleEviction::Minutes(5)
    ),
    None
  );
  assert_eq!(
    idle_window(
      gates(1, 0, false, false),
      active(0),
      0,
      IdleEviction::Minutes(5)
    ),
    None
  );
}

/// F5: a session its client left for another one (`/new`) is released
/// after the left grace, counted from the leave or its last run end,
/// whichever is later; work or an `"off"` threshold keeps it as before.
#[test]
fn a_left_session_waits_only_the_left_grace() {
  let parked = gates(0, 0, false, false);
  let left = |last_ms, left_ms| Activity {
    last_ms,
    left_ms: Some(left_ms),
  };
  let window =
    |gates, activity, now_ms| idle_window(gates, activity, now_ms, IdleEviction::Minutes(90));
  assert_eq!(
    (
      window(parked, left(1_000, 5_000), 5_000),
      window(parked, left(1_000, 5_000), 15_000),
      window(parked, left(1_000, 5_000), 60_000),
      window(parked, left(20_000, 5_000), 30_000),
      window(
        ParkGates {
          busy: true,
          ..parked
        },
        left(1_000, 5_000),
        60_000
      ),
      window(gates(0, 1, false, false), left(1_000, 5_000), 60_000),
      idle_window(parked, left(1_000, 5_000), 60_000, IdleEviction::Off),
    ),
    (
      Some(LEFT_SESSION_GRACE),
      Some(Duration::from_secs(20)),
      Some(Duration::ZERO),
      Some(Duration::from_secs(20)),
      None,
      Some(Duration::ZERO),
      None,
    )
  );
}

/// A fire that finds the window not quite run out (the wall clock
/// behind the timer) re-arms the park: no later event wakes an idle
/// session's loop, so it would stay resident (F5).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_early_fire_re_arms_the_park() {
  use futures::FutureExt as _;
  let (dir, worker) = crate::durable_test_support::created_worker_with(
    "early-fire",
    serde_json::json!(["done"]),
    serde_json::json!({}),
  )
  .await;
  // The context's own wake: the worker's loop must not take it.
  let park_notify = Arc::new(Notify::new());
  let context = ParkContext {
    core: Arc::clone(&worker.core),
    session: worker.session.clone(),
    user_bash: Arc::clone(&worker.user_bash),
    input_pauses: worker.input_pauses.clone(),
    scheduled: Arc::clone(&worker.scheduled),
    link: Arc::new(SupervisorLink::new(PathBuf::new())),
    worker_token: "token".to_owned(),
    agent_dir: dir.path().join("agent"),
    park_notify: Arc::clone(&park_notify),
  };
  let cwd = {
    let mut core = lock(&worker.core);
    core.attached_client_ids.clear();
    core.left_at_ms = Some(crate::util::now_ms());
    core.cwd.clone()
  };
  maybe_request_idle_passivation(&context, cwd).await;
  assert!(
    park_notify.notified().now_or_never().is_some(),
    "the early fire re-armed the park"
  );
}

/// Regression: a parked child whose kernel ran a background `bash()`
/// command (a long build) released its kernel at the park, and the
/// dispose killed the command (`exit -15`). The release holds while
/// the kernel has background work; once the command settled and the
/// run its notice woke parked, the release goes through.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_child_keeps_its_kernel_while_a_background_job_runs() {
  const SESSION: &str = "child-background-job";
  let gate_dir = tempfile::tempdir().expect("tempdir");
  let gate = gate_dir.path().join("gate");
  let command = format!("while [ ! -f '{}' ]; do sleep 0.05; done", gate.display());
  let cell = format!("from rlm import bash\nbuild = bash({command:?})");
  let (dir, worker) = crate::durable_test_support::created_worker_with(
            SESSION,
            serde_json::json!([
                { "content": [{ "type": "toolCall", "name": "python", "arguments": { "code": cell }, "id": "call-1" }] },
                "started",
                "settled",
            ]),
            serde_json::json!({ "rlmDepth": 1 }),
        )
        .await;
  let context = ParkContext {
    core: Arc::clone(&worker.core),
    session: worker.session.clone(),
    user_bash: Arc::clone(&worker.user_bash),
    input_pauses: worker.input_pauses.clone(),
    scheduled: Arc::clone(&worker.scheduled),
    link: Arc::new(SupervisorLink::new(PathBuf::new())),
    worker_token: "token".to_owned(),
    agent_dir: dir.path().join("agent"),
    park_notify: Arc::clone(&worker.park_notify),
  };
  let park = || {
    let core = lock(&worker.core);
    let gates = ParkGates::of(&core, false, false);
    assert!(
      child_release_due(gates, RunPark::Free),
      "the child parked: {gates:?}"
    );
    gates
  };
  let jobs = || {
    let hosted = worker.session.get().expect("a hosted session");
    let main = hosted.main().expect("main conversation");
    eukhe_core::execution::rlm::kernel_background_jobs(hosted.deps(), main.id())
  };
  let idle = |payload: serde_json::Value| {
    let worker = Arc::clone(&worker);
    async move {
      let idle = worker.dispatch("wait_for_idle", &payload).await;
      assert!(idle.success, "wait_for_idle: {idle:?}");
    }
  };

  let prompt = worker
    .dispatch("prompt", &serde_json::json!({ "message": "build" }))
    .await;
  assert!(prompt.success, "prompt: {prompt:?}");
  idle(serde_json::json!({})).await;
  assert_eq!(jobs(), 1, "the build runs in the child's kernel");
  release_settled_child_kernel(&context, park(), SESSION).await;
  assert_eq!(jobs(), 1, "the park kept the kernel and its build");

  std::fs::write(&gate, "").expect("open the gate");
  idle(serde_json::json!({ "waitForRlmQuiescence": true, "waitForBackgroundJobs": true })).await;
  release_settled_child_kernel(&context, park(), SESSION).await;
  let listed = worker
    .dispatch(
      "list_kernel_bash",
      &serde_json::json!({ "activeSessionId": SESSION }),
    )
    .await;
  assert_eq!(
    listed.error.as_deref(),
    Some("Kernel is not running"),
    "the settled child released its kernel: {listed:?}"
  );
}
