use serde_json::Value;

use super::durable_host::bridge::QueuedInput;
use super::durable_host::{DurableView, ShownView};
use eukhe_types::daemon::SessionActionSnapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeKind {
  TopLevel,
  Subagent,
}

impl RuntimeKind {
  pub(crate) fn as_str(self) -> &'static str {
    match self {
      Self::TopLevel => "top-level",
      Self::Subagent => "subagent",
    }
  }
}

pub(crate) struct SessionCore {
  pub(crate) active_session_id: String,
  pub(crate) generation: String,
  pub(crate) last_event_sequence: u64,
  pub(crate) created: bool,
  pub(crate) session_id: String,
  pub(crate) session_dir: Option<std::path::PathBuf>,
  pub(crate) session_name: Option<String>,
  pub(crate) anthropic_warning_shown: bool,
  pub(crate) created_at: Option<String>,
  pub(crate) budget: Option<eukhe_types::budget::BudgetReport>,
  pub(crate) budget_epoch: u64,
  pub(crate) view: Option<ShownView>,
  pub(crate) durable: Option<DurableView>,
  pub(crate) suspended: Vec<QueuedInput>,
  pub(crate) held: Vec<QueuedInput>,
  pub(crate) withdrawn_gate: std::sync::Arc<eukhe_core::session::submission::withdrawn::InputGate>,
  pub(crate) input_pauses: crate::session_input_pause::InputPauseTable,
  pub(crate) prompt_admissions: crate::prompt_admission::WorkerAdmissions,

  pub(crate) cwd: String,
  pub(crate) attached_client_ids: Vec<String>,
  pub(crate) editor_client_ids: Vec<String>,
  pub(crate) pinned_client_ids: Vec<String>,
  pub(crate) shutdown_requested: bool,
  pub(crate) last_activity_ms: u64,
  pub(crate) left_at_ms: Option<u64>,
  pub(crate) last_action_snapshot: Option<SessionActionSnapshot>,
  pub(crate) rlm_depth: u32,
  pub(crate) runtime_kind: RuntimeKind,
  pub(crate) rlm_child_id: Option<String>,
  pub(crate) parent_active_session_id: Option<String>,
  pub(crate) parent_session_id: Option<String>,
  pub(crate) parent_session_path: Option<String>,
  pub(crate) tree: Option<eukhe_types::daemon::agent_tree::TreePlace>,
  pub(crate) child_script: Option<String>,
  pub(crate) service_tier: Option<eukhe_types::ai::ServiceTier>,
  pub(crate) active_service_tier: Option<eukhe_types::ai::ServiceTier>,
  pub(crate) scoped_models: std::sync::Arc<[Value]>,
  pub(crate) prompt: eukhe_core::session::PromptConfig,
  pub(crate) progress_note: Option<super::summary::TimedNote>,
  pub(crate) work_ledger: eukhe_core::orchestration::children::WorkLedger,
  pub(crate) model_admission: Option<eukhe_types::daemon::agent_roster::ModelAdmission>,
  pub(crate) waiting_on: Option<eukhe_types::daemon::WaitingOn>,
  pub(crate) pending_child_reports: Option<u32>,
  pub(crate) run_gate: super::run_gate::RunGate,
}

