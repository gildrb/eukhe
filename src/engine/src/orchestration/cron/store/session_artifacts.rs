use std::path::{Path, PathBuf};

use super::state::read_jobs_state;
use super::{AgentCronJobStore, SESSION_SCHEDULED_JOBS_FILENAME};
use crate::orchestration::cron::AgentCronJob;

impl AgentCronJobStore {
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

#[must_use]
pub fn read_scheduled_jobs_artifact(path: &Path) -> Vec<AgentCronJob> {
  read_jobs_state(path).jobs
}

#[cfg(test)]
#[path = "session_artifacts_tests.rs"]
mod tests;
