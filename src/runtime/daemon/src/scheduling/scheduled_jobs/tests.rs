use eukhe_core::orchestration::cron::JobSource;
use std::sync::Arc;

use super::*;
use crate::durable_test_support::{
  created_worker, wait_busy, worker_entries, worker_inbox, worker_rows,
};

const SESSION: &str = "cron-session";

fn job_for(
  worker: &Worker,
  id: &str,
  prompt: &str,
  heartbeat: Option<DeliveryMode>,
) -> AgentCronJob {
  let (binding, _) = live_binding(&lock(&worker.core)).expect("a persisted session");
  AgentCronJob {
    id: id.to_owned(),
    status: JobStatus::Active,
    source: heartbeat.map_or(JobSource::Cron, |_| JobSource::RlmHeartbeat),
    runtime_kind: None,
    delivery_mode: heartbeat,
    active_session_id: binding.active_session_id,
    session_id: binding.session_id,
    session_file: binding.session_file,
    cwd: binding.cwd,
    label: None,
    prompt: prompt.to_owned(),
    schedule: eukhe_core::orchestration::cron::AgentCronSchedule {
      kind: eukhe_core::orchestration::cron::ScheduleKind::Interval,
      expression: "every 10s".to_owned(),
      interval_ms: Some(10_000),
    },
    created_at: "2026-09-22T00:00:00.000Z".to_owned(),
    updated_at: "2026-09-22T00:00:00.000Z".to_owned(),
    next_run_at: None,
    last_run_at: None,
    last_skipped_at: None,
    last_error: None,
    run_count: 0,
    failure_streak: 0,
  }
}

async fn busy_worker() -> (tempfile::TempDir, Arc<Worker>) {
  let (dir, worker) = created_worker(
    SESSION,
    json!([{ "text": "held", "delayMs": 600_000 }, "ack"]),
  )
  .await;
  let prompt = worker
    .dispatch(
      "prompt",
      &json!({ "activeSessionId": SESSION, "message": "work" }),
    )
    .await;
  assert!(prompt.success, "{prompt:?}");
  wait_busy(&worker, true).await;
  (dir, worker)
}

fn fire(
  worker: &Arc<Worker>,
  job: AgentCronJob,
) -> tokio::task::JoinHandle<anyhow::Result<Option<&'static str>>> {
  let hooks = Arc::clone(&worker.scheduled.hooks);
  tokio::spawn(async move { hooks.run_job(&job).await })
}

async fn wait_inbox(worker: &Worker, count: usize) -> Vec<(String, String)> {
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
  loop {
    let inbox = worker_inbox(worker).await;
    if inbox.len() == count {
      return inbox;
    }
    assert!(
      std::time::Instant::now() < deadline,
      "the inbox never reached {count} items: {inbox:?}"
    );
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
  }
}

