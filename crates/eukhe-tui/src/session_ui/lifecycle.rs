use super::{
  attach_data_from_response, create_session, mpsc, reconstruct, resume_hint_from_stats,
  ActivityUpdates, AgentView, BTreeMap, CatalogLanding, ChatEntry, CompactionAbortNote, Context,
  DaemonClient, DaemonCommand, DockFold, Duration, HashSet, InteractiveOptions, LoaderTokenTracker,
  LoopView, Map, MessageBlock, PromptOrder, PromptSubmitNote, ReattachOutcome, RebuildKind,
  ReloadNote, Result, ResyncBash, SessionSelection, SessionUi, Value, EXIT_DETACH_TIMEOUT_MS,
  EXIT_STATS_TIMEOUT_MS, UI_REQUEST_TIMEOUT_MS,
};
use crate::activity::TurnPhase;

const SESSION_REATTACH_ATTEMPT_TIMEOUT_S: u64 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReattachBy {
  ActiveId,
  ActiveThenDurable,
}

impl SessionUi {
  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn open(
    client: DaemonClient,
    options: &InteractiveOptions,
    notes: mpsc::UnboundedSender<super::InterruptNote>,
    compaction_abort_notes: mpsc::UnboundedSender<CompactionAbortNote>,
    prompt_notes: mpsc::UnboundedSender<PromptSubmitNote>,
    reload_notes: mpsc::UnboundedSender<ReloadNote>,
    catalog_updates: mpsc::UnboundedSender<CatalogLanding>,
    auth_panel_notes: mpsc::UnboundedSender<crate::auth_panel::AuthPanelRequest>,
    activity_updates: ActivityUpdates,
  ) -> Result<SessionUi> {
    let active_session_id = match &options.session {
      SessionSelection::New | SessionSelection::NewChild { .. } => {
        create_session(&client, options, None).await?
      }
      SessionSelection::Attach(id) => id.clone(),
      SessionSelection::Resume(_) => {
        create_session(&client, options, Some(&options.session)).await?
      }
    };
    let (orders_tx, orders_rx) = mpsc::unbounded_channel::<PromptOrder>();
    tokio::spawn(Self::prompt_submit_worker(orders_rx, prompt_notes.clone()));
    let mut session = SessionUi {
      client,
      active_session_id: String::new(),
      session_id: String::new(),
      attach_event_generation: String::new(),
      attach_event_sequence: 0,
      last_event_sequence: 0,
      attach_cursor_present: false,
      restore_notices: crate::restore_notices::RestoreNotices::default(),
      session_name: None,
      cwd: options.cwd.clone(),
      session_dir: options.session_dir.clone(),
      script_path: options.script_path.clone(),
      model_selection: options.model_selection.clone(),
      models: options.models.clone(),
      launch_budget: options.budget,
      model_catalog: options.model_catalog.clone(),
      model_configured_providers: options.model_configured_providers.clone(),
      model_recent_models: options.model_recent_models.clone(),
      default_thinking_level: options.default_thinking_level.clone(),
      models_fetched_at: None,
      catalog_updates,
      heartbeat_updates: activity_updates.heartbeats,
      code_block_indent: options.code_block_indent.clone(),
      tree_filter_mode: crate::tree_list::filter_mode_from_str(&options.tree_filter_mode),
      branch_summary_skip_prompt: options.branch_summary_skip_prompt,
      last_status_index: None,
      show_images: options.show_images,
      service_tier: None,
      speed_display_enabled: false,
      speed_stats: None,
      speed_clock: crate::gen_speed::SpeedClock::default(),
      client_settings: options.client_settings.clone(),
      anthropic_subscription_warning_shown: false,
      anthropic_warning_mark_pending: std::sync::Arc::default(),
      active_side_question_id: None,
      side_question_counter: 0,
      reload: None,
      reload_notes,
      pasted_images: BTreeMap::default(),
      next_image_marker_id: 1,
      pending_snapshot: None,
      pending_open_message: None,
      pending_model: None,
      pending_model_provider: None,
      pending_thinking_suffix: None,
      pending_queue: None,
      queue_selection: crate::queued::QueueSelection::default(),
      context: None,
      budget: None,
      list_rows: Vec::new(),
      turn_active: false,
      turn_ends_seen: 0,
      last_prompt_turn_end: 0,
      streaming_index: None,
      adopted_index: None,
      working_tokens: LoaderTokenTracker::default(),
      turn_error_shown: false,
      run_open: false,
      run_rounds: 0,
      run_awaits_turn: false,
      turn_usage: crate::turn_usage::TurnUsage::default(),
      run_interrupted: false,
      session_closed: false,
      resynced_phase: None,
      rebuild_keeps_clock: false,
      carried_rows: Vec::new(),
      kernel_notice: None,
      maybe_sent: None,
      last_user_text: None,
      retry_popped_attempt: None,
      pending_tools: HashSet::default(),
      aborted_tools: HashSet::default(),
      last_assistant_text: None,
      run_ends: 0,
      last_run_end: None,
      family_generation: 0,
      terminal_progress: options.client_settings.as_ref().map_or(
        crate::terminal_status::TerminalProgress::Off,
        |settings| {
          crate::terminal_status::TerminalProgress::of_setting(settings.show_terminal_progress())
        },
      ),
      osc_sink: crate::clipboard::OscSink::Stdout,
      pending_confirm: None,
      provider_auth: options.provider_auth.clone(),
      pending_model_sign_in: None,
      auth_panel_notes,
      auth_panel_cancel: None,
      exit_requested: false,
      open_agents_view: false,
      scoped_agents_view: None,
      roster: Vec::new(),
      heartbeat_catalog: Vec::new(),
      heartbeat_refresh_in_flight: false,
      heartbeat_refresh_queued: false,
      heartbeat_refresh_epoch: 0,
      command_updates: activity_updates.commands,
      command_refresh_epoch: 0,
      skill_commands_cache: Vec::new(),
      chat_view_updates: activity_updates.chat_view,
      chat_view_epoch: 0,
      memory_tree_updates: activity_updates.memory_tree,
      memory_tree_epoch: 0,
      agents_updates: activity_updates.agent_messages,
      workers: Vec::new(),
      dictation: options.dictation.clone(),
      dictation_take: None,
      dictation_takes: 0,
      dictation_updates: activity_updates.dictation,
      memory: None,
      verification: None,
      checks: std::collections::BTreeMap::new(),
      bash_activities: serde_json::json!({"activities": []}),
      bash_list_epoch: 0,
      bash_updates: activity_updates.bash,
      factory_graph: serde_json::json!({"runs": []}),
      factory_view_session: None,
      factory_refresh_in_flight: false,
      factory_refresh_queued: false,
      factory_list_epoch: 0,
      factory_updates: activity_updates.factory,
      workflow_lane: super::workflows::WorkflowLane::default(),
      workflow_updates: activity_updates.workflows,
      factory_selected_run: None,
      subagents_focused: false,
      activity_group: crate::chrome::ActivityGroup::Subagents,
      subagent_counts: crate::subagents::SubagentCounts::default(),
      session_file: None,
      pending_selection: None,
      return_to_agents_view: !options.no_session,
      restarter: options.restart.clone(),
      restart_target: None,
      client_auth: options.client_auth.clone(),
      keybindings: options.keybindings.clone(),
      prompt_stash: options.prompt_stash.clone(),
      stash_session_id: String::new(),
      dirty: true,
      ctrl_c_hint_until: None,
      unknown_effects: Vec::new(),
      loop_view: LoopView::default(),
      notes,
      compaction_abort_notes,
      prompt_orders: orders_tx,
      input_submission_generation: 0,
      prompt_in_flight: 0,
      transcript_stale: false,
      daemon_closing_notice: None,
      transport_lost: None,
      pending_rebind: None,
      reconnection_failed: None,
      exit_guard: crate::exit_guard::ExitGuard::new(),
      escape_repeat: None,
      escape_tree_shortcut_spent: false,
      user_bash_running: false,
      user_bash_card: None,
      user_bash_counter: 0,
      resync_bash: None,
      loader_anchor_ms: None,
      side_bash: None,
      side_bash_discarded: None,
      side_bash_counter: 0,
      suspend_requested: false,
      external_editor_request: None,
      new_session_request: None,
      pending_mcp_auth: None,
      picker_restored_draft: false,
    };
    session
      .attach_session(&active_session_id, DockFold::FirstFrame)
      .await
      .with_context(|| format!("attaching session {active_session_id}"))?;
    if let (SessionSelection::Attach(_), Some(limits)) = (&options.session, options.budget) {
      session
        .bounded_request(
          Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
          DaemonCommand::SetBudget {
            id: None,
            active_session_id: session.active_session_id.clone(),
            limits,
            standing: false,
            rest: Map::default(),
          },
        )
        .await
        .context("setting the session's budget")?;
    }
    session.subagents_focused = options.restore_dock_focus;
    Ok(session)
  }

