use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, Context, Result};
use eukhe_core::settings::SessionArchivePolicy;

use crate::lease::canonical_session_path;
use crate::session_store::{is_durable_storage, session_file_name};
use eukhe_types::session::is_valid_session_id;

pub const ARCHIVE_DIR_NAME: &str = "sessions-archive";

pub fn archive_dir(agent_dir: &Path) -> PathBuf {
  agent_dir.join(ARCHIVE_DIR_NAME)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepCandidate {
  pub path: PathBuf,
  pub session_id: String,
  pub modified: SystemTime,
  pub protected: bool,
}

pub fn plan_archive<'a>(
  candidates: &'a [SweepCandidate],
  policy: &SessionArchivePolicy,
  now: SystemTime,
) -> Vec<&'a SweepCandidate> {
  let max_age = policy
    .max_age_days
    .map(|days| Duration::from_secs(days * 24 * 60 * 60));
  let mut doomed: Vec<&SweepCandidate> = Vec::new();
  for candidate in candidates {
    if candidate.protected {
      continue;
    }
    if let (Some(max_age), Ok(age)) = (max_age, now.duration_since(candidate.modified)) {
      if age >= max_age {
        doomed.push(candidate);
      }
    }
  }
  if let Some(max_sessions) = policy.max_sessions {
    if candidates.len() > max_sessions {
      let mut ranked: Vec<&SweepCandidate> = candidates.iter().collect();
      ranked.sort_by(|left, right| {
        right
          .modified
          .cmp(&left.modified)
          .then_with(|| left.path.cmp(&right.path))
      });
      doomed.extend(ranked[max_sessions..].iter().filter(|c| !c.protected));
    }
  }
  doomed.sort_by(|left, right| {
    left
      .modified
      .cmp(&right.modified)
      .then_with(|| left.path.cmp(&right.path))
  });
  doomed.dedup_by_key(|candidate| candidate.path.clone());
  doomed
}

pub fn sweep_sessions(
  sessions_dir: &Path,
  archive_dir: &Path,
  protected: &HashSet<PathBuf>,
  policy: &SessionArchivePolicy,
  now: SystemTime,
) -> Result<Vec<String>> {
  if policy.max_age_days.is_none() && policy.max_sessions.is_none() {
    return Ok(Vec::new());
  }
  let candidates = collect_candidates(sessions_dir, protected);
  let doomed = plan_archive(&candidates, policy, now);
  if doomed.is_empty() {
    return Ok(Vec::new());
  }
  fs::create_dir_all(archive_dir)
    .with_context(|| format!("create archive dir {}", archive_dir.display()))?;
  let mut archived = Vec::new();
  for candidate in doomed {
    let moves = session_moves(&candidate.path, &candidate.session_id, archive_dir);
    if moves.iter().any(|(_, destination)| destination.exists()) {
      continue;
    }
    match move_all(&moves) {
      Ok(()) => archived.push(candidate.session_id.clone()),
      Err(error) => {
        eprintln!(
          "session archive: could not move {}: {error:#}",
          candidate.path.display()
        );
      }
    }
  }
  Ok(archived)
}

fn session_moves(path: &Path, session_id: &str, target_dir: &Path) -> Vec<(PathBuf, PathBuf)> {
  let Some(parent) = path.parent() else {
    return Vec::new();
  };
  let storage = parent.join(session_id);
  let legacy = parent.join(session_file_name(session_id));
  let mut moves = Vec::with_capacity(2);
  if is_durable_storage(&storage) {
    moves.push((storage, target_dir.join(session_id)));
    if legacy.is_file() {
      moves.push((legacy, target_dir.join(session_file_name(session_id))));
    }
  } else {
    moves.push((
      path.to_path_buf(),
      target_dir.join(session_file_name(session_id)),
    ));
  }
  moves
}

fn move_all(moves: &[(PathBuf, PathBuf)]) -> Result<()> {
  for (source, destination) in moves {
    move_path(source, destination)?;
  }
  Ok(())
}

