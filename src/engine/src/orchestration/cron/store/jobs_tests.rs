use super::*;
use crate::orchestration::cron::store::input;
use crate::orchestration::cron::ScheduleKind;

#[test]
fn create_list_and_cancel() {
  let dir = tempfile::TempDir::new().unwrap();
  let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let now = 1_700_000_000_000;
  let job = store
    .create(&input("check the build", "every 10m", now))
    .unwrap();
  assert_eq!(job.status, JobStatus::Active);
  assert_eq!(job.source, JobSource::Cron);
  assert_eq!(job.schedule.kind, ScheduleKind::Interval);
  assert_eq!(store.list().len(), 1);
  let due = store.due(now + 600_000);
  assert!(due.iter().any(|found| found.id == job.id));
  // Cancel.
  let cancelled = store.cancel(&job.id, now + 1).unwrap().unwrap();
  assert_eq!(cancelled.status, JobStatus::Cancelled);
  assert_eq!(store.list()[0].status, JobStatus::Cancelled);
  // Empty prompt rejected.
  assert!(store.create(&input("  ", "every 10m", now)).is_err());
}

/// A switch to a session that kept its own heartbeat moves it onto the
/// live session beside the live session's own: the newest stays, the
/// other stops (regression: both stayed active and both fired).
#[test]
fn a_switch_keeps_one_heartbeat() {
  let dir = tempfile::TempDir::new().unwrap();
  let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let now = 1_700_000_000_000;
  let own = store
    .create_heartbeat(&input("own heartbeat", "every 5m", now))
    .unwrap();
  let mut kept_input = input("kept heartbeat", "every 10m", now + 1);
  kept_input.active_session_id = "live-0".to_string();
  kept_input.session_id = "session-2".to_string();
  kept_input.session_file = "/w/other.jsonl".to_string();
  let kept = store.create_heartbeat(&kept_input).unwrap();
  let binding = SessionBinding {
    active_session_id: "live-1".to_string(),
    session_id: "session-2".to_string(),
    session_file: "/w/other.jsonl".to_string(),
    cwd: "/w".to_string(),
  };
  let changed = store.rebind_session_jobs(&binding, now + 2).unwrap();
  let moved = |job: &AgentCronJob| AgentCronJob {
    active_session_id: "live-1".to_string(),
    session_id: "session-2".to_string(),
    session_file: "/w/other.jsonl".to_string(),
    ..job.clone()
  };
  let mut expected = vec![
    AgentCronJob {
      status: JobStatus::Cancelled,
      next_run_at: None,
      updated_at: iso_from_millis(now + 2),
      ..moved(&own)
    },
    moved(&kept),
  ];
  expected.sort_by(|left, right| left.id.cmp(&right.id));
  let by_id = |mut jobs: Vec<AgentCronJob>| {
    jobs.sort_by(|left, right| left.id.cmp(&right.id));
    jobs
  };
  assert_eq!(by_id(changed), expected);
  assert_eq!(by_id(store.read_jobs()), expected);
  assert_eq!(store.get_heartbeat("live-1"), Some(moved(&kept)));
}

#[test]
fn cancel_does_not_ack_when_state_lock_is_held() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("jobs.json");
  let store = AgentCronJobStore::new(path.clone());
  let now = 1_700_000_000_000;
  let job = store.create(&input("tick", "every 10m", now)).unwrap();
  let before = std::fs::read(&path).unwrap();
  let held =
    eukhe_platform::lock_dir::LockDir::acquire(&path, std::time::Duration::from_secs(30)).unwrap();
  assert!(store.cancel(&job.id, now + 1).is_err());
  assert_eq!(std::fs::read(&path).unwrap(), before);
  drop(held);
  assert_eq!(store.list(), vec![job]);
}

#[test]
fn job_change_listeners_fire_on_every_job_write_only() {
  use std::sync::atomic::{AtomicUsize, Ordering};
  let dir = tempfile::tempdir().unwrap();
  let mut store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let writes = Arc::new(AtomicUsize::new(0));
  let seen = Arc::clone(&writes);
  store.on_job_change(Box::new(move || {
    seen.fetch_add(1, Ordering::SeqCst);
  }));
  let now = 1_700_000_000_000;
  let job = store.create(&input("tick", "in 10m", now)).unwrap();
  assert_eq!(writes.load(Ordering::SeqCst), 1, "create writes");
  assert!(store.cancel(&job.id, now + 1).unwrap().is_some());
  assert_eq!(writes.load(Ordering::SeqCst), 2, "cancel writes");
  // A cancel of an unknown id changes no file.
  assert!(store.cancel("ghost", now + 2).unwrap().is_none());
  assert_eq!(writes.load(Ordering::SeqCst), 2, "no-op writes nothing");
}

