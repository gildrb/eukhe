//! The worker's client-visible surface: summaries, connection state, the
//! queue projection, the roster push, and the event emission family. Every
//! read comes from the shown conversation's event mirror on the core, so a
//! summary never waits on the Harness.

use std::time::Duration;

use super::durable_host::bridge::{QueuedMode, ShownView};
#[cfg(test)]
use super::durable_host::wire_messages::entry_wire_message;
use super::durable_host::wire_messages::{
  entry_has_wire_message, entry_model_message, entry_wire_timestamp, wire_message_counts,
};
use super::lifecycle::active_lifecycle;
use super::{
  create_daemon_event_meta, lock_core, AgentConnectionState, Arc, DaemonOutbound,
  DaemonSessionClosedReason, EventPump, Map, Mutex, OutboundFrame, Result, SessionActionSnapshot,
  SessionCore, SessionSlot, Value, Worker,
};
#[cfg(test)]
use crate::types::{message_role, MessageRole};

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::directors::run_left;
use eukhe_core::durable::jobs::JobKind;
use eukhe_core::durable::pending::{pending_work, PendingWorkError};
use eukhe_durable::entries::{ASSISTANT_ENTRY, COMPACTION_ENTRY, USER_ENTRY};
use eukhe_durable::harness::types::ModelRef;
use eukhe_durable::harness::usage::UsageState;
use eukhe_types::daemon::agent_tree::TreeStatus;
use eukhe_types::daemon::{
  CurrentTool, QueuedItem, QuotaPark, RetryWait, SessionEvent, WaitingJob, WaitingJobKind,
  WaitingOn,
};
use eukhe_types::pi_ai::{AssistantMessage, Message, Model, StopReason};
use serde_json::json;

use crate::session_usage::SessionUsageSummary;
use eukhe_types::daemon::SessionSummary;

/// Immutable records captured with the event sequence. The translator owns
/// invalidation; readers can finish the expensive projection without core.
#[derive(Debug)]
pub(crate) struct SummaryHistory {
  entries: Vec<Arc<eukhe_durable::types::EntryRecord>>,
  derived: std::sync::OnceLock<HistorySummary>,
  counts: std::sync::OnceLock<HistoryCounts>,
  context: std::sync::OnceLock<eukhe_durable::harness::types::ContextView>,
}

#[derive(Debug)]
struct HistoryCounts {
  counts: eukhe_core::session::window::WindowStats,
  compaction_count: u32,
}

#[derive(Debug)]
struct HistorySummary {
  first_message: Option<String>,
  last_timestamp_ms: Option<u64>,
  notes: NoteCandidates,
}

impl SummaryHistory {
  pub(crate) fn new(entries: Vec<Arc<eukhe_durable::types::EntryRecord>>) -> Self {
    Self {
      entries,
      derived: std::sync::OnceLock::new(),
      counts: std::sync::OnceLock::new(),
      context: std::sync::OnceLock::new(),
    }
  }

  fn derived(&self) -> &HistorySummary {
    self.derived.get_or_init(|| {
      let entries = self.entries.iter().map(AsRef::as_ref);
      HistorySummary {
        first_message: first_user_text(entries.clone()),
        last_timestamp_ms: entries
          .clone()
          .rev()
          .find_map(entry_wire_timestamp)
          .filter(|timestamp| *timestamp > 0),
        notes: history_note_candidates(entries),
      }
    })
  }

  fn counts(&self) -> &HistoryCounts {
    self.counts.get_or_init(|| HistoryCounts {
      counts: wire_message_counts(self.entries.iter().map(AsRef::as_ref)),
      compaction_count: u32::try_from(
        self
          .entries
          .iter()
          .filter(|entry| entry.kind == COMPACTION_ENTRY.kind())
          .count(),
      )
      .unwrap_or(u32::MAX),
    })
  }

  pub(crate) fn context_usage(&self, meter: &crate::state_getters::ContextMeter) -> Value {
    let view = self
      .context
      .get_or_init(|| eukhe_durable::harness::derive_view(&self.entries));
    crate::state_getters::context_usage(view, meter)
  }

  pub(crate) fn message_counts(&self) -> eukhe_core::session::window::WindowStats {
    self.counts().counts.clone()
  }
}

pub(crate) struct SummarySnapshot {
  summary: SessionSummary,
  history: Option<Arc<SummaryHistory>>,
  model: Option<Model>,
  runtime_kind: super::session_core::RuntimeKind,
  progress: Option<TimedNote>,
}

impl SummarySnapshot {
  pub(crate) fn finish(mut self) -> SessionSummary {
    if let Some(history) = &self.history {
      let derived = history.derived();
      self.summary.message_count =
        u32::try_from(history.counts().counts.total_messages).unwrap_or(u32::MAX);
      self
        .summary
        .first_message
        .clone_from(&derived.first_message);
      self.summary.last_activity_at = derived
        .last_timestamp_ms
        .map(crate::util::iso_from_unix_ms)
        .or_else(|| self.summary.created.clone());
      self
        .summary
        .modified
        .clone_from(&self.summary.last_activity_at);
      self.summary.note = roster_note_with_progress(&derived.notes, self.progress.as_ref());
      self.summary.context_usage = self
        .model
        .as_ref()
        .and_then(crate::state_getters::ContextMeter::of_model)
        .map(|meter| history.context_usage(&meter));
    }
    active_lifecycle(
      self.runtime_kind,
      self.summary.message_count == 0,
      self.summary.is_streaming,
    )
    .clone_into(&mut self.summary.lifecycle);
    self.summary
  }

  pub(crate) fn finish_connection(self, state: &mut AgentConnectionState) -> SessionSummary {
    state.compaction_count = self
      .history
      .as_ref()
      .map_or(0, |history| history.counts().compaction_count);
    let summary = self.finish();
    state.message_count = summary.message_count;
    state.context_usage.clone_from(&summary.context_usage);
    summary
  }

  pub(crate) fn model(&self) -> Option<&Model> {
    self.model.as_ref()
  }
}

pub(crate) struct ConnectionSettings {
  steering_mode: String,
  follow_up_mode: String,
  auto_compaction_enabled: bool,
}

