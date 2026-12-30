use super::*;
use crate::util::{iso_from_unix_ms, now_ms};
use serde_json::Map;

fn descriptor(session_file: Option<&Path>) -> DaemonWorkerDescriptor {
  DaemonWorkerDescriptor {
    version: 2,
    worker_id: "w1".to_string(),
    pid: 4_194_303,
    process_start_id: None,
    socket_path: "/nonexistent/w1.sock".to_string(),
    recovery_journal_path: String::new(),
    orphan_process_journal_path: None,
    supervisor_socket_path: "/tmp/s.sock".to_string(),
    authentication_token: "token".to_string(),
    worker_instance_id: None,
    root_active_session_id: "w1".to_string(),
    owner_client_id: None,
    root_session_id: None,
    session_file: session_file.map(|p| p.to_string_lossy().to_string()),
    session_dir: None,
    created_at: String::new(),
    updated_at: String::new(),
    lifecycle: DaemonWorkerLifecycle::Ready,
    create_command: eukhe_types::daemon::DurableDaemonCreateCommand {
      session_path: None,
      no_session: None,
      rest: Map::default(),
    },
    consecutive_failures: 0,
    stop_requested_at: None,
    archive_on_stop: None,
    last_failure_at: None,
    last_error: None,
    rest: Map::default(),
  }
}

fn session_file(state: Option<&str>) -> std::path::PathBuf {
  let dir = std::env::temp_dir().join(format!("pa-revival-gate-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let mut session = crate::session_store::SessionFile::create("/work", None, 0);
  session.append_message(&serde_json::json!({
      "role": "user", "content": "hi", "timestamp": 1u64
  }));
  if let Some(state) = state {
    let _ = session.append_session_state(state);
  }
  let path = dir.join(format!("{}.jsonl", session.session_id()));
  session.set_path(path.clone());
  session.rewrite().unwrap();
  path
}

fn agent_dir() -> std::path::PathBuf {
  let dir = std::env::temp_dir().join(format!("pa-revival-agent-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  dir
}

#[test]
fn fresh_busy_evidence_passes_the_gate() {
  let file = session_file(Some("active"));
  let recorded_at = iso_from_unix_ms(now_ms() - 1_000);
  let agent_dir = agent_dir();
  assert!(revival_veto(
    &agent_dir,
    &descriptor(Some(&file)),
    Some(&recorded_at),
    now_ms()
  )
  .is_none());
}

#[test]
fn an_unparsable_evidence_timestamp_vetoes_the_revival() {
  let file = session_file(Some("active"));
  let agent_dir = agent_dir();
  let veto = revival_veto(
    &agent_dir,
    &descriptor(Some(&file)),
    Some("when?"),
    now_ms(),
  )
  .expect("uncertainty must not revive");
  assert!(matches!(veto, RevivalVeto::StaleBusyEvidence { .. }));
}

#[test]
fn the_give_up_verdict_vetoes_even_fresh_busy_evidence() {
  let file = session_file(Some("active"));
  let recorded_at = iso_from_unix_ms(now_ms());
  let agent_dir = agent_dir();
  let mut descriptor = descriptor(Some(&file));
  descriptor.lifecycle = DaemonWorkerLifecycle::Failed;
  let veto = revival_veto(&agent_dir, &descriptor, Some(&recorded_at), now_ms())
    .expect("failed lifecycle must veto");
  assert!(matches!(veto, RevivalVeto::GaveUp));
}

#[test]
fn the_archived_belt_vetoes_even_fresh_busy_evidence() {
  // The captured zombie shape: a stopped session (archived at
  // 15:57) whose journal still holds a busy record.
  let file = session_file(Some("archived"));
  let recorded_at = iso_from_unix_ms(now_ms());
  let agent_dir = agent_dir();
  let veto = revival_veto(
    &agent_dir,
    &descriptor(Some(&file)),
    Some(&recorded_at),
    now_ms(),
  )
  .expect("an archived session must not revive");
  assert!(matches!(veto, RevivalVeto::SessionArchived));
}

#[test]
fn a_live_foreign_lease_vetoes_the_revival() {
  let file = session_file(Some("active"));
  let recorded_at = iso_from_unix_ms(now_ms());
  let agent_dir = agent_dir();
  // A live lease written the way another daemon's worker writes it
  // (this test process holds it): the file is owned elsewhere.
  std::env::set_var(crate::lease::SESSION_LEASES_ENABLED_ENV, "1");
  let lease = crate::lease::acquire_runtime_session_lease(&file, &agent_dir);
  std::env::remove_var(crate::lease::SESSION_LEASES_ENABLED_ENV);
  let _lease = lease.expect("the test process acquires the lease");
  let veto = revival_veto(
    &agent_dir,
    &descriptor(Some(&file)),
    Some(&recorded_at),
    now_ms(),
  )
  .expect("a live lease must veto");
  assert!(matches!(veto, RevivalVeto::LiveLeaseHeld { .. }));
}

#[test]
fn a_released_lease_does_not_veto() {
  let file = session_file(Some("active"));
  let recorded_at = iso_from_unix_ms(now_ms());
  let agent_dir = agent_dir();
  std::env::set_var(crate::lease::SESSION_LEASES_ENABLED_ENV, "1");
  let lease = crate::lease::acquire_runtime_session_lease(&file, &agent_dir);
  std::env::remove_var(crate::lease::SESSION_LEASES_ENABLED_ENV);
  drop(lease.expect("the test process acquires the lease"));
  assert!(revival_veto(
    &agent_dir,
    &descriptor(Some(&file)),
    Some(&recorded_at),
    now_ms()
  )
  .is_none());
}

/// A long run's busy evidence stays fresh: the refresh re-records it,
/// so a boot after the max age (counted from the run's start) still
/// revives the session. Without the refresh, the same record is stale.
#[test]
fn refreshed_busy_evidence_outlives_the_max_age() {
  let file = session_file(Some("active"));
  let agent_dir = agent_dir();
  let journal = agent_dir.join("w1.recovery.jsonl");
  let now = now_ms();
  let max_age = crate::timeouts::derived().revival_busy_evidence_max_age_ms;
  let started = iso_from_unix_ms(now - max_age - 60_000);
  let record = crate::journal::WorkerRecoveryRecord {
    active_session_id: "w1".to_string(),
    session_id: "s1".to_string(),
    session_file: Some(file.to_string_lossy().to_string()),
    busy: true,
    operation: "run_started".to_string(),
    recorded_at: started.clone(),
    failure: None,
  };
  crate::journal::append_record(&journal, &serde_json::to_value(&record).unwrap()).unwrap();
  let gate = |recorded_at: Option<String>| {
    revival_veto(
      &agent_dir,
      &descriptor(Some(&file)),
      recorded_at.as_deref(),
      now,
    )
  };
  let unrefreshed = gate(crate::journal::WorkerRecoveryJournal::latest_busy_recorded_at(&journal));
  assert_eq!(
    unrefreshed,
    Some(RevivalVeto::StaleBusyEvidence {
      recorded_at: started
    })
  );

  crate::journal::WorkerRecoveryJournal::open(&journal)
    .unwrap()
    .refresh_busy()
    .unwrap();

  let refreshed = gate(crate::journal::WorkerRecoveryJournal::latest_busy_recorded_at(&journal));
  assert_eq!(refreshed, None);
}