pub fn restore_session(
  archive_dir: &Path,
  sessions_dir: &Path,
  session_id: &str,
) -> Result<PathBuf> {
  if !is_valid_session_id(session_id) {
    return Err(anyhow!("invalid session id {session_id:?}"));
  }
  let storage = archive_dir.join(session_id);
  let legacy = archive_dir.join(session_file_name(session_id));
  let source = if is_durable_storage(&storage) {
    storage
  } else if legacy.is_file() {
    legacy
  } else {
    return Err(anyhow!(
      "archived session \"{session_id}\" not found in {}",
      archive_dir.display()
    ));
  };
  let moves = session_moves(&source, session_id, sessions_dir);
  if moves.iter().any(|(_, destination)| destination.exists()) {
    return Err(anyhow!(
      "session \"{session_id}\" already exists in {}",
      sessions_dir.display()
    ));
  }
  fs::create_dir_all(sessions_dir)
    .with_context(|| format!("create sessions dir {}", sessions_dir.display()))?;
  move_all(&moves)?;
  Ok(moves.into_iter().next().map_or_else(
    || sessions_dir.join(session_id),
    |(_, destination)| destination,
  ))
}

fn move_path(source: &Path, destination: &Path) -> Result<()> {
  if fs::rename(source, destination).is_ok() {
    return Ok(());
  }
  if source.is_dir() {
    copy_dir(source, destination)?;
    fs::remove_dir_all(source).with_context(|| format!("remove {}", source.display()))?;
  } else {
    fs::copy(source, destination)
      .with_context(|| format!("copy {} -> {}", source.display(), destination.display()))?;
    fs::remove_file(source).with_context(|| format!("remove {}", source.display()))?;
  }
  Ok(())
}

fn copy_dir(source: &Path, destination: &Path) -> Result<()> {
  fs::create_dir_all(destination).with_context(|| format!("create {}", destination.display()))?;
  for entry in fs::read_dir(source).with_context(|| format!("read {}", source.display()))? {
    let entry = entry.with_context(|| format!("read {}", source.display()))?;
    let from = entry.path();
    let to = destination.join(entry.file_name());
    if entry.file_type()?.is_dir() {
      copy_dir(&from, &to)?;
    } else {
      fs::copy(&from, &to)
        .with_context(|| format!("copy {} -> {}", from.display(), to.display()))?;
    }
  }
  Ok(())
}

fn collect_candidates(sessions_dir: &Path, protected: &HashSet<PathBuf>) -> Vec<SweepCandidate> {
  let mut candidates = Vec::new();
  for (item, modified) in crate::session_scan::roster_items(sessions_dir) {
    let (path, session_id) = match item {
      crate::session_scan::RosterItem::Durable(path) => {
        let session_id = path
          .file_name()
          .unwrap_or_default()
          .to_string_lossy()
          .into_owned();
        (path, session_id)
      }
      crate::session_scan::RosterItem::Legacy(path) => {
        let Some(header) = crate::session_store::read_session_header(&path) else {
          continue;
        };
        (path, header.id.as_ref().to_owned())
      }
    };
    candidates.push(SweepCandidate {
      protected: protected.contains(&canonical_session_path(&path)),
      session_id,
      path,
      modified,
    });
  }
  candidates
}

const SWEEP_INTERVAL: Duration = Duration::from_mins(5);
const SWEEP_SLEEP_CHUNK: Duration = Duration::from_secs(5);

pub(crate) async fn archive_sweep_loop(supervisor: &std::sync::Arc<crate::supervisor::Supervisor>) {
  let report = |name: &str, result: Result<()>| {
    if let Err(error) = result {
      supervisor.log_line(&format!("session {name} sweep failed: {error:#}"));
    }
  };
  loop {
    report("archive", run_archive_sweep(supervisor).await);
    report("staging", run_staging_sweep(supervisor).await);
    let mut remaining = SWEEP_INTERVAL;
    while remaining > Duration::ZERO {
      if supervisor.is_shutting_down() {
        return;
      }
      let chunk = remaining.min(SWEEP_SLEEP_CHUNK);
      tokio::time::sleep(chunk).await;
      remaining -= chunk;
    }
  }
}