/// TS `sessionUsageSummaryFrom` over the shown conversation's own spend
/// (`pi.usage`: its entries, summarization attempts, and tool results):
/// `inputTokens` folds cache reads and writes in; absent when the session
/// recorded no billable work.
fn usage_summary(usage: &UsageState) -> Option<SessionUsageSummary> {
  let (mut input_tokens, mut output_tokens, mut cost) = (0u64, 0u64, 0.0);
  for usage in usage.models.values().chain(usage.tools.values()) {
    input_tokens = input_tokens.saturating_add(usage.prompt_tokens());
    output_tokens = output_tokens.saturating_add(usage.output);
    cost += usage.cost.total;
  }
  (input_tokens > 0 || output_tokens > 0 || cost != 0.0).then_some(SessionUsageSummary {
    input_tokens,
    output_tokens,
    cost,
  })
}

fn shown_reference(core: &SessionCore) -> Option<&ModelRef> {
  core.view.as_ref()?.translator.mirror().agent.model.as_ref()
}

/// A snapshot resolves its catalog entry once. Refresh can change the next lookup.
pub(crate) fn shown_model(core: &SessionCore, session: &SessionSlot) -> Option<Model> {
  let reference = shown_reference(core)?;
  session
    .get()?
    .deps()
    .models
    .get_model(&reference.provider, &reference.model_id)
}

/// The context tree needs only the provider and id, even for a known model.
pub(crate) fn model_identity(core: &SessionCore, catalog: Option<&Model>) -> Option<Value> {
  let (provider, id) = if let Some(model) = catalog {
    (model.provider.as_str(), model.id.as_ref())
  } else {
    let reference = shown_reference(core)?;
    (reference.provider.as_str(), reference.model_id.as_str())
  };
  Some(json!({ "provider": provider, "id": id }))
}

/// Summary and attach carry the full catalog model, or just its unresolved identity.
fn model_metadata(core: &SessionCore, catalog: Option<&Model>) -> Option<Value> {
  if let Some(model) = catalog {
    return Some(serde_json::to_value(model).unwrap_or(Value::Null));
  }
  let reference = shown_reference(core)?;
  Some(json!({ "id": reference.model_id, "provider": reference.provider }))
}

/// An unset level shows as `default`, not `off`. A known model clamps it to its ladder.
fn thinking_level(core: &SessionCore, model: Option<&Model>) -> String {
  let level = core
    .view
    .as_ref()
    .and_then(|view| view.translator.mirror().agent.thinking_level);
  let Some(level) = level else {
    return "default".to_owned();
  };
  model
    .map_or(level, |model| {
      eukhe_ai::models::clamp_thinking_level(model, level)
    })
    .as_str()
    .to_owned()
}

/// The thinking levels the shown model supports (`["off"]` without a
/// reasoning model).
fn available_thinking_levels(model: Option<&Model>) -> Vec<String> {
  match model {
    Some(model) => eukhe_ai::models::get_supported_thinking_levels(model)
      .into_iter()
      .map(|level| level.as_str().to_string())
      .collect(),
    None => vec!["off".to_string()],
  }
}

/// The service tiers the shown model honors (`["default"]` without one),
/// by the quirks rulebook.
fn available_service_tiers(model: Option<&Model>) -> Vec<String> {
  match model {
    Some(model) => eukhe_ai::quirks::service_tiers(model.into())
      .into_iter()
      .map(|tier| tier.as_str().to_string())
      .collect(),
    None => vec![eukhe_types::ai::ServiceTier::Default.as_str().to_string()],
  }
}

impl Worker {
  pub(crate) fn summary_snapshot_locked(&self, core: &SessionCore) -> SummarySnapshot {
    let mut snapshot = summary_snapshot(
      core,
      shown_model(core, &self.session).as_ref(),
      self.user_bash.is_running(),
      quota_park(&self.session),
    );
    let summary = &mut snapshot.summary;
    // The worker's roster-delta counter at snapshot time and the
    // process instance that read it: the supervisor's pull gate orders
    // this summary against in-flight deltas.
    summary.roster_delta_sequence = Some(
      self
        .roster_delta_sequence
        .load(std::sync::atomic::Ordering::SeqCst),
    );
    summary.worker_instance_id =
      (!self.config.worker_instance_id.is_empty()).then(|| self.config.worker_instance_id.clone());
    summary.model_fallback_message = model_moves(&self.session);
    summary.accounts = pinned_accounts(&self.session);
    snapshot
  }