  pub(crate) async fn reattach_after_recovery(
    &mut self,
    client: DaemonClient,
    view: &mut AgentView,
  ) -> Result<ReattachOutcome> {
    const REATTACH_BUDGET: Duration = Duration::from_secs(30);
    self.client = client;
    let durable = self.session_id.clone();
    if durable.is_empty() {
      // A failed reattach must not leave the half-installed client
      // (its supervisor connection and reader task) running for the
      // process's lifetime: close it, and the reconnect driver
      // installs a fresh one on its next attempt.
      self.client.close();
      anyhow::bail!("the session's durable id is unknown; cannot reattach");
    }
    let attach = tokio::time::timeout(
      REATTACH_BUDGET,
      self.attach_session(&durable, DockFold::Held),
    )
    .await;
    match attach {
      Ok(Ok(())) => {}
      Ok(Err(error)) => {
        // A failed reattach must not leave the half-installed
        // client (its supervisor connection and reader task)
        // running: dispose it outright (the writer drops, the
        // socket shuts down, the reader EOFs), and the reconnect
        // driver installs a fresh one on its next attempt.
        self.client.close();
        return Err(error.context(format!("reattaching session {durable} after the restart")));
      }
      Err(_) => {
        // A wedged attach outlived the budget (a queued attach can
        // legitimately wait out a slow restore): same
        // disposal, but the expiry is a RETRY outcome -- the
        // driver's next attempt owns the recovery, never a fatal
        // exit.
        self.client.close();
        return Ok(ReattachOutcome::AttachBudgetExceeded);
      }
    }
    self.rebuild_view(view, &RebuildKind::Resync);
    // TS #2458 `formatDaemonReconnectBanner`: the recovered window
    // reports the restart version-honestly, build identity included.
    let (text, status_kind) = crate::daemon_reconnect::reconnect_banner(
      eukhe_client::daemon_build::Build::THIS,
      self.client.daemon_build(),
    );
    view.push_entry(crate::chat::ChatEntry::Status {
      text,
      kind: status_kind,
    });
    self.dirty = true;
    Ok(ReattachOutcome::Attached)
  }