async fn run_staging_sweep(
  supervisor: &std::sync::Arc<crate::supervisor::Supervisor>,
) -> Result<()> {
  let agent_dir = supervisor.options.agent_dir.clone();
  let sessions_dir = crate::paths::sessions_dir(&agent_dir)?;
  let artifacts_dir = crate::context_tree_children::session_artifacts_dir(&agent_dir);
  let sweep = tokio::task::spawn_blocking(move || {
    eukhe_core::durable::sweep_stale_staging_dirs(&[&sessions_dir, &artifacts_dir])
  })
  .await
  .context("join the staging sweep")?
  .context("list a staging root")?;
  for (path, error) in &sweep.failed {
    supervisor.log_line(&format!(
      "staging sweep: cannot remove stale session entry {}: {error}",
      path.display()
    ));
  }
  if !sweep.removed.is_empty() {
    supervisor.log_line(&format!(
      "staging sweep: removed {} stale session staging dir(s), tombstone(s) or lock file(s)",
      sweep.removed.len()
    ));
  }
  Ok(())
}

pub(crate) async fn run_archive_sweep(
  supervisor: &std::sync::Arc<crate::supervisor::Supervisor>,
) -> Result<()> {
  use std::collections::HashSet as Set;
  use std::path::Path;

  let agent_dir = supervisor.options.agent_dir.clone();
  let settings = eukhe_core::settings::SettingsManager::create(
    std::env::current_dir().unwrap_or_default(),
    &agent_dir,
  );
  let policy = settings.get_session_archive_policy();
  let sessions_dir = crate::paths::sessions_dir(&agent_dir)?;
  let mut protected = Set::new();
  for resident in supervisor.registry.list().await {
    let descriptor = resident.descriptor.lock().await;
    if let Some(session_file) = &descriptor.session_file {
      protected.insert(canonical_session_path(Path::new(session_file)));
    }
  }
  for job in crate::scheduling_catalog::scan_scheduled_jobs(&agent_dir) {
    if job.status == eukhe_core::cron::JobStatus::Active && !job.session_file.is_empty() {
      protected.insert(canonical_session_path(Path::new(&job.session_file)));
    }
  }
  let archived = sweep_sessions(
    &sessions_dir,
    &archive_dir(&agent_dir),
    &protected,
    &policy,
    SystemTime::now(),
  )?;
  if !archived.is_empty() {
    supervisor.log_line(&format!(
      "archived {} session(s) into {}",
      archived.len(),
      archive_dir(&agent_dir).display()
    ));
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashSet;

  fn candidate(id: &str, days_ago: u64, protected: bool, now: SystemTime) -> SweepCandidate {
    SweepCandidate {
      path: PathBuf::from(format!("/sessions/{id}.jsonl")),
      session_id: id.to_string(),
      modified: now - Duration::from_secs(days_ago * 24 * 60 * 60),
      protected,
    }
  }

  fn policy(age: Option<u64>, max_sessions: Option<usize>) -> SessionArchivePolicy {
    SessionArchivePolicy {
      max_age_days: age,
      max_sessions,
    }
  }

  #[test]
  fn age_rule_archives_at_and_past_the_boundary() {
    let now = SystemTime::now();
    let candidates = [
      candidate("fresh", 0, false, now),
      candidate("edge", 30, false, now),
      candidate("old", 31, false, now),
    ];
    let doomed = plan_archive(&candidates, &policy(Some(30), None), now);
    let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
    assert_eq!(ids, vec!["old", "edge"]);
  }

  #[test]
  fn age_rule_off_archives_nothing() {
    let now = SystemTime::now();
    let candidates = [candidate("ancient", 400, false, now)];
    let doomed = plan_archive(&candidates, &policy(None, None), now);
    assert_eq!(doomed.len(), 0);
  }

  #[test]
  fn count_rule_keeps_the_newest_cap_and_spares_protected() {
    let now = SystemTime::now();
    let candidates = [
      candidate("a", 1, false, now),
      candidate("b", 2, false, now),
      candidate("c", 3, false, now),
      candidate("protected-old", 9, true, now),
    ];
    let doomed = plan_archive(&candidates, &policy(None, Some(2)), now);
    let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
    assert_eq!(ids, vec!["c"]);
    let candidates = [
      candidate("a", 1, false, now),
      candidate("b", 2, false, now),
      candidate("c", 3, false, now),
      candidate("protected-oldest", 4, true, now),
    ];
    let doomed = plan_archive(&candidates, &policy(None, Some(2)), now);
    let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
    assert_eq!(ids, vec!["c"]);
  }

  #[test]
  fn count_rule_under_the_cap_archives_nothing() {
    let now = SystemTime::now();
    let candidates = [
      candidate("a", 100, false, now),
      candidate("b", 200, false, now),
    ];
    let doomed = plan_archive(&candidates, &policy(None, Some(5)), now);
    assert_eq!(doomed.len(), 0);
  }

  #[test]
  fn both_rules_union_without_duplicates() {
    let now = SystemTime::now();
    let candidates = [
      candidate("a", 0, false, now),
      candidate("b", 29, false, now),
      candidate("old", 31, false, now),
    ];
    let doomed = plan_archive(&candidates, &policy(Some(30), Some(1)), now);
    let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
    assert_eq!(ids, vec!["old", "b"]);
  }

  #[test]
  fn sweep_moves_doomed_sessions_and_keeps_the_rest() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sessions = dir.path().join("sessions");
    let archive = dir.path().join("archive");
    fs::create_dir_all(&sessions).expect("sessions dir");
    let fresh = write_session(&sessions, "11111111-1111-1111-1111-111111111111");
    let old = write_session(&sessions, "22222222-2222-2222-2222-222222222222");
    set_mtime_days_ago(&old, 40);
    fs::write(sessions.join("junk.jsonl"), "not a session").expect("junk");

    let doomed = sweep_sessions(
      &sessions,
      &archive,
      &HashSet::new(),
      &policy(Some(30), None),
      SystemTime::now(),
    )
    .expect("sweep");
    assert_eq!(doomed, vec!["22222222-2222-2222-2222-222222222222"]);
    assert!(fresh.is_file(), "fresh session stays");
    assert!(sessions.join("junk.jsonl").is_file(), "junk stays");
    let archived_file = archive.join(session_file_name("22222222-2222-2222-2222-222222222222"));
    assert!(archived_file.is_file(), "aged session archived");
    assert!(!old.is_file(), "aged session left the sessions dir");
  }

  #[test]
  fn sweep_with_both_rules_off_is_a_noop() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sessions = dir.path().join("sessions");
    fs::create_dir_all(&sessions).expect("sessions dir");
    let old = write_session(&sessions, "33333333-3333-3333-3333-333333333333");
    set_mtime_days_ago(&old, 400);
    let doomed = sweep_sessions(
      &sessions,
      &dir.path().join("archive"),
      &HashSet::new(),
      &policy(None, None),
      SystemTime::now(),
    )
    .expect("sweep");
    assert_eq!(doomed.len(), 0);
    assert!(old.is_file());
  }

  #[test]
  fn restore_round_trips_an_archived_session() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sessions = dir.path().join("sessions");
    let archive = dir.path().join("archive");
    fs::create_dir_all(&archive).expect("archive dir");
    let id = "44444444-4444-4444-4444-444444444444";
    let archived = write_session(&archive, id);
    let restored = restore_session(&archive, &sessions, id).expect("restore");
    assert!(restored.is_file());
    assert!(sessions.join(session_file_name(id)).is_file());
    assert!(!archived.is_file(), "left the archive");
    assert!(restore_session(&archive, &sessions, id).is_err());
    assert!(restore_session(&archive, &sessions, "missing").is_err());
  }

  #[test]
  fn a_durable_storage_archives_with_its_imported_file_and_restores() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sessions = dir.path().join("sessions");
    let archive = dir.path().join("archive");
    let id = "55555555-5555-5555-5555-555555555555";
    let storage = sessions.join(id);
    fs::create_dir_all(&storage).expect("storage dir");
    fs::write(storage.join("main.jsonl"), "{}\n").expect("commit log");
    let legacy = write_session(&sessions, id);
    set_mtime_days_ago(&storage.join("main.jsonl"), 40);
    let doomed = sweep_sessions(
      &sessions,
      &archive,
      &HashSet::new(),
      &policy(Some(30), None),
      SystemTime::now(),
    )
    .expect("sweep");
    assert_eq!(doomed, vec![id]);
    assert!(
      archive.join(id).join("main.jsonl").is_file(),
      "storage archived"
    );
    assert!(
      archive.join(session_file_name(id)).is_file(),
      "import source archived"
    );
    assert!(
      !storage.exists() && !legacy.exists(),
      "both left the sessions dir"
    );

    let restored = restore_session(&archive, &sessions, id).expect("restore");
    assert_eq!(restored, storage);
    assert!(storage.join("main.jsonl").is_file() && legacy.is_file());
    assert!(!archive.join(id).exists(), "left the archive");
  }

  #[test]
  fn a_header_id_that_is_not_one_path_component_never_drives_a_move() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sessions = dir.path().join("sessions");
    let agent = dir.path().join("agent");
    let archive = agent.join("archive");
    fs::create_dir_all(&sessions).expect("sessions dir");
    fs::create_dir_all(&archive).expect("archive dir");
    let mut crafted = Vec::new();
    for (file, id) in [("climb.jsonl", "../escaped"), ("nul.jsonl", "a\0b")] {
      let path = sessions.join(file);
      let header = serde_json::json!({
          "type": "session",
          "id": id,
          "cwd": "/work",
          "timestamp": "2026-01-01T00:00:00.000Z",
      });
      fs::write(&path, format!("{header}\n")).expect("crafted session");
      set_mtime_days_ago(&path, 40);
      crafted.push(path);
    }
    let doomed = sweep_sessions(
      &sessions,
      &archive,
      &HashSet::new(),
      &policy(Some(30), None),
      SystemTime::now(),
    )
    .expect("sweep");
    assert_eq!(doomed, Vec::<String>::new());
    assert!(crafted.iter().all(|path| path.is_file()), "nothing moved");
    assert!(!agent.join("escaped.jsonl").exists());

    let outside = agent.join("outside.jsonl");
    fs::copy(&crafted[0], &outside).expect("outside file");
    let error = restore_session(&archive, &sessions, "../outside").expect_err("refused");
    assert_eq!(error.to_string(), r#"invalid session id "../outside""#);
    assert!(outside.is_file(), "the outside file stays put");
    assert!(!dir.path().join("outside.jsonl").exists());
  }

  fn write_session(dir: &Path, id: &str) -> PathBuf {
    let path = dir.join(session_file_name(id));
    let header = serde_json::json!({
        "type": "session",
        "id": id,
        "cwd": "/work",
        "timestamp": "2026-01-01T00:00:00.000Z",
    });
    fs::write(&path, format!("{header}\n")).expect("write session");
    path
  }

  fn set_mtime_days_ago(path: &Path, days: u64) {
    let mtime = filetime::FileTime::from_unix_time((days * 24 * 60 * 60) as i64, 0);
    filetime::set_file_mtime(path, mtime).expect("set mtime");
  }
}
