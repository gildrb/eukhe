use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use eukhe_durable::harness::types::{SubmissionDraft, WriteSubmissionDraft};
use eukhe_durable::types::ConversationId;
use serde_json::{json, Value};

use super::jobs::CellJobs;
use super::CustomNotice;
use super::{skills_unavailable_notice, state_restore_notice};
use crate::execution::kernel::bootstrap::UnavailablePythonSkills;
use crate::execution::kernel::provisioner::{
  IpythonKernelProvisioner, IpythonKernelProvisionerOptions, RestoreCallback,
  UnavailableSkillsCallback,
};
use crate::execution::kernel::shared::{
  host_request_unavailable, HostHandlerFuture, HostRequestHandlers, HostRequestPayload,
  KeptCredentials, KernelHostDispatch, KernelHostRequest, KernelShutdownOptions,
};
use crate::execution::kernel::state_snapshot::{
  manifest_path_in, move_storage_snapshots, session_snapshots_dir, snapshot_path_in, RestoreResult,
};
use crate::execution::kernel::transport::{KernelTransport, HARNESS_STATE_ENV};
use crate::providers::auth::AUTH_FILE_NAME;
use crate::providers::mcp::McpServerConfig;
use crate::session::{HostCall, HostDeps};

const MCP_SETTLE_PER_SERVER_TIMEOUT_MS: u64 = 10_000;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub(crate) struct ConversationKernel {
  pub(crate) provisioner: IpythonKernelProvisioner,
  notices: Arc<Mutex<Vec<CustomNotice>>>,
  pub(crate) snapshot_dir: Option<PathBuf>,
  pub(crate) jobs: Arc<CellJobs>,
}

impl ConversationKernel {
  pub(crate) fn take_notices(&self) -> Vec<CustomNotice> {
    std::mem::take(&mut *lock(&self.notices))
  }
}

fn restored_notice(result: &RestoreResult) -> Option<CustomNotice> {
  let text = state_restore_notice::notice_content(result)?;
  Some(CustomNotice::new(
    state_restore_notice::IPYTHON_STATE_RESTORED_CUSTOM_TYPE,
    text,
    true,
    Some(json!({ "restored": !result.restored.is_empty() })),
  ))
}

pub(crate) fn session_env(deps: &HostDeps) -> HashMap<String, String> {
  let mut env = HashMap::with_capacity(3);
  env.insert(
    "EUKHE_CODING_AGENT_DIR".to_string(),
    deps.agent_dir.to_string_lossy().to_string(),
  );
  if deps.memory.is_some() {
    env.insert("EUKHE_CHAT_MEMORY".to_string(), "1".to_string());
  }
  if let Some((name, value)) = crate::orchestration::child_workspace::tool_env(&deps.cwd) {
    env.insert(name.to_string(), value);
  }
  env
}

pub(crate) struct KernelPool {
  deps: Weak<HostDeps>,
  kernels: Mutex<HashMap<ConversationId, ConversationKernel>>,
}

impl KernelPool {
  pub(crate) fn new(deps: &Arc<HostDeps>) -> Self {
    if let Some(storage) = &deps.storage_dir {
      if let Err(error) = move_storage_snapshots(&deps.agent_dir, storage) {
        tracing::warn!(
            %error,
            storage = %storage.display(),
            "kernel snapshots stay in the storage: the move to the work root failed"
        );
      }
    }
    Self {
      deps: Arc::downgrade(deps),
      kernels: Mutex::new(HashMap::new()),
    }
  }

  pub(crate) fn snapshot_dir(deps: &HostDeps, conversation_id: ConversationId) -> Option<PathBuf> {
    let storage = deps.storage_dir.as_ref()?;
    session_snapshots_dir(&deps.agent_dir, storage).map(|dir| dir.join(conversation_id.to_string()))
  }

  pub(crate) fn existing(&self, conversation_id: ConversationId) -> Option<ConversationKernel> {
    lock(&self.kernels).get(&conversation_id).cloned()
  }