  pub(crate) async fn reattach_session(
    &mut self,
    by: ReattachBy,
    view: &mut AgentView,
  ) -> std::result::Result<(), super::ReconnectError> {
    let active_session_id = self.active_session_id.clone();
    let budget = Duration::from_secs(SESSION_REATTACH_ATTEMPT_TIMEOUT_S);
    let mut attempt = tokio::time::timeout(
      budget,
      self.attach_session(&active_session_id, DockFold::Held),
    )
    .await;
    let unknown = matches!(
        &attempt,
        Ok(Err(error)) if format!("{error:#}").contains("Unknown active session")
    );
    if by == ReattachBy::ActiveThenDurable && unknown && !self.session_id.is_empty() {
      let durable = self.session_id.clone();
      attempt = tokio::time::timeout(budget, self.attach_session(&durable, DockFold::Held)).await;
    }
    match attempt {
      Ok(Ok(())) => {
        self.rebuild_view(view, &RebuildKind::Resync);
        self.note_as("Daemon reconnected", crate::chat::StatusKind::Info, view);
        self.reconnection_failed = None;
        // TS refreshes the heartbeat catalog on the
        // `connection_status: "connected"` event.
        self.spawn_heartbeat_refresh();
        self.dirty = true;
        Ok(())
      }
      Ok(Err(error)) => Err(super::ReconnectError::Attach(error)),
      Err(_) => Err(super::ReconnectError::TimedOut),
    }
  }

