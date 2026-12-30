mod assign;
mod budget;
mod commands;
mod depth;
mod host;
mod notice;
pub mod parent_notice;
mod pause;
mod progress;
mod registry;
mod rename;
mod requests;
mod spawn;
mod task;
mod tree;
mod watch;
mod wire;
mod work;
mod work_list;
mod worker;
mod worker_queue;

pub use budget::{reconcile, relend};
pub use pause::{PauseView, RunPause, Wake};
pub use worker::{
  list_workers, pause_own_tree, pause_workers, watch_workers, worker_session_command,
  WorkerUpdates, WORKER_ASSIGN, WORKER_FORWARD, WORKER_STATUS,
};
pub(crate) use worker_queue::dispatch_queued;

#[cfg(test)]
mod tests;

use std::{path::PathBuf, sync::Arc};

use eukhe_ai::models::Models;
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::Extension;

pub use commands::{
  cancel_child, cancel_tree, delete_inactive_child, find_child, list_children, mark_child_replied,
  DeleteChildOutcome, RlmChildRecord,
};
pub use depth::{read_max_depth_override, set_max_depth_override};
pub use host::{
  ChildMessageKind, HandbackChecks, NoRlmChildren, PauseAction, RlmChildActivityKind,
  RlmChildCancelRequest, RlmChildCheckRequest, RlmChildCommandRequest, RlmChildDeleteRequest,
  RlmChildHandback, RlmChildHandbackRequest, RlmChildIdentity, RlmChildListing,
  RlmChildObservation, RlmChildOutcome, RlmChildPauseRequest, RlmChildPromptRequest,
  RlmChildRunState, RlmChildSession, RlmChildSpawnRequest, RlmChildVerdict, RlmChildWaitRequest,
  RlmHostFuture, RlmRenameRequest, RlmRenameTarget, RlmSubagentHost, RLM_CHILD_ANSWER_MAX_BYTES,
};
pub(super) use registry::tx_children;
pub(crate) use registry::{child_activity, children_verdicts, ChildActivity};
pub use registry::{
  has_unsettled_children, unsettled_child_tasks, unsettled_children, UnsettledChildren,
};
#[cfg(test)]
pub(crate) use registry::{tx_put_row, ChildRow, ChildRun};
pub use wire::{
  RlmChildResult, RlmDeleteSubagentResult, RlmSpawnHandle, RlmSubagentActivity, RlmSubagentEntry,
};
pub use work::WorkLedger;
pub use work_list::{items_account, ItemAccount, ItemMark};

use crate::budget::BudgetGate;
use crate::session::deps::{
  HarnessCell, HostDeps, HostRequestRegistry, ProgressNoteSink, SessionClosing, SessionShape,
};
use crate::session::observe::semantic_edges::SemanticEdgeRecorder;
use crate::session::settings::EukheSettings;
use task::{child_task, ChildTask, ChildrenServices};
pub(crate) use task::{report_step, Fate, ReportStep};
pub(crate) use tree::place_of;
pub use tree::root_place;

pub const EXTENSION_NAME: &str = "eukhe.children";

pub(crate) struct Children {
  services: Arc<ChildrenServices>,
  has_runtime: bool,
  task: ChildTask,
  harness: HarnessCell,
  models: Models,
  progress_note: Option<ProgressNoteSink>,
  shape: SessionShape,
  pause: Arc<RunPause>,
}

pub(crate) struct ChildrenConfig {
  pub(crate) host: Option<Arc<dyn RlmSubagentHost>>,
  pub(crate) parent_session_id: String,
  pub(crate) cwd: PathBuf,
  pub(crate) rlm_depth: u32,
  pub(crate) rlm_max_depth: u32,
  pub(crate) harness: HarnessCell,
  pub(crate) models: Models,
  pub(crate) semantic_edges: Option<Arc<SemanticEdgeRecorder>>,
  pub(crate) progress_note: Option<ProgressNoteSink>,
  pub(crate) settings: Arc<EukheSettings>,
  pub(crate) closing: SessionClosing,
  pub(crate) shape: SessionShape,
  pub(crate) pause: Arc<RunPause>,
  pub(crate) place: Option<eukhe_types::daemon::agent_tree::TreePlace>,
  pub(crate) budget: Arc<BudgetGate>,
  pub(crate) checks: tokio::sync::broadcast::Sender<eukhe_types::daemon::agent_tree::CheckProgress>,
}

impl Children {
  pub(crate) fn new(config: ChildrenConfig) -> Arc<Self> {
    let has_runtime = config.host.is_some();
    let services = Arc::new(ChildrenServices {
      host: config.host.unwrap_or_else(|| Arc::new(NoRlmChildren)),
      parent_session_id: config.parent_session_id,
      cwd: config.cwd,
      rlm_depth: config.rlm_depth,
      rlm_max_depth: config.rlm_max_depth,
      semantic_edges: config.semantic_edges,
      closing: config.closing,
      settings: config.settings,
      budget: config.budget,
      checks: config.checks,
      polled: std::sync::Mutex::default(),
      harness: config.harness.clone(),
      place: config.place,
    });
    let task = child_task(&services);
    Arc::new(Self {
      services,
      has_runtime,
      task,
      harness: config.harness,
      models: config.models,
      progress_note: config.progress_note,
      shape: config.shape,
      pause: config.pause,
    })
  }

  pub(crate) fn install(self: &Arc<Self>, host_requests: &HostRequestRegistry) -> Arc<Extension> {
    requests::register(host_requests, self);
    let tools = match self.shape {
      SessionShape::Main => worker::worker_tools(self),
      SessionShape::Single => Vec::new(),
    };
    define_extension(Extension {
      tasks: vec![self.task.erase()],
      tools,
      hooks: pause::pause_hooks(&self.pause),
      ..Extension::named(EXTENSION_NAME)
    })
  }
}

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  Children::new(ChildrenConfig {
    host: deps.children.clone(),
    parent_session_id: deps.session_id.clone(),
    cwd: deps.cwd.clone(),
    rlm_depth: deps.role.rlm_depth,
    rlm_max_depth: deps.role.rlm_max_depth,
    harness: deps.harness.clone(),
    models: deps.models.clone(),
    semantic_edges: Some(Arc::clone(&deps.semantic_edges)),
    progress_note: deps.progress_note.clone(),
    settings: Arc::clone(&deps.settings),
    closing: deps.closing.clone(),
    shape: deps.shape,
    pause: Arc::clone(&deps.run_pause),
    place: tree::place_of(&deps.role, deps.shape),
    budget: Arc::clone(&deps.budget),
    checks: deps.checks.clone(),
  })
  .install(&deps.host_requests)
}