#[test]
fn claim_dispatch_and_result_recording() {
  let dir = tempfile::TempDir::new().unwrap();
  let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let now = 1_700_000_000_000;
  let job = store.create(&input("tick", "every 10m", now)).unwrap();
  // Not due yet.
  assert!(store.claim_due(now, now).unwrap().is_empty());
  // Due later: claim advances the schedule and records a dispatch.
  let dispatches = store.claim_due(now + 600_000, now + 600_000).unwrap();
  assert_eq!(dispatches.len(), 1);
  assert_eq!(dispatches[0].dispatch().job.id, job.id);
  assert_eq!(
    dispatches[0].dispatch().job.next_run_at.as_deref(),
    Some(iso_from_millis(now + 1_200_000).as_str())
  );
  // The claimed job is retrievable.
  assert!(store.get_claimed_job(&job.id).is_some());
  // Record a run result: clears the dispatch, bumps counters.
  let updated = store
    .record_dispatch_result(
      &dispatches[0].dispatch().id,
      &DispatchResultOptions {
        now: Some(now + 600_001),
        outcome: DispatchOutcome::Ran,
        error: None,
      },
    )
    .unwrap()
    .unwrap();
  assert_eq!(updated.run_count, 1);
  assert!(store.get_claimed_job(&job.id).is_none());
  // A claim whose run is live is not recovered; once its pass
  // unwinds (the running dispatch drops), it is.
  let second = store.claim_due(now + 1_200_000, now + 1_200_000).unwrap();
  assert_eq!(second.len(), 1);
  assert_eq!(
    store
      .recover_interrupted_dispatches(now + 1_250_000)
      .unwrap()
      .len(),
    0
  );
  drop(second);
  let recovered = store
    .recover_interrupted_dispatches(now + 1_300_000)
    .unwrap();
  assert_eq!(recovered.len(), 1);
  assert_eq!(
    recovered[0].last_error.as_deref(),
    Some("Interrupted before scheduled operation completion")
  );
}

/// A one-shot whose claim a recovery clears (its pass unwound before
/// its result was recorded) is fired again: it stays active, due at the
/// occurrence it was claimed for, its run count kept, so the next claim
/// pass fires it under the same request id; its recorded run completes
/// it, and no later pass fires it.
#[test]
fn a_recovered_one_shot_fires_again_under_its_request_id() {
  let dir = tempfile::TempDir::new().unwrap();
  let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let now = 1_700_000_000_000;
  let job = store.create(&input("tick", "in 10m", now)).unwrap();
  let first = store.claim_due(now + 600_000, now + 600_000).unwrap();
  assert_eq!(first.len(), 1);
  let claimed = first[0].dispatch().job.clone();
  drop(first);
  let refired = AgentCronJob {
    status: JobStatus::Active,
    next_run_at: job.next_run_at.clone(),
    last_error: Some("Interrupted before scheduled operation completion".to_string()),
    updated_at: iso_from_millis(now + 600_001),
    ..claimed
  };
  assert_eq!(
    store.recover_interrupted_dispatches(now + 600_001).unwrap(),
    vec![refired.clone()]
  );
  assert_eq!(store.list(), vec![refired]);
  let second = store.claim_due(now + 600_002, now + 600_002).unwrap();
  assert_eq!(
    second
      .iter()
      .map(|run| (run.dispatch().job.id.clone(), run.dispatch().job.run_count))
      .collect::<Vec<_>>(),
    vec![(job.id.clone(), job.run_count)]
  );
  let done = store
    .record_dispatch_result(
      &second[0].dispatch().id,
      &DispatchResultOptions {
        now: Some(now + 600_003),
        outcome: DispatchOutcome::Ran,
        error: None,
      },
    )
    .unwrap()
    .unwrap();
  assert_eq!(
    (done.status, done.run_count),
    (JobStatus::Completed, job.run_count + 1)
  );
  drop(second);
  assert!(store
    .claim_due(now + 1_200_000, now + 1_200_000)
    .unwrap()
    .is_empty());
}