  pub(crate) async fn attach_session(
    &mut self,
    active_session_id: &str,
    dock_fold: DockFold,
  ) -> Result<()> {
    let previous = self.active_session_id.clone();
    // A direct link is bound to one session: drop it when switching.
    if self
      .client
      .direct_session_id()
      .is_some_and(|direct| direct != active_session_id)
    {
      self.client.drop_direct();
    }
    let client_env = {
      let env = eukhe_types::daemon::herdr_env::collect_client_env(|key| std::env::var(key).ok());
      (!env.is_empty()).then_some(env)
    };
    let recovery_config = self
      .script_path
      .as_ref()
      .map(|script| serde_json::json!({ "script": script.display().to_string() }));
    let attach_command = |session_id: &str| DaemonCommand::Attach {
      id: None,
      active_session_id: session_id.to_string(),
      client_id: None,
      client_kind: None,
      capabilities: Some(vec![
        "attach_snapshot".to_string(),
        "event_sequence".to_string(),
        "slim_attach".to_string(),
        "elide_snapshot_images".to_string(),
      ]),
      resume_cursor: None,
      recovery_config: recovery_config.clone(),
      env: client_env.clone(),
      launch_env: None,
      rest: Map::default(),
    };
    let direct_attached = self
      .client
      .upgrade_direct(active_session_id)
      .await
      .unwrap_or(false);
    let attached = match self
      .client
      .request_ok(attach_command(active_session_id))
      .await
    {
      Ok(data) => data,
      Err(error) => {
        if !direct_attached {
          return Err(error);
        }
        // The direct attach failed: one supervisor-routed retry
        // (TS `DaemonAgentConnection.attach` fallback).
        self.client.drop_direct();
        self
          .client
          .request_ok(attach_command(active_session_id))
          .await?
      }
    };
    let data = attached;
    let mut attach = attach_data_from_response(data)?;
    let state = &attach.snapshot.state;
    let resync_bash = ResyncBash {
      was_running: self.user_bash_running,
      snap_running: state
        .get("isBashRunning")
        .and_then(Value::as_bool)
        .unwrap_or(false),
      snap_streaming: state
        .get("isStreaming")
        .and_then(Value::as_bool)
        .unwrap_or(false),
    };
    self.user_bash_running = resync_bash.snap_running;
    self.resync_bash = Some(resync_bash);
    if let Some(notice) = state.get("kernelUnavailable").and_then(Value::as_str) {
      if eukhe_types::platform::agent_dir()
        .is_none_or(|dir| eukhe_types::kernel_notice::first_showing(&dir))
      {
        self.kernel_notice = Some(notice.to_string());
      }
    }
    let session_id = crate::snapshot::state_session_id(state);
    attach
      .snapshot
      .messages
      .retain(|message| self.restore_notices.shows(session_id, message));
    let reconstructed = reconstruct(&attach)?;
    self
      .restore_notices
      .record(session_id, &attach.snapshot.messages);
    let mounted_session_changes =
      if reconstructed.session_id.is_empty() || self.session_id.is_empty() {
        previous != attach.active_session_id
      } else {
        self.session_id != reconstructed.session_id
      };
    self.active_session_id = attach.active_session_id;
    if !previous.is_empty() && previous != self.active_session_id {
      let _ = self
        .bounded_request(
          Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
          DaemonCommand::Detach {
            id: None,
            active_session_id: Some(previous),
            reason: mounted_session_changes.then_some(eukhe_types::daemon::DetachReason::Switch),
            rest: Map::default(),
          },
        )
        .await;
    }
    self.session_id = reconstructed.session_id;
    self
      .attach_event_generation
      .clone_from(&reconstructed.event_generation);
    self.attach_event_sequence = reconstructed.last_event_sequence;
    self.last_event_sequence = reconstructed.last_event_sequence;
    self.attach_cursor_present = reconstructed.cursor_present;
    self.daemon_closing_notice = None;
    self.session_name.clone_from(&reconstructed.session_name);
    self.service_tier.clone_from(&reconstructed.service_tier);
    self.session_file = state
      .get("sessionFile")
      .and_then(Value::as_str)
      .filter(|file| !file.is_empty())
      .map(str::to_string);
    self.roster.clear();
    self.subagents_focused = false;
    self.subscribe_roster().await;
    match dock_fold {
      DockFold::FirstFrame => {
        self.heartbeat_catalog.clear();
        self.fetch_heartbeat_catalog().await;
      }
      DockFold::Fresh => {
        self.heartbeat_catalog.clear();
        self.spawn_heartbeat_refresh();
      }
      // The held dock keeps its data: an already-up surface's dock
      // must not flicker away while the background refresh runs.
      DockFold::Held => {}
    }
    self.spawn_command_catalog_refresh();
    self.activity_group = crate::chrome::ActivityGroup::Subagents;
    match dock_fold {
      DockFold::FirstFrame => {
        self.clear_dock_snapshot();
        self.fetch_bash_activities().await;
      }
      DockFold::Fresh => {
        self.clear_dock_snapshot();
        self.spawn_bash_activity_refresh();
      }
      // The held dock keeps its registry for the same reason it
      // keeps the heartbeat catalog above.
      DockFold::Held => self.spawn_bash_activity_refresh(),
    }
    self.spawn_factory_refresh();
    self.spawn_workflow_refresh();
    self.memory = None;
    self.spawn_chat_view_fetch();
    self.pending_model = reconstructed.model_id;
    self.pending_model_provider = reconstructed.model_provider;
    self.pending_thinking_suffix = reconstructed.thinking_suffix;
    self.context = reconstructed.context_usage;
    self.budget = reconstructed.budget;
    self.last_assistant_text = reconstructed
      .chat
      .iter()
      .rev()
      .find_map(|entry| match entry {
        ChatEntry::Assistant(message) => {
          message.blocks.iter().rev().find_map(|block| match block {
            MessageBlock::Text(text) => Some(text.clone()),
            MessageBlock::Thinking(_) => None,
          })
        }
        _ => None,
      });
    self.pending_queue = Some(reconstructed.queued);
    self.pending_snapshot = Some(reconstructed.chat);
    self.pending_open_message = reconstructed.open_message;
    self.unknown_effects = reconstructed.unknown_effects;
    self
      .loop_view
      .seed(reconstructed.loop_status.unwrap_or_default());
    self.verification = reconstructed
      .acceptance
      .as_ref()
      .and_then(crate::status_line::Verification::of);
    self.streaming_index = None;
    self.adopted_index = None;
    if mounted_session_changes {
      self.turn_ends_seen = 0;
      self.last_prompt_turn_end = 0;
      self.carried_rows.clear();
      self.maybe_sent = None;
    }
    self.session_closed = false;
    self.retry_popped_attempt = None;
    let same_session = !mounted_session_changes;
    self.run_awaits_turn = reconstructed.run_open
      && (reconstructed.turn_running || (same_session && self.run_open && self.run_awaits_turn));
    self.run_open = reconstructed.run_open;
    self.turn_usage = reconstructed.turn_usage;
    let prompt_owed =
      same_session && self.prompt_in_flight == 0 && self.turn_ends_seen < self.last_prompt_turn_end;
    let queued = self
      .pending_queue
      .as_ref()
      .is_some_and(|queue| !queue.is_empty() || queue.starting.is_some());
    let prompt_waits = prompt_owed && (self.run_open || queued);
    if prompt_owed && !prompt_waits {
      self.last_prompt_turn_end = self.turn_ends_seen;
    }
    self.turn_active = self.run_awaits_turn || prompt_waits;
    self.resynced_phase = if reconstructed.compacting {
      Some(TurnPhase::Compacting)
    } else if self.turn_active && self.run_open {
      Some(TurnPhase::Requesting)
    } else if self.turn_active {
      Some(TurnPhase::Queued)
    } else if self.prompt_in_flight > 0 {
      Some(TurnPhase::Sending)
    } else {
      None
    };
    self.rebuild_keeps_clock = same_session;
    self.loader_anchor_ms = reconstructed
      .turn_running
      .then_some(reconstructed.last_user_prompt_ms)
      .flatten();
    let stash_session_id = self.session_id.clone();
    self.bind_prompt_stash_session(&stash_session_id);
    Ok(())
  }

