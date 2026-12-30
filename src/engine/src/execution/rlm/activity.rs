use eukhe_chord::context::Context;
use eukhe_durable::harness::Conversation;
use eukhe_durable::types::ConversationId;
use eukhe_types::daemon::KERNEL_NOT_RUNNING_MESSAGE;
use serde_json::Value;

use super::factory::{
  FactoryActivityAction, FactoryActivityRequest, FactoryHost, FactoryHostConfig,
};
use crate::execution::kernel::manager::ReplKernelManager;
use crate::orchestration::refinement::{get_global_harness_state_dir, get_local_harness_state_dir};
use crate::session::HostDeps;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BashActivityAction {
  List,
  Tail,
  Kill,
}

const ACTION_NAMES: [&str; 3] = ["list", "tail", "kill"];

impl BashActivityAction {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    ACTION_NAMES[self as usize]
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashActivityRequest {
  pub action: BashActivityAction,
  pub activity_id: Option<String>,
  pub lines: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum KernelActivityError {
  #[error("{KERNEL_NOT_RUNNING_MESSAGE}")]
  NotRunning,
  #[error("{0:#}")]
  Failed(anyhow::Error),
}

fn running_manager(
  deps: &HostDeps,
  conversation: ConversationId,
) -> Result<ReplKernelManager, KernelActivityError> {
  deps
    .rlm_kernels
    .get()
    .and_then(std::sync::Weak::upgrade)
    .and_then(|pool| pool.existing(conversation))
    .and_then(|kernel| kernel.provisioner.manager())
    .ok_or(KernelActivityError::NotRunning)
}

#[must_use]
pub fn kernel_background_jobs(deps: &HostDeps, conversation: ConversationId) -> usize {
  running_manager(deps, conversation).map_or(0, |manager| manager.background_job_count())
}

pub async fn kernel_job_progress(deps: &HostDeps, conversation: ConversationId) -> u64 {
  if let Ok(manager) = running_manager(deps, conversation) {
    manager.job_output_progress().await
  } else {
    0
  }
}

pub async fn kernel_background_jobs_settled(deps: &HostDeps, conversation: ConversationId) {
  if let Ok(manager) = running_manager(deps, conversation) {
    manager.background_jobs_settled().await;
  }
}

pub async fn release_settled_kernel(deps: &HostDeps, conversation: ConversationId) -> bool {
  if let Some(pool) = deps.rlm_kernels.get().and_then(std::sync::Weak::upgrade) {
    pool.release(conversation).await
  } else {
    false
  }
}

pub async fn transfer_kernel(deps: &HostDeps, from: ConversationId, to: ConversationId) -> bool {
  if let Some(pool) = deps.rlm_kernels.get().and_then(std::sync::Weak::upgrade) {
    pool.transfer(from, to).await
  } else {
    false
  }
}

fn classify(error: anyhow::Error) -> KernelActivityError {
  if error.to_string() == KERNEL_NOT_RUNNING_MESSAGE {
    KernelActivityError::NotRunning
  } else {
    KernelActivityError::Failed(error)
  }
}

/// # Errors
pub async fn kernel_bash_activity(
  deps: &HostDeps,
  conversation: ConversationId,
  request: BashActivityRequest,
) -> Result<Value, KernelActivityError> {
  let manager = running_manager(deps, conversation)?;
  manager
    .bash_activity(
      request.action.as_str(),
      request.activity_id.as_deref(),
      request.lines,
    )
    .await
    .map_err(classify)
}

/// # Errors
pub async fn kernel_factory_activity(
  deps: &HostDeps,
  conversation: &Conversation,
  request: FactoryActivityRequest,
  cx: &Context,
) -> Result<Value, KernelActivityError> {
  if request.action == FactoryActivityAction::Run {
    let Some(spec_id) = request.spec_id.clone() else {
      return Err(::core::convert::Into::into({
        KernelActivityError::Failed(anyhow::anyhow!("factory activity run requires specId"))
      }));
    };
    let host = factory_host(deps, conversation, cx)
      .await
      .map_err(KernelActivityError::Failed)?;
    tokio::task::spawn_blocking(move || host.preflight_run(&spec_id))
      .await
      .map_err(|join| {
        KernelActivityError::Failed(anyhow::anyhow!("factory run preflight join failed: {join}"))
      })?
      .map_err(KernelActivityError::Failed)?;
  }
  let manager = running_manager(deps, conversation.id())?;
  manager
    .factory_activity(
      request.action.as_str(),
      request.run_id.as_deref(),
      request.spec_id.as_deref(),
      request.timeout_ms,
    )
    .await
    .map_err(classify)
}

async fn factory_host(
  deps: &HostDeps,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<FactoryHost> {
  let agent = conversation.agent(cx).await?;
  let session_model = agent
    .model
    .as_ref()
    .and_then(|model| deps.models.get_model(&model.provider, &model.model_id));
  Ok(FactoryHost::new(FactoryHostConfig {
    agent_dir: deps.agent_dir.clone(),
    global_harness_dir: get_global_harness_state_dir(&deps.agent_dir),
    local_harness_dir: get_local_harness_state_dir(deps.storage_dir.as_deref()),
    session_model,
    allowed_models: deps.settings.manager().get_allowed_models(),
  }))
}