impl SessionCore {
  pub(crate) fn new(active_session_id: String) -> Self {
    SessionCore {
      active_session_id,
      generation: crate::util::new_display_id(),
      last_event_sequence: 0,
      created: false,
      session_id: String::new(),
      session_dir: None,
      session_name: None,
      anthropic_warning_shown: false,
      created_at: None,
      budget: None,
      budget_epoch: 0,
      cwd: String::new(),
      view: None,
      durable: None,
      suspended: Vec::new(),
      held: Vec::new(),
      withdrawn_gate: std::sync::Arc::default(),
      input_pauses: crate::session_input_pause::InputPauseTable::new(),
      prompt_admissions: crate::prompt_admission::WorkerAdmissions::new(),
      attached_client_ids: Vec::new(),
      editor_client_ids: Vec::new(),
      pinned_client_ids: Vec::new(),
      shutdown_requested: false,
      last_activity_ms: 0,
      left_at_ms: None,
      last_action_snapshot: Some(SessionActionSnapshot::default()),
      rlm_depth: 0,
      runtime_kind: RuntimeKind::TopLevel,
      rlm_child_id: None,
      parent_active_session_id: None,
      parent_session_id: None,
      parent_session_path: None,
      tree: None,
      child_script: None,
      service_tier: None,
      active_service_tier: None,
      scoped_models: std::sync::Arc::default(),
      prompt: eukhe_core::session::PromptConfig::default(),
      progress_note: None,
      work_ledger: eukhe_core::orchestration::children::WorkLedger::default(),
      model_admission: None,
      waiting_on: None,
      pending_child_reports: None,
      run_gate: super::run_gate::RunGate::default(),
    }
  }

  pub(super) fn reset_activity(&mut self) {
    self.run_gate.clear_child_submission();
    self.progress_note = None;
    self.work_ledger = eukhe_core::orchestration::children::WorkLedger::default();
    self.model_admission = None;
    self.waiting_on = None;
    self.pending_child_reports = None;
  }

  pub(crate) fn parent(&self) -> Option<String> {
    self
      .parent_session_id
      .clone()
      .or_else(|| self.parent_active_session_id.clone())
  }

  pub(crate) fn note_waiting_on(
    &mut self,
    read: Result<
      super::summary::BackgroundActivity,
      eukhe_core::session::pending::PendingWorkError,
    >,
  ) {
    (read).map_or_else(
      |error| tracing::warn!(%error, "the summary keeps its last waitingOn"),
      |activity| {
        self.waiting_on = activity.waiting_on;
        self.pending_child_reports = activity.pending_child_reports;
      },
    );
  }

  pub(crate) fn is_busy(&self) -> bool {
    self.durable.as_ref().is_some_and(DurableView::run_live)
  }

  pub(crate) fn is_compacting(&self) -> bool {
    self
      .view
      .as_ref()
      .is_some_and(|view| view.translator.mirror().is_compacting())
  }

  pub(crate) fn work(&self) -> crate::hosting::work_gate::Work {
    let queued = self
      .view
      .as_ref()
      .is_some_and(|view| !view.inbox.is_empty());
    if self.is_busy() || self.is_compacting() || queued {
      crate::hosting::work_gate::Work::Ongoing
    } else {
      crate::hosting::work_gate::Work::Idle
    }
  }

  pub(crate) fn shown_work(&self) -> crate::hosting::work_gate::Work {
    if self.run_gate.admitted() {
      crate::hosting::work_gate::Work::Ongoing
    } else {
      self.work()
    }
  }

  pub(super) fn queued(&self) -> impl Iterator<Item = &QueuedInput> {
    self
      .view
      .iter()
      .flat_map(|view| &view.inbox)
      .chain(&self.suspended)
      .chain(&self.held)
  }

  pub(crate) fn matches_expected_session(&self, payload: &Value) -> bool {
    if payload["expectedSessionId"].as_str() != Some(self.session_id.as_str()) {
      return false;
    }
    match (
      payload.get("expectedSessionFile"),
      self.session_dir.as_deref(),
    ) {
      (Some(Value::String(file)), Some(actual)) => {
        let expected = std::path::Path::new(file);
        expected == actual
          || crate::lease::canonical_session_path(expected)
            == crate::lease::canonical_session_path(actual)
      }
      (None | Some(Value::Null), None) => true,
      _ => false,
    }
  }

  pub(crate) fn session_file(&self) -> Option<String> {
    self
      .session_dir
      .as_ref()
      .map(|dir| dir.to_string_lossy().into_owned())
  }

  #[cfg(test)]
  pub(crate) fn test_core(cwd: String) -> Self {
    let mut core = SessionCore::new("test-session".to_string());
    core.created = true;
    core.cwd = cwd;
    core
  }
}