  /// Publish `summary` as this session's own summary (the kernel
  /// messaging controllers' sender block and family edges).
  pub(crate) fn publish_own_summary(&self, summary: &SessionSummary) {
    *self
      .own_summary
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner) = serde_json::to_value(summary).ok();
  }

  /// Push one roster delta from a command arm.
  pub(crate) fn push_roster_delta(&self) {
    self.roster_pushes.push();
  }

  pub(crate) fn connection_state_base_locked(
    &self,
    core: &SessionCore,
    settings: &ConnectionSettings,
    model: Option<&Model>,
  ) -> AgentConnectionState {
    let mirror = core.view.as_ref().map(|view| view.translator.mirror());
    AgentConnectionState {
      is_streaming: core.is_busy(),
      is_compacting: core.is_compacting(),
      active_session_id: Some(core.active_session_id.clone()),
      cwd: core.cwd.clone(),
      model: model_metadata(core, model),
      thinking_level: thinking_level(core, model),
      service_tier: core
        .active_service_tier
        .unwrap_or(eukhe_types::ai::ServiceTier::Auto)
        .as_str()
        .to_string(),
      available_thinking_levels: available_thinking_levels(model),
      available_service_tiers: available_service_tiers(model),
      is_bash_running: self.user_bash.is_running(),
      retry_attempt: mirror
        .and_then(|mirror| mirror.retry.as_ref())
        .map_or(0, |retry| u32::try_from(retry.attempt).unwrap_or(u32::MAX)),
      steering_mode: settings.steering_mode.clone(),
      follow_up_mode: settings.follow_up_mode.clone(),
      session_file: core.session_file(),
      session_id: core.session_id.clone(),
      session_name: core.session_name.clone(),
      session_dir: core
        .session_dir
        .as_ref()
        .and_then(|dir| dir.parent())
        .map(|dir| dir.to_string_lossy().into_owned()),
      leaf_id: mirror
        .and_then(|mirror| mirror.entries.last())
        .map(|entry| entry.id.to_string()),
      auto_compaction_enabled: settings.auto_compaction_enabled,
      message_count: 0,
      session_actions: session_snapshot(core),
      compaction_count: 0,
      unknown_effects: core
        .view
        .as_ref()
        .map_or_default(|view| view.unknown_effects.clone()),
      ran_effects: core
        .view
        .as_ref()
        .map_or_default(|view| view.ran_effects.clone()),
      r#loop: core
        .view
        .as_ref()
        .and_then(|view| view.loop_status.clone())
        .unwrap_or_default(),
      budget: core.budget.clone(),
      acceptance: core
        .view
        .as_ref()
        .map_or(Value::Null, |view| view.acceptance.clone()),
      scoped_models: core.scoped_models.to_vec(),
      active_tool_names: Vec::new(),
      context_usage: None,
      kernel_unavailable: self
        .session
        .get()
        .and_then(|hosted| hosted.deps().kernel_unavailable_notice()),
      run_limit_error: None,
    }
  }

  /// The settings the connection state reads: the hosted session's
  /// (reloaded when settings.json changes — the same values the Harness
  /// reads per use), else the session cwd's over this worker's agent dir.
  pub(crate) fn connection_settings(&self) -> ConnectionSettings {
    let cwd = lock_core(&self.core).cwd.clone();
    let settings = self.session.get().map_or_else(
      || {
        Arc::new(eukhe_core::settings::SettingsManager::create(
          &cwd,
          &self.config.agent_dir,
        ))
      },
      |hosted| hosted.deps().settings.manager(),
    );
    ConnectionSettings {
      steering_mode: queue_mode_setting(settings.get_steering_mode()),
      follow_up_mode: queue_mode_setting(settings.get_follow_up_mode()),
      auto_compaction_enabled: settings.get_compaction_enabled(),
    }
  }

  pub(crate) fn connection_state(&self) -> AgentConnectionState {
    let settings = self.connection_settings();
    let (mut state, history, model) = {
      let core = lock_core(&self.core);
      let model = shown_model(&core, &self.session);
      let state = self.connection_state_base_locked(&core, &settings, model.as_ref());
      let history = core
        .view
        .as_ref()
        .map(|view| view.translator.summary_history());
      (state, history, model)
    };
    if let Some(history) = history {
      let counts = history.counts();
      state.message_count = u32::try_from(counts.counts.total_messages).unwrap_or(u32::MAX);
      state.compaction_count = counts.compaction_count;
      state.context_usage = model
        .as_ref()
        .and_then(crate::state_getters::ContextMeter::of_model)
        .map(|meter| history.context_usage(&meter));
    }
    state
  }

  /// Record the revival evidence through the worker's journal.
  pub(crate) fn record_recovery(&self, busy: bool, operation: &str) -> Result<()> {
    super::record_recovery_with(&self.recovery, &self.core, busy, operation)
  }

  /// Sequence and broadcast one `session_event` frame at the worker level.
  pub(crate) fn emit_worker_event(&self, event: SessionEvent) {
    emit_worker_event_with(&self.core, &self.events, event);
  }

  /// Broadcast the queue projection when it changed.
  pub(crate) fn emit_action_update(&self) {
    let mut core = lock_core(&self.core);
    emit_action_update_locked(&mut core, &self.events);
  }

  pub(crate) fn emit_session_closed(
    &self,
    active_session_id: &str,
    reason: DaemonSessionClosedReason,
  ) -> Result<()> {
    let mut core = lock_core(&self.core);
    let sequence = core.last_event_sequence + 1;
    core.last_event_sequence = sequence;
    let meta = create_daemon_event_meta(
      &core.active_session_id,
      sequence,
      None,
      Some(&core.generation),
    );
    let outbound = DaemonOutbound::SessionClosed {
      active_session_id: active_session_id.to_string(),
      reason,
      meta: Some(meta),
      rest: Map::default(),
    };
    let payload = serde_json::to_vec(&outbound)?;
    self.events.send(OutboundFrame::session_event(payload));
    Ok(())
  }
}

/// Sequence and broadcast one `session_event` under the held core lock (the
/// event bridge's path: the mirror and the sequence advance together).
pub(crate) fn emit_event_locked(core: &mut SessionCore, events: &EventPump, event: SessionEvent) {
  let sequence = core.last_event_sequence + 1;
  core.last_event_sequence = sequence;
  let meta = create_daemon_event_meta(
    &core.active_session_id,
    sequence,
    None,
    Some(&core.generation),
  );
  let outbound = DaemonOutbound::SessionEvent {
    active_session_id: core.active_session_id.clone(),
    event,
    meta: Some(meta),
    rest: Map::default(),
  };
  match serde_json::to_vec(&outbound) {
    Ok(payload) => events.send(OutboundFrame::session_event(payload)),
    Err(error) => eprintln!("eukhe-daemon worker: session event serialization failed: {error}"),
  }
}

/// Emit `session_action_update` when the queue projection changed since
/// the last broadcast.
pub(crate) fn emit_action_update_locked(core: &mut SessionCore, events: &EventPump) {
  let snapshot = session_snapshot(core);
  if core.last_action_snapshot.as_ref() == Some(&snapshot) {
    return;
  }
  core.last_action_snapshot = Some(snapshot.clone());
  emit_event_locked(
    core,
    events,
    SessionEvent::SessionActionUpdate { actions: snapshot },
  );
}

pub(crate) fn emit_worker_event_with(
  core: &Arc<Mutex<SessionCore>>,
  events: &Arc<EventPump>,
  event: SessionEvent,
) {
  let mut core = lock_core(core);
  emit_event_locked(&mut core, events, event);
}