#[test]
fn claim_due_skips_while_the_state_lock_is_held() {
  let dir = tempfile::tempdir().unwrap();
  let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let now = 1_700_000_000_000;
  let job = store.create(&input("tick", "every 10m", now)).unwrap();
  let path = store.require_file_path();
  let before = std::fs::read(&path).unwrap();
  {
    let _held =
      eukhe_platform::lock_dir::LockDir::acquire(&path, std::time::Duration::from_secs(30))
        .unwrap();
    assert!(store.claim_due(now + 600_000, now + 600_000).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
  }
  let dispatches = store.claim_due(now + 600_000, now + 600_000).unwrap();
  assert_eq!(dispatches.len(), 1);
  assert_eq!(dispatches[0].dispatch().job.id, job.id);
}

/// Audit F6: a job record this build cannot read was dropped by the
/// next write. Now it, an unread claim and an unknown key stay as
/// they are.
#[test]
fn an_unread_job_survives_a_create() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("jobs.json");
  let unread_job = serde_json::json!({"id": "newer", "schedule": {"kind": "lunar"}});
  let unread_claim =
    serde_json::json!({"id": "old", "jobId": "x", "claimedAt": "", "scheduledFor": ""});
  std::fs::write(
    &path,
    serde_json::json!({"jobs": [unread_job], "dispatches": [unread_claim], "note": 1.5})
      .to_string(),
  )
  .unwrap();
  let store = AgentCronJobStore::new(path.clone());
  let job = store
    .create(&input("tick", "every 10m", 1_700_000_000_000))
    .unwrap();
  let written: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
  assert_eq!(
    written,
    serde_json::json!({
        "jobs": [serde_json::to_value(&job).unwrap(), unread_job],
        "dispatches": [unread_claim],
        "note": 1.5
    })
  );
}

/// Audit F6: a corrupt file read as empty and the next write replaced
/// it. Now a read leaves it, and the next update moves it aside first.
#[test]
fn a_corrupt_file_is_moved_aside() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("jobs.json");
  std::fs::write(&path, "{\"jobs\": [ torn").unwrap();
  let store = AgentCronJobStore::new(path.clone());
  assert_eq!(store.list(), Vec::new());
  assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"jobs\": [ torn");
  let job = store
    .create(&input("tick", "every 10m", 1_700_000_000_000))
    .unwrap();
  let aside: Vec<String> = std::fs::read_dir(dir.path())
    .unwrap()
    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
    .filter(|name| name.starts_with("jobs.json.corrupt-"))
    .map(|name| std::fs::read_to_string(dir.path().join(name)).unwrap())
    .collect();
  assert_eq!(aside, vec!["{\"jobs\": [ torn".to_string()]);
  assert_eq!(store.list(), vec![job]);
}

