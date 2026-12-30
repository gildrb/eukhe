use super::*;

#[test]
fn duplicate_ids_share_the_first_slot_but_keep_their_own_schedule() -> anyhow::Result<()> {
  use crate::orchestration::cron::{store::input, JobSource};

  let job = input("poll", "every 1m", 1_700_000_000_000).heartbeat(JobSource::Heartbeat, "poll")?;
  let mut duplicate = job.clone();
  duplicate.next_run_at = None;
  let state = CronJobsState {
    jobs: vec![job, duplicate],
    ..Default::default()
  };
  let (slots, _) = state.project(|key, _| key, std::iter::empty());
  assert_eq!(
    slots
      .iter()
      .map(|slot| (slot.key, slot.fact.next))
      .collect::<Vec<_>>(),
    [(0, Some(1_700_000_060_000)), (0, None)]
  );
  Ok(())
}

#[test]
fn jobs_state_write_propagates_physical_failure() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("jobs.json");
  std::fs::create_dir(&path).unwrap();
  assert!(write_jobs_state(&path, &CronJobsState::default()).is_err());
}

/// Per-call-site served-path oracle (cron-jobs.ts:1697 passes
/// `{ mode: 0o600, fsync: true }` — the TS test pins
/// `expect(options).toMatchObject({ fsync: true, mode: 0o600 })`):
/// the cron state write opts in and syncs exactly once, landing exactly
/// `to_string_pretty(state) + "\n"` bytes.
#[test]
fn jobs_state_write_keeps_exactly_one_fsync() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("jobs.json");
  let state = CronJobsState::default();
  let expected = format!("{}\n", serde_json::to_string_pretty(&state).unwrap());
  let before = crate::resources::settings::storage::opt_in_fsync_calls();
  write_jobs_state(&path, &state).unwrap();
  assert_eq!(
    crate::resources::settings::storage::opt_in_fsync_calls(),
    before + 1,
    "the cron state write must keep its one opt-in fsync"
  );
  assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
  assert_eq!(
    eukhe_platform::perms::file_mode(&path),
    Some(0o600),
    "the durable write keeps the private mode"
  );
}