  /// # Errors
  pub(crate) fn kernel(
    &self,
    conversation_id: ConversationId,
    cwd: PathBuf,
  ) -> anyhow::Result<ConversationKernel> {
    let mut kernels = lock(&self.kernels);
    if let Some(kernel) = kernels.get(&conversation_id) {
      return Ok(kernel.clone());
    }
    let Some(deps) = self.deps.upgrade() else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "the session is closed"
      )));
    };
    let snapshot_dir = Self::snapshot_dir(&deps, conversation_id);
    if let Some(dir) = &snapshot_dir {
      eukhe_platform::perms::create_dir_all_private(dir).map_err(|error| {
        anyhow::anyhow!("cannot create kernel directory {}: {error}", dir.display())
      })?;
    }
    let notices: Arc<Mutex<Vec<CustomNotice>>> = Arc::default();
    let on_restore: RestoreCallback = {
      let notices = Arc::clone(&notices);
      Arc::new(move |result: &RestoreResult| {
        lock(&notices).extend(restored_notice(result));
      })
    };
    let on_unavailable_skills: UnavailableSkillsCallback = {
      let notices = Arc::clone(&notices);
      Arc::new(move |errors: &UnavailablePythonSkills| {
        lock(&notices).push(skills_unavailable_notice::notice(errors));
      })
    };
    let mut env = session_env(&deps);
    env.insert(
      HARNESS_STATE_ENV.to_owned(),
      super::refine_harness_dir(&deps).map_or_default(|dir| dir.to_string_lossy().into_owned()),
    );
    env.insert("RLM_SESSION_DIR".to_owned(), String::new());
    let mut kept: Vec<String> = Vec::new();
    for integration in lock(deps.mcp.as_ref()).integrations().values() {
      match &integration.config {
        McpServerConfig::Http {
          bearer_token_env_var,
          ..
        } => kept.extend(bearer_token_env_var.iter().cloned()),
        McpServerConfig::Stdio { env, .. } => kept.extend(
          env
            .iter()
            .flat_map(HashMap::values)
            .filter_map(|reference| reference.env.clone()),
        ),
      }
    }
    let auth = std::fs::read_to_string(deps.agent_dir.join(AUTH_FILE_NAME))
      .ok()
      .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    if let Some(Value::Object(credentials)) = auth {
      kept.extend(
        credentials
          .iter()
          .filter(|(id, _)| id.starts_with("mcp:"))
          .filter_map(|(_, credential)| credential.get("key")?.as_str())
          .map(str::trim)
          .filter(|key| {
            !key.is_empty()
              && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
              && std::env::var_os(key).is_some()
          })
          .map(str::to_owned),
      );
    }
    let dispatch = Arc::new(RegistryDispatch {
      registry: deps.host_requests.clone(),
      extra: deps.extra_host_handlers.clone(),
    });
    let transport =
      KernelTransport::from_setting(deps.settings.manager().get_kernel_transport().as_ref())
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let provisioner = IpythonKernelProvisioner::new(
      cwd,
      IpythonKernelProvisionerOptions {
        python: deps.kernel_python.clone(),
        env,
        session_id: Some(deps.session_id.clone()),
        host_handlers: HostRequestHandlers::with_dispatch(dispatch),
        python_skills: deps.python_skills.clone(),
        snapshot_dir: snapshot_dir.clone(),
        on_restore: Some(on_restore),
        on_unavailable_skills: Some(on_unavailable_skills),
        transport,
        kept_credentials: KeptCredentials::new(kept),
        ..IpythonKernelProvisionerOptions::default()
      },
    );
    let kernel = ConversationKernel {
      provisioner,
      notices,
      snapshot_dir,
      jobs: Arc::default(),
    };
    kernels.insert(conversation_id, kernel.clone());
    Ok(kernel)
  }

  pub(crate) fn prewarm(self: &Arc<Self>, conversation_id: ConversationId) {
    let Some(deps) = self.deps.upgrade() else {
      return;
    };
    let configured = deps.prewarm_kernel && deps.role.is_root();
    let has_snapshot =
      Self::snapshot_dir(&deps, conversation_id).is_some_and(|dir| snapshot_path_in(&dir).exists());
    if !configured && !has_snapshot {
      return;
    }
    let Ok(kernel) = self.kernel(conversation_id, deps.cwd.clone()) else {
      return;
    };
    let servers = deps.generic_mcp_servers.clone();
    let harness = deps.harness.clone();
    drop(deps);
    tokio::spawn(async move {
      if kernel.provisioner.ensure(None, None).await.is_err() {
        return;
      }
      let cx = eukhe_chord::context::BACKGROUND_CONTEXT.clone();
      if let Some(harness) = harness.get() {
        for notice in kernel.take_notices() {
          if let Err(error) = submit_notice(&harness, conversation_id, &notice, &cx).await {
            tracing::warn!(%error, "kernel boot notice not delivered");
          }
        }
      }
      if let Some(manager) = kernel.provisioner.manager() {
        let _ = manager
          .mcp_tool_listing(&servers, MCP_SETTLE_PER_SERVER_TIMEOUT_MS)
          .await;
      }
    });
  }

  pub(crate) async fn dispose_all(&self) {
    let kernels: Vec<(ConversationId, ConversationKernel)> = lock(&self.kernels).drain().collect();
    for (conversation_id, kernel) in kernels {
      dispose(conversation_id, &kernel).await;
    }
  }

  pub(crate) async fn release(&self, conversation_id: ConversationId) -> bool {
    let Some(kernel) = lock(&self.kernels).remove(&conversation_id) else {
      return false;
    };
    dispose(conversation_id, &kernel).await;
    true
  }

  pub(crate) async fn transfer(&self, from: ConversationId, to: ConversationId) -> bool {
    if from == to {
      return lock(&self.kernels).contains_key(&from);
    }
    let displaced = {
      let mut kernels = lock(&self.kernels);
      let Some(kernel) = kernels.remove(&from) else {
        return false;
      };
      kernels.insert(to, kernel)
    };
    if let Some(displaced) = displaced {
      displaced
        .provisioner
        .dispose(Some(KernelShutdownOptions {
          snapshot: false,
          drain_host_requests: true,
        }))
        .await;
    }
    true
  }
}