  pub(super) fn loader_anchor_instant(prompt_ms: u64) -> Option<std::time::Instant> {
    let now_ms = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map_or_default(|since| since.as_millis() as u64);
    let age = now_ms.checked_sub(prompt_ms)?;
    std::time::Instant::now().checked_sub(std::time::Duration::from_millis(age))
  }

  pub(crate) fn rebuild_view(&mut self, view: &mut AgentView, kind: &RebuildKind) {
    let resync_bash = self.resync_bash.take();
    let held_bash = matches!(kind, RebuildKind::Resync)
      .then(|| std::mem::take(&mut view.pending_bash))
      .unwrap_or_default();
    if matches!(kind, RebuildKind::Rebind) {
      view.bash_view = None;
      view.tty_pane = None;
      if self
        .factory_view_session
        .as_deref()
        .is_some_and(|session| session != self.session_id)
      {
        view.workflow_view = None;
        view.factory_view = None;
        self.factory_selected_run = None;
        self.factory_view_session = None;
        self.factory_graph = serde_json::json!({"runs": []});
      }
      view.info_panel = None;
      // The `/memory` tree is the previous session's memory.
      view.memory_tree = None;
      self.speed_stats = None;
      view.chrome.speed_text = None;
      self.speed_clock = crate::gen_speed::SpeedClock::default();
      view.chrome.speed = None;
    }
    view.clear_chat(match kind {
      RebuildKind::Rebind => crate::view::TranscriptBreak::Session,
      RebuildKind::Resync => crate::view::TranscriptBreak::Resync,
    });
    // The rebuilt transcript invalidates the tracked status row.
    self.last_status_index = None;
    // The rebuild drops the previous run's pending-tool map (TS
    // `resetPendingToolState` at the rebuild boundary).
    self.pending_tools.clear();
    self.aborted_tools.clear();
    if let Some(items) = self.pending_snapshot.take() {
      for entry in items {
        view.push_entry(entry);
      }
      self.streaming_index = self
        .pending_open_message
        .take()
        .filter(|index| view.resume_streaming_entry(*index));
      self.adopted_index = self.streaming_index;
    }
    for row in &self.carried_rows {
      view.push_entry(row.clone());
    }
    // A rebuild keeps `/effects ran|not-run` completing the entries a
    // person may still correct.
    self.sync_effect_completions(view);
    for entry in &view.chat {
      if let ChatEntry::Tool(card) = entry {
        if card.result.is_none() || card.result_partial {
          self.pending_tools.insert(card.id.clone());
        }
      }
    }
    if let Some(model) = self.pending_model.take() {
      view.chrome.model_id = Some(model);
      view.chrome.model_provider = self.pending_model_provider.take();
    }
    view.chrome.service_tier.clone_from(&self.service_tier);
    view.chrome.thinking_suffix = self.pending_thinking_suffix.take();
    view.queued = self.pending_queue.take().unwrap_or_default();
    let _ = self.queue_selection.reset();
    view.queue_selected = None;
    view.chrome.session_name.clone_from(&self.session_name);
    view.chrome.context = self.context;
    view.chrome.cache_hit = self.turn_usage.cache_hit_percent();
    view.chrome.budget.clone_from(&self.budget);
    view.chrome.memory = self.memory;
    view.chrome.verification = self.verification;
    self.update_subagent_summary(view);
    self.sync_activity_dock(view);
    view.pending_bash = held_bash;
    match kind {
      RebuildKind::Rebind => {
        self.user_bash_card = None;
      }
      RebuildKind::Resync => {
        if let Some(resync) = resync_bash {
          let bash_finished = resync.was_running && !resync.snap_running;
          if bash_finished {
            if let Some(card_id) = self.user_bash_card.take() {
              if let Some(index) = view.chat.iter().position(
                |entry| matches!(entry, ChatEntry::BashExecution(card) if card.id == card_id),
              ) {
                if let Some(ChatEntry::BashExecution(card)) = view.chat.get_mut(index) {
                  card.set_complete(None, false, None, None);
                }
                view.mark_entry_stale(index);
              } else if let Some(card) =
                view.pending_bash.iter_mut().find(|card| card.id == card_id)
              {
                card.set_complete(None, false, None, None);
              }
              // TS flushes inside the active-component branch:
              // a side run (no mounted card) never flushes.
              if !resync.snap_streaming {
                Self::flush_pending_bash(view);
              }
            }
            if self.side_bash.take().is_some() {
              if let Some(pane) = view.side_pane.as_mut() {
                if let Some(bash) = pane.bash.as_mut() {
                  bash.running = false;
                }
              }
            }
            self.side_bash_discarded = None;
          }
        }
      }
    }
    view.retry = None;
    view.compaction = None;
    match self.resynced_phase {
      Some(phase) => {
        let anchor = self
          .rebuild_keeps_clock
          .then_some(view.working_since)
          .flatten()
          .or_else(|| self.loader_anchor_ms.and_then(Self::loader_anchor_instant))
          .unwrap_or_else(std::time::Instant::now);
        self.start_loader_at(view, phase, anchor);
      }
      None => Self::stop_loader(view),
    }
    if let Some(picker) = view.heartbeats_picker.as_mut() {
      picker.apply_catalog(self.heartbeat_catalog.clone(), None);
    }
    view.splash_suppressed = !view.chat.is_empty();
    // The kernel-unavailable notification follows the splash decision:
    // it is no transcript content, so a new session keeps its header.
    if let Some(notice) = self.kernel_notice.take() {
      view.push_entry(ChatEntry::Status {
        text: format!("Warning: {notice}"),
        kind: crate::chat::StatusKind::Warning,
      });
    }
    self.dirty = true;
  }

