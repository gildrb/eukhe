use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, Context, Result};
use eukhe_core::resources::settings::SessionArchivePolicy;
use eukhe_core::storage::SessionLocation;

use crate::lease::canonical_session_path;
use crate::session_store::session_file_name;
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
  let candidates = collect_candidates(sessions_dir, protected)?;
  let doomed = plan_archive(&candidates, policy, now);
  if doomed.is_empty() {
    return Ok(Vec::new());
  }
  fs::create_dir_all(archive_dir)
    .with_context(|| format!("create archive dir {}", archive_dir.display()))?;
  let mut archived = Vec::new();
  for candidate in doomed {
    let moves = session_moves(&candidate.path, &candidate.session_id, archive_dir)?;
    if moves.is_empty()
      || !SessionLocation::Durable(archive_dir.join(&candidate.session_id)).vacant()?
    {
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

fn session_moves(
  path: &Path,
  session_id: &str,
  target_dir: &Path,
) -> Result<Vec<(PathBuf, PathBuf)>> {
  let mut moves = Vec::with_capacity(2);
  match SessionLocation::from_path(path.to_owned()).movable()? {
    Some(SessionLocation::Durable(storage)) => {
      let legacy = storage.with_added_extension("jsonl");
      moves.push((storage, target_dir.join(session_id)));
      if legacy.is_file() {
        moves.push((legacy, target_dir.join(session_file_name(session_id))));
      }
    }
    Some(SessionLocation::Legacy(file)) => {
      moves.push((file, target_dir.join(session_file_name(session_id))));
    }
    None => {}
  }
  Ok(moves)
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
  let moves = session_moves(&archive_dir.join(session_id), session_id, sessions_dir)?;
  if moves.is_empty() {
    return Err(anyhow!(
      "archived session \"{session_id}\" not found in {}",
      archive_dir.display()
    ));
  }
  if !SessionLocation::Durable(sessions_dir.join(session_id)).vacant()? {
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

fn collect_candidates(
  sessions_dir: &Path,
  protected: &HashSet<PathBuf>,
) -> Result<Vec<SweepCandidate>> {
  let mut budget = crate::workspace::session_scan::CatalogBudget::new();
  let mut candidates = Vec::new();
  for (item, modified) in crate::workspace::session_scan::roster_items(sessions_dir)? {
    let (path, session_id) = match item {
      SessionLocation::Durable(path) => {
        let session_id = path
          .file_name()
          .unwrap_or_default()
          .to_string_lossy()
          .into_owned();
        (path, session_id)
      }
      SessionLocation::Legacy(path) => {
        let Some(header) = crate::session_store::read_session_header_checked(&path)? else {
          continue;
        };
        (path, header.id.as_ref().to_owned())
      }
    };
    budget.charge_bytes(
      path.capacity() + session_id.capacity() + std::mem::size_of::<SweepCandidate>(),
    )?;
    candidates.push(SweepCandidate {
      protected: protected.contains(&canonical_session_path(&path)),
      session_id,
      path,
      modified,
    });
  }
  Ok(candidates)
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
  let artifacts_dir = crate::workspace::context_tree_children::session_artifacts_dir(&agent_dir);
  let sweep = tokio::task::spawn_blocking(move || {
    eukhe_core::storage::sweep_stale_staging_dirs(&[&sessions_dir, &artifacts_dir])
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
  let settings = eukhe_core::resources::settings::SettingsManager::create(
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
  for job in crate::scheduling::scheduling_catalog::scan_scheduled_jobs(&agent_dir) {
    if job.status == eukhe_core::orchestration::cron::JobStatus::Active
      && !job.session_file.is_empty()
    {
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
mod tests;