/// The roster push context: what a `worker_roster_delta` summary reads.
pub(crate) struct RosterPushContext {
  pub(crate) core: Arc<Mutex<SessionCore>>,
  pub(crate) session: SessionSlot,
  pub(crate) user_bash: std::sync::Arc<crate::user_bash::UserBash>,
  pub(crate) roster_link: std::sync::Arc<crate::supervisor_link::SupervisorLink>,
  pub(crate) worker_token: String,
  pub(crate) worker_instance_id: String,
  pub(crate) roster_delta_sequence: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// The session's live quota park (the durable `eukhe.quota_park` state:
/// its wake time and provider); `None` unparked or without a hosted
/// session.
fn quota_park(session: &SessionSlot) -> Option<QuotaPark> {
  let park = session.get()?.deps().provider_runtime.get()?.quota_park()?;
  Some(QuotaPark {
    resume_at: crate::util::iso_from_unix_ms(park.resume_at_ms),
    provider: park.provider,
  })
}

/// The report of the session's switches (the provider runtime's account
/// switches, then its model moves, one line each, oldest first,
/// [`eukhe_core::durable::ProviderRuntime::switch_report`]); `None` when
/// its requests stayed on their accounts and models or no session is
/// hosted.
fn model_moves(session: &SessionSlot) -> Option<String> {
  let lines = session
    .get()?
    .deps()
    .provider_runtime
    .get()?
    .switch_report();
  (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The account each provider's requests of the session use (identity by
/// provider, [`eukhe_core::durable::ProviderRuntime::pinned_accounts`]);
/// empty before the session sent to a provider or without a hosted
/// session.
fn pinned_accounts(session: &SessionSlot) -> std::collections::BTreeMap<String, String> {
  session
    .get()
    .and_then(|hosted| {
      hosted
        .deps()
        .provider_runtime
        .get()
        .map(|runtime| runtime.pinned_accounts())
    })
    .unwrap_or_default()
}

/// What the session waits on now, as the summary carries it: the running
/// work of the one rule of what a turn's end leaves running
/// ([`pending_work`]); `None` when none runs or no session is hosted (a
/// result held for a watching wait is that wait's, not a wait of the
/// session's).
///
/// # Errors
///
/// The main conversation, its children document or its workflow-run
/// document cannot be read.
pub(crate) async fn read_waiting_on(
  session: &SessionSlot,
) -> std::result::Result<Option<WaitingOn>, PendingWorkError> {
  let Some(hosted) = session.get() else {
    return Ok(None);
  };
  let main = hosted.main()?;
  let pending = pending_work(
    hosted.deps(),
    hosted.harness(),
    main.id(),
    &BACKGROUND_CONTEXT,
  )
  .await?;
  let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
  let waiting = WaitingOn {
    jobs: pending
      .jobs
      .into_iter()
      .map(|job| WaitingJob {
        id: job.id,
        kind: waiting_job_kind(job.kind),
        label: job.label,
        started_at_ms: Some(job.started_at_ms),
      })
      .collect(),
    kernel_jobs: count(pending.kernel_jobs),
    subagents: count(pending.children),
    workflow_runs: count(pending.workflow_runs),
  };
  Ok((waiting != WaitingOn::default()).then_some(waiting))
}

/// What the session's last run found left of its task, as `get_state`
/// carries it ([`run_left`]); `None` when nothing is left, the next run
/// started, no session is hosted, or the read failed (logged).
pub(crate) async fn read_left(session: &SessionSlot) -> Option<Vec<String>> {
  let hosted = session.get()?;
  let read = match hosted.main() {
    Ok(main) => run_left(hosted.harness(), &main, &BACKGROUND_CONTEXT).await,
    Err(error) => Err(error),
  };
  read.unwrap_or_else(|error| {
    tracing::warn!(%error, "the run's left work read failed");
    None
  })
}

/// The wire kind of a pending job (the user's bash never waits a session,
/// [`pending_work`] leaves it out).
fn waiting_job_kind(kind: JobKind) -> WaitingJobKind {
  match kind {
    JobKind::Cell => WaitingJobKind::Cell,
    JobKind::Shell => WaitingJobKind::Shell,
    JobKind::UserBash => WaitingJobKind::Unknown,
  }
}

/// The worker's roster-delta push: the fresh session summary rides the
/// supervisor link with the worker's monotonic counter (the supervisor's
/// stale-delta gate drops delayed older snapshots). The push queue's one
/// consumer awaits each request, so a wedged supervisor holds at most one
/// roster connection open and pushes never reorder.
pub(crate) async fn push_roster_delta(context: &RosterPushContext) {
  if std::env::var_os("EUKHE_WORKER_DISABLE_ROSTER_PUSH").is_some() {
    return;
  }
  if context.worker_token.is_empty() || context.roster_link.socket_path().as_os_str().is_empty() {
    return;
  }
  // The waiting-on read goes first: it reads the Harness, which never
  // runs under the core lock.
  let waiting_on = read_waiting_on(&context.session).await;
  // A pull may race this push, but both read the counter with their core
  // snapshot held: an equal-counter pull was captured after this push.
  let (snapshot, sequence_value) = {
    let mut core = lock_core(&context.core);
    core.note_waiting_on(waiting_on);
    let mut snapshot = summary_snapshot(
      &core,
      shown_model(&core, &context.session).as_ref(),
      context.user_bash.is_running(),
      quota_park(&context.session),
    );
    let summary = &mut snapshot.summary;
    summary.model_fallback_message = model_moves(&context.session);
    summary.accounts = pinned_accounts(&context.session);
    // The embedded counter is the pre-stamp value: every sequence
    // stamped before the snapshot is at or below it.
    summary.roster_delta_sequence = Some(
      context
        .roster_delta_sequence
        .load(std::sync::atomic::Ordering::SeqCst),
    );
    let sequence_value = context
      .roster_delta_sequence
      .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
      + 1;
    (snapshot, sequence_value)
  };
  let command = json!({
      "type": "worker_roster_delta",
      "workerToken": context.worker_token,
      "summary": snapshot.finish(),
      "sequence": sequence_value,
      "workerInstanceId": context.worker_instance_id,
  });
  if let Err(error) = context
    .roster_link
    .request(command, Duration::from_secs(10))
    .await
  {
    tracing::warn!(%error, "worker roster delta push failed");
  }
}

/// Messages the transcript shows (attach `messages` rows).
#[cfg(test)]
fn message_count(core: &SessionCore) -> u32 {
  let count = core.view.as_ref().map_or(0, |view| {
    view
      .translator
      .mirror()
      .entries
      .iter()
      .filter(|entry| entry_wire_message(entry).is_some())
      .count()
  });
  u32::try_from(count).unwrap_or(u32::MAX)
}

/// The first user message's text (summary `firstMessage`); the engine's
/// own inputs (hidden custom messages on the wire) are not the user's.
pub(super) fn first_message(view: &ShownView) -> Option<String> {
  first_user_text(view.translator.mirror().entries.iter().map(AsRef::as_ref))
}

fn user_text(content: &eukhe_types::pi_ai::UserContent) -> String {
  use eukhe_types::pi_ai::{UserContent, UserContentBlock};
  match content {
    UserContent::Text(text) => text.clone(),
    UserContent::Blocks(blocks) => crate::types::join_parts(
      blocks.iter().filter_map(|block| match block {
        UserContentBlock::Text(text) => Some(text.text.as_ref()),
        UserContentBlock::Image(_) => None,
      }),
      ' ',
    )
    .unwrap_or_default(),
  }
}

fn first_user_text<'a>(
  entries: impl Iterator<Item = &'a eukhe_durable::types::EntryRecord>,
) -> Option<String> {
  entries
    .filter(|entry| entry.kind == USER_ENTRY.kind())
    .filter(|entry| eukhe_core::durable::hidden_input(entry).is_none())
    .find_map(|entry| match entry_model_message(entry) {
      Some(Message::User(message)) => Some(user_text(&message.content)),
      _ => None,
    })
}

fn history_note_candidates<'a>(
  entries: impl DoubleEndedIterator<Item = &'a eukhe_durable::types::EntryRecord> + Clone,
) -> NoteCandidates {
  use eukhe_core::durable::CUSTOM_ENTRY;
  use eukhe_durable::entries::TOOL_RESULT_ENTRY;
  let task = entries.clone().find_map(|entry| {
    let text = if entry.kind == CUSTOM_ENTRY.kind() {
      if !entry_has_wire_message(entry) {
        return None;
      }
      let data = entry.data.as_ref()?;
      if data.get("customType")?.as_str()? != "agent_message" {
        return None;
      }
      data.get("details")?.get("message")?.as_str()?.to_owned()
    } else if (entry.kind == USER_ENTRY.kind() || entry.kind == TOOL_RESULT_ENTRY.kind())
      && eukhe_core::durable::hidden_input(entry).is_none()
    {
      let Message::User(message) = entry_model_message(entry)? else {
        return None;
      };
      user_text(&message.content)
    } else {
      return None;
    };
    (!text.trim().is_empty()).then_some(text)
  });
  let report = entries.rev().find_map(|entry| {
    if entry.kind != ASSISTANT_ENTRY.kind()
      && entry.kind != USER_ENTRY.kind()
      && entry.kind != TOOL_RESULT_ENTRY.kind()
    {
      return None;
    }
    let message = entry_model_message(entry)?.as_assistant()?;
    let stopped = message.stop_reason == StopReason::Stop
      || (entry.kind == ASSISTANT_ENTRY.kind()
        && matches!(
          message.stop_reason,
          StopReason::Pending | StopReason::Deferred
        ));
    if !stopped {
      return None;
    }
    let text = crate::types::join_parts(
      message.content.iter().filter_map(|block| match block {
        eukhe_types::pi_ai::AssistantContentBlock::Text(text) => Some(text.text.as_ref()),
        eukhe_types::pi_ai::AssistantContentBlock::Thinking(_)
        | eukhe_types::pi_ai::AssistantContentBlock::ToolCall(_) => None,
      }),
      ' ',
    )
    .unwrap_or_default();
    (!text.trim().is_empty()).then_some(TimedNote {
      text,
      at_ms: message.timestamp,
    })
  });
  NoteCandidates { task, report }
}

/// One timed roster-note candidate: its text and when it was written (ms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TimedNote {
  pub(crate) text: String,
  pub(crate) at_ms: u64,
}