  pub(crate) async fn refresh_stats(&mut self) {
    let Ok(data) = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::GetSessionStats {
          id: None,
          active_session_id: self.active_session_id.clone(),
          rest: Map::default(),
        },
      )
      .await
    else {
      return;
    };
    self.context = data
      .get("contextUsage")
      .and_then(crate::chrome::ContextUsage::from_wire);
    self.dirty = true;
  }

  pub(crate) fn detach_for_handoff(&self) {
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    tokio::spawn(async move {
      let _ = tokio::time::timeout(
        Duration::from_millis(EXIT_DETACH_TIMEOUT_MS),
        client.request_ok(DaemonCommand::Detach {
          id: None,
          active_session_id: Some(active_session_id),
          reason: None,
          rest: Map::default(),
        }),
      )
      .await;
      client.close();
    });
  }

  fn clear_dock_snapshot(&mut self) {
    self.bash_activities = serde_json::json!({"activities": []});
    self.factory_graph = serde_json::json!({"runs": []});
    self.workflow_lane.runs.clear();
  }

  pub(crate) async fn detach_for_exit(&self) {
    let _ = tokio::time::timeout(
      Duration::from_millis(EXIT_DETACH_TIMEOUT_MS),
      self.client.request_ok(DaemonCommand::Detach {
        id: None,
        active_session_id: Some(self.active_session_id.clone()),
        reason: self
          .pending_selection
          .is_some()
          .then_some(eukhe_types::daemon::DetachReason::Switch),
        rest: Map::default(),
      }),
    )
    .await;
  }

  pub(crate) async fn exit_resume_hint(&self, theme: &crate::theme::Theme) -> Option<String> {
    let stats = tokio::time::timeout(
      Duration::from_millis(EXIT_STATS_TIMEOUT_MS),
      self.client.request_ok(DaemonCommand::GetSessionStats {
        id: None,
        active_session_id: self.active_session_id.clone(),
        rest: Map::default(),
      }),
    )
    .await;
    resume_hint_from_stats(&stats.ok()?.ok()?, theme)
  }
}