const HEARTBEAT_TEXT: &str = "[heartbeat: every 10s run#0]\n\nprint hello world";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_heartbeat_fire_runs_its_row_and_settles_as_a_run() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let job = job_for(
    &worker,
    "hb-1",
    "print hello world",
    Some(DeliveryMode::Steer),
  );
  let outcome = worker.scheduled.hooks.run_job(&job).await.expect("fire");
  assert_eq!(outcome, None, "an answered fire is a run");

  let rows = worker_rows(&worker, "eukhe.custom").await;
  let types: Vec<&Value> = rows.iter().map(|row| &row["customType"]).collect();
  assert_eq!(types, [&json!("heartbeat_prompt")]);
  assert_eq!(rows[0]["content"], json!(HEARTBEAT_TEXT));
  assert_eq!(rows[0]["details"]["jobId"], json!("hb-1"));
  assert_eq!(rows[0]["details"]["runCount"], json!(0));
  let kinds: Vec<String> = worker_entries(&worker)
    .await
    .into_iter()
    .map(|entry| entry.kind)
    .filter(|kind| kind != "pi.system")
    .collect();
  assert_eq!(kinds, ["eukhe.custom", "pi.assistant"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quota_wake_fires_with_the_quota_resume_origin() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let plain = job_for(&worker, "cron-1", "check", None);
  let wake = AgentCronJob {
    source: JobSource::QuotaResume,
    ..plain.clone()
  };
  assert_eq!(
    [
      QueueHooks::fire_request(&plain).origin,
      QueueHooks::fire_request(&wake).origin
    ],
    [InputOrigin::User, InputOrigin::QuotaResume]
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_fire_of_one_run_never_duplicates() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack", "again"])).await;
  let job = job_for(
    &worker,
    "hb-1",
    "print hello world",
    Some(DeliveryMode::Steer),
  );
  for _ in 0..2 {
    let outcome = worker.scheduled.hooks.run_job(&job).await.expect("fire");
    assert_eq!(outcome, None);
  }
  let inputs = worker_entries(&worker)
    .await
    .into_iter()
    .filter(eukhe_core::storage::is_input_entry)
    .count();
  assert_eq!(inputs, 1);
  let heartbeat_rows = worker_rows(&worker, "eukhe.custom")
    .await
    .into_iter()
    .filter(|row| row["customType"] == "heartbeat_prompt")
    .count();
  assert_eq!(heartbeat_rows, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_later_heartbeat_fire_replaces_the_queued_one() {
  let (_dir, worker) = busy_worker().await;
  let first = job_for(
    &worker,
    "hb-1",
    "print hello world",
    Some(DeliveryMode::Steer),
  );
  let first_fire = fire(&worker, first.clone());
  assert_eq!(
    wait_inbox(&worker, 1).await,
    vec![("steer".to_owned(), HEARTBEAT_TEXT.to_owned())]
  );
  let mut second = first;
  second.run_count = 1;
  let second_fire = fire(&worker, second);
  assert_eq!(
    first_fire
      .await
      .expect("first fire")
      .expect("first outcome"),
    Some("skipped"),
    "the replaced fire never ran"
  );
  let inbox = wait_inbox(&worker, 1).await;
  assert_eq!(
    inbox,
    vec![(
      "steer".to_owned(),
      "[heartbeat: every 10s run#1]\n\nprint hello world".to_owned()
    )]
  );

  let cron = job_for(&worker, "cron-1", "run the report", None);
  let cron_fire = fire(&worker, cron);
  let inbox = wait_inbox(&worker, 2).await;
  assert_eq!(
    inbox[1],
    ("followUp".to_owned(), "run the report".to_owned())
  );

  let aborted = worker
    .dispatch(
      "abort_and_clear_queue",
      &json!({ "activeSessionId": SESSION }),
    )
    .await;
  assert!(aborted.success, "{aborted:?}");
  assert_eq!(
    second_fire.await.expect("second fire").expect("outcome"),
    Some("skipped")
  );
  assert_eq!(
    cron_fire.await.expect("cron fire").expect("outcome"),
    Some("skipped")
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follow_up_heartbeat_due_mid_turn_is_delivered_once_after_the_turn() {
  let (_dir, worker) = created_worker(
    SESSION,
    json!([{ "text": "held", "delayMs": 3_000 }, "ack"]),
  )
  .await;
  let prompt = worker
    .dispatch(
      "prompt",
      &json!({ "activeSessionId": SESSION, "message": "work" }),
    )
    .await;
  assert!(prompt.success, "{prompt:?}");
  wait_busy(&worker, true).await;
  let job = job_for(
    &worker,
    "hb-1",
    "print hello world",
    Some(DeliveryMode::FollowUp),
  );
  let hooks = Arc::clone(&worker.scheduled.hooks);
  let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), hooks.run_job(&job))
    .await
    .expect("the fire never waits out the turn")
    .expect("fire");
  assert_eq!(outcome, None, "a fire queued behind the turn is a run");
  assert_eq!(
    worker_inbox(&worker).await,
    vec![("followUp".to_owned(), HEARTBEAT_TEXT.to_owned())]
  );
  let mut later = job.clone();
  later.run_count = 1;
  assert_eq!(
    hooks.run_job(&later).await.expect("later fire"),
    Some("skipped"),
    "the still-queued fire stands for the later one"
  );
  assert_eq!(
    worker_inbox(&worker).await.len(),
    1,
    "one queued fire per job"
  );

  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
  loop {
    let answered = worker_entries(&worker)
      .await
      .iter()
      .filter(|entry| entry.kind == "pi.assistant")
      .count();
    let idle = !lock(&worker.core).is_busy();
    if answered == 2 && idle {
      break;
    }
    assert!(
      std::time::Instant::now() < deadline,
      "the queued heartbeat was never answered"
    );
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
  }
  let rows = worker_rows(&worker, "eukhe.custom").await;
  let heartbeats: Vec<&Value> = rows
    .iter()
    .filter(|row| row["customType"] == "heartbeat_prompt")
    .collect();
  assert_eq!(heartbeats.len(), 1, "delivered once: {rows:?}");
  assert_eq!(heartbeats[0]["content"], json!(HEARTBEAT_TEXT));
  assert_eq!(worker_inbox(&worker).await.len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mutation_hook_withdraws_a_dropped_heartbeats_queued_fire() {
  let (_dir, worker) = busy_worker().await;
  let job = job_for(
    &worker,
    "hb-1",
    "print hello world",
    Some(DeliveryMode::Steer),
  );
  let fired = fire(&worker, job.clone());
  wait_inbox(&worker, 1).await;
  let hook = worker.scheduled.mutation_hook();
  hook(
    eukhe_core::orchestration::cron::rlm_heartbeat::RlmHeartbeatMutation {
      job,
      drop_queued: true,
    },
  )
  .await;
  assert_eq!(worker_inbox(&worker).await, Vec::<(String, String)>::new());
  assert_eq!(
    fired.await.expect("fire").expect("outcome"),
    Some("skipped")
  );
  let aborted = worker
    .dispatch("abort", &json!({ "activeSessionId": SESSION }))
    .await;
  assert!(aborted.success, "{aborted:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fire_at_a_killed_or_deleted_session_cancels_and_skips() {
  let (dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let mut gone = job_for(&worker, "hb-gone", "nudge", Some(DeliveryMode::Steer));
  gone.session_file = dir
    .path()
    .join("agent/sessions/0192a000-dead-7000-8000-000000000000")
    .to_string_lossy()
    .into_owned();
  let created = worker
    .scheduled
    .store()
    .create_rlm_heartbeat(&CreateAgentCronJobInput {
      active_session_id: gone.active_session_id.clone(),
      session_id: gone.session_id.clone(),
      session_file: gone.session_file.clone(),
      cwd: gone.cwd.clone(),
      source: Some(JobSource::RlmHeartbeat),
      prompt: "nudge".to_owned(),
      schedule_text: "every 10s".to_owned(),
      delivery_mode: Some(DeliveryMode::Steer),
      ..Default::default()
    })
    .expect("create");
  assert_eq!(created.session_file, gone.session_file);
  assert_eq!(
    worker
      .scheduled
      .hooks
      .run_job(&created)
      .await
      .expect("fire"),
    Some("skipped")
  );
  let listed = worker.scheduled.store().list();
  assert!(
    listed
      .iter()
      .filter(|job| job.id == created.id)
      .all(|job| job.status != JobStatus::Active),
    "the dead target's jobs cancel: {listed:?}"
  );

  let live = job_for(&worker, "hb-live", "nudge", Some(DeliveryMode::Steer));
  let hosted = worker.session.get().expect("hosted");
  meta::mark_archived(hosted.harness(), &BACKGROUND_CONTEXT)
    .await
    .expect("archive");
  assert_eq!(
    worker.scheduled.hooks.run_job(&live).await.expect("fire"),
    Some("skipped")
  );
  assert_eq!(worker_rows(&worker, "eukhe.custom").await.len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_kernel_cron_wiring_binds_the_live_session() {
  let (_dir, worker) = created_worker(SESSION, json!(["ack"])).await;
  let (binding, artifacts) = live_binding(&lock(&worker.core)).expect("persisted");
  let wiring = worker.kernel_cron_wiring(
    &binding.session_id,
    Some(Path::new(&binding.session_file)),
    &binding.cwd,
  );
  let bound = wiring.binding.expect("binding");
  assert_eq!(bound.active_session_id, SESSION);
  assert_eq!(bound.session_id, binding.session_id);
  assert_eq!(bound.session_file, binding.session_file);
  assert!(wiring.mutation_hook.is_some());
  let artifacts = artifacts.expect("artifact dir");
  assert!(
    artifacts.ends_with(Path::new("session-artifacts").join(&binding.session_id)),
    "{}",
    artifacts.display()
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduled_replay_cannot_bypass_an_input_pause_after_abort() {
  let (_dir, worker) = created_worker(SESSION, json!(["scheduled", "another", "resumed"])).await;
  let pause = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({"leaseKey":"editing"}),
    )
    .await;
  let id = pause.data.expect("pause id")["pauseId"].clone();
  let held = worker
    .dispatch("prompt", &json!({"message":"parked prompt"}))
    .await;
  assert!(held.success, "{held:?}");
  assert!(worker.dispatch("abort", &json!({})).await.success);
  let job = job_for(&worker, "unrelated", "cron fire", None);
  assert_eq!(
    worker.scheduled.hooks.run_job(&job).await.expect("fire"),
    None
  );
  let rows = worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 1, "{rows:?}");
  assert!(rows[0].to_string().contains("cron fire"));
  assert_eq!(lock(&worker.core).suspended.len(), 1);
  assert!(worker.dispatch("resume_queue", &json!({})).await.success);
  assert_eq!(worker_rows(&worker, "pi.user").await, rows);
  let job = job_for(&worker, "another", "second fire", None);
  assert_eq!(
    worker
      .scheduled
      .hooks
      .run_job(&job)
      .await
      .expect("fire while held"),
    None
  );
  let rows = worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 2, "{rows:?}");
  assert!(rows[1].to_string().contains("second fire"));
  for _ in 0..2 {
    let response = worker
      .dispatch("release_session_input_pause", &json!({"pauseId":id}))
      .await;
    assert!(response.success, "{response:?}");
  }
  assert!(worker.dispatch("wait_for_idle", &json!({})).await.success);
  let rows = worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 3, "{rows:?}");
  assert!(rows[2].to_string().contains("parked prompt"));
}