/// Historical task/report candidates. Live progress stays on the core and
/// overlays these candidates at snapshot time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NoteCandidates {
  /// The first user message, or the first agent message the session
  /// received (a subagent's kickoff), whichever came first.
  pub(crate) task: Option<String>,
  /// The last assistant message that stopped (`stopReason: stop`) with
  /// text.
  pub(crate) report: Option<TimedNote>,
}

// Independent pre-optimization wire projection for complete-summary equivalence.
#[cfg(test)]
/// The task text one wire message carries: a user message's text, or an
/// `agent_message` row's `details.message`.
fn task_text(message: &Value) -> Option<String> {
  let text = match message_role(message)? {
    MessageRole::User => crate::types::message_text(message),
    MessageRole::Custom
      if message.get("customType").and_then(Value::as_str) == Some("agent_message") =>
    {
      message
        .get("details")?
        .get("message")?
        .as_str()?
        .to_string()
    }
    MessageRole::Assistant | MessageRole::ToolResult | MessageRole::Custom | MessageRole::Other => {
      return None
    }
  };
  (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
/// The final report one wire message carries: an assistant message that
/// stopped with text, timed by its timestamp.
fn report_note(message: &Value) -> Option<TimedNote> {
  if message_role(message) != Some(MessageRole::Assistant)
    || message.get("stopReason").and_then(Value::as_str) != Some("stop")
  {
    return None;
  }
  let text = crate::types::message_text(message);
  (!text.trim().is_empty()).then(|| TimedNote {
    text,
    at_ms: crate::types::message_timestamp_ms(message).unwrap_or_default(),
  })
}

#[cfg(test)]
/// The task and report candidates of a transcript's wire messages (the
/// progress candidate lives on the core).
fn note_candidates<I>(messages: I) -> NoteCandidates
where
  I: DoubleEndedIterator<Item = Value> + Clone,
{
  NoteCandidates {
    task: messages.clone().find_map(|message| task_text(&message)),
    report: messages.rev().find_map(|message| report_note(&message)),
  }
}

/// Independent original note selection for the wire-history equivalence oracle.
#[cfg(test)]
fn reference_roster_note(
  candidates: &NoteCandidates,
  progress: Option<&TimedNote>,
) -> Option<String> {
  let latest = match (candidates.report.as_ref(), progress) {
    (Some(report), Some(progress)) if report.at_ms > progress.at_ms => Some(report),
    (_, Some(progress)) => Some(progress),
    (Some(report), None) => Some(report),
    (None, None) => None,
  };
  let text = latest
    .map(|note| note.text.as_str())
    .or(candidates.task.as_deref())?;
  text
    .lines()
    .find(|line| !line.trim().is_empty())
    .map(crate::rlm_child_model::compact_rlm_text)
}

fn roster_note_with_progress(
  candidates: &NoteCandidates,
  progress: Option<&TimedNote>,
) -> Option<String> {
  let latest = match (candidates.report.as_ref(), progress) {
    (Some(report), Some(progress)) if report.at_ms > progress.at_ms => Some(report),
    (_, Some(progress)) => Some(progress),
    (Some(report), None) => Some(report),
    (None, None) => None,
  };
  let text = latest
    .map(|note| note.text.as_str())
    .or(candidates.task.as_deref())?;
  text
    .lines()
    .find(|line| !line.trim().is_empty())
    .map(crate::rlm_child_model::compact_rlm_text)
}

/// The newest message timestamp (ms) of the shown conversation.
#[cfg(test)]
fn last_timestamp_ms(view: &ShownView) -> Option<u64> {
  view
    .translator
    .mirror()
    .entries
    .iter()
    .rev()
    .find_map(|entry| entry_wire_message(entry)?.get("timestamp")?.as_u64())
    .filter(|timestamp| *timestamp > 0)
}

/// The inputs still owed a turn: the shown conversation's inbox, the
/// inputs an abort suspended, and the admissions an input pause holds.
pub(crate) fn queued_inputs(core: &SessionCore) -> usize {
  core.view.as_ref().map_or(0, |view| view.inbox.len()) + core.suspended.len() + core.held.len()
}

/// The shown conversation's last assistant message: the last run's
/// terminal once no run is in flight.
pub(crate) fn last_assistant(core: &SessionCore) -> Option<&AssistantMessage> {
  core.view.as_ref().and_then(|view| {
    view
      .translator
      .mirror()
      .entries
      .iter()
      .rev()
      .filter(|entry| entry.kind == ASSISTANT_ENTRY.kind())
      .find_map(|entry| {
        entry
          .model
          .as_deref()
          .and_then(<[Message]>::first)
          .and_then(Message::as_assistant)
      })
  })
}

/// A tree node's status: running while it works or waits on work, else
/// how its last run ended.
fn tree_status(working: bool, last: Option<&AssistantMessage>) -> TreeStatus {
  if working {
    return TreeStatus::Running;
  }
  match last.map(|message| message.stop_reason) {
    Some(StopReason::Error) => TreeStatus::Failed,
    Some(StopReason::Aborted) => TreeStatus::Cancelled,
    Some(
      StopReason::Stop
      | StopReason::Length
      | StopReason::ToolUse
      | StopReason::Pending
      | StopReason::Deferred,
    )
    | None => TreeStatus::Finished,
  }
}

fn summary_snapshot(
  core: &SessionCore,
  model: Option<&Model>,
  bash_running: bool,
  quota_park: Option<QuotaPark>,
) -> SummarySnapshot {
  let streaming = core.is_busy();
  let compacting = core.is_compacting();
  let waiting_on = core.waiting_on.as_ref();
  let has_running_subagents = waiting_on.is_some_and(|waiting| waiting.subagents > 0);
  let working = streaming || compacting || waiting_on.is_some();
  let active = working || queued_inputs(core) > 0;
  let view = core.view.as_ref();
  let mirror = view.map(|view| view.translator.mirror());
  let last_activity_at = core.created_at.clone();
  // The pinned agents block's live fields: the running tool, the retry
  // wait, and the context use (the attach snapshot's count).
  let current_tool = mirror
    .and_then(|mirror| mirror.tools.first())
    .map(|tool| CurrentTool {
      name: tool.name.clone(),
      started_at: tool.started_at_ms.map(crate::util::iso_from_unix_ms),
    });
  let retry = mirror
    .and_then(|mirror| mirror.retry.as_ref())
    .map(|retry| RetryWait {
      attempt: retry.attempt,
      max_attempts: retry.max_attempts,
      retry_at: crate::util::iso_from_unix_ms(retry.retry_at_ms),
      error: retry.error.clone(),
    });
  let summary = SessionSummary {
    id: core.active_session_id.clone(),
    lifecycle: String::new(),
    activity: if working { "working" } else { "idle" }.to_string(),
    is_session_active: active,
    has_registered_cron_job: Some(false),
    last_activity_at: last_activity_at.clone(),
    rlm_depth: Some(core.rlm_depth),
    active_session_id: Some(core.active_session_id.clone()),
    session_id: core.session_id.clone(),
    session_file: core.session_file(),
    session_name: core.session_name.clone(),
    cwd: core.cwd.clone(),
    thinking_level: Some(thinking_level(core, model)),
    is_streaming: streaming,
    is_compacting: compacting,
    is_quota_parked: Some(quota_park.is_some()),
    quota_park,
    is_running_tools: streaming && current_tool.is_some(),
    current_tool,
    retry,
    context_usage: None,
    is_bash_running: Some(bash_running),
    has_running_subagents,
    waiting_on: core.waiting_on.clone(),
    left: None,
    admission: core.model_admission,
    attached_clients: u32::try_from(core.attached_client_ids.len()).unwrap_or(u32::MAX),
    message_count: 0,
    session_actions: session_snapshot(core),
    created: core.created_at.clone(),
    modified: last_activity_at,
    first_message: None,
    note: None,
    parent_session_path: core.parent_session_path.clone(),
    parent_active_session_id: core.parent_active_session_id.clone(),
    parent_session_id: core.parent_session_id.clone(),
    rlm_child_id: core.rlm_child_id.clone(),
    tree_role: core.tree.as_ref().map(|place| place.role),
    tree_scope: core.tree.as_ref().map(|place| place.scope.clone()),
    tree_path: core.tree.as_ref().map(|place| place.path.clone()),
    tree_status: core
      .tree
      .as_ref()
      .map(|_| tree_status(active, last_assistant(core))),
    usage: view
      .and_then(|view| usage_summary(&view.translator.mirror().usage))
      .map(|usage| json!(usage)),
    worker_state: Some("ready".to_string()),
    worker_pid: Some(std::process::id()),
    roster_delta_sequence: None,
    worker_instance_id: None,
    model: model_metadata(core, model),
    model_fallback_message: None,
    accounts: std::collections::BTreeMap::new(),
    runtime_kind: Some(eukhe_types::daemon::agent_roster::RuntimeKind::parse(
      core.runtime_kind.as_str(),
    )),
    unfinished_action_count: Some(0),
    anthropic_warning_shown: core.created.then_some(core.anthropic_warning_shown),
    workers: view
      .map(|view| view.workers.clone())
      .filter(|workers| !workers.is_empty()),
    is_paused: view.is_some_and(|view| view.paused),
  };
  SummarySnapshot {
    summary,
    history: view.map(|view| view.translator.summary_history()),
    model: model.cloned(),
    runtime_kind: core.runtime_kind,
    progress: core.progress_note.clone(),
  }
}

#[cfg(test)]
fn session_summary(
  core: &SessionCore,
  model: Option<&Model>,
  bash_running: bool,
  quota_park: Option<QuotaPark>,
) -> SessionSummary {
  summary_snapshot(core, model, bash_running, quota_park).finish()
}

/// The queue snapshot for one core (TS `sessionActions`): the queued
/// steer and follow-up inputs of the shown conversation's inbox, then the
/// inputs an abort suspended and the admissions an input pause holds, each
/// with its origin; `active` is the run the bridge's active action tracks
/// (the strip's Starting row).
pub(super) fn session_snapshot(core: &SessionCore) -> SessionActionSnapshot {
  let (steering, follow_ups) = QueuedMode::split(core.queued().map(|input| {
    (
      input.mode,
      QueuedItem {
        text: input.text.clone(),
        origin: input.origin.clone(),
      },
    )
  }));
  SessionActionSnapshot {
    queued_count: u32::try_from(steering.len() + follow_ups.len()).unwrap_or(u32::MAX),
    steering,
    follow_ups,
    active: core.view.as_ref().and_then(|view| view.active.clone()),
  }
}

/// The configured queue delivery mode (settings; the Harness reads the same
/// setting per use).
fn queue_mode_setting(mode: eukhe_core::settings::QueueModeSetting) -> String {
  match mode {
    eukhe_core::settings::QueueModeSetting::All => "all".to_string(),
    eukhe_core::settings::QueueModeSetting::OneAtATime => "one-at-a-time".to_string(),
  }
}

#[cfg(test)]
pub(super) mod tests {
  use eukhe_durable::harness::SnapshotEvent;
  use eukhe_durable::types::SubmissionId;
  use serde_json::json;

  use super::super::durable_host::bridge::{QueuedInput, QueuedMode};
  use super::super::durable_host::ShownView;
  use super::*;
  use eukhe_types::input_origin::{ChildExit, InputOrigin, Report};

  fn queued(id: u64, mode: QueuedMode, text: &str) -> QueuedInput {
    queued_from(id, mode, text, InputOrigin::User)
  }

  fn queued_from(id: u64, mode: QueuedMode, text: &str, origin: InputOrigin) -> QueuedInput {
    QueuedInput {
      id: SubmissionId::from_number(id),
      mode,
      text: text.to_owned(),
      content: eukhe_types::pi_ai::UserContent::Text(text.to_owned()),
      entry: None,
      origin,
      request: None,
    }
  }

  /// A core with the given inbox.
  pub(in crate::worker) fn core_with(
    inbox: Vec<QueuedInput>,
    suspended: Vec<QueuedInput>,
    held: Vec<QueuedInput>,
  ) -> SessionCore {
    let mut core = SessionCore::test_core("/tmp".to_string());
    let snapshot: SnapshotEvent = serde_json::from_value(json!({
        "entries": [], "tools": [], "nestedTools": [], "compactions": [], "inbox": [],
        "agent": {}, "usage": { "models": {}, "tools": {} },
    }))
    .expect("snapshot");
    core.view = Some(ShownView {
      epoch: 1,
      translator: super::super::durable_host::translator::EventTranslator::new(
        &snapshot,
        super::super::durable_host::translator::CoalesceMode::Immediate,
      ),
      inbox,
      active: None,
      unknown_effects: Vec::new(),
      ran_effects: Vec::new(),
      loop_status: None,
      acceptance: Value::Null,
      workers: Vec::new(),
      paused: false,
    });
    core.suspended = suspended;
    core.held = held;
    core
  }

  /// Withdrawn and held inputs ride the strip after the inbox ones, each
  /// with the origin its producer set.
  #[test]
  fn the_queue_items_carry_their_origins() {
    let child = InputOrigin::Report {
      report: Report::ChildExited {
        child: "a".to_owned(),
        exit: ChildExit::NoReply,
      },
    };
    let heartbeat = InputOrigin::Report {
      report: Report::Heartbeat {
        schedule: "every 10m".to_owned(),
        run: 0,
      },
    };
    let core = core_with(
      vec![
        queued(1, QueuedMode::Steer, "user text"),
        queued_from(2, QueuedMode::Steer, "child notice", child.clone()),
      ],
      vec![queued(3, QueuedMode::FollowUp, "aborted earlier")],
      vec![queued_from(
        4,
        QueuedMode::Steer,
        "paused admission",
        heartbeat.clone(),
      )],
    );
    let item = |text: &str, origin: InputOrigin| QueuedItem {
      text: text.to_owned(),
      origin,
    };
    let snapshot = session_snapshot(&core);
    assert_eq!(snapshot.queued_count, 4);
    assert_eq!(
      snapshot.steering,
      [
        item("user text", InputOrigin::User),
        item("child notice", child),
        item("paused admission", heartbeat),
      ]
    );
    assert_eq!(
      snapshot.follow_ups,
      [item("aborted earlier", InputOrigin::User)]
    );
  }

  /// The active action rides the projection as the bridge tracked it.
  #[test]
  fn the_active_action_rides_the_snapshot() {
    let mut core = core_with(vec![], vec![], vec![]);
    core.view.as_mut().expect("view").active = Some(eukhe_types::daemon::SessionActionActive {
      kind: "turn".to_string(),
      phase: "preparing".to_string(),
      label: Some("go".to_string()),
    });
    let snapshot = session_snapshot(&core);
    assert_eq!(
      snapshot.active,
      Some(eukhe_types::daemon::SessionActionActive {
        kind: "turn".to_string(),
        phase: "preparing".to_string(),
        label: Some("go".to_string()),
      })
    );
  }

  /// The summary carries the running tool, the retry wait, and the
  /// context use the pinned agents block renders; a session with none
  /// carries none.
  #[test]
  fn the_summary_carries_the_live_fields() {
    use eukhe_ai::providers::faux::{faux_provider, RegisterFauxProviderOptions};
    let mut core = core_with(vec![], vec![], vec![]);
    let mut model = faux_provider(RegisterFauxProviderOptions::default()).get_model();
    model.context_window = 1_000;
    let idle = session_summary(&core, Some(&model), false, None);
    assert_eq!(
      (idle.current_tool, idle.retry),
      (None, None),
      "an idle session runs no tool and waits on no retry"
    );
    let snapshot: SnapshotEvent = serde_json::from_value(json!({
        "entries": [], "nestedTools": [], "compactions": [], "inbox": [],
        "run": { "inputs": [3] },
        "generation": { "attempt": 2, "retry": { "at": 8_000.0, "error": "overloaded" } },
        "tools": [
            { "callId": "c1", "name": "bash", "status": "running" },
            { "callId": "c2", "name": "read", "status": "running" },
        ],
        "agent": {}, "usage": { "models": {}, "tools": {} },
    }))
    .expect("snapshot");
    core.view.as_mut().expect("view").translator =
      super::super::durable_host::translator::EventTranslator::new(
        &snapshot,
        super::super::durable_host::translator::CoalesceMode::Immediate,
      );
    let live = session_summary(&core, Some(&model), false, None);
    assert_eq!(
      (live.current_tool, live.retry, live.context_usage),
      (
        Some(CurrentTool {
          name: "bash".to_string(),
          started_at: None,
        }),
        Some(RetryWait {
          attempt: 2,
          max_attempts: None,
          retry_at: crate::util::iso_from_unix_ms(8_000),
          error: "overloaded".to_string(),
        }),
        Some(json!({ "tokens": 0, "contextWindow": 1_000, "percent": 0.0 })),
      )
    );
  }

  /// The strip label collapses whitespace and caps at 160 chars.
  #[test]
  fn the_compact_label_matches_the_ts_shape() {
    assert_eq!(crate::rlm_child_model::compact_rlm_text("  a   b  "), "a b");
    let long = crate::rlm_child_model::compact_rlm_text(&"x".repeat(400));
    assert_eq!(long.chars().count(), 160);
    assert!(long.ends_with("..."));
  }

  /// The roster note's candidates: the kickoff agent message is the task
  /// (before any later user row), the last stopped assistant text is the
  /// report (tool-use turns and empty text never count).
  #[test]
  fn note_candidates_read_the_task_and_the_last_report() {
    use super::history_tests::{assistant, entry};
    let entries = [
      entry(
        1,
        "eukhe.custom",
        None,
        Some(json!({
          "customType": "agent_message", "display": false,
          "details": { "message": "  map the parser\nthen report" },
        })),
      ),
      entry(
        2,
        "pi.user",
        Some(json!({
          "role": "user", "content": "later user text", "timestamp": 1,
        })),
        None,
      ),
      entry(
        3,
        "pi.assistant",
        Some(assistant("first report", "stop", 10)),
        None,
      ),
      entry(
        4,
        "pi.assistant",
        Some(assistant("calling a tool", "toolUse", 20)),
        None,
      ),
      entry(5, "pi.assistant", Some(assistant("  ", "stop", 30)), None),
    ];
    assert_eq!(
      history_note_candidates(entries.iter().map(AsRef::as_ref)),
      NoteCandidates {
        task: Some("  map the parser\nthen report".to_string()),
        report: Some(TimedNote {
          text: "first report".to_string(),
          at_ms: 10,
        }),
      }
    );
  }

  /// The note is the newer of report and progress, else the task: its
  /// first non-empty line, whitespace-collapsed and capped at 160 chars.
  #[test]
  fn the_roster_note_prefers_the_newest_report_or_progress() {
    let report = TimedNote {
      text: "\nparser mapped:   three entry points\nsecond line".to_string(),
      at_ms: 30,
    };
    let progress = TimedNote {
      text: "reading lexer.rs".to_string(),
      at_ms: 20,
    };
    let task = Some("map the parser".to_string());
    let candidates = [
      (
        NoteCandidates {
          task: task.clone(),
          report: Some(report.clone()),
        },
        Some(progress.clone()),
      ),
      (
        NoteCandidates {
          task: task.clone(),
          report: Some(TimedNote {
            at_ms: 10,
            ..report
          }),
        },
        Some(progress),
      ),
      (NoteCandidates { task, report: None }, None),
      (
        NoteCandidates {
          task: Some("x".repeat(400)),
          report: None,
        },
        None,
      ),
      (NoteCandidates::default(), None),
    ];
    let notes = candidates
      .map(|(candidates, progress)| roster_note_with_progress(&candidates, progress.as_ref()));
    assert_eq!(
      notes,
      [
        Some("parser mapped: three entry points".to_string()),
        Some("reading lexer.rs".to_string()),
        Some("map the parser".to_string()),
        Some(format!("{}...", "x".repeat(157))),
        None,
      ]
    );
  }
}

#[cfg(test)]
#[path = "summary/history_tests.rs"]
mod history_tests;
