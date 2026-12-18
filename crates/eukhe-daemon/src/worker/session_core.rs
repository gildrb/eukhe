//! The live session's state block: the event sequence, the shown
//! conversation's view (the durable event mirror the attach snapshot and
//! the summaries read), and the worker-side session identity. Every access
//! is through the core mutex; the event bridge emits under it, so the
//! sequence and the view always advance together.

use serde_json::Value;

use super::durable_host::bridge::QueuedInput;
use super::durable_host::{DurableView, ShownView};
use eukhe_types::daemon::SessionActionSnapshot;

/// A session's runtime kind (summary `runtimeKind`).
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
    /// The per-process event generation (resume cursors from another
    /// process replay from the snapshot).
    pub(crate) generation: String,
    pub(crate) last_event_sequence: u64,
    pub(crate) created: bool,
    /// The durable session id (`UUIDv7`); empty before `create`.
    pub(crate) session_id: String,
    /// The durable storage directory; `None` for `noSession` sessions.
    pub(crate) session_dir: Option<std::path::PathBuf>,
    /// The session name (`eukhe.daemon.session` doc mirror).
    pub(crate) session_name: Option<String>,
    /// Whether the Anthropic subscription warning was shown (doc mirror).
    pub(crate) anthropic_warning_shown: bool,
    /// When the session was created here (ISO), for the summary.
    pub(crate) created_at: Option<String>,
    /// The session's budget as the last `budget_update` carried it (the
    /// attach snapshot's `state.budget`); `None` without a budget.
    pub(crate) budget: Option<eukhe_types::budget::BudgetReport>,
    /// Which budget forwarder writes `budget`: each follow of a session's
    /// budget takes the next number, and a forwarder of an earlier one
    /// stops.
    pub(crate) budget_epoch: u64,
    /// The shown conversation's event mirror; `None` before `create`.
    pub(crate) view: Option<ShownView>,
    /// The shown conversation's durable view, installed with `view`: the
    /// lifecycle truth busy derives from; `None` before `create`.
    pub(crate) durable: Option<DurableView>,
    /// Inputs an `abort` withdrew from the inbox: they stay visible in the
    /// queue and resubmit on `resume_queue` (or the next steered prompt),
    /// like the TS suspended session-input pump. Durable: the
    /// `eukhe.daemon.suspended` document on the main conversation; this
    /// field is its cache.
    pub(crate) suspended: Vec<QueuedInput>,
    /// Admissions an input-pause lease holds (never submitted: the pause
    /// keeps them out of the run; the release resubmits them). Durable
    /// with `suspended`.
    pub(crate) held: Vec<QueuedInput>,
    /// The withdrawn-input store's mutation gate: every durable
    /// `eukhe.daemon.suspended` exchange (read, document write, cache
    /// install) holds it, so concurrent mutations cannot lose one
    /// another's writes. Lives on the core (not the worker) because the
    /// scheduler's fire hooks mutate the store with only the core.
    pub(crate) withdrawn_gate: std::sync::Arc<tokio::sync::Mutex<()>>,

    pub(crate) cwd: String,
    pub(crate) attached_client_ids: Vec<String>,
    /// The attached clients that attached with the `editor_permission`
    /// capability (an ACP editor; a subset of `attached_client_ids`): a
    /// root session asks them before each irreversible effect.
    pub(crate) editor_client_ids: Vec<String>,
    pub(crate) shutdown_requested: bool,
    /// The wall-clock ms of this session's last activity (run end);
    /// zero before any.
    pub(crate) last_activity_ms: u64,
    /// The wall-clock ms its last attached client left the session for
    /// another one (a `detach` with reason `switch`); cleared by the
    /// next attach. Such a session's idle window is the short left grace.
    pub(crate) left_at_ms: Option<u64>,
    /// The last broadcast queue snapshot: `session_action_update` fires
    /// only when the projection changed.
    pub(crate) last_action_snapshot: Option<SessionActionSnapshot>,
    /// This session's RLM recursion depth (children run at depth + 1).
    pub(crate) rlm_depth: u32,
    /// Summary `runtimeKind`.
    pub(crate) runtime_kind: RuntimeKind,
    /// The subagent runtime identity (create `runtimeMetadata`).
    pub(crate) rlm_child_id: Option<String>,
    pub(crate) parent_active_session_id: Option<String>,
    pub(crate) parent_session_id: Option<String>,
    /// The parent's session file (create `parentSessionPath`): the
    /// subagent's file-bound parent edge (summary `parentSessionPath`).
    pub(crate) parent_session_path: Option<String>,
    /// The node's place in the agent tree (create `runtimeMetadata`).
    pub(crate) tree: Option<eukhe_types::daemon::agent_tree::TreePlace>,
    /// The create command's `childScript` (scripted RLM children).
    pub(crate) child_script: Option<String>,
    /// The service-tier preference (`None` = settings default "auto").
    pub(crate) service_tier: Option<eukhe_types::ai::ServiceTier>,
    /// The ACTIVE tier: the preference clamped to the current model.
    pub(crate) active_service_tier: Option<eukhe_types::ai::ServiceTier>,
    /// The scoped model list `{ model, thinkingLevel? }` the cycler uses.
    pub(crate) scoped_models: std::sync::Arc<[Value]>,
    /// The create command's prompt inputs (`systemPrompt`,
    /// `appendSystemPrompt`, `skills`, `promptTemplates`); a replacement
    /// session keeps them, like the TS runtime config.
    pub(crate) prompt: eukhe_core::durable::PromptConfig,
    /// The session's latest accepted `rlm.progress.note` (a roster `note`
    /// candidate); set by the session's progress-note sink.
    pub(crate) progress_note: Option<super::summary::TimedNote>,
    /// The distinct acts of the shown conversation and the accepted
    /// progress notes: the progress token `get_run_outcome` reports to a
    /// parent (rule H5) counts them, so a looping session shows none.
    pub(crate) work_ledger: eukhe_core::durable::children::WorkLedger,
    /// Where the session's model requests stand against their provider's
    /// admission limit (summary `admission`); set by the session's
    /// admission sink.
    pub(crate) model_admission: Option<eukhe_types::daemon::agent_roster::ModelAdmission>,
    /// The work the session waits on (summary `waitingOn`), as the last
    /// read of it found it ([`super::summary::read_waiting_on`]).
    pub(crate) waiting_on: Option<eukhe_types::daemon::WaitingOn>,
    /// The run-start gate an idle shutdown quiesces.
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
            withdrawn_gate: std::sync::Arc::new(tokio::sync::Mutex::new(())),
            attached_client_ids: Vec::new(),
            editor_client_ids: Vec::new(),
            shutdown_requested: false,
            last_activity_ms: 0,
            left_at_ms: None,
            // The empty projection: a fresh session's first empty snapshot
            // is not an update.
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
            prompt: eukhe_core::durable::PromptConfig::default(),
            progress_note: None,
            work_ledger: eukhe_core::durable::children::WorkLedger::default(),
            model_admission: None,
            waiting_on: None,
            run_gate: super::run_gate::RunGate::default(),
        }
    }

    /// The parent session's durable id, else its live id when the durable
    /// id has not been assigned yet.
    pub(crate) fn parent(&self) -> Option<String> {
        self.parent_session_id
            .clone()
            .or_else(|| self.parent_active_session_id.clone())
    }

    /// Keep one read of what the session waits on
    /// ([`super::summary::read_waiting_on`]); a failed read keeps the last
    /// one the summary showed.
    pub(crate) fn note_waiting_on(
        &mut self,
        read: Result<
            Option<eukhe_types::daemon::WaitingOn>,
            eukhe_core::durable::pending::PendingWorkError,
        >,
    ) {
        match read {
            Ok(waiting_on) => self.waiting_on = waiting_on,
            Err(error) => tracing::warn!(%error, "the summary keeps its last waitingOn"),
        }
    }

    /// A run is active on the shown conversation (its committed
    /// `pi.live.run`, on a usable Harness).
    pub(crate) fn is_busy(&self) -> bool {
        self.durable.as_ref().is_some_and(DurableView::run_live)
    }

    /// A compaction is running on the shown conversation.
    pub(crate) fn is_compacting(&self) -> bool {
        self.view
            .as_ref()
            .is_some_and(|view| view.translator.mirror().is_compacting())
    }

    /// The work the session holds: a run, a compaction, or a queued
    /// input is [`Work::Ongoing`](crate::work_gate::Work::Ongoing). An
    /// admitted run start counts even before its input is visible.
    pub(crate) fn work(&self) -> crate::work_gate::Work {
        let queued = self
            .view
            .as_ref()
            .is_some_and(|view| !view.inbox.is_empty());
        if self.is_busy() || self.is_compacting() || queued {
            crate::work_gate::Work::Ongoing
        } else {
            crate::work_gate::Work::Idle
        }
    }

    /// The work the session shows from the core alone: an admitted run
    /// start is ongoing whatever the view says, else [`Self::work`].
    pub(crate) fn shown_work(&self) -> crate::work_gate::Work {
        if self.run_gate.admitted() {
            crate::work_gate::Work::Ongoing
        } else {
            self.work()
        }
    }

    pub(super) fn queued(&self) -> impl Iterator<Item = &QueuedInput> {
        self.view
            .iter()
            .flat_map(|view| &view.inbox)
            .chain(&self.suspended)
            .chain(&self.held)
    }

    /// The session's storage path as the summaries report it
    /// (`sessionFile`): the durable storage directory.
    pub(crate) fn session_file(&self) -> Option<String> {
        self.session_dir
            .as_ref()
            .map(|dir| dir.to_string_lossy().into_owned())
    }

    /// A created session core for command modules' unit tests.
    #[cfg(test)]
    pub(crate) fn test_core(cwd: String) -> Self {
        let mut core = SessionCore::new("test-session".to_string());
        core.created = true;
        core.cwd = cwd;
        core
    }
}
