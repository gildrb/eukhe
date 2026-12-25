use eukhe_chord::context::Context;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::ConversationId;
use eukhe_types::job::JobId;

use super::children::unsettled_child_tasks;
use super::deps::HostDeps;
use super::jobs::{Job, JobKind};
use super::rlm::kernel_background_jobs;
use super::workflow::unsettled_run_tasks;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingJob {
  pub id: JobId,
  pub kind: JobKind,
  pub label: String,
  pub started_at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingWork {
  pub jobs: Vec<PendingJob>,
  pub held_results: bool,
  pub kernel_jobs: usize,
  pub children: usize,
  pub workflow_runs: usize,
}

impl PendingWork {
  #[must_use]
  pub fn is_none(&self) -> bool {
    self.jobs.is_empty()
      && !self.held_results
      && self.kernel_jobs == 0
      && self.children == 0
      && self.workflow_runs == 0
  }
}

#[derive(Debug, thiserror::Error)]
pub enum PendingWorkError {
  #[error("cannot read the conversation's pending work: {0}")]
  Read(#[from] SessionError),
}

/// # Errors
pub async fn pending_work(
  deps: &HostDeps,
  harness: &Harness,
  conversation: ConversationId,
  cx: &Context,
) -> Result<PendingWork, PendingWorkError> {
  let jobs = deps
    .jobs
    .agent_jobs()
    .into_iter()
    .filter(Job::is_running)
    .map(|job| PendingJob {
      id: job.id().clone(),
      kind: job.kind(),
      label: job.label().to_owned(),
      started_at_ms: job.started_at_ms(),
    })
    .collect();
  let held_results = deps.jobs.pending_work();
  let children = unsettled_child_tasks(harness, conversation, cx)
    .await?
    .len();
  let workflow_runs = unsettled_run_tasks(harness, conversation, cx).await?.len();
  Ok(PendingWork {
    jobs,
    held_results,
    kernel_jobs: kernel_background_jobs(deps, conversation),
    children,
    workflow_runs,
  })
}