/// Three processes share one jobs file, each with its own store and
/// claim owner. Every decision on the file is the compiled core's
/// (`rules::cron` file passes): another process's live claim stays, a
/// second process only rolls a job that already has a claim, a process
/// clears its own claim once its run unwinds and a dead process's
/// claim, a finish step after the claim was cleared by another process
/// changes nothing, a claim record this build cannot read stays through
/// every update, and a corrupt file is moved aside.
#[test]
fn processes_share_one_jobs_file() {
  use super::super::owner::ClaimOwner;
  use super::super::state::read_jobs_state;
  use super::super::{AgentCronDispatchRecord, CronJobsState};
  use eukhe_platform::process::ProcessIdentity;
  use std::collections::HashSet;
  use std::sync::Mutex;

  const MINUTE: u64 = 60_000;
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("jobs.json");
  let dead = Arc::new(Mutex::new(HashSet::new()));
  let store = |pid| AgentCronJobStore::with_owner(path.clone(), ClaimOwner::simulated(pid, &dead));
  let (p0, p1, p2) = (store(0), store(1), store(2));
  let now = 1_700_000_000_000;
  let a = p0.create(&input("a", "every 10m", now)).unwrap();
  let b = p1.create(&input("b", "every 10m", now)).unwrap();
  // Another writer adds a claim record this build cannot read.
  let raw_claim = serde_json::json!({"rawClaim": 1});
  let mut file: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
  file["dispatches"]
    .as_array_mut()
    .unwrap()
    .push(raw_claim.clone());
  std::fs::write(&path, file.to_string()).unwrap();
  let created = read_jobs_state(&path);

  // p0 claims both due jobs: one claim record each, naming p0.
  let mut runs = p0.claim_due(now + 10 * MINUTE, now + 10 * MINUTE).unwrap();
  let claimed = read_jobs_state(&path);
  let at = |minutes: u64| iso_from_millis(now + minutes * MINUTE);
  assert_eq!(
    claimed,
    CronJobsState {
      jobs: created
        .jobs
        .iter()
        .map(|job| AgentCronJob {
          next_run_at: Some(at(20)),
          updated_at: at(10),
          ..job.clone()
        })
        .collect(),
      dispatches: runs
        .iter()
        .map(|run| AgentCronDispatchRecord {
          id: run.dispatch().id.clone(),
          job_id: run.dispatch().job.id.clone(),
          claimed_at: at(10),
          scheduled_for: at(10),
          owner: ProcessIdentity {
            pid: 0,
            process_start_id: Some("sim:0".to_string()),
          },
        })
        .collect(),
      ..created
    }
  );

  // p1's recovery keeps p0's live claims and the unread record.
  assert_eq!(
    p1.recover_interrupted_dispatches(now + 11 * MINUTE)
      .unwrap(),
    Vec::new()
  );
  assert_eq!(read_jobs_state(&path), claimed);

  // p1's claim pass finds both jobs due and claimed: it only rolls
  // their next runs.
  assert!(p1
    .claim_due(now + 20 * MINUTE, now + 20 * MINUTE)
    .unwrap()
    .is_empty());
  let rolled = read_jobs_state(&path);
  assert_eq!(
    rolled,
    CronJobsState {
      jobs: claimed
        .jobs
        .iter()
        .map(|job| AgentCronJob {
          next_run_at: Some(at(30)),
          last_skipped_at: Some(at(20)),
          updated_at: at(20),
          ..job.clone()
        })
        .collect(),
      ..claimed
    }
  );

  // p0's run of a unwinds: p0's recovery clears its own claim, and a
  // records the interruption.
  runs.retain(|run| run.dispatch().job.id != a.id);
  let interrupted = |state: &CronJobsState, id: &str, minutes: u64| -> Vec<AgentCronJob> {
    state
      .jobs
      .iter()
      .filter(|job| job.id == id)
      .map(|job| AgentCronJob {
        last_error: Some("Interrupted before scheduled operation completion".to_string()),
        updated_at: at(minutes),
        ..job.clone()
      })
      .collect()
  };
  assert_eq!(
    p0.recover_interrupted_dispatches(now + 21 * MINUTE)
      .unwrap(),
    interrupted(&rolled, &a.id, 21)
  );
  let own_cleared = read_jobs_state(&path);
  assert_eq!(
    own_cleared,
    CronJobsState {
      jobs: rolled
        .jobs
        .iter()
        .map(|job| {
          interrupted(&rolled, &a.id, 21)
            .pop()
            .filter(|_| job.id == a.id)
            .unwrap_or_else(|| job.clone())
        })
        .collect(),
      dispatches: rolled
        .dispatches
        .iter()
        .filter(|dispatch| dispatch.job_id == b.id)
        .cloned()
        .collect(),
      ..rolled
    }
  );

  // p0 dies while it runs b: p2's recovery clears p0's claim.
  dead.lock().unwrap().insert(0);
  assert_eq!(
    p2.recover_interrupted_dispatches(now + 22 * MINUTE)
      .unwrap(),
    interrupted(&own_cleared, &b.id, 22)
  );
  let dead_cleared = read_jobs_state(&path);
  assert_eq!(
    dead_cleared,
    CronJobsState {
      jobs: own_cleared
        .jobs
        .iter()
        .map(|job| {
          interrupted(&own_cleared, &b.id, 22)
            .pop()
            .filter(|_| job.id == b.id)
            .unwrap_or_else(|| job.clone())
        })
        .collect(),
      dispatches: Vec::new(),
      ..own_cleared
    }
  );

  // p0's finish step of b, its claim cleared by p2, changes nothing;
  // the unread claim record is still there.
  let run_b = runs.pop().unwrap();
  assert_eq!(
    p0.record_dispatch_result(
      &run_b.dispatch().id,
      &DispatchResultOptions {
        now: Some(now + 23 * MINUTE),
        outcome: DispatchOutcome::Ran,
        error: None,
      },
    )
    .unwrap(),
    None
  );
  assert_eq!(read_jobs_state(&path), dead_cleared);
  assert_eq!(dead_cleared.unread_dispatches, vec![raw_claim]);

  // The next update of a corrupt file moves it aside.
  std::fs::write(&path, "{\"jobs\": [ torn").unwrap();
  assert!(p1
    .claim_due(now + 30 * MINUTE, now + 30 * MINUTE)
    .unwrap()
    .is_empty());
  let aside: Vec<String> = std::fs::read_dir(dir.path())
    .unwrap()
    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
    .filter(|name| name.starts_with("jobs.json.corrupt-"))
    .map(|name| std::fs::read_to_string(dir.path().join(name)).unwrap())
    .collect();
  assert_eq!(
    (aside, path.exists()),
    (vec!["{\"jobs\": [ torn".to_string()], false)
  );
}
