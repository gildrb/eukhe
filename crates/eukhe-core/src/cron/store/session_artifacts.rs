use std::path::{Path, PathBuf};

use super::state::read_jobs_state;
use super::{AgentCronJobStore, SESSION_SCHEDULED_JOBS_FILENAME};
use crate::cron::AgentCronJob;

impl AgentCronJobStore {
  /// Register one session's artifact partition. Idempotent: re-registering
  /// the same directory is a no-op, so call sites can bind on every read.
  pub fn register_session_artifact(&self, session_id: &str, artifact_dir: &Path) -> bool {
    if self.file_path.is_some() {
      return false;
    }
    let path = artifact_dir.join(SESSION_SCHEDULED_JOBS_FILENAME);
    let mut files = self
      .session_artifact_files
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if files.get(session_id) == Some(&path) {
      return false;
    }
    files.insert(session_id.to_string(), path);
    true
  }

  /// Every registered `(session id, artifact file)` pair.
  pub fn session_artifacts(&self) -> Vec<(String, PathBuf)> {
    let files = self
      .session_artifact_files
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    files
      .iter()
      .map(|(id, path)| (id.clone(), path.clone()))
      .collect()
  }
}

/// Read one scheduled-jobs artifact file's job rows: an unlocked read-only
/// scan (the atomic rename means a reader never sees a torn file) shared by
/// the update-flow roster projection (heartbeat rows are a projection of
/// these files, never a separate write path) and the supervisor's boot
/// re-arm. A missing or unparseable file reads as no jobs.
#[must_use]
pub fn read_scheduled_jobs_artifact(path: &Path) -> Vec<AgentCronJob> {
  read_jobs_state(path).jobs
}

#[cfg(test)]
#[path = "session_artifacts_tests.rs"]
mod tests;