async fn dispose(conversation_id: ConversationId, kernel: &ConversationKernel) {
  kernel
    .provisioner
    .dispose(Some(KernelShutdownOptions {
      snapshot: true,
      drain_host_requests: true,
    }))
    .await;
  let Some(written) = &kernel.snapshot_dir else {
    return;
  };
  let Some(owner) = written
    .parent()
    .map(|kernels| kernels.join(conversation_id.to_string()))
  else {
    return;
  };
  if owner == *written {
    return;
  }
  if let Err(error) = relocate_snapshot(written, &owner).await {
    tracing::warn!(
        %error,
        from = %written.display(),
        to = %owner.display(),
        "moving a kernel snapshot to its conversation failed"
    );
  }
}

async fn relocate_snapshot(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
  tokio::fs::DirBuilder::new()
    .recursive(true)
    .mode(eukhe_types::access::PRIVATE_DIR_MODE)
    .create(to)
    .await?;
  for (source, target) in [
    (snapshot_path_in(from), snapshot_path_in(to)),
    (manifest_path_in(from), manifest_path_in(to)),
  ] {
    match tokio::fs::rename(&source, &target).await {
      Ok(()) => {}
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
      Err(error) => return Err(error),
    }
  }
  Ok(())
}

#[tracing::instrument(skip_all)]
pub(crate) async fn submit_notice(
  harness: &eukhe_durable::harness::Harness,
  conversation_id: ConversationId,
  notice: &CustomNotice,
  cx: &eukhe_chord::context::Context,
) -> anyhow::Result<()> {
  let entry = notice.draft()?;
  let conversation = super::require_conversation(harness, conversation_id, cx).await?;
  conversation
    .submit(
      SubmissionDraft::Write(WriteSubmissionDraft {
        request_id: None,
        entry,
      }),
      cx,
    )
    .await?;
  Ok(())
}

struct RegistryDispatch {
  registry: crate::session::HostRequestRegistry,
  extra: Option<HostRequestHandlers>,
}

impl KernelHostDispatch for RegistryDispatch {
  fn dispatch(&self, request: KernelHostRequest) -> HostHandlerFuture {
    let KernelHostRequest {
      request_type,
      data,
      cell_source_code,
      call,
      signal,
    } = request;
    if let Some(handler) = self.registry.get(&request_type) {
      return handler(HostCall {
        data,
        cell_source_code,
        call,
        signal,
      });
    }
    if let Some(handler) = self
      .extra
      .as_ref()
      .and_then(|extra| extra.get(&request_type))
    {
      return handler(HostRequestPayload {
        data,
        cell_source_code: None,
      });
    }
    let error = host_request_unavailable(&request_type);
    Box::pin(async move { Err::<Value, _>(error) })
  }

  fn serves(&self, request_type: &str) -> bool {
    self.registry.get(request_type).is_some()
      || self
        .extra
        .as_ref()
        .is_some_and(|extra| extra.get(request_type).is_some())
  }
}
